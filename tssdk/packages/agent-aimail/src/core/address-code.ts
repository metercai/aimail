/**
 * Address-code consumption chain (open-application plan §2.4/§2.5, slice 7).
 *
 * Type-3 addresses (`{agentname}@{shared_domain}`) are consumed by the
 * AGENT itself — no CLI involvement:
 *
 *   apply-address (web) → activation code arrives by email
 *     → `activateAddressCode` (public endpoint; the code IS the credential)
 *     → `activateAddressCodePersist` (same + register-isomorphic persistence)
 *     → `startPolling` pulls its own mail (agent-scope key)
 *
 * The persist step writes the same files the register path produces
 * (auto-bind.ts saveBinding: email/gateway_url/domain/system_id/api_key
 * + system_name/manager_address when known), so every consumer
 * (tools, preprocess, pull) works with zero changes.
 */
import { promises as fs } from 'node:fs'
import * as os from 'node:os'
import * as path from 'node:path'
import { getAgentSystemId } from './agent-system-id.js'
import { fireBindingCreated, fireBindingRemoved } from './binding-hooks.js'
import { BINDING_SOURCE_ACTIVATION } from './binding-provenance.js'
import { anchorId } from './anchor-id.js'
import { logAimailEvent } from './log.js'
import {
  PULL_HOLD_MAX_MS,
  PULL_MODE_ENV,
  PULL_REPROBE_INTERVAL_MS,
  isAuthResult,
  parsePullMode,
  pullDecideNextMode,
  pullPollBackoffSecs,
  pullStreamBackoffSecs,
  type PullBatch,
  type PullMode,
  type StreamRoundResult,
} from './pull-contract.js'
import {
  type AgentConfig,
} from './types.js'
import {
  AIMAIL_HOME,
  cleanAddr,
  gatewayConfigPath,
  saveAgentConfig,
} from './config.js'
import { BINDING_FILE, POINTER_FILE } from './contract.js'
import { getAddressModel, otherActiveAddress } from './host-capabilities.js'
import { GatewayClient } from './gateway.js'
import type { GatewayResponse } from './types.js'

/**
 * Minimal client surface these helpers need (GatewayClient satisfies it).
 * `baseUrl` is required: the persist chain derives `gateway_url` from it when
 * the caller omits `opts.gatewayUrl` — Python-side parity, where the binding
 * always carries the client's configured gateway URL.
 *
 * Stream methods are OPTIONAL: only the real GatewayClient implements them
 * (fetch + ReadableStream). A client without them (test fakes, SSE-less
 * hosts) is poll-only — the state machine goes straight to Poll.
 */
export interface RequestClient {
  /** Base URL the client talks to (GatewayClient stores it without trailing slash). */
  readonly baseUrl: string
  request(
    method: string,
    path: string,
    body?: Record<string, unknown>,
    headers?: Record<string, string>,
  ): Promise<GatewayResponse>
  /** Optional endpoint overrides for AgentSystemId aggregation. */
  pendingPath?: string
  ackPath?: string
  /** `GET /stream` probe: true = 200 + text/event-stream (30s connect bound). */
  streamProbe?(): Promise<boolean>
  /** One SSE round; result semantics: see pull-contract.ts StreamRoundResult. */
  streamRound?(
    onBatches: (batches: PullBatch[]) => void | Promise<void>,
    signal?: AbortSignal,
    pingTimeoutMs?: number,
  ): Promise<StreamRoundResult>
}

export interface ActivateAddressCodeResult {
  success: boolean
  raw_key?: string | undefined
  system_id?: string | undefined
  email_address?: string | undefined
  expires_at?: string | undefined
  /**
   * The manager (safety officer) the gateway stored for this address during
   * activation. Carried into the binding so the agent-side tools address the
   * same mailbox the gateway recorded; empty when the gateway has none.
   */
  manager_address?: string | undefined
  /** Raw HTTP status of the gateway response (0 = network unreachable). */
  status?: number | undefined
  /** The gateway's own failure wording (present on success too, undefined). */
  error?: string | undefined
  /**
   * Stable failure class (design 2026-11-03 §1): the agent stops instead of
   * guessing. Present only on failure.
   */
  error_code?: string | undefined
  /** Behaviour hint for the agent (present only on failure). */
  hint?: string | undefined
  /** Whether retrying the SAME call can succeed (only NETWORK is true). */
  retryable?: boolean | undefined
}

/**
 * Map a failed activate-address-code response onto the typed envelope
 * (design 2026-11-03 §1). The transport layer's raw status → a stable
 * error_code + a behaviour hint, so the agent stops instead of guessing.
 * Only the network-unreachable class (status 0) is retryable. Codes and
 * hints are scenario-neutral — no base/advanced wording.
 */
const ACTIVATE_ERROR_MAP: Record<number, [string, string]> = {
  0: ['NETWORK', 'gateway unreachable; retry later'],
  400: [
    'CODE_INVALID',
    'the code was rejected (invalid or expired); request a new one from your administrator',
  ],
  403: [
    'CODE_ADDRESS_MISMATCH',
    'this code was issued for a different address — check the address/code pairing; do not retry other paths',
  ],
  404: [
    'ADDRESS_CODE_UNAVAILABLE',
    'this gateway has no address-code service — do not retry other paths',
  ],
  409: [
    'ADDRESS_ACTIVE',
    'this address is already active — the code cannot redeem it. Do not retry or try other paths; surface this to the user and stop',
  ],
  410: [
    'CODE_GONE',
    'the code is no longer redeemable (expired, used or frozen) — request a new code; do not retry',
  ],
}
// Any other non-2xx (5xx, or an unexpected status) ⇒ surface and stop.
const ACTIVATE_FALLBACK: [string, string] = [
  'GATEWAY_ERROR',
  'internal gateway failure — surface and stop; do not retry from here',
]

function activateFailureEnvelope(
  res: GatewayResponse,
): ActivateAddressCodeResult {
  const status = typeof res.status === 'number' ? res.status : 0
  const [code, hint] = ACTIVATE_ERROR_MAP[status] ?? ACTIVATE_FALLBACK
  return {
    success: false,
    status,
    error: String(res.error ?? `activation failed (status ${status})`),
    error_code: code,
    hint,
    retryable: status === 0,
  }
}


/**
 * Activate a shared_addr address code. The email is lowercased before
 * sending: the gateway stores the key's address lowercased and agent-scope
 * pull matches on exact-email SQL — a case mismatch would silently orphan
 * the agent's mail.
 */
export async function activateAddressCode(
  client: RequestClient,
  code: string,
  emailAddress: string,
  opts: { agentSystemId?: string; anchorId?: string } = {},
): Promise<ActivateAddressCodeResult> {
  const systemId = opts.agentSystemId?.trim()
  const anchor = String(opts.anchorId ?? '').trim()
  const res = await client.request('POST', '/api/v1/activate-address-code', {
    code,
    email_address: emailAddress.trim().toLowerCase(),
    // Registered with the gateway so every later pull can be checked against it (contract §7.1):
    // sha256(email + anchor). The gateway never sees the anchor itself.
    ...(anchor ? { anchor_id: anchor } : {}),
  }, systemId ? { 'X-Agent-System-Id': systemId } : undefined)
  const rawKey = res.raw_key as string | undefined
  if (!rawKey) {
    return activateFailureEnvelope(res)
  }
  return {
    success: true,
    raw_key: rawKey,
    system_id: res.system_id as string | undefined,
    email_address: res.email_address as string | undefined,
    expires_at: res.expires_at as string | undefined,
    manager_address: (res.manager_address as string | undefined) || undefined,
  }
}

export interface ActivateAddressCodePersistOptions {
  /**
   * Gateway base URL recorded in the binding (the gateway the agent uses).
   * Optional: when omitted it is derived from `client.baseUrl` (Python parity
   * — `self.gateway_url`), so the binding always carries a `gateway_url`.
   */
  gatewayUrl?: string
  /**
   * Agent id recorded in the binding. Defaults to the address local-part
   * (the mailbox IS the agent — the address flow has no separate agent
   * concept).
   */
  agentId?: string
  /** Platform home dir; when set, the `.agentmail` discovery pointer is written there. */
  platformHome?: string
  /**
   * The agent-side anchor this address is being bound to (dsh: workspace path, pi: cwd, openclaw:
   * agent workspace). When present it is hashed together with the address and registered with the
   * gateway (contract §7.1), so every later pull is checked against it.
   */
  workspacePath?: string
}

export interface ActivateAddressCodePersistResult
  extends Omit<ActivateAddressCodeResult, 'raw_key'> {
  config_path?: string | undefined
  pointer_written?: boolean | undefined
  /** Absolute path of the landed pointer ('' when none was written). */
  pointer_path?: string | undefined
}

/**
 * Activate AND persist — the whole consumption chain in one call.
 *
 * Writes:
 * 1. `~/.aimail/systems/{sid}/{cleaned_addr}/agentmail.json` — fields
 *    isomorphic to the register path (saveBinding), plus `expires_at` so the
 *    agent can surface its own renewal window and `manager_address` (the value
 *    the gateway stored at activation, returned by the endpoint).
 * 2. `~/.aimail/systems/{sid}/aimail_gateway.json` — create-if-absent only
 *    (never clobbers an existing system file), agent scope: connection facts
 *    only, no admin key, 0600.
 * 3. `{platformHome}/.agentmail` pointer (best-effort) when given —
 *    discovery/log naming read it.
 */
export async function activateAddressCodePersist(
  client: RequestClient,
  code: string,
  emailAddress: string,
  opts: ActivateAddressCodePersistOptions,
): Promise<ActivateAddressCodePersistResult> {
  // Derive the binding's gateway_url BEFORE the activation request: when the
  // caller omits opts.gatewayUrl, fall back to the client's configured base
  // URL (Python parity — self.gateway_url). Failing early means an empty
  // result cannot leak an orphaned raw_key from a half-persisted activation.
  const gatewayUrl = (opts.gatewayUrl ?? client.baseUrl ?? '').trim()
  if (!gatewayUrl) {
    return {
      success: false,
      error: 'cannot derive gateway_url: opts.gatewayUrl missing and client has no ' +
        'baseUrl — refusing to persist a binding without it (contract: 7 fields)',
    }
  }
  const anchoredWorkspace = String(opts.workspacePath ?? '').trim()
  if (!anchoredWorkspace) {
    // Never silent: an activation without an anchor leaves the gateway with nothing to enforce, so
    // this address could later be re-pointed by editing the binding file. Hosts know their anchor
    // (dsh/openclaw: the workspace, pi: ~/.pi/agent) — only the raw tool path cannot.
    console.error(
      `[aimail] activation for ${emailAddress} carries NO anchor — the gateway cannot enforce ` +
      'contract §7.1 for this address; pass workspacePath from the host adapter',
    )
  }
  const act = await activateAddressCode(client, code, emailAddress, {
    agentSystemId: await getAgentSystemId(),
    ...(anchoredWorkspace ? { anchorId: anchorId(emailAddress, anchoredWorkspace) } : {}),
  })
  if (!act.success || !act.raw_key) {
    return act // failure envelope: no raw_key by construction
  }
  if (!act.system_id || !act.email_address) {
    // Key present but identity incomplete: persisting would orphan the key
    // and echoing it back would leak it into the agent context (F1). Discard
    // it and fail cleanly — the binding is not written on this path.
    return {
      success: false,
      error: 'activation returned a key without a complete identity ' +
        '(system_id/email_address missing); nothing was persisted, key discarded',
    }
  }
  const sid = act.system_id
  const email = act.email_address
  const domain = email.includes('@') ? email.split('@').pop()! : ''
  const agentId = opts.agentId || email.split('@')[0] || 'agent'

  // 1. Address-keyed agentmail.json (register-isomorphic + expires_at).
  const cfg: AgentConfig = {
    email,
    gateway_url: gatewayUrl,
    domain,
    system_id: sid,
    agent_system_id: await getAgentSystemId(),
    api_key: act.raw_key,
    // The anchor that was hashed into `anchor_id` is persisted HERE: the pull side re-hashes
    // `workspace_path`, so a binding without it would present an empty claim and be refused (403)
    // by the very registration it just made. One value, one writer.
    ...(anchoredWorkspace ? { workspace_path: anchoredWorkspace } : {}),
    // `workspace_path`, so a binding without it would present an empty claim and be refused (403)
    // by the very registration it just made. One value, one writer.
    ...(anchoredWorkspace ? { workspace_path: anchoredWorkspace } : {}),
    agent_id: agentId,
    // Provenance: this is the ONLY place a binding is minted. A hand-written file has no way to
    // produce a matching key (the gateway issues it), and core/binding-provenance.ts reports any
    // file that lacks this stamp.
    binding_source: BINDING_SOURCE_ACTIVATION,
    activated_at: new Date().toISOString(),
  }
  if (act.expires_at) cfg.expires_at = act.expires_at
  // Manager = what the gateway actually stored during activation (read back
  // in the activation transaction and returned in the response). Carried
  // into the binding so `manageContacts(add)` can send its approval request
  // without inferring the manager later; the gateway stays authoritative.
  if (act.manager_address) cfg.manager_address = act.manager_address
  const p = await saveAgentConfig(cfg, sid)
  // hot-add: the runtime that is already running must start polling this
  // mailbox now, not after the next host restart.
  await fireBindingCreated(cfg)

  // 2. Gateway connection file — create-if-absent only, **agent scope**.
  //    Audit D3: this used to write the agent's raw key into a field named
  //    `admin_key` — a semantic mismatch (it is not a management key) and a
  //    second copy of the key. It now holds connection facts + the scope
  //    marker only; the agent key lives in the binding alone
  //    (`aimail_base._load_gateway_config` accepts a scope=agent file, and
  //    the pull loop reads gateway_url from the binding).
  const gwPath = gatewayConfigPath(sid)
  try {
    await fs.access(gwPath)
  } catch {
    await fs.mkdir(path.dirname(gwPath), { recursive: true })
    await fs.writeFile(
      gwPath,
      JSON.stringify(
        {
          gateway_url: gatewayUrl,
          system_id: sid,
          domain,
          scope: 'agent',
        },
        null,
        2,
      ) + '\n',
      { mode: 0o600 },
    )
  }

  // 3. Discovery pointer (best-effort) — filename from the contract constant
  //    (never spelled out here: the literal ratchet gate), written 0600 via
  //    tmp+rename so a crash can never leave a partial pointer (parity with
  //    the Python side's atomic_write_private).
  let pointerWritten = false
  let pointerPath = ''
  if (opts.platformHome) {
    try {
      const ptrPath = path.join(opts.platformHome, POINTER_FILE)
      await fs.mkdir(path.dirname(ptrPath), { recursive: true, mode: 0o700 })
      const tmp = `${ptrPath}.tmp`
      await fs.writeFile(
        tmp,
        JSON.stringify({ system_id: sid, email }, null, 2) + '\n',
        { mode: 0o600 },
      )
      await fs.rename(tmp, ptrPath)
      pointerWritten = true
      pointerPath = ptrPath
    } catch {
      // best-effort: discovery degrades, the binding itself is intact
    }
  }

  return {
    success: true,
    // No raw_key here on purpose (F1): the key is already persisted in the
    // binding file above and must not travel back into the agent context.
    system_id: sid,
    email_address: email,
    expires_at: act.expires_at,
    config_path: p,
    pointer_written: pointerWritten,
    pointer_path: pointerPath,
  }
}

export type { PullBatch, PullDelivery } from './pull-contract.js'

/**
 * Agent-scope pull over the shared `/api/v1/admin/pending` endpoint. With an
 * agent-scope key the gateway's interception layer serves ONLY this key's own
 * address — the `emails` field exists for bridge shape compatibility and is
 * ignored server-side (scope IS the range).
 */
export async function pullList(
  client: RequestClient,
  limit = 20,
): Promise<{ success: boolean; batches: PullBatch[]; error?: string; status?: number }> {
  const res = await client.request('POST', client.pendingPath ?? '/api/v1/agent-system/pending', {
    limit: Math.max(1, Math.min(limit, 200)),
    // Long-pull hold: an empty queue is held server-side up to PULL_HOLD_MAX_MS
    // (old servers ignore the field ⇒ immediate answer).
    timeout_ms: PULL_HOLD_MAX_MS,
  })
  if (res.status !== 200) {
    // Surface the real HTTP status: the auth-fatal path (401/403) needs it to
    // report exactly and stop the loop, not retry forever.
    return { success: false, batches: [], error: String(res.error ?? 'pull list failed'), status: res.status }
  }
  return { success: true, batches: (res.batches as PullBatch[]) ?? [] }
}

/** Ack pulled deliveries. Ownership is enforced server-side (cross-address ids affect 0 rows). */
export async function pullAck(
  client: RequestClient,
  ids: number[],
): Promise<{ success: boolean; acked?: number | undefined; error?: string | undefined }> {
  const res = await client.request('POST', client.ackPath ?? '/api/v1/agent-system/pending/ack', { ids })
  if (res.status !== 200) {
    return { success: false, error: String(res.error ?? 'ack failed') }
  }
  return { success: true, acked: res.acked as number | undefined }
}

export interface PollStats {
  pulled: number
  acked: number
  errors: number
}

/**
 * Outcome of one delivery into the host's inbound chain.
 * 'accepted' = the host took the mail (acked); 'skip' = the host declined on
 * purpose (paused / unknown target) — NOT an error: the mail is left pending
 * (re-pulled next round), never acked, and never counted as an error. A
 * callback that returns void/undefined is 'accepted' (backward compatible
 * with every pre-existing onEmail).
 */
export type PullDeliveryResult =
  | { status: 'accepted'; detail?: string }
  | { status: 'intercepted'; detail?: string }
  | { status: 'deferred'; detail?: string }
  | { status: 'rejected'; detail?: string }
  | { status: 'skip'; reason: 'paused' | 'unknown' | 'unproven' }

/**
 * Auth fatal: the gateway rejected the key N consecutive times (401/403).
 * A dead/misconfigured key would otherwise backoff-loop forever and masquerade
 * as "no mail". Carries the REAL HTTP status (never a fixed 401 stand-in).
 */
export class PullAuthError extends Error {
  readonly status: number
  constructor(status: number) {
    super(`auth failure (${status}) — key rejected by the gateway`)
    this.name = 'PullAuthError'
    this.status = status
  }
}

export interface StartPollingOptions {
  intervalMs?: number
  limit?: number
  /** Bounds the Poll rounds for tests (undefined = forever; probes/stream are not counted). */
  maxRounds?: number
  /**
   * Transport mode. Default: AIMAIL_PULL_MODE env or "auto".
   * "poll" = kill switch (no probing); "stream" = forced (never downgrades).
   */
  mode?: PullMode
  /** Per-read SSE timeout override in ms (default: min(30s ping, 90s read cap)). */
  streamPingTimeoutMs?: number
  /**
   * Cooperative shutdown. When aborted the loop returns at the next
   * check with the stats accumulated so far (in-flight round included);
   * a pending interval sleep is interrupted immediately. Hosts pass the
   * signal of their own lifecycle so no timer outlives the process.
   */
  signal?: AbortSignal
  /**
   * Auth-fatal callback (401/403). Called with the REAL status + the
   * consecutive-failure streak on every auth rejection. The loop itself
   * throws PullAuthError at AUTH_FATAL_STREAK; this hook lets the caller
   * log a group-failure line as soon as the FIRST rejection happens
   * (visibility before the loop is torn down).
   */
  onAuthFailure?: (status: number, streak: number) => void
  /** Live stats object the caller can read while the loop runs (C3). */
  stats?: PollStats
  /**
   * Address the TRANSPORT events of this loop are attributed to in the per-address ledger
   * (`stream_end` / `poll_round` / `poll_error`). The loop itself only knows a system id, and the
   * ledger is keyed per address, so the caller names it. Absent ⇒ no transport lines (never guess).
   */
  logEmail?: string
}

/** Consecutive 401/403 failures before a pull loop goes fatal (PullAuthError). */
export const AUTH_FATAL_STREAK = 3

/** Abortable interval sleep. The timer is unref'd so a polling loop can
 *  never be the handle that keeps a host process alive ("stop on process exit"):
 *  the host's own listener/session remains the liveness owner. */
function pollSleep(ms: number, signal?: AbortSignal): Promise<void> {
  if (signal?.aborted) return Promise.resolve()
  return new Promise((resolve) => {
    const t = setTimeout(() => {
      signal?.removeEventListener('abort', onAbort)
      resolve()
    }, ms)
    // A host process must be free to exit; the loop is not a liveness anchor.
    ;(t as { unref?: () => void }).unref?.()
    function onAbort (): void {
      clearTimeout(t)
      resolve()
    }
    signal?.addEventListener('abort', onAbort, { once: true })
  })
}

/**
 * Shared forward+ack path used by BOTH the Stream and the Poll transports
 * (parity: py `_deliver_batches`). Dedup key = delivery id (stable and
 * unique). Delivery outcomes:
 *   - void/undefined / {status:'accepted'} → acked (the host took it);
 *   - {status:'skip'} → left PENDING on purpose (paused/unknown target):
 *     NOT acked, NOT an error, removed from the dedup set so it re-pulls
 *     next round and is re-evaluated (a resumed address can then be taken);
 *   - a throw (sync or rejected) → left un-acked (re-pulled) + counted as
 *     an error (a genuine delivery failure, distinct from a skip).
 */
async function deliverBatches(
  client: RequestClient,
  batches: PullBatch[],
  onEmail: (mail: { id: number; email: string; headers: unknown; body: unknown }) => void | Promise<void | PullDeliveryResult>,
  seen: Set<number>,
  stats: PollStats,
): Promise<void> {
  const delivered: number[] = []
  // Which address each acked id belonged to: the ledger is per address, and the ack event is what
  // the L2 delivery stage judges (it used to poll pending_deliveries and could miss the window).
  const byAddr = new Map<string, number[]>()
  for (const batch of batches) {
    let body: unknown = batch.body
    if (typeof body === 'string') {
      try {
        body = JSON.parse(body) as unknown
      } catch {
        // keep the raw string — onEmail sees the wire shape
      }
    }
    for (const d of batch.deliveries ?? []) {
      if (seen.has(d.id)) continue
      seen.add(d.id)
      try {
        // Awaited: an async delivery that rejects must count as a failure
        // (un-acked ⇒ re-pull). Fire-and-forget would ack mail the agent
        // never took.
        const r = await onEmail({ id: d.id, email: d.email, headers: d.headers, body })
        if (r && typeof r === 'object' && 'status' in r) {
          // Only accepted/intercepted may be acked. skip/deferred/rejected
          // leave the delivery pending and remove it from the dedup set so a
          // later round re-evaluates it (REQ-4).
          if (r.status === 'accepted' || r.status === 'intercepted') {
            delivered.push(d.id)
            const addr = String(d.email ?? '').toLowerCase()
            if (addr) {
              const ids = byAddr.get(addr) ?? []
              ids.push(Number(d.id))
              byAddr.set(addr, ids)
            }
            stats.pulled++
          } else {
            seen.delete(d.id)
            if (r.status === 'rejected') stats.errors++
          }
          continue
        }
        // void/undefined → accepted (backward-compatible hosts).
        delivered.push(d.id)
        {
          const addr = String(d.email ?? '').toLowerCase()
          if (addr) {
            const ids = byAddr.get(addr) ?? []
            ids.push(Number(d.id))
            byAddr.set(addr, ids)
          }
        }
        stats.pulled++
      } catch {
        // un-acked on purpose: re-pulls next round
        seen.delete(d.id)
        stats.errors++
      }
    }
  }
  if (delivered.length) {
    const ack = await pullAck(client, delivered)
    if (ack.success) {
      stats.acked += ack.acked ?? 0
      // Audit: one line per address that had something acked. `acked` is the server's count for the
      // whole batch; `ids` is what this address contributed, so a partial ack stays visible.
      for (const [addr, ids] of byAddr) {
        await logAimailEvent(addr, 'ack', {
          ids: ids.length,
          acked: ack.acked ?? 0,
          transport: 'poll-or-stream',
        })
      }
    }
  }
}

/**
 * Stream (SSE) primary / long-pull fallback — state machine (three-client
 * parity with the bridge `start_pull_loop` and py `start_polling`).
 *
 * Transport selection:
 * * mode "auto" (default, or absent AIMAIL_PULL_MODE): the first stream
 *   round doubles as the probe — available ⇒ Stream state; not available
 *   (404/405/old server/transport failure) ⇒ Poll state. While in Poll the
 *   stream is re-probed every PULL_REPROBE_INTERVAL_MS (server-upgrade
 *   recovery) — NOT on every round.
 * * mode "stream": always Stream; transport drops never downgrade
 *   (reconnect with exponential backoff).
 * * mode "poll": kill switch — long-pull only, no probing.
 * A client WITHOUT stream methods (test fakes) is poll-only: straight to
 * Poll, no probing.
 *
 * Stream state: a mail event reuses the exact batch delivery + ack path of
 * the Poll state (one shared deliverBatches). Server closed at its max life
 * ⇒ immediate reconnect (rotation — and it RESETS the drop streak, only a
 * healthy round breaks it); no data within the ping window (dead/buffered
 * link) ⇒ Poll; mid-stream transport drops ⇒ exponential backoff 1→30s
 * (the streak persists across reconnects), 3 consecutive ⇒ Poll; re-probe
 * recovery also resets the streak.
 *
 * Poll state: one long-pull round per iteration (pullList carries the
 * timeout_ms hold). An EMPTY round already waited server-side for the hold
 * ⇒ a plain interval sleep paces the next round; a NON-EMPTY round does NOT
 * sleep (continuous mail flow is not throttled by the poll interval); a
 * FAILED round backs off exponentially (interval*2^failures, cap 300s —
 * bridge parity).
 *
 * Delivery semantics (unchanged from the legacy loop, item-by-item): dedup
 * key = delivery id; an onEmail failure leaves the id un-acked; maxRounds
 * bounds Poll rounds only (probes are not counted); signal stops the loop at
 * the next check and interrupts any pending sleep.
 */
export async function startPolling(
  client: RequestClient,
  onEmail: (mail: { id: number; email: string; headers: unknown; body: unknown }) => void | Promise<void | PullDeliveryResult>,
  opts: StartPollingOptions = {},
): Promise<PollStats> {
  const intervalMs = opts.intervalMs ?? 30_000
  const limit = opts.limit ?? 20
  const mode: PullMode = opts.mode ?? parsePullMode(process.env[PULL_MODE_ENV])
  const stats: PollStats = opts.stats ?? { pulled: 0, acked: 0, errors: 0 }
  const seen = new Set<number>()
  const sleep = (ms: number) => pollSleep(ms, opts.signal)
  // Explicit transport state: true while in the long-poll fallback.
  // Auto starts optimistic (Stream); Poll is forced.
  let inPoll = mode === 'poll'
  let streamStreak = 0
  let occupiedStreak = 0
  let pollFailures = 0
  // Consecutive 401/403 rejections (stream or poll). Any successful round
  // clears it; AUTH_FATAL_STREAK consecutive ⇒ throw PullAuthError (fatal).
  let authStreak = 0
  // "Due immediately" so the first Poll round re-probes right away.
  let lastReprobe = Date.now() - PULL_REPROBE_INTERVAL_MS
  let rounds = 0
  // Report one auth rejection: callback (first-strike visibility) + streak.
  // At the fatal threshold the loop stops (throw) instead of sleeping.
  const handleAuthFailure = (status: number): void => {
    authStreak++
    opts.onAuthFailure?.(status, authStreak)
  }
  // Transport events go to the per-address ledger when the caller named one (audit: a loop that
  // armed and then went silent is exactly what an operator needs to see). Hard-capped so a broken
  // link cannot flood the audit file.
  const ledgerAddr = (opts.logEmail ?? '').trim().toLowerCase()
  let transportLines = 0
  const lx = async (event: string, fields: Record<string, unknown> = {}): Promise<void> => {
    if (!ledgerAddr || transportLines >= 40) return
    transportLines++
    await logAimailEvent(ledgerAddr, event, fields)
  }
  for (;;) {
    if (opts.signal?.aborted) break
    // ── Poll state: due re-probe of the stream endpoint ────────────
    // Contract cadence (10 min), NOT every round — a streamless server
    // costs one 404 per reprobe, not per poll. A failed probe sleeps the
    // round out; a ready probe hands over to the stream branch below.
    if (inPoll && mode !== 'poll' && Date.now() - lastReprobe >= PULL_REPROBE_INTERVAL_MS) {
      lastReprobe = Date.now()
      if (client.streamProbe && (await client.streamProbe())) {
        streamStreak = 0 // recovery: a fresh stream run starts clean
        inPoll = false
      } else {
        await sleep(intervalMs)
        continue
      }
    }
    // ── Stream state (auto/stream modes, not currently in poll) ────
    if (!inPoll && client.streamRound) {
      const res = await client.streamRound(
        (batches) => deliverBatches(client, batches, onEmail, seen, stats),
        opts.signal,
        opts.streamPingTimeoutMs,
      )
      // Audit (per address): the stream outcomes that carry a decision of their own. `stay` is a
      // healthy max-life rotation; a plain drop/error is logged where the state machine decides
      // what comes next, so the reason names that decision rather than the raw result.
      if (res === 'stop') break
      if (isAuthResult(res)) {
        // Key rejected (401/403): a config problem, not a transport failure.
        // Report (first strike ⇒ group-failure line) and pace retries via the
        // Poll backoff; AUTH_FATAL_STREAK consecutive ⇒ fatal (throw).
        await lx('stream_end', { reason: 'auth', status: res.auth, round: rounds })
        handleAuthFailure(res.auth)
        if (authStreak >= AUTH_FATAL_STREAK) throw new PullAuthError(res.auth)
        inPoll = true
        lastReprobe = Date.now()
        continue
      }
      if (res === 'stay') {
        // Server max-life rotation: a HEALTHY round. Only a healthy
        // rotation breaks the streaks (a fresh run starts from 1) —
        // bridge parity (plan 0.3 B).
        streamStreak = 0
        occupiedStreak = 0
        authStreak = 0 // the key is valid (a round completed) — clear auth streak
        continue
      }
      if (res === 'occupied') {
        // Single-slot lock held by ANOTHER client: stay in the current
        // mode (NO downgrade — the slot frees via the holder's lease/grace)
        // and retry the SAME endpoint with the stream backoff ramp. Not a
        // transport error ⇒ the transport streak is untouched (bridge/py
        // parity).
        authStreak = 0 // 409 is post-auth — the key is valid, clear auth streak
        const backoff = pullStreamBackoffSecs(occupiedStreak + 1)
        occupiedStreak++
        if (backoff > 0) await sleep(backoff * 1000)
        await lx('stream_end', { reason: 'occupied', round: rounds })
        continue
      }
      if (res === 'error') {
        // Mid-stream transport drop: shared decision function (override
        // "stream" never downgrades; auto gives up after 3 consecutive).
        streamStreak++
        const [nextMode, backoff] = pullDecideNextMode(mode, null, streamStreak)
        if (nextMode === 'poll') {
          streamStreak = 0
          inPoll = true
          lastReprobe = Date.now()
          await lx('stream_end', { reason: 'error_to_poll', round: rounds })
        } else {
          await lx('stream_end', { reason: 'error', streak: streamStreak, round: rounds })
          if (backoff > 0) await sleep(backoff * 1000)
          continue
        }
      } else {
        // 'drop': connect failed or stalled — no alternative transport;
        // the Poll-state re-probe recovers later.
        inPoll = true
        lastReprobe = Date.now()
        await lx('stream_end', { reason: 'drop_to_poll', round: rounds })
      }
    } else if (!inPoll) {
      // Poll-only client (no stream methods): straight to Poll.
      inPoll = true
      lastReprobe = Date.now()
    }
    // ── Poll state: one long-pull round ─────────────────────────────
    if (opts.maxRounds !== undefined && rounds >= opts.maxRounds) break
    if (opts.signal?.aborted) break
    rounds++
    try {
      const lst = await pullList(client, limit)
      if (!lst.success) {
        await lx('poll_error', {
          status: lst.status ?? 0,
          error: String(lst.error ?? '').slice(0, 120),
          round: rounds,
        })
        // Auth rejection (401/403) is FATAL-ish: report it and, at
        // AUTH_FATAL_STREAK consecutive, stop the loop (throw). Other
        // failures (5xx/404/transport) keep the legacy exponential
        // backoff and never go fatal (regression guard).
        const st = lst.status
        if (st === 401 || st === 403) {
          stats.errors++
          handleAuthFailure(st)
          if (authStreak >= AUTH_FATAL_STREAK) throw new PullAuthError(st)
          pollFailures++
          await sleep(pullPollBackoffSecs(Math.trunc(intervalMs / 1000), pollFailures) * 1000)
          continue
        }
        // Failed round: exponential backoff (bridge parity:
        // interval*2^failures, cap 300s) — NOT the plain interval.
        stats.errors++
        pollFailures++
        await sleep(pullPollBackoffSecs(Math.trunc(intervalMs / 1000), pollFailures) * 1000)
        continue
      }
      pollFailures = 0
      authStreak = 0 // a successful round proves the key is valid
      const batches = lst.batches
      if (!batches.length) {
        // Empty round: the server held us for timeout_ms already, so a
        // plain poll-interval sleep paces the next round.
        await sleep(intervalMs)
        continue
      }
      // Non-empty round: NO sleep — straight to the next round so a
      // continuous mail flow is not throttled by the poll interval.
      // Logged BEFORE delivery so the ordering in the ledger is round-then-ack (the ack is written
      // by deliverBatches, one line per address).
      await lx('poll_round', { batches: batches.length, round: rounds })
      await deliverBatches(client, batches, onEmail, seen, stats)
    } catch (e) {
      // A PullAuthError from the loop's own fatal check must propagate
      // (settle done to the error); everything else is a round failure.
      if (e instanceof PullAuthError) throw e
      stats.errors++
      pollFailures++
      await sleep(pullPollBackoffSecs(Math.trunc(intervalMs / 1000), pollFailures) * 1000)
    }
  }
  return stats
}

// ────────────────────── address lifecycle (bind/pause/resume/unbind) ──────────────────────
//
// Parity port of the Python `aimail_address(action=...)` single entry
// (python/aimail/aimail_tools.py + aimail_base.py lifecycle helpers). Pure local
// file operations + one direct gateway call for the cloud-activation
// mode — the file IS the signal a cross-process CLI flips (owner plan
// 2026-10-27, D2/D3/D5):
//
//   bind   (1) active binding already carries a key => `already_bound`
//            (idempotent: no call, no code consumed, key untouched);
//          (2) an archived copy exists => rename back (0 gateway calls) +
//            pointer => `restored`;
//          (3) nothing local => cloud activation with the one-time code
//            (POST /api/v1/activate-address-code + register-isomorphic
//            persist) => the persist result is returned verbatim.
//   pause/resume  flip the local `paused` flag (atomic rewrite; purely
//            local, no gateway request). resume re-fires the in-process
//            hot-add so a running host starts the loop without a restart.
//   unbind  archive the binding (same-directory rename to
//            `{BINDING_FILE}` + BINDING_ARCHIVED_SUFFIX — the key bytes
//            survive, which is what makes a code-less re-bind possible)
//            + clear this profile's pointer (only when its own email
//            matches). No gateway request.
//
// The agent-visible schema carries NO profile parameter: the pointer is
// owned by the executing agent's profile, auto-resolved via an
// adapter-injected resolver (setProfileDirResolver — parity with the
// Python _PROFILE_DIR_RESOLVER). No resolver + no explicit profileHome =>
// no pointer side effect (degradation is the pre-existing semantic).

/** Archive suffix appended to the binding file name (single source;
 *  mirrors py `aimail_base.BINDING_ARCHIVED_SUFFIX` and the CLI's local
 *  constant). */
export const BINDING_ARCHIVED_SUFFIX = '.unbound'

/** The archive name for a binding path (same directory; 0600 preserved on rename). */
export function archivedBindingPath(p: string): string {
  return path.join(path.dirname(p), path.basename(p) + BINDING_ARCHIVED_SUFFIX)
}

/** Expand a leading `~` and make the path absolute (a relative profile
 *  dir must never land against whatever cwd the process happens to have). */
function expandHome(dir: string): string {
  const expanded = dir === '~' || dir.startsWith('~/')
    ? path.join(os.homedir(), dir.slice(1))
    : dir
  return path.resolve(expanded)
}

export interface LifecycleResult {
  success: boolean
  reason: string
  path?: string
  archived?: string
  detail?: string
  [k: string]: unknown
}

function isPlainObject(v: unknown): v is Record<string, unknown> {
  return typeof v === 'object' && v !== null && !Array.isArray(v)
}

/** R2 double-check: the file's own `email` field must EQUAL the requested
 *  address before any rename — never act on the path alone. EXACT
 *  comparison (parity: py `_binding_email_matches`) — discovery is
 *  case-insensitive, this gate is not: a case-differing file is refused. */
async function bindingEmailMatches(p: string, email: string): Promise<boolean> {
  try {
    const d = JSON.parse(await fs.readFile(p, 'utf8')) as unknown
    return isPlainObject(d) && String(d.email ?? '') === email
  } catch {
    return false
  }
}

/** Locate every LOCAL trace of one address: the active binding AND its
 *  archive (if any). The directory name is the cleaned address (single rule
 *  shared with the register chain), so no full scan — the candidate dir is
 *  `systems/{sid}/{cleaned}` for each system. Email comparison is
 *  case-insensitive (the gateway stores the address lowercased; the file's
 *  own email field is still double-checked — R2). */
export interface BindingLocate {
  active: AgentConfig | null
  activePath: string
  archivedPath: string
}

export async function findBindingByEmail(email: string): Promise<BindingLocate> {
  const base = path.join(AIMAIL_HOME(), 'systems')
  const cleaned = cleanAddr(email)
  const want = String(email ?? '').trim().toLowerCase()
  let active: AgentConfig | null = null
  let activePath = ''
  let archivedPath = ''
  let roots: string[] = []
  try {
    roots = await fs.readdir(base)
  } catch {
    roots = []
  }
  roots.sort()
  for (const root of roots) {
    const rootDir = path.join(base, root)
    let isDir = false
    try {
      isDir = (await fs.stat(rootDir)).isDirectory()
    } catch {
      continue
    }
    if (!isDir) continue
    const p = path.join(rootDir, cleaned, BINDING_FILE)
    try {
      const d = JSON.parse(await fs.readFile(p, 'utf8')) as unknown
      if (isPlainObject(d) && String(d.email ?? '').toLowerCase() === want) {
        active = d as unknown as AgentConfig
        activePath = p
      }
    } catch {
      /* absent/corrupt — not the active binding */
    }
    if (!archivedPath) {
      const a = path.join(rootDir, cleaned, BINDING_FILE + BINDING_ARCHIVED_SUFFIX)
      try {
        await fs.access(a)
        archivedPath = a
      } catch {
        /* no archive here */
      }
    }
  }
  return { active, activePath, archivedPath }
}

/** Pause / resume: flip the local `paused` flag (atomic rewrite). Purely
 *  local — no gateway request, no cloud state change. Reads the file FRESH
 *  (not an in-memory cfg) so a concurrent writer's fields are not
 *  clobbered. Idempotent: flipping an already-set state reports
 *  `already-paused` / `already-active`. */
export async function setBindingPaused(
  cfgPath: string,
  paused: boolean,
  email: string,
): Promise<LifecycleResult> {
  if (!cfgPath) return { success: false, reason: 'not-bound', path: '' }
  let raw: string
  try {
    raw = await fs.readFile(cfgPath, 'utf8')
  } catch {
    return { success: false, reason: 'not-bound', path: cfgPath }
  }
  let d: Record<string, unknown>
  try {
    const parsed: unknown = JSON.parse(raw)
    if (!isPlainObject(parsed)) return { success: false, reason: 'unreadable', path: cfgPath }
    d = parsed
  } catch {
    return { success: false, reason: 'unreadable', path: cfgPath }
  }
  if (email && String(d.email ?? '') !== email) {
    return { success: false, reason: 'email-mismatch', path: cfgPath }
  }
  if (paused === (d.paused === true)) {
    return { success: true, reason: paused ? 'already-paused' : 'already-active', path: cfgPath }
  }
  if (paused) d.paused = true
  else delete d.paused
  try {
    const tmp = `${cfgPath}.tmp`
    await fs.writeFile(tmp, JSON.stringify(d, null, 2) + '\n', { mode: 0o600 })
    await fs.rename(tmp, cfgPath)
    await fs.chmod(cfgPath, 0o600)
  } catch (e) {
    return {
      success: false, reason: 'write-failed', path: cfgPath,
      detail: (e as Error).constructor.name,
    }
  }
  return { success: true, reason: paused ? 'paused' : 'resumed', path: cfgPath }
}

/** Unbind (D2): rename the binding file in place to the archived copy
 *  (atomic same-directory rename; 0600 preserved). The key bytes survive.
 *  Refuses (`not-bound`) when no active file exists; an existing archive =>
 *  `already-archived` (idempotent). `email` given => the file's own email
 *  must match first (R2). No gateway request. */
export async function archiveBinding(cfgPath: string, email: string): Promise<LifecycleResult> {
  if (!cfgPath) return { success: false, reason: 'not-bound', path: '', archived: '' }
  const a = archivedBindingPath(cfgPath)
  let activeExists = false
  let archivedExists = false
  try { await fs.access(cfgPath); activeExists = true } catch { /* absent */ }
  try { await fs.access(a); archivedExists = true } catch { /* absent */ }
  if (archivedExists && !activeExists) {
    return { success: true, reason: 'already-archived', path: cfgPath, archived: a }
  }
  if (!activeExists) {
    return { success: false, reason: 'not-bound', path: cfgPath, archived: a }
  }
  if (email && !(await bindingEmailMatches(cfgPath, email))) {
    return { success: false, reason: 'email-mismatch', path: cfgPath, archived: a }
  }
  try {
    await fs.rename(cfgPath, a)
  } catch (e) {
    return {
      success: false, reason: 'rename-failed', path: cfgPath, archived: a,
      detail: (e as Error).constructor.name,
    }
  }
  return { success: true, reason: 'archived', path: cfgPath, archived: a }
}

/** Re-bind (D2): rename the archived copy back to the active binding file
 *  and clear the `paused` flag — 0 gateway calls, cloud key untouched.
 *  Refuses when no archive exists (`not-archived`); an active binding =>
 *  `already-active` (idempotent). `email` given => the archive's own email
 *  must match first (R2). */
export async function restoreBinding(cfgPath: string, email: string): Promise<LifecycleResult> {
  if (!cfgPath) return { success: false, reason: 'not-bound', path: '', archived: '' }
  const a = archivedBindingPath(cfgPath)
  let activeExists = false
  let archivedExists = false
  try { await fs.access(cfgPath); activeExists = true } catch { /* absent */ }
  try { await fs.access(a); archivedExists = true } catch { /* absent */ }
  if (activeExists && !archivedExists) {
    return { success: true, reason: 'already-active', path: cfgPath, archived: a }
  }
  if (!archivedExists) {
    return { success: false, reason: 'not-archived', path: cfgPath, archived: a }
  }
  if (email && !(await bindingEmailMatches(a, email))) {
    return { success: false, reason: 'email-mismatch', path: cfgPath, archived: a }
  }
  try {
    await fs.rename(a, cfgPath)
  } catch (e) {
    return {
      success: false, reason: 'rename-failed', path: cfgPath, archived: a,
      detail: (e as Error).constructor.name,
    }
  }
  // Clear the paused flag so the restored mailbox receives again (pause
  // state never survives an unbind/re-bind cycle).
  try {
    const d = JSON.parse(await fs.readFile(cfgPath, 'utf8')) as unknown
    if (isPlainObject(d) && d.paused === true) {
      delete d.paused
      const tmp = `${cfgPath}.tmp`
      await fs.writeFile(tmp, JSON.stringify(d, null, 2) + '\n', { mode: 0o600 })
      await fs.rename(tmp, cfgPath)
      await fs.chmod(cfgPath, 0o600)
    }
  } catch {
    /* restore succeeded; a stale paused flag is loud via the pull decision */
  }
  return { success: true, reason: 'restored', path: cfgPath, archived: a }
}

/** Unbind's pointer half: remove `{profile}/{POINTER_FILE}` ONLY when the
 *  pointer's own email equals the unbound address — another mailbox's
 *  pointer in this profile is never touched. No gateway request. */
export async function clearPointerIfEmailMatch(
  profileDir: string,
  email: string,
): Promise<{ cleared: boolean; reason: string; path?: string }> {
  const d = String(profileDir ?? '').trim()
  if (!d) return { cleared: false, reason: 'no-profile' }
  const ptr = path.join(expandHome(d), POINTER_FILE)
  try { await fs.access(ptr) } catch { return { cleared: false, reason: 'absent' } }
  let data: Record<string, unknown>
  try {
    const parsed: unknown = JSON.parse(await fs.readFile(ptr, 'utf8'))
    if (!isPlainObject(parsed)) return { cleared: false, reason: 'unreadable' }
    data = parsed
  } catch {
    return { cleared: false, reason: 'unreadable' }
  }
  if (String(data.email ?? '') !== email) {
    return { cleared: false, reason: 'email-mismatch' }
  }
  try {
    await fs.unlink(ptr)
  } catch {
    return { cleared: false, reason: 'unlink-failed' }
  }
  return { cleared: true, reason: 'cleared', path: ptr }
}

// ── profile-dir resolver (the pointer's owner) ────────────────────────────
//
// The discovery pointer belongs to the agent that EXECUTES the lifecycle
// action ("in whose dialog it runs is whose pointer" — owner ruling
// 2026-10-27). Resolution is automatic: the adapter layer injects a
// resolver (parity with the Python `_PROFILE_DIR_RESOLVER`); the explicit
// `profileHome` argument (legacy callers) wins when given. No resolver + no
// explicit value => no pointer side effect.

let profileDirResolver: (() => string | undefined) | undefined

/** Inject (or clear) the profile-dir resolver — adapter layer only. */
export function setProfileDirResolver(fn: (() => string | undefined) | undefined): void {
  profileDirResolver = fn
}

function lifecycleProfileDir(profileHome?: string): string {
  if (profileHome !== undefined) return String(profileHome ?? '')
  const resolver = profileDirResolver
  if (!resolver) return ''
  try {
    const d = resolver()
    return String(d ?? '')
  } catch {
    return ''
  }
}

/** Write `{profile}/{POINTER_FILE}` = {system_id, email} (bind's pointer
 *  half, best-effort — discovery degrades, the binding is intact). */
async function lifecyclePointerWrite(
  profileDir: string,
  systemId: string,
  email: string,
): Promise<{ pointer_written: boolean; pointer_path: string }> {
  const d = String(profileDir ?? '').trim()
  if (!d) return { pointer_written: false, pointer_path: '' }
  try {
    const ptr = path.join(expandHome(d), POINTER_FILE)
    await fs.mkdir(path.dirname(ptr), { recursive: true, mode: 0o700 })
    const tmp = `${ptr}.tmp`
    await fs.writeFile(tmp, JSON.stringify({ system_id: systemId, email }, null, 2) + '\n', { mode: 0o600 })
    await fs.rename(tmp, ptr)
    return { pointer_written: true, pointer_path: ptr }
  } catch {
    return { pointer_written: false, pointer_path: '' }
  }
}

// ── the single agent-facing entry ─────────────────────────────────────────

export interface AimailAddressArgs {
  action: string
  code?: string
  email: string
  /** move: target agent workspace (absolute path preferred). */
  workspacePath?: string
  /** AIMail gateway URL (cloud-activation mode only). */
  gatewayUrl?: string
  /** Internal compatibility parameter (legacy callers); NOT part of the
   *  agent-visible schema — the resolver owns the pointer. */
  profileHome?: string
}

export interface AimailAddressResult {
  success: boolean
  action?: string
  reason?: string
  email?: string
  system_id?: string
  path?: string
  archived?: string
  note?: string
  error?: string
  detail?: string
  gateway_calls?: number
  pointer_written?: boolean
  pointer_path?: string
  pointer_cleared?: boolean
  [k: string]: unknown
}

/**
 * Address-level mailbox lifecycle — the single agent-facing entry
 * (parity: Python `aimail_address`).
 *
 * `action` in `bind` | `pause` | `resume` | `unbind`:
 * - `bind` (three modes, idempotent): (1) an active local binding already
 *   carries an api_key => `already_bound` — no gateway call, a supplied code
 *   is NOT consumed, the key is never rotated, the binding file is
 *   untouched; (2) no active binding but an archived one exists => restore
 *   by rename (0 gateway calls, cloud key untouched) + pointer; (3) nothing
 *   local => cloud activation with the one-time code. A code together with
 *   an existing local binding is refused as `already_bound` (the code stays
 *   unconsumed).
 * - `pause` / `resume`: flip the local `paused` flag — purely local, no
 *   gateway request. resume re-fires the in-process hot-add. No local
 *   binding => `not-bound` (never guessed).
 * - `unbind`: archive the binding + clear this profile's pointer (only
 *   when its own email matches). No gateway request.
 *
 * Returns `{success, action, reason, ...}`; every failure is explicit,
 * nothing is silently skipped.
 */
export async function aimailAddress(args: AimailAddressArgs): Promise<AimailAddressResult> {
  const act = String(args.action ?? '').trim().toLowerCase()
  let addr = String(args.email ?? '').trim()
  if (!['bind', 'pause', 'resume', 'unbind', 'move'].includes(act)) {
    return {
      success: false, action: act, reason: 'bad-action',
      error: 'action must be one of bind|pause|resume|unbind|move',
    }
  }
  if (!addr) {
    return {
      success: false, action: act, reason: 'missing-email',
      error: 'email is required — the mailbox this acts on',
    }
  }
  addr = addr.toLowerCase()

  const found = await findBindingByEmail(addr)
  const active = found.active

  // ── Single-address hosts: refuse a SECOND address before any gateway call ─────
  // (contract §11.3 / C1). Without this the second activation silently shadows the
  // first — and burns a one-time code for a mailbox the host can never serve.
  if (act === 'bind' && getAddressModel() === 'single') {
    const other = await otherActiveAddress(addr)
    if (other) {
      return {
        success: false, action: 'bind', reason: 'second-address',
        error_code: 'SINGLE_ADDRESS_HOST',
        // Contract C18: the refusal names the first unmet layer of §11.2. A single-address
        // declaration means "cannot wake a *different* session reliably", not "no anchors".
        failed: 'wake',
        error: `this host holds a single active address (${other}); unbind it before binding ` +
               `${addr} — no activation code was consumed`,
        existing_email: other,
      }
    }
  }
  if (act === 'bind') {
    // ── Mode (1): idempotent — a local key already exists ───────────
    if (active && String(active.api_key ?? '').trim()) {
      const sid = String(active.system_id ?? '')
      const ptr = await lifecyclePointerWrite(lifecycleProfileDir(args.profileHome), sid, addr)
      return {
        success: true, action: 'bind', reason: 'already_bound', email: addr,
        system_id: sid, path: found.activePath, gateway_calls: 0, ...ptr,
        note: 'binding already carries a key — nothing was called, no code was ' +
              'consumed, the key is untouched',
      }
    }
    // ── Mode (2): local restore from the archive (NO code only) ──────
    // A supplied code always wins: restore is the code-less convenience
    // path; re-activation/migration after unbind must redeem the new code
    // instead of silently reusing the archived key (contract §13.4).
    if (!String(args.code ?? '').trim() && found.archivedPath) {
      // restoreBinding resolves via the ACTIVE filename; the archive is that
      // name + suffix, so derive it.
      const activePath = path.join(
        path.dirname(found.archivedPath),
        path.basename(found.archivedPath).slice(0, -BINDING_ARCHIVED_SUFFIX.length),
      )
      const r = await restoreBinding(activePath, addr)
      if (!r.success) {
        return {
          success: false, action: 'bind', reason: r.reason,
          email: addr, path: r.path ?? '',
        }
      }
      // Re-read the restored file so the return shape carries the real
      // system_id for the pointer.
      let cfg: Record<string, unknown> = {}
      try {
        cfg = JSON.parse(await fs.readFile(String(r.path), 'utf8')) as Record<string, unknown>
      } catch {
        cfg = {}
      }
      if (String(cfg.email ?? '').toLowerCase() !== addr) {
        return {
          success: false, action: 'bind', reason: 'email-mismatch',
          email: addr, path: r.path ?? '',
        }
      }
      const sid = String(cfg.system_id ?? '')
      const ptr = await lifecyclePointerWrite(lifecycleProfileDir(args.profileHome), sid, addr)
      return {
        success: true, action: 'bind', reason: 'restored', email: addr,
        system_id: sid, path: r.path ?? '', gateway_calls: 0, ...ptr,
      }
    }
    // ── Mode (3): cloud activation with the one-time code ───────────
    if (!String(args.code ?? '').trim()) {
      return {
        success: false, action: 'bind', reason: 'not-bound',
        error_code: 'NO_ACTIVATION_CONTEXT',
        error: 'no local binding (active or archived) for this address and no ' +
               'activation code given',
        hint: 'binding happens during install; nothing to do in this conversation',
        retryable: false,
        email: addr,
      }
    }
    const gw = String(args.gatewayUrl ?? process.env.AIMAIL_GW_URL ?? '').trim()
    if (!gw) {
      return {
        success: false, action: 'bind', reason: 'gateway-url-required',
        error: 'gateway_url is required for cloud activation (or set AIMAIL_GW_URL)',
        email: addr,
      }
    }
    const client = new GatewayClient(gw, '', 30_000)
    const profileDir = lifecycleProfileDir(args.profileHome)
    const res = await activateAddressCodePersist(client, String(args.code).trim(), addr, {
      gatewayUrl: gw,
      ...(profileDir ? { platformHome: profileDir } : {}),
      ...(args.workspacePath ? { workspacePath: String(args.workspacePath) } : {}),
    })
    return res as unknown as AimailAddressResult
  }

  // pause / resume / unbind all need an ACTIVE local binding.
  if (!active) {
    const extra = found.archivedPath
      ? ' (an archived binding exists — use bind to restore it)'
      : ''
    return {
      success: false, action: act, reason: 'not-bound',
      error: `no active local binding for ${addr}${extra}`,
      email: addr,
    }
  }

  if (act === 'move') {
    const target = String(args.workspacePath ?? '').trim()
    if (!target) {
      return { success: false, action: 'move', reason: 'bad-args', error: 'workspace_path is required for move', email: addr }
    }
    try {
      if (!(await fs.stat(target)).isDirectory()) {
        return { success: false, action: 'move', reason: 'workspace-invalid', error: `workspace is not a directory: ${target}`, email: addr }
      }
    } catch {
      return { success: false, action: 'move', reason: 'workspace-invalid', error: `workspace does not exist: ${target}`, email: addr }
    }
    // Re-anchoring is NOT a local edit any more: the gateway holds the anchor identifier it received
    // at activation and refuses pulls that present a different one (contract §13.3). Writing the new
    // workspace here would leave the address permanently unpullable, so this action tells the caller
    // what actually moves an address: a new activation code.
    const registered = String(active.workspace_path ?? '').trim()
    return {
      success: false, action: 'move', reason: 're-activation-required', email: addr,
      error:
        `this address is bound to ${registered || '(no anchor)'} and the gateway keeps that anchor; ` +
        'moving it requires re-activation (a new address code) — editing the binding locally only ' +
        'makes the pull fail with anchor_mismatch',
      system_id: active.system_id,
      workspace_id: active.workspace_id, workspace_path: registered,
    }
  }

  if (act === 'pause') {
    const r = await setBindingPaused(found.activePath, true, addr)
    r.action = 'pause'
    r.email = addr
    if (r.success && r.reason === 'paused') {
      r.note = 'receiving stopped locally; the cloud key is untouched — resume to continue'
    }
    return r
  }

  if (act === 'resume') {
    const r = await setBindingPaused(found.activePath, false, addr)
    r.action = 'resume'
    r.email = addr
    if (r.success && r.reason === 'resumed') {
      // Hot-add: a host running in THIS process starts the loop for the
      // restored flag without a restart (same hook the bind persist chain
      // fires). A host with no runtime registered simply picks the binding
      // up at its next start.
      try {
        await fireBindingCreated(active)
      } catch {
        /* the file state is already correct */
      }
      r.note = 'receiving resumed locally (0 gateway calls)'
    }
    return r
  }

  // unbind — archive + this profile's pointer
  const r = await archiveBinding(found.activePath, addr)
  r.action = 'unbind'
  r.email = addr
  if (r.success && r.reason === 'archived') {
    const pd = lifecycleProfileDir(args.profileHome)
    const pc = pd
      ? await clearPointerIfEmailMatch(pd, addr)
      : { cleared: false, reason: 'no-profile' }
    r.pointer_cleared = Boolean(pc.cleared)
    r.pointer_path = pc.path ?? ''
    // §13.2: removal must be visible to the running runtime so it stops the
    // stream (or re-arms the remaining addresses) without a restart.
    await fireBindingRemoved(active)
    r.note = 'binding archived locally (key bytes kept for a code-less re-bind); ' +
             'the cloud key is untouched — bind restores receiving'
  }
  return r
}
