/**
 * Address-code consumption chain (open-application plan §2.4/§2.5, slice 7).
 *
 * Type-3 addresses (`{agentname}@{shared_domain}`) are consumed by the
 * AGENT itself — no CLI involvement:
 *
 *   apply-address (web) → activation code arrives by email
 *     → `activateAddressCode` (public endpoint; the code IS the credential)
 */
import { promises as fs } from 'node:fs'
import * as os from 'node:os'
import * as path from 'node:path'
import { getAgentSystemId } from './agent-system-id.js'
import { fireBindingCreated, fireBindingRemoved } from './binding-hooks.js'
import { kernel } from '../com/native.js'
import {
  PULL_MODE_ENV,
  parsePullMode,
  type PullBatch,
  type PullMode,
} from './pull-contract.js'
import {
  type AgentConfig,
} from './types.js'
import {
  AIMAIL_HOME,
  cleanAddr,
  gatewayConfigPath,
  systemDir,
} from './config.js'
import { assertPathWithin, isValidClientId, isValidEmail, isValidSystemId } from './identifiers.js'
import { BINDING_FILE, POINTER_FILE } from './contract.js'
import { getAddressModel } from './host-capabilities.js'
import { parseStep, type KernelDelivery } from '../com/native.js'
import { attestationTrustRootForClient } from './attestation.js'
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
  /** Reused wholesale: `X-Aimail-Anchor` and any other mailbox header the gateway requires. */
  readonly extraHeaders?: Record<string, string>
  /** The address identity the kernel signs for (`X-Aimail-Did`). */
  readonly identity?: string
  request(
    method: string,
    path: string,
    body?: Record<string, unknown>,
    headers?: Record<string, string>,
  ): Promise<GatewayResponse>
  /** Optional endpoint overrides for AgentSystemId aggregation. */
  pendingPath?: string
  ackPath?: string
  streamProbe?(): Promise<boolean>
  /** One SSE round; result semantics: see pull-contract.ts StreamRoundResult. */
  streamRound?(
    onBatches: (batches: PullBatch[]) => void | Promise<void>,
    signal?: AbortSignal,
    pingTimeoutMs?: number,
  ): Promise<import('./pull-contract.js').StreamRoundResult>
}

export interface ActivateAddressCodeResult {
  success: boolean
  system_id?: string | undefined
  email_address?: string | undefined
  expires_at?: string | undefined
  /**
   * The manager (safety officer) the gateway stored for this address during
   * activation. Carried into the binding so the agent-side tools address the
   * same mailbox the gateway recorded; empty when the gateway has none.
   */
  manager_address?: string | undefined
  /** Persisted DID binding fields (M3). */
  did_mail?: string | undefined
  did_api?: string | undefined
  did_anchor_id?: string | undefined
  did_api_anchor_id?: string | undefined
  did_issuer?: string | undefined
  key_encryption_ref?: string | undefined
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

function invalidActivationResponse(
  field: string,
  value: unknown,
  status = 0,
): ActivateAddressCodeResult {
  return {
    success: false,
    status,
    error: `gateway activation response carried an invalid ${field}: ${JSON.stringify(value)}`,
    error_code: 'GATEWAY_ERROR',
    hint: 'nothing was persisted — the response identifier failed path/format validation',
    retryable: false,
  }
}


/**
 * Activate an address code. A V2 activation passes `agentSystemId` (sent as
 * `X-Aimail-Client-Id`); a V1 code resolves under its `shared_addr_*` host
 * system. The email is lowercased before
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
  const requestedEmail = emailAddress.trim().toLowerCase()
  if (!isValidEmail(requestedEmail)) {
    return invalidActivationResponse('email_address', requestedEmail)
  }
  const systemId = opts.agentSystemId?.trim()
  const anchor = String(opts.anchorId ?? '').trim()
  const res = await client.request('POST', '/api/v1/activate-address-code', {
    code,
    email_address: requestedEmail,
    // Registered with the gateway so every later pull can be checked against it (contract §7.1):
    // sha256(email + anchor). The gateway never sees the anchor itself.
    ...(anchor ? { anchor_id: anchor } : {}),
  }, systemId ? { 'X-Aimail-Client-Id': systemId } : undefined)
  const status = Number(res.status ?? 0)
  if (status < 200 || status >= 300) {
    return activateFailureEnvelope(res)
  }
  if (res.system_id !== undefined && !isValidSystemId(res.system_id)) {
    return invalidActivationResponse('system_id', res.system_id, status)
  }
  if (res.email_address !== undefined && !isValidEmail(res.email_address)) {
    return invalidActivationResponse('email_address', res.email_address, status)
  }
  return {
    success: true,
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
  /** @internal test seam; production uses kernel().bindAddress. */
  binder?: (gatewayUrl: string, code: string, email: string, home: string,
    agentId: string, agentSystemId: string, workspacePath: string,
    now: string, timeoutMs: number) => string | Promise<string>
}

export interface ActivateAddressCodePersistResult
  extends ActivateAddressCodeResult {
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
  if (!isValidEmail(emailAddress.trim().toLowerCase())) {
    return invalidActivationResponse('email_address', emailAddress)
  }
  // Derive the binding's gateway_url BEFORE the activation request: when the
  // caller omits opts.gatewayUrl, fall back to the client's configured base
  // URL (Python parity — self.gateway_url). Failing early means an empty
  // result cannot leak a half-persisted activation.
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
  // The whole bind is one kernel call now: pending key, AimailBind-v1 proof, activation HTTP,
  // adoption into the frozen leaf, and the binding file. The adapter keeps only its platform
  // facts and the profile pointer below.
  const rawBound = await (opts.binder ?? kernel().bindAddress)(
    gatewayUrl, code, emailAddress, AIMAIL_HOME(), opts.agentId ?? '',
    String(await getAgentSystemId()), anchoredWorkspace,
    new Date().toISOString(), 30_000,
  )
  const bound = JSON.parse(rawBound) as Record<string, unknown> & { success: boolean }
  if (!bound.success) {
    return bound as unknown as ActivateAddressCodePersistResult
  }
  const sid = String(bound.system_id ?? '')
  const email = String(bound.email_address ?? '')
  if (!sid || !email) {
    return {
      success: false,
      error: 'the kernel bind returned no system_id/email_address; nothing was persisted',
    }
  }
  if (!isValidSystemId(sid)) return invalidActivationResponse('system_id', sid)
  if (!isValidEmail(email)) return invalidActivationResponse('email_address', email)
  const domain = String(bound.domain ?? (email.includes('@') ? email.split('@').pop()! : ''))
  const bindingPath = String(bound.binding_path ?? '')
  if (bindingPath) {
    try {
      assertPathWithin(systemDir(sid), bindingPath, 'binding path from activation response')
    } catch {
      return invalidActivationResponse('binding_path', bindingPath)
    }
  }
  let cfg: AgentConfig
  try {
    cfg = JSON.parse(
      await fs.readFile(bindingPath, 'utf8'),
    ) as AgentConfig
  } catch {
    return {
      success: false,
      error: 'the binding written by the kernel could not be read back',
    }
  }
  if (cfg.agent_system_id !== undefined && cfg.agent_system_id !== '' && !isValidClientId(cfg.agent_system_id)) {
    return invalidActivationResponse('agent_system_id', cfg.agent_system_id)
  }
  // hot-add: the runtime that is already running must start polling this
  // mailbox now, not after the next host restart.
  await fireBindingCreated(cfg)

  // 2. Gateway connection file — create-if-absent only, **agent scope**.
  //    It holds connection facts + the scope marker only; the address's
  //    DID binding lives in the binding file alone (the gateway config
  //    reader accepts a scope=agent file, and the pull loop reads
  //    gateway_url from the binding).
  const gwPath = gatewayConfigPath(sid)
  try {
    await fs.access(gwPath)
  } catch {
    // S7-L2: the mode is set at creation by the kernel (`0600`), not by a `writeFile` option that a later
    // refactor can drop without anything failing.
    await fs.mkdir(path.dirname(gwPath), { recursive: true })
    kernel().writePrivateText(
      gwPath,
      JSON.stringify({ gateway_url: gatewayUrl, system_id: sid, domain, scope: 'agent' }, null, 2) + '\n',
      false,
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
      // S7-L2: parent `0700` + atomic rename + `0600` at creation are the kernel's.
      kernel().writePrivateText(ptrPath, JSON.stringify({ system_id: sid, email }, null, 2) + '\n', true)
      pointerWritten = true
      pointerPath = ptrPath
    } catch {
      // best-effort: discovery degrades, the binding itself is intact
    }
  }

  return {
    success: true,
    system_id: sid,
    email_address: email,
    expires_at: bound.expires_at as string | undefined,
    manager_address: cfg.manager_address ?? undefined,
    did_mail: cfg.did_mail,
    did_api: cfg.did_api,
    did_anchor_id: String(bound.did_anchor_id ?? cfg.did_anchor_id ?? '') || undefined,
    did_api_anchor_id: String(bound.did_api_anchor_id ?? cfg.did_api_anchor_id ?? '') || undefined,
    did_issuer: String(bound.issuer_did ?? cfg.did_issuer ?? '') || undefined,
    key_encryption_ref: cfg.key_encryption_ref,
    config_path: String(bound.binding_path ?? ''),
    pointer_written: pointerWritten,
    pointer_path: pointerPath,
  }
}

export type { PullBatch, PullDelivery } from './pull-contract.js'

/**
 * Legacy per-address pull batch shapes. The `/api/v1/admin/pending` endpoint they were modelled on
 * was retired with per-address pull (2026-11-26); the types stay because the stream-round seam and
 * the transport test vectors still speak this batch shape.
 */

/** Ack pulled deliveries. Ownership is enforced server-side (cross-address ids affect 0 rows). */

export interface PollStats {
  pulled: number
  acked: number
  errors: number
  /** Deliveries the host declined on purpose: not acked, not an error. */
  skipped?: number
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
  | {
      status: 'accepted'
      detail?: string
      /**
       * The session the host actually placed the mail in, when it differed from the one the kernel
       * offered. A host whose session handle is its own (`openclaw`'s `session_key`) reports it here,
       * so the kernel's ledger records the handle that will be needed next time.
       */
      session_id?: string
    }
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
  /** Kernel stop reason: `auth-fatal` (key rejected) vs `anchor-refused` (claim stale — re-arm). */
  readonly reason: string
  constructor(status: number, reason = 'auth-fatal') {
    super(reason === 'anchor-refused'
      ? 'anchor claim refused by the gateway — re-arm with the current address set'
      : `auth failure (${status}) — key rejected by the gateway`)
    this.name = 'PullAuthError'
    this.status = status
    this.reason = reason
  }
}

export interface StartPollingOptions {
  /** The kernel service (tests). Production omits it and the loop builds one from `client`. */
  service?: import('./native.js').KernelPullService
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
  /** Loop lifecycle line (why the kernel stopped it non-fatally). */
  log?: (line: string) => void
}

/** Consecutive 401/403 failures before a pull loop goes fatal (PullAuthError). */
export const AUTH_FATAL_STREAK = 3

/** Abortable interval sleep. The timer is unref'd so a polling loop can
 *  never be the handle that keeps a host process alive ("stop on process exit"):
 *  the host's own session remains the liveness owner. */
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
 * Poll state: one long-pull round per iteration (the pending request carries
 * the timeout_ms hold). An EMPTY round already waited server-side for the hold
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
export async function startPolling(  // carrier-allowed: host loop entry over PullService (deliveries and acks are the kernel's)
  client: RequestClient,
  onEmail: (delivery: KernelDelivery) => void | Promise<void | PullDeliveryResult>,
  opts: StartPollingOptions = {},
): Promise<PollStats> {
  const stats: PollStats = opts.stats ?? { pulled: 0, acked: 0, errors: 0 }
  const service = opts.service ?? new (kernel().PullService)(serviceConfigForClient(client, opts))
  let rounds = 0
  for (;;) {
    if (opts.signal?.aborted) {
      service.stop()
      break
    }
    // A *step* bound, not a gateway-round bound (one round of N deliveries costs N+1 steps). Tests only.
    if (opts.maxRounds !== undefined && rounds >= opts.maxRounds) {
      service.stop()
      break
    }
    rounds += 1
    const step = parseStep(service.advance())
    if (step.step === 'stop') {
      if (step.fatal) {
        // The kernel decides that a rejected key ends the group; the SDK only reports it.
        opts.onAuthFailure?.(401, 1)
        throw new PullAuthError(401, String((step as { reason?: string }).reason ?? 'auth-fatal'))
      }
      // Non-fatal stop: say why (a silent break looks like "still pulling").
      opts.log?.(`[aimail-pull] loop ended: ${String((step as { reason?: string }).reason ?? 'stopped')}`)
      break
    }
    if (step.step === 'idle') {
      await pollSleep(step.ms ?? 0, opts.signal)
      continue
    }
    const delivery = step.delivery
    let verdict: Record<string, unknown>
    try {
      const result = (await onEmail(delivery)) as { status?: string; reason?: string } | undefined
      if (result && String(result.status ?? '') === 'skip') {
        stats.skipped = (stats.skipped ?? 0) + 1
        verdict = { status: 'skipped', reason: String(result.reason ?? '') }
      } else if (
        result && ['rejected', 'deferred', 'intercepted'].includes(String(result.status ?? ''))
      ) {
        // Only `accepted` — or silence — may ack. A host that could not deliver leaves the mail
        // pending (contract §7.2: no workspace ⇒ do not ack); folding these into `accepted` turned
        // "not delivered" into mail loss (dsh's boot window: no agents service yet).
        stats.errors += 1
        verdict = { status: 'failed', detail: String((result as { detail?: string }).detail ?? result.status) }
      } else {
        stats.pulled += 1
        verdict = { status: 'accepted' }
        // The verdict carries the same snake_case keys the kernel's `feed` reads. What the host
        // actually used wins: a host may name its sessions itself.
        const used = (result as PullDeliveryResult | undefined)
        const session = used && used.status === 'accepted' && used.session_id
          ? used.session_id
          : delivery.sessionId
        if (session) verdict['session_id'] = session
      }
    } catch (e) {
      // Plan D-3: a raised host is not an accepted delivery — not acked, offered again next round.
      stats.errors += 1
      verdict = { status: 'failed', detail: e instanceof Error ? e.message : String(e) }
    }
    service.feed(JSON.stringify(verdict))
  }
  const final = JSON.parse(service.stats()) as { acked?: number; skipped?: number; round_errors?: number }
  stats.acked = final.acked ?? 0
  stats.skipped = Math.max(stats.skipped ?? 0, final.skipped ?? 0)
  stats.errors += final.round_errors ?? 0
  return stats
}

/**
 * The one document the kernel needs, from what the client already holds.
 *
 * Exported because the shared supervisor builds the same document for a registry group: the
 * ServiceConfig JSON and the per-service constructor must not drift, or a group armed through the
 * registry would read a different key/anchor than the one armed through `startPolling`.
 */
export function serviceConfigForClient(
  client: RequestClient,
  opts: Pick<StartPollingOptions, 'limit' | 'intervalMs' | 'mode'> = {},
): string {
  // H-03: pin the chain-owner attestation signer. The binding/system gateway config wins over
  // AIMAIL_ATTESTATION_TRUST_ROOT; with none of them the field is omitted and the kernel uses
  // its compiled chain-owner default rather than trusting the gateway's keys.
  const attestationTrustRoot = attestationTrustRootForClient(client)
  return JSON.stringify({
    base_url: client.baseUrl,
    identity: client.identity ?? '',
    anchor: client.extraHeaders?.['X-Aimail-Anchor'] ?? '',
    agent_system_id: client.extraHeaders?.['X-Aimail-Client-Id'] ?? '',
    ...(attestationTrustRoot ? { attestation_trust_root: attestationTrustRoot } : {}),
    // The kernel resolves the binding, ledger and thread edge under `home`; the per-profile dir has no
    // `systems/`, which made every delivery skip (measured 2026-12-04: zero inbound, zero ack).
    home: AIMAIL_HOME(),
    limit: Math.max(1, Math.min(opts.limit ?? 20, 200)),
    interval_ms: Math.max(0, opts.intervalMs ?? 30_000),
    mode: opts.mode ?? parsePullMode(process.env[PULL_MODE_ENV]),
  })
}
// ────────────────────── address lifecycle (bind/pause/resume/unbind) ──────────────────────
// Local file operations plus one gateway call for cloud activation — the file IS the signal a
// cross-process CLI flips (owner plan 2026-10-27). bind: already_bound (idempotent) / restored from
// the archived copy / cloud activation whose persist result is returned verbatim.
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
    // S7-L2: atomic write at `0600` — the `chmod` after the rename is gone with it.
    kernel().writePrivateText(cfgPath, JSON.stringify(d, null, 2) + '\n', false)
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
      kernel().writePrivateText(tmp, JSON.stringify(d, null, 2) + '\n', false)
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
// The adapter injects the resolver (Python parity); an explicit home wins; neither ⇒ no pointer.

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
 *   carries a DID binding => `already_bound` — no gateway call, a supplied code
 *   is NOT consumed, the DID binding is never rotated, the binding file is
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
  // The whole lifecycle is `aimail-tools::lifecycle`'s: locating the binding and its archive, the
  // three bind modes (a supplied code always wins — contract §13.4), the pointer's write and its
  // clear-only-if-mine, pause/archive/restore, the activation persist and every refusal. The two SDKs
  // used to implement this twice and had already disagreed about the code-vs-archive rule and the
  // single-address fields.
  //
  // What stays here is what only this host knows: the profile directory that owns the pointer, the
  // address model and the AgentSystemId it declares, and the runtime hooks below.
  const act = String(args.action ?? '').trim().toLowerCase()
  const addr = String(args.email ?? '').trim()
  const profileDir = lifecycleProfileDir(args.profileHome)
  const gateway = String(args.gatewayUrl ?? '').trim()
  const response = JSON.parse(
    await kernel().toolAimailAddress(
      act,
      addr.toLowerCase(),
      String(args.code ?? '').trim(),
      gateway,
      AIMAIL_HOME(),
      profileDir,
      getAddressModel(),
      await getAgentSystemId(),
      String(args.workspacePath ?? '').trim(),
      String(process.env.AIMAIL_GW_URL ?? '').trim(),
      new Date().toISOString(),
      30_000,
    ),
  ) as { value: AimailAddressResult; added?: AgentConfig; removed?: AgentConfig }
  const result = response.value
  // The kernel says *when* a binding appeared or went away; running the runtime hooks is ours.
  if (response.added) {
    try {
      await fireBindingCreated(response.added)
    } catch {
      /* the file state is already correct */
    }
  }
  if (response.removed) {
    try {
      await fireBindingRemoved(response.removed)
    } catch {
      /* ditto */
    }
  }
  return result
}
