/**
 * The inbound helpers that are still a host's business (S7).
 *
 * The 13-step chain that used to live here is the kernel's now — preprocess, attachments, meta,
 * snapshot, search index and the route all happen before a host sees the mail. What remains are the
 * pieces a host legitimately reads: the routing header, the persona math (mirrors
 * `parse_aimail_persona`), the `{{KEY}}` filler, the prompt-rule table, and the ping/pong log.
 */
import { appendLog } from './log.js'
import type { AgentConfig, InboundPayload } from './types.js'

// ── inbound routing (mirror Python bridge routing — Q3) ─────────
// The gateway/bridge injects a per-recipient X-AIMail-Email header on each
// forwarded delivery. payload.to is the FILTERED full list (external
// recipients first), so to[0] is often an external address and must NOT
// drive routing. The header is authoritative when present; payload.to is
// only a fallback when the header is absent.

/**
 * Resolve the authoritative inbound route address from HTTP headers.
 * The header is X-AIMail-Email (the only name the gateway/bridge emits;
 * mirrors the Python bridge). Case-insensitive (node lowercases header
 * names; direct callers may pass mixed case). Empty string when absent —
 * the caller then falls back to payload.to.
 */
export function routeAddressFromHeaders(headers: Record<string, unknown>): string {
  const pick = (names: Set<string>): string => {
    for (const [k, v] of Object.entries(headers)) {
      if (!names.has(k.toLowerCase())) continue
      if (typeof v === 'string' && v.trim()) return v.trim()
      if (Array.isArray(v)) {
        for (const x of v) if (typeof x === 'string' && x.trim()) return x.trim()
      }
    }
    return ''
  }
  return pick(new Set(['x-aimail-email']))
}

// ── ping/pong contract (never diverge) ─────────────────────────

export const PING_PREFIX = '__aimail_ping__:'
export const PONG_PREFIX = '__aimail_pong__:'

// ── logs ───────────────────────────────────────────────────────
// Shared helpers live in log.js (also used by tools.ts for outbound lines —
// keeping one implementation avoids drift between inbound and log formats).

/** Three-stage ping event log (ping_intercepted / pong_sent / pong_returned). */
export async function logPingEvent(
  dir: string,
  pingId: string,
  payload: InboundPayload,
  pongStatus = '',
): Promise<void> {
  const to = payload.to
  const first = Array.isArray(to) ? to[0] : to
  const entry: Record<string, unknown> = {
    dir,
    ping_id: pingId,
    from: payload.from ?? '',
    to: first ?? '',
  }
  if (pongStatus) entry.pong_status = pongStatus
  const email = typeof first === 'string' && first.includes('@') ? first : (payload.from as string) || 'unknown'
  await appendLog(email, entry)
}

/** Lightweight inbound log (mirror _log_aimail("inbound", ...)). */
export async function logAimailInbound(email: string, from: string, to: string, subject: string): Promise<void> {
  await appendLog(email, { event: 'inbound', from, to, subject })
}

// ── address helpers (mirror parse_aimail_persona / base_email) ──

export function parseAimailPersona(email: string, systemName = ''): { persona: string; profile: string; sysName: string } {
  const local = email.includes('@') ? email.split('@')[0] ?? '' : email
  const parts = local.split('.')

  // short form: sys_name@domain → (default agent)
  if (systemName && parts.length === 1 && parts[0] === systemName) {
    return { persona: '', profile: 'default', sysName: systemName }
  }
  // three-part: persona.profile.sys_name@domain
  if (systemName && parts.length >= 2 && parts[parts.length - 1] === systemName) {
    const profileParts = parts.slice(0, -1)
    if (profileParts.length >= 2) {
      const profile = profileParts[profileParts.length - 1] ?? ''
      return {
        persona: profileParts.slice(0, -1).join('.'),
        profile,
        sysName: systemName,
      }
    }
    return { persona: '', profile: profileParts[0] ?? '', sysName: systemName }
  }
  // traditional two-part: persona.profile@domain
  if (parts.length >= 2) {
    const profile = parts[parts.length - 1] ?? ''
    return { persona: parts.slice(0, -1).join('.'), profile, sysName: '' }
  }
  return { persona: '', profile: parts[0] ?? '', sysName: '' }
}

/** Strip persona prefix: support.alice@agent.com → alice@agent.com */
export function baseEmail(email: string, systemName: string): string {
  const p = parseAimailPersona(email, systemName)
  const domain = email.includes('@') ? email.split('@', 2)[1] ?? '' : ''
  return p.sysName ? `${p.profile}.${p.sysName}@${domain}` : `${p.profile}@${domain}`
}

// ── header parsing (mirror _parse_header_addrs) ────────────────

// ── attachment download (mirror preprocess steps 10-11) ────────


// ── a2a_board role templates (mirror _read_role_file / fill_template /
//    build_ctx; Q2 — dsh keeps the same role-file layout so the whoami.md /
//    board role .md files authored for the Python side work unchanged) ──

/** Replace {{KEY}} placeholders with ctx values (all occurrences). */
export function fillTemplate(text: string, ctx: Record<string, string>): string {
  let out = text
  for (const [key, val] of Object.entries(ctx)) {
    out = out.split(`{{${key}}}`).join(val)
  }
  return out
}

/**
 * Read an a2a_board role file with the Python three-level lookup:
 *   1. {home}/systems/{sid}/{addr}/role_prompt/{name}.md  (address override)
 *   2. {home}/systems/{sid}/board/role_prompt/{name}.md   (system-level)
 *   3. {home}/systems/{sid}/board/role_prompt/common.md   (board channel ONLY,
 *      allowCommon=true — ruling 2026-10-25; mirror Python allow_common)
 * Empty string when nothing is found (defect 2: non-board channels must NOT
 * silently absorb common.md — the missing file is a loud ERROR, no injection).
 * Role names are case-insensitive: the filename is always lowercased
 * before lookup (mirror Python _read_role_file .lower()).
 */
// ── prompt_rules: recognition ⇄ role file (ruling 2026-09-23; mirror
// pysdk aimail_base.prompt_rule_matches / read_prompt_rules) ──
// Fields = subject/body/sender/recipient; containment (case-insensitive);
// keywords inside one field are OR, the fields are AND. name = {serial10-99}_-
// {filename}; the actual file comes from rule.file (no string derivation).
// Single source within TS: preprocess evaluates these; the CLI's own dry-run
// lives in pysdk (language-native copy, parity locked by contract tests).
const PROMPT_RULE_NAME_RE = /^[1-9][0-9]_[a-z0-9_-]{1,64}$/
const PROMPT_RULE_FIELDS = ['subject', 'body', 'sender', 'recipient'] as const

export interface PromptRule {
  name: string
  file: string
  subject?: string | string[]
  body?: string | string[]
  sender?: string | string[]
  recipient?: string | string[]
  enabled?: boolean
}

export function promptRuleNameOk(name: string): boolean {
  return PROMPT_RULE_NAME_RE.test(name ?? '')
}

function ruleFieldKeywords(rule: PromptRule, key: (typeof PROMPT_RULE_FIELDS)[number]): string[] | null {
  const v = (rule as unknown as Record<string, unknown>)[key]
  if (v === undefined || v === null) return null // field absent → not evaluated
  if (typeof v === 'string') return [v]
  if (Array.isArray(v)) return v.map((k) => String(k))
  return null // wrong type → loader treats as no-field (WARN+drop); matcher → false
}

function ruleHasAnyField(rule: PromptRule): boolean {
  for (const key of PROMPT_RULE_FIELDS) {
    const arr = ruleFieldKeywords(rule, key)
    if (arr && arr.some((k) => k.trim())) return true
  }
  return false
}

/** Load + validate + sort (name order = serial order). Bad items: WARN + drop. */
export function readPromptRules(cfg: AgentConfig): PromptRule[] {
  const raw = cfg.prompt_rules
  if (raw === undefined || raw === null) return []
  if (!Array.isArray(raw)) {
    console.warn('[aimail] prompt_rules is not a list — ignored')
    return []
  }
  const kept: PromptRule[] = []
  for (const item of raw) {
    if (typeof item !== 'object' || item === null || Array.isArray(item)) {
      console.warn(`[aimail] prompt rule skipped (not an object): ${JSON.stringify(item)}`)
      continue
    }
    const r = item as PromptRule
    if (!promptRuleNameOk(r.name)) {
      console.warn(`[aimail] prompt rule skipped (bad name: ${JSON.stringify(r.name)})`)
      continue
    }
    if (typeof r.file !== 'string' || !r.file.trim()) {
      console.warn(`[aimail] prompt rule ${r.name} skipped (missing 'file')`)
      continue
    }
    if (r.enabled === false) continue
    if (!ruleHasAnyField(r)) {
      console.warn(`[aimail] prompt rule ${r.name} skipped (no non-empty field)`)
      continue
    }
    kept.push(r)
  }
  return kept.sort((a, b) => (a.name < b.name ? -1 : a.name > b.name ? 1 : 0))
}

/** Field-internal OR / cross-field AND (ruling ①). Absent field = skip;
 *  empty list = not given; wrong type = no match. */
export function promptRuleMatches(
  rule: PromptRule,
  subject: string,
  body: string,
  sender: string,
  recipient: string,
): boolean {
  const hay: Record<(typeof PROMPT_RULE_FIELDS)[number], string> = {
    subject: (subject ?? '').toLowerCase(),
    body: (body ?? '').toLowerCase(),
    sender: (sender ?? '').toLowerCase(),
    recipient: (recipient ?? '').toLowerCase(),
  }
  for (const key of PROMPT_RULE_FIELDS) {
    const v = (rule as unknown as Record<string, unknown>)[key]
    if (v === undefined || v === null) continue
    let items: string[]
    if (typeof v === 'string') items = [v]
    else if (Array.isArray(v)) items = v.map((k) => String(k).trim().toLowerCase()).filter(Boolean)
    else return false // wrong type → no match (loader already WARNs)
    if (items.length === 0) continue // empty list = not given
    if (!items.some((kw) => hay[key].includes(kw))) return false
  }
  return true
}


// ── per-agent SOUL / skills / toolset providers (host adapters inject; mirror
// Python _SOUL_PROVIDER/_SKILLS_PROVIDER/_TOOLSET_PROVIDER) ────────────────
// The core stays platform-agnostic: it passes the agent's loaded config
// (agent_id / email / system_id — the identity of WHICH agent this inbound
// mail belongs to) to the adapter-provided reader and renders whatever it
// returns. Multi-agent hosts resolve per-agent SOUL.md / skills / toolset
// from that identity (e.g. openclaw agents/{agent_id}/SOUL.md, dsh
// profiles/{profile}/, hermes $HERMES_PROFILE_DIR/SOUL.md). Uninjected ⇒
// empty (same shape as the Python default: the core never touches the FS,
// never falls back to a static constant).
// Installed by hosts (pi/dsh wire these). Nothing host-side reads them any more: the kernel renders
// SOUL/skills/toolset into the payload from the host context a host hands it. They stay exported so
// the wiring a host already does keeps compiling until its providers move into that context.
export let soulProvider: ((cfg: AgentConfig) => string) | null = null
export let skillsProvider: ((cfg: AgentConfig) => string[]) | null = null
export let toolsetProvider: ((cfg: AgentConfig) => string[]) | null = null

export function setSoulProvider(fn: ((cfg: AgentConfig) => string) | null): void {
  soulProvider = fn
}

export function setSkillsProvider(fn: ((cfg: AgentConfig) => string[]) | null): void {
  skillsProvider = fn
}

export function setToolsetProvider(fn: ((cfg: AgentConfig) => string[]) | null): void {
  toolsetProvider = fn
}






// ── ping/pong handling ─────────────────────────────────────────

