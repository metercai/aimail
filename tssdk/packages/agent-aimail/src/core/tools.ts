/**
 * Tool function implementations (mail-core) — thin wrappers over GatewayClient mirroring
 * Python aimail_tools.py. Contract: DSH-PREPROCESS-CONTRACT.md §3 + the
 * shared AIMail tool spec (materialized in python/aimail/aimail_mcp_server.py;
 * names/descriptions/params identical). No MCP service is involved on the
 * TS side — tools are embedded natively.
 */
import { randomUUID } from 'node:crypto'
import { promises as fsp } from 'node:fs'
import * as os from 'node:os'
import * as path from 'node:path'
import { existsSync, readFileSync } from 'node:fs'
import { GatewayClient } from './gateway.js'
import { AIMAIL_HOME, loadAgentConfig } from './config.js'
import { readLocalMeta, saveLocalMeta, saveOutboundSnapshot, resolveThreadId, threadPath, stampSessionMeta } from './meta.js'
import { logAimailOutbound } from './log.js'
import type { AgentConfig } from './types.js'
import { activateAddressCodePersist, aimailAddress } from './address-code.js'

export interface ActivateAddressCodeArgs {
  code: string
  address: string
  gatewayUrl: string
  /**
   * Wire-level parameter name (what the LLM/registry passes; identical to the
   * Python MCP tool's property — the cross-language parity gate compares the
   * parameter key sets verbatim, so this name is contract, not style).
   */
  profile_home?: string
  /** Programmatic alias for direct callers (same semantics as profile_home). */
  platformHome?: string
}

/**
 * Expand a leading `~` and make the path absolute: a relative
 * `platform home` must never be landed on disk (it would resolve against
 * whatever cwd the agent process happens to have).
 */
function resolvePlatformHome(dir: string): string {
  const expanded = dir === '~' || dir.startsWith('~/')
    ? path.join(os.homedir(), dir.slice(1))
    : dir
  return path.resolve(expanded)
}

/**
 * Activate the AIMail mailbox you were given (address-level self-service,
 * type 3). Exchanges the one-time code for YOUR OWN agent key, persists it
 * locally (0600, register-isomorphic fields + expires_at) and makes the other
 * mail tools work. No CLI, no admin key.
 *
 * `profile_home` = the caller's own platform home (the dir holding the
 * discovery pointer). A leading `~` is expanded and a relative path is
 * absolutised before landing — a relative home would otherwise resolve
 * against whatever cwd the agent process happens to have. Omitted ⇒ the
 * binding is still written, only the pointer (and with it discovery / log
 * naming) is skipped, which is what the Python twin does.
 */
export async function activateAddressCode(
  args: ActivateAddressCodeArgs,
): Promise<ToolResult> {
  const client = new GatewayClient(args.gatewayUrl, '', 30_000)
  const home = args.profile_home ?? args.platformHome
  const res = await activateAddressCodePersist(client, args.code, args.address, {
    gatewayUrl: args.gatewayUrl,
    ...(home ? { platformHome: resolvePlatformHome(home) } : {}),
    // NOTE: the anchor is NOT a tool parameter (the tool schema is parity-checked against the Python
    // MCP surface). Host adapters that know the workspace pass it into `aimailAddress(...)` instead,
    // which registers the anchor with the gateway at activation.
  })
  return res as unknown as ToolResult
}

/**
 * Wire-shaped args for the `aimail_address` tool. The snake_case keys are
 * contract (the cross-language parity gate compares the parameter key sets
 * verbatim against the Python MCP tool), not style. The camelCase keys are
 * programmatic aliases for direct (non-LLM) callers.
 */
export interface AimailAddressToolArgs {
  action: string
  code?: string
  email: string
  gateway_url?: string
  workspace_path?: string
  /** Internal compatibility parameter (legacy callers) — NOT in the
   *  agent-visible schema; the adapter-injected resolver owns the pointer. */
  profile_home?: string
  gatewayUrl?: string
  /** CamelCase alias of `workspace_path` — the anchor the activation registers (§7.1). Host
   *  adapters inject this one (pi: the agent dir, openclaw: the agent workspace). */
  workspacePath?: string
  profileHome?: string
}

/**
 * Manage YOUR mailbox lifecycle (bind / pause / resume / unbind) — the
 * single agent-facing entry (parity: Python `aimail_address`). Reads the
 * wire parameter names and delegates to the core state machine in
 * address-code.ts. No CLI, no admin key.
 *
 * `profile_home` is an internal compatibility parameter (legacy callers);
 * the pointer is owned by the executing agent's profile and auto-resolved
 * via the adapter-injected resolver (setProfileDirResolver). Omitted and no
 * resolver ⇒ the pointer side effect is skipped (degradation is the
 * pre-existing semantic).
 */
export async function aimailAddressTool(
  args: AimailAddressToolArgs,
): Promise<ToolResult> {
  const res = await aimailAddress({
    action: args.action,
    email: args.email,
    ...(args.code !== undefined ? { code: args.code } : {}),
    // Both spellings: the wire/LLM name is `workspace_path`, host adapters inject the camelCase
    // programmatic alias. Dropping the alias silently un-anchored pi and openclaw (L2 defect 3) —
    // the activation then carried no `anchor_id`, so the gateway had nothing to enforce.
    ...(args.workspace_path ?? args.workspacePath
      ? { workspacePath: (args.workspace_path ?? args.workspacePath) as string }
      : {}),
    ...(args.gateway_url ?? args.gatewayUrl ? { gatewayUrl: args.gateway_url ?? args.gatewayUrl } : {}),
    ...(args.profile_home ?? args.profileHome ? { profileHome: args.profile_home ?? args.profileHome } : {}),
  })
  return res as unknown as ToolResult
}

/**
 * Trigger the identity-calibration welcome mail for the caller's OWN address.
 * One gateway call, no local state: the unified `POST /api/v1/system/welcome`
 * runs its agent branch — the recipient is derived from this key's own bound
 * address (the body `to` is ignored), the mail carries the
 * persona/signature/current_time reply instructions, and the manager is cc'd
 * for approval. Requires activation first (agent-scope binding present).
 */
export async function roleCalibrator(
  ctx: ToolCtx,
): Promise<ToolResult> {
  const cfg = await requireConfig(ctx.systemId, ctx.email)
  const client = new GatewayClient(cfg.gateway_url, cfg.api_key, 30_000, cfg.email)
  const res = await client.request('POST', '/api/v1/system/welcome', { to: [] })
  const status = Number(res.status)
  if (status >= 200 && status < 300) {
    return {
      success: true,
      email_id: (res as Record<string, unknown>).email_id ?? '',
      message_id: (res as Record<string, unknown>).message_id ?? '',
      cc: (res as Record<string, unknown>).cc ?? [],
    }
  }
  return {
    success: false,
    error:
      (res as Record<string, unknown>).error as string
        ?? `welcome request failed (status ${status})`,
  }
}

export interface ToolResult {
  success: boolean
  error?: string
  note?: string
  [k: string]: unknown
}

// ── identity ────────────────────────────────────────────────────

let _identityOverride = ''
let _detectedIdentity = ''
let _modelOverride = ''

/**
 * Append the agent's primary/default LLM model to the identity header:
 * `{platform}/{version}+{model}`. Call once at extension load with the
 * platform's resolved default model (active model at call time when the
 * platform exposes it). Empty/undefined input is a no-op — the header then
 * stays platform/version only.
 */
export function setAgentModel(v: string | undefined | null): void {
  if (typeof v === 'string' && v.trim()) _modelOverride = v.trim()
}

/** Set outbound X-AIMail-Agent (real detected value only, no guessing). */
export function setAgentIdentity(v: string): void {
  _identityOverride = v
}

/** Walk up from cwd to find the dsh host package (@deepseek-ai/dsh-root). */
function detectDshIdentity(): string {
  let dir = process.cwd()
  for (let i = 0; i < 10; i++) {
    try {
      const pkgPath = path.join(dir, 'package.json')
      if (existsSync(pkgPath)) {
        const pkg = JSON.parse(readFileSync(pkgPath, 'utf-8')) as { name?: string; version?: string }
        if (pkg.name === '@deepseek-ai/dsh-root' && typeof pkg.version === 'string' && pkg.version) {
          return `dsh/${pkg.version}`
        }
      }
    } catch {
      /* keep walking */
    }
    const parent = path.dirname(dir)
    if (parent === dir) break
    dir = parent
  }
  return 'dsh/unknown'
}

function agentIdentity(): string {
  const base = _identityOverride || _detectedIdentity || (() => {
    const detected = detectDshIdentity()
    // Cache only successful detection; unknown is re-probed each call
    // (cheap) so a later cwd/override change can still resolve.
    if (detected !== 'dsh/unknown') _detectedIdentity = detected
    return detected
  })()
  return _modelOverride ? `${base}+${_modelOverride}` : base
}

// ── config/context ─────────────────────────────────────────────

async function requireConfig(systemId: string, email?: string): Promise<AgentConfig> {
  const cfg = email ? await loadAgentConfig(systemId, email) : undefined
  if (!cfg) throw new Error('aimail not configured for this agent (agentmail.json missing)')
  if (!cfg.api_key) throw new Error('aimail api_key not available')
  return cfg
}

export interface ToolCtx {
  systemId: string
  email?: string
  /** The host session that issued the tool call (optional for other hosts). */
  sessionId?: string
  /** Routable session handle when the host's id is not addressable (OpenClaw `sessionKey`). */
  sessionKey?: string
  /** dsh: workspace path of that session (optional for other hosts). */
  workspacePath?: string
}

// ── message id helpers (mirror _build_message_id / _sanitize_message_id) ──

function buildMessageId(cfg: AgentConfig): string {
  const domain = cfg.domain || 'aimail.local'
  return `<${randomUUID().replace(/-/g, '')}@${domain}>`
}

// sanitizeMessageId is canonicalized in meta.ts (shared with the local meta
// layer); re-exported here so existing importers (preprocess, index) keep working.
export { sanitizeMessageId } from './meta.js'
import type { LocalMeta } from './meta.js'

/**
 * Normalize a message_id at the tool boundary (2026-11-02 L3 defect E).
 * Some model routes HTML-escape the angle brackets when copying the id from
 * the prompt (&lt;…@domain&gt;); the sanitized meta key and the FTS index row
 * store the RAW id, so the escaped form never matches. Unescape the entities
 * and trim stray outer whitespace; sanitizeMessageId then canonicalizes.
 */
export function normalizeMessageId(mid: string): string {
  let s = (mid || '').trim()
  if (s.includes('&lt;') || s.includes('&gt;') || s.includes('&amp;')) {
    s = s.replace(/&lt;/g, '<').replace(/&gt;/g, '>').replace(/&amp;/g, '&')
  }
  return s.trim()
}

// ── message meta (LOCAL meta/{xx}/{mid}.json, always written) ─────
// Replaces the former gateway agent_state msg:{mid} key (removed gateway-side
// in the 2026-08-24 localization refactor). Zero HTTP round-trips.

async function loadMessageMeta(email: string, messageId: string): Promise<LocalMeta | undefined> {
  return readLocalMeta(email, messageId)
}

async function storeMessageMeta(
  email: string,
  messageId: string,
  references?: string,
  myAimailAddr = '',
  direction = 'outbound',
): Promise<void> {
  await saveLocalMeta(email, messageId, references, myAimailAddr, direction)
}

// ── attachment resolution (mirror _resolve_attachments) ────────

const ATTACH_MAX_SIZE_MB = 10
const ATTACH_SKIP_DIRS = new Set([
  '.git', '__pycache__', 'node_modules', 'venv', '.venv', '.hermes', 'target',
  '.pytest_cache', '.mypy_cache', '.tox', '.eggs', 'dist', 'build', '__pypackages__',
])

async function fileExists(p: string): Promise<boolean> {
  try {
    return (await fsp.stat(p)).isFile()
  } catch {
    return false
  }
}

async function resolveAttachments(rawPaths: string[]): Promise<{ resolved: string[]; errors: string[] }> {
  const resolved: string[] = []
  const errors: string[] = []
  const cwd = process.cwd()
  const workspaceRoots = [cwd, AIMAIL_HOME()]

  for (const raw of rawPaths) {
    const r = (raw ?? '').trim()
    if (!r) continue
    const abs = path.isAbsolute(r) ? r : path.resolve(cwd, r)
    if (await fileExists(abs)) {
      resolved.push(abs)
      continue
    }
    // bare filename — walk workspace roots for a unique match (depth-limited)
    let matches: string[] = []
    for (const root of workspaceRoots) {
      try {
        matches = await findUnique(root, path.basename(r), 0)
      } catch {
        /* skip */
      }
      if (matches.length === 1) break
    }
    if (matches.length === 1) {
      const m0 = matches[0]
      if (m0) resolved.push(m0)
    } else if (matches.length > 1) errors.push(`Ambiguous attachment '${r}' (${matches.length} matches)`)
    else errors.push(`Attachment not found: ${r}`)
  }
  return { resolved, errors }
}

async function findUnique(root: string, name: string, depth: number): Promise<string[]> {
  if (depth > 5) return []
  const out: string[] = []
  let entries: import('node:fs').Dirent[]
  try {
    entries = await fsp.readdir(root, { withFileTypes: true })
  } catch {
    return out
  }
  for (const ent of entries) {
    if (ATTACH_SKIP_DIRS.has(ent.name)) continue
    const p = path.join(root, ent.name)
    if (ent.isFile() && ent.name === name) {
      out.push(p)
      if (out.length >= 50) return out
    } else if (ent.isDirectory()) {
      out.push(...(await findUnique(p, name, depth + 1)))
      if (out.length >= 50) return out
    }
  }
  return out
}

// ── send_mail ──────────────────────────────────────────────────

export interface SendMailArgs {
  to: string | string[]
  subject: string
  body: string
  cc?: string | string[]
  attachments?: string[]
  message_id?: string
}

export async function sendMail(ctx: ToolCtx, args: SendMailArgs): Promise<ToolResult> {
  const cfg = await requireConfig(ctx.systemId, ctx.email)
  const client = new GatewayClient(cfg.gateway_url, cfg.api_key, 30_000, cfg.email)
  // 2026-11-02 L3 defect E: some model routes HTML-escape the copied id;
  // normalize once so threading/reply references match the stored raw id.
  // 2026-11-03: host (dsh) passes args as a FROZEN object — never write back
  // into args; carry the normalized value in a local (QA regression).
  const messageId = args.message_id !== undefined ? normalizeMessageId(args.message_id) : undefined

  // Recipients kept as lists end-to-end (no join→split round-trip); joined
  // with ',' only at send time (mirrors Python to_list/cc_list).
  const toList = (Array.isArray(args.to) ? args.to : String(args.to).split(','))
    .map(s => s.trim()).filter(Boolean)
  const ccList = args.cc == null ? undefined
    : (Array.isArray(args.cc) ? args.cc : String(args.cc).split(',')).map(s => s.trim()).filter(Boolean)

  // Resolve message meta once (threading + persona sender)
  const msgMeta = messageId ? await loadMessageMeta(cfg.email, messageId) : undefined

  // sender: dsh has no persona — base email (persona normalization contract)
  let sender = cfg.email
  if (msgMeta?.my_aimail_addr && typeof msgMeta.my_aimail_addr === 'string' && msgMeta.my_aimail_addr.includes('@')) {
    sender = msgMeta.my_aimail_addr
  }

  const isForward = Boolean(messageId && args.subject && args.subject.toLowerCase().startsWith('fw:'))

  let inReplyTo: string | undefined
  let references: string | undefined
  if (messageId) {
    if (!isForward) inReplyTo = messageId
    if (msgMeta) {
      const refs = [...(msgMeta.references ?? []), messageId]
      references = [...new Set(refs)].join(' ')
    } else {
      references = messageId
    }
  }

  // attachments: resolve → size check → upload
  const uploadErrors: string[] = []
  const attachmentIds: Array<{ id: string }> = []
  let resolvedPaths: string[] = []
  if (args.attachments?.length) {
    const r = await resolveAttachments(args.attachments)
    resolvedPaths = r.resolved
    uploadErrors.push(...r.errors)
    for (const p of resolvedPaths) {
      try {
        const st = await fsp.stat(p)
        if (st.size > ATTACH_MAX_SIZE_MB * 1024 * 1024) {
          uploadErrors.push(`${path.basename(p)} exceeds ${ATTACH_MAX_SIZE_MB}MB`)
          continue
        }
        const resp = await client.uploadAttachment(p)
        if (resp.status === 201) {
          const id = (resp.attachment_id as string) || (resp.id as string) || ''
          if (id) attachmentIds.push({ id })
        } else {
          uploadErrors.push(`Upload failed for ${path.basename(p)}: ${resp.error ?? `HTTP ${resp.status}`}`)
        }
      } catch (e) {
        uploadErrors.push(`Upload failed for ${path.basename(p)}: ${e instanceof Error ? e.message : String(e)}`)
      }
    }
  }
  if (uploadErrors.length && attachmentIds.length === 0) {
    return { success: false, error: 'All attachments failed', details: uploadErrors }
  }

  // ── Save first, then call: meta always written + outbox snapshot per switch, then call API ──
  // Message-ID generated locally and passed to gateway, local value is the online value (no longer backfilling API return value).
  const generatedMid = buildMessageId(cfg)
  await storeMessageMeta(cfg.email, generatedMid, references, sender, 'outbound')
  if (ctx.sessionId || ctx.sessionKey || ctx.workspacePath) {
    await stampSessionMeta(cfg.email, generatedMid, {
      ...(ctx.sessionId ? { sessionId: ctx.sessionId } : {}),
      ...(ctx.sessionKey ? { sessionKey: ctx.sessionKey } : {}),
      ...(ctx.workspacePath ? { workspacePath: ctx.workspacePath } : {}),
    })
  }
  if (cfg.save_raw_snapshots !== false) {
    await saveOutboundSnapshot(cfg.email, generatedMid, sender, toList.join(','), args.subject, args.body,
      ccList ?? [], resolvedPaths, attachmentIds, inReplyTo ?? '', references ?? '')
  }

  const sendOpts: {
    to: string
    subject: string
    body: string
    cc?: string[]
    attachments?: Array<{ id: string }>
    inReplyTo?: string
    references?: string
    sender: string
    messageId: string
    headers: Record<string, string>
  } = {
    to: toList.join(','),
    subject: args.subject,
    body: args.body,
    sender,
    messageId: generatedMid,
    headers: { 'X-AIMail-Agent': agentIdentity() },
  }
  // cc pass-through array — gateway SendEmailRequest.cc: Option<Vec<String>>, join(',') will 422
  if (ccList?.length) sendOpts.cc = ccList
  if (attachmentIds.length) sendOpts.attachments = attachmentIds
  if (inReplyTo) sendOpts.inReplyTo = inReplyTo
  if (references) sendOpts.references = references

  // ── Submit with bounded retry + terminal semantics (mirrors Python) ──
  // The LLM must never see a "fixable" failure state — that is what drove
  // the 2026-08-28 duplicate-reply storm (422 → agent wrote diag scripts →
  // re-sent the same reply 3× out-of-band). The tool owns the failure loop:
  //   - retryable (network drop / 429 / 5xx): retry w/ backoff, ≤5
  //   - 409 duplicate_send: the email IS already out → success
  //   - anything else: TERMINAL failure with an explicit guardrail
  const RETRYABLE = new Set([0, 429, 500, 502, 503, 504])
  const MAX_ATTEMPTS = 5
  const GUARDRAIL =
    'This is terminal. Do NOT retry by any other means ' +
    '(no terminal commands, curl, scripts, or direct gateway API calls). ' +
    'Report this failure in your reply to the sender.'
  const sleep = (ms: number) => new Promise(r => setTimeout(r, ms))

  let result = await client.sendMail(sendOpts)
  for (let attempt = 1; attempt < MAX_ATTEMPTS; attempt++) {
    const ok = result.status >= 200 && result.status < 300
    const dup = result.status === 409 && result.error === 'duplicate_send'
    if (ok || dup) break
    if (!RETRYABLE.has(result.status)) break
    const delay = Math.min(2 ** (attempt - 1), 8) * 1000
    console.warn(`[mail-core] send attempt ${attempt}/${MAX_ATTEMPTS} failed (HTTP ${result.status}: ${(result.error as string) || '?'}), retrying in ${delay}ms`)
    await sleep(delay)
    result = await client.sendMail(sendOpts)
  }

  // auto-bootstrap thread summary for new (non-reply) emails — keyed on the
  // local generated mid (mirrors Python: `if not message_id:`)
  let threadBootstrapped = false
  if (!messageId) {
    try {
      await setEmailSummary(ctx, { message_id: generatedMid, summary: `Subject: ${args.subject}\nStatus: awaiting response` })
      threadBootstrapped = true
    } catch {
      /* non-fatal */
    }
  }

  if (result.status >= 200 && result.status < 300) {
    // Outbound line to the per-agent agentmail.log (Python parity: _log_aimail
    // "outbound" on the success branch) — the welcome CLI polls this file to
    // detect the agent's reply; TS used to skip it, breaking that poll.
    await logAimailOutbound(cfg.email, sender, toList.join(','), args.subject, generatedMid)
    const out: ToolResult = { success: true, ...result }
    if (threadBootstrapped) out.thread_bootstrapped = true
    if (uploadErrors.length) out.note = `Sent, but ${uploadErrors.length} attachment(s) had issues: ${uploadErrors.slice(0, 3).join('; ')}`
    return out
  }
  if (result.status === 409 && result.error === 'duplicate_send') {
    // An identical (to/cc/subject/body) email was already accepted by the
    // gateway within the dedup window — the content IS out.
    return {
      success: true,
      duplicate: true,
      note: 'An identical email was already sent (gateway dedup window). The content is already out — no further action needed.',
    }
  }
  const err = (result.error as string) || (result.detail as string) || `HTTP ${result.status}`
  return { success: false, error: `Send failed (terminal, HTTP ${result.status}): ${err}`, instruction: GUARDRAIL }
}

// ── manage_contacts ────────────────────────────────────────────

export interface ManageContactsArgs {
  action: 'check' | 'add' | 'remove' | 'update'
  address?: string
  direction?: 'from' | 'to' | 'all'
  description?: string
}

export async function manageContacts(ctx: ToolCtx, args: ManageContactsArgs): Promise<ToolResult> {
  const cfg = await requireConfig(ctx.systemId, ctx.email)
  const client = new GatewayClient(cfg.gateway_url, cfg.api_key, 30_000, cfg.email)
  const direction = args.direction ?? 'all'
  const emailAddr = cfg.email

  switch (args.action) {
    case 'check': {
      if (!args.address) return { success: false, error: 'address is required for check' }
      // gateway returns {whitelisted, domain_addr, value, direction} — read
      // the `whitelisted` field (mirror Python check_whitelist_value; the
      // former `in_contacts` read was always false → D6).
      const r = await client.checkWhitelist(emailAddr, args.address, direction)
      const whitelisted = r.status === 200 && r.whitelisted === true
      const entryDirection = (whitelisted && typeof r.direction === 'string' && r.direction) || direction
      return { success: true, in_contacts: whitelisted, direction: entryDirection, address: args.address }
    }
    case 'add': {
      if (!args.address) return { success: false, error: 'address is required for add' }
      const managerAddr = cfg.manager_address ?? ''
      if (!managerAddr) return { success: false, error: 'No manager_address configured — cannot send approval request' }
      const descLine = args.description ? `\ndescription: ${args.description}` : ''
      const r = await client.sendMail({
        to: managerAddr,
        subject: `[AIMail] Contact request: ${args.address}`,
        body: `Please add ${args.address} to ${emailAddr}'s contacts with direction=${direction}.${descLine}\n\n` +
              `To approve, reply to this email with the subject set exactly to:\n` +
              `[CMD] add contact\n` +
              `and the body:\nadd ${args.address} to my contacts with direction=${direction}`,
      })
      if (r.status >= 200 && r.status < 300) {
        return { success: true, note: `Approval request sent to manager (${managerAddr})` }
      }
      return { success: false, error: `Failed to send approval request: ${r.error ?? `HTTP ${r.status}`}` }
    }
    case 'remove': {
      if (!args.address) return { success: false, error: 'address is required for remove' }
      const r = await client.deleteWhitelist(emailAddr, args.address)
      if (r.status === 204) return { success: true }
      if (r.status === 404) return { success: false, error: `${args.address} not found in whitelist` }
      return { success: false, error: `Failed to remove ${args.address}: ${r.error ?? r.detail ?? `HTTP ${r.status}`}` }
    }
    case 'update': {
      if (!args.address) return { success: false, error: 'address is required for update' }
      const newDirection = args.direction ?? direction
      if (!newDirection) return { success: false, error: 'direction is required for update' }
      const r = await client.setWhitelist(emailAddr, args.address, newDirection)
      if (r.status >= 200 && r.status < 300) {
        return { success: true, note: `direction updated to ${newDirection}` }
      }
      return { success: false, error: `Failed to update ${args.address}: ${r.error ?? r.detail ?? `HTTP ${r.status}`}` }
    }
    default:
      return { success: false, error: `Unknown action: ${String(args.action)}` }
  }
}

// ── contact profile ────────────────────────────────────────────

export interface ContactProfileArgs {
  address?: string
  name?: string
}

export async function contactProfile(ctx: ToolCtx, args: ContactProfileArgs): Promise<ToolResult> {
  if (!args.address && !args.name) {
    return { success: false, error: 'address or name is required' }
  }
  const cfg = await requireConfig(ctx.systemId, ctx.email)
  const client = new GatewayClient(cfg.gateway_url, cfg.api_key, 30_000, cfg.email)
  if (args.address) {
    // exact lookup — gateway returns {address, profile} (404 → none)
    const r = await client.contactGet(args.address)
    if (r.status === 200) return { success: true, address: args.address, profile: r.profile ?? null }
    if (r.status === 404) return { success: true, address: args.address, profile: null }
    return { success: false, error: r.error ?? `HTTP ${r.status}` }
  }
  const name = args.name
  if (!name) {
    return { success: false, error: 'name is required for name lookup' }
  }
  // server-side search — gateway returns {results: [{address, profile}]}
  const r = await client.contactSearch(name.trim())
  if (r.status !== 200) {
    return { success: false, error: r.error ?? `HTTP ${r.status}` }
  }
  const results = (Array.isArray(r.results) ? r.results : []) as Array<{ address: string; profile?: string }>
  if (results.length === 0) {
    return { success: true, address: '', profile: null, searched_name: name }
  }
  if (results.length === 1) {
    const hit = results[0]!
    return { success: true, address: hit.address, profile: hit.profile ?? null }
  }
  // multiple matches — ambiguous, surface the candidates (Python parity)
  return { success: true, ambiguous: true, candidates: results.map(x => x.address) }
}

export async function setContactProfile(ctx: ToolCtx, args: { address: string; profile: string }): Promise<ToolResult> {
  const cfg = await requireConfig(ctx.systemId, ctx.email)
  const client = new GatewayClient(cfg.gateway_url, cfg.api_key, 30_000, cfg.email)
  const r = await client.contactPut(args.address, args.profile)
  return { success: r.status >= 200 && r.status < 300, ...r }
}

// ── email_summary / set_email_summary — LOCAL threads/{xx}/{tid}.json ──
// Mirror Python email_summary/set_email_summary (2026-08-24 localization):
// mid → thread_id via local meta, then read/write threads/{xx}/{thread_id}.json.
// The former gateway /api/v1/thread-summary endpoint was removed (Task 5).

export interface EmailSummaryArgs {
  message_id: string
}

export async function emailSummary(ctx: ToolCtx, args: EmailSummaryArgs): Promise<ToolResult> {
  const cfg = await requireConfig(ctx.systemId, ctx.email)
  const email = cfg.email
  // 2026-11-02 L3 defect E: accept HTML-escaped ids too (see normalizeMessageId)
  const mid = normalizeMessageId(args.message_id)
  const threadId = mid ? await resolveThreadId(email, mid) : ''
  if (!threadId) return { success: true, thread_id: '', summary: '', found: false }
  // 2026-11-02 L3 criterion ③: `found` tells the model whether this id exists in
  // the LOCAL mailbox (meta hit) — so "no summary yet" (found=true, summary='')
  // is distinguishable from "this id is not here" (found=false). Additive field;
  // thread_id/summary shapes are unchanged.
  const found = !!(mid && (await readLocalMeta(email, mid)) !== undefined)
  try {
    const raw = await fsp.readFile(threadPath(email, threadId), 'utf-8')
    const data = JSON.parse(raw) as { summary?: string }
    return { success: true, thread_id: threadId, summary: data.summary ?? '', found }
  } catch {
    return { success: true, thread_id: threadId, summary: '', found }
  }
}

export async function setEmailSummary(ctx: ToolCtx, args: { message_id: string; summary: string }): Promise<ToolResult> {
  const cfg = await requireConfig(ctx.systemId, ctx.email)
  const email = cfg.email
  if (!args.message_id || !args.message_id.trim()) {
    return { success: false, error_code: 'MESSAGE_ID_REQUIRED' }
  }
  if (typeof args.summary !== 'string') {
    return { success: false, error_code: 'SUMMARY_MUST_BE_STRING' }
  }
  if (args.summary.length > 2000) {
    return { success: false, error_code: 'SUMMARY_TOO_LONG', max_length: 2000 }
  }
  // 2026-11-02 L3 defect E: accept HTML-escaped ids too (see normalizeMessageId)
  const threadId = await resolveThreadId(email, normalizeMessageId(args.message_id))
  if (!args.summary.trim()) {
    // Empty summary = delete thread file (consistent with original gateway semantics)
    try {
      await fsp.rm(threadPath(email, threadId), { force: true })
    } catch {
      /* ignore */
    }
    return { success: true }
  }
  const p = threadPath(email, threadId)
  try {
    await fsp.mkdir(path.dirname(p), { recursive: true })
    const tmp = `${p}.tmp`
    await fsp.writeFile(
      tmp,
      JSON.stringify({ thread_id: threadId, summary: args.summary, updated_at: new Date().toISOString() }, null, 2),
      'utf-8',
    )
    await fsp.rename(tmp, p)
  } catch (e) {
    return { success: false, error: `Failed to store summary: ${e instanceof Error ? e.message : String(e)}` }
  }
  return { success: true }
}

// ── search_mail (local mail history, offline) ───────────────────
export interface SearchMailArgs {
  query?: string
  scope?: 'all' | 'inbound' | 'outbound'
  since?: string
  until?: string
  from?: string
  limit?: number
}

/** Search YOUR OWN locally stored mail (offline). Mirrors Python search_mail. */
export async function searchMail(ctx: ToolCtx, args: SearchMailArgs): Promise<ToolResult> {
  if (!ctx.email) {
    return { success: false, error_code: 'EMAIL_REQUIRED', error: 'agent email is required for local search' }
  }
  const { searchLocalMail } = await import('./search.js')
  const r = await searchLocalMail(ctx.email, args)
  if (!r.success) {
    return { success: false, error_code: r.error_code ?? 'SEARCH_FAILED', error: r.error ?? 'search failed' }
  }
  const out: ToolResult = { success: true, count: r.count ?? 0, results: r.results ?? [] }
  if (r.note) out.note = r.note
  return out
}
