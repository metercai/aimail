/**
 * Tool function implementations (mail-core) — thin wrappers over GatewayClient mirroring
 * Python aimail_tools.py. Contract: DSH-PREPROCESS-CONTRACT.md §3 + the
 * shared AIMail tool spec (materialized in pysdk/aimail/aimail_mcp_server.py;
 * names/descriptions/params identical). No MCP service is involved on the
 * TS side — tools are embedded natively.
 */
import * as os from 'node:os'
import * as path from 'node:path'
import { existsSync, readFileSync } from 'node:fs'
import { GatewayClient } from '../com/gateway.js'
import { loadAgentConfig } from '../com/config.js'
import { syncAttestationTrustRootForNative } from '../com/attestation.js'
import { agentMailDir, stampSessionMeta } from '../com/meta.js'
import { kernel } from '../com/native.js'
import { logAimailOutbound } from '../com/log.js'
import type { AgentConfig } from '../com/types.js'
import { activateAddressCodePersist, aimailAddress } from '../com/address-code.js'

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
 * type 3). Exchanges the one-time code for YOUR OWN DID binding, persists it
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
  const client = new GatewayClient(args.gatewayUrl, 30_000)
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
  const client = new GatewayClient(cfg.gateway_url, 30_000, cfg.email)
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
  if (!cfg.did_mail || !cfg.did_api) throw new Error('aimail DID binding not available')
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

// sanitizeMessageId is canonicalized in meta.ts (shared with the local meta
// layer); re-exported here so existing importers (preprocess, index) keep working.
export { sanitizeMessageId } from '../com/meta.js'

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
// ── send_mail ──────────────────────────────────────────────────

export interface SendMailArgs {
  to: string | string[]
  subject: string
  body: string
  cc?: string | string[]
  attachments?: string[]
  message_id?: string; security_level?: 'plain' | 'restricted' | 'confidential' | 'secret'
}

export async function sendMail(ctx: ToolCtx, args: SendMailArgs): Promise<ToolResult> {
  // No `requireConfig` here on purpose: the three profile refusals are the crate's wording, and a
  // thrown error from the adapter is a different contract. An absent profile is passed as such.
  const cfg = ctx.email ? await loadAgentConfig(ctx.systemId, ctx.email) : undefined
  // 2026-11-02 L3 defect E: some models HTML-escape the copied id; normalize once. Never write back
  // into `args` — the dsh host freezes it.
  const messageId = args.message_id !== undefined ? normalizeMessageId(args.message_id) : undefined

  // The whole tool is `aimail-tools::send`'s: resolving and uploading the attachments (an absolute
  // path, one relative to this working directory, or a bare filename searched under the workspace
  // roots), the size guard, the minted Message-ID, the local meta written before the request, the
  // retry ladder, the outbound alias, the thread summary and the snapshot. The dsh host has no
  // persona, so none is offered; the roots and the clock are its own.
  // H-03: the native send path reads the attestation signer override from the environment; sync
  // the binding/system-config value before the call (absent stays absent; kernel uses its default).
  syncAttestationTrustRootForNative(cfg)
  const out = JSON.parse(
    await kernel().toolSendMail(
      cfg?.gateway_url ?? '',
      cfg?.email ?? '',
      agentMailDir(cfg?.email ?? ''),
      bindingDir(cfg),
      !!cfg,
      cfg?.email ?? '',
      cfg?.domain ?? '',
      '',
      false,
      agentIdentity(),
      messageId ?? '',
      JSON.stringify(args.to),
      JSON.stringify(args.cc ?? null),
      args.subject ?? '',
      args.body ?? '',
      JSON.stringify(args.attachments ?? []),
      JSON.stringify(workspaceRoots(cfg)),
      process.cwd(),
      cfg?.save_raw_snapshots !== false,
      new Date().toISOString(),
      Math.floor(Date.now() / 1000),
      30_000, args.security_level ?? 'plain',
    ),
  ) as ToolResult

  const line = String(out.log_line ?? '')
  delete out.log_line
  const errors = Array.isArray(out.attachment_errors) ? (out.attachment_errors as string[]) : []
  delete out.attachment_errors
  // Session provenance rides on the same meta document the kernel wrote, so a reply to this mail
  // returns to the thread that sent it.
  const mid = String(out.message_id ?? '')
  if (out.success === true && out.duplicate !== true && mid) {
    if (ctx.sessionId || ctx.sessionKey || ctx.workspacePath) {
      await stampSessionMeta(cfg?.email ?? '', mid, {
        ...(ctx.sessionId ? { sessionId: ctx.sessionId } : {}),
        ...(ctx.sessionKey ? { sessionKey: ctx.sessionKey } : {}),
        ...(ctx.workspacePath ? { workspacePath: ctx.workspacePath } : {}),
      })
    }
    if (line) await logAimailOutbound(cfg?.email ?? '', String(out.sender ?? cfg?.email ?? ''),
      Array.isArray(args.to) ? args.to.join(',') : String(args.to), args.subject, mid)
  }
  if (out.success === true && errors.length) {
    out.note = `Sent, but ${errors.length} attachment(s) had issues: ${errors.slice(0, 3).join('; ')}`
  }
  return out
}

/** Where a bare attachment filename is searched for, in order (the kernel walks these). */
function workspaceRoots(cfg: AgentConfig | undefined): string[] {
  // H-06: the attachment allow-list is the mailbox's bound workspace only. Including
  // `AIMAIL_HOME()` would let a prompt-injected send attach local key material under
  // `~/.aimail`; with no bound workspace fall back to the process cwd, nothing wider.
  const workspace = String(cfg?.workspace_path ?? '').trim()
  return [workspace || process.cwd()]
}

/** The directory that owns this binding: the outbound alias lives next to it, not under `mail/`. */
function bindingDir(cfg: AgentConfig | undefined): string {
  const configured = cfg?._config_path
  return configured ? path.dirname(configured) : path.dirname(agentMailDir(cfg?.email ?? ''))
}

// ── manage_contacts ────────────────────────────────────────────

export interface ManageContactsArgs {
  action: 'check' | 'add' | 'remove' | 'update'
  address?: string
  direction?: 'from' | 'to' | 'all'
  description?: string
}

export async function manageContacts(ctx: ToolCtx, args: ManageContactsArgs): Promise<ToolResult> {
  // The whitelist's semantics — the refusal wording, the approval mail the gateway's command
  // handler parses, the queries, and what each status means — are `aimail-tools::contacts`' now.
  // What is left here is the profile and the call: no config means `configured: false`, which the
  // crate answers with the shipped refusal instead of a thrown error.
  const cfg = ctx.email ? await loadAgentConfig(ctx.systemId, ctx.email) : undefined
  return JSON.parse(
    await kernel().toolManageContacts(
      cfg?.gateway_url ?? '',
      cfg?.email ?? '',
      cfg?.manager_address ?? '',
      args.action,
      args.address ?? '',
      args.direction ?? 'all',
      args.description ?? '',
      !!cfg,
      30_000,
    ),
  ) as ToolResult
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
  const client = new GatewayClient(cfg.gateway_url, 30_000, cfg.email)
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
  const client = new GatewayClient(cfg.gateway_url, 30_000, cfg.email)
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
  // Resolving the message to its thread and reading that thread's document are the kernel's
  // (`aimail-tools::summary::read`): which file a summary lives in cannot differ between the SDKs.
  const cfg = await requireConfig(ctx.systemId, ctx.email)
  const mid = normalizeMessageId(args.message_id)
  return JSON.parse(kernel().toolEmailSummary(agentMailDir(cfg.email), mid)) as ToolResult
}

export async function setEmailSummary(ctx: ToolCtx, args: { message_id: string; summary: string }): Promise<ToolResult> {
  // Validation (MESSAGE_ID_REQUIRED / SUMMARY_MUST_BE_STRING / SUMMARY_TOO_LONG), the thread
  // resolution and the write are the kernel's; empty means delete, and the clock is ours.
  const cfg = await requireConfig(ctx.systemId, ctx.email)
  return JSON.parse(
    kernel().toolSetEmailSummary(
      agentMailDir(cfg.email),
      normalizeMessageId(args.message_id),
      JSON.stringify(args.summary),
      new Date().toISOString(),
    ),
  ) as ToolResult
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
  // The query, the filters and the answer shape are the kernel's (`aimail-store::search`), so the
  // result is returned as it comes back — including the refusals, which carry their own error codes.
  if (!ctx.email) {
    return { success: false, error_code: 'EMAIL_REQUIRED', error: 'agent email is required for local search' }
  }
  return JSON.parse(kernel().searchMailJson(agentMailDir(ctx.email), JSON.stringify({
    query: String(args.query ?? ''),
    scope: args.scope ?? 'all',
    since: String(args.since ?? ''),
    until: String(args.until ?? ''),
    from: String(args.from ?? ''),
    limit: args.limit ?? 20,
  }))) as ToolResult
}
