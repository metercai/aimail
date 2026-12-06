/**
 * pull-supervisor.ts — the ONE pull lifecycle every host shares.
 *
 * Why this module exists (owner directive 2026-12-06): arm / re-arm / stop / reconcile were
 * duplicated per host. dsh kept a private `handles` list and its reconcile stopped every handle and
 * re-opened the SSE; the gateway sees that as an abrupt close (zero grace), so a second client could
 * take the single stream slot (measured: dsh S9 probe 200 while pi/openclaw held the stream, 409 for
 * the holder). The lifecycle is not a host concern and it is not even a TypeScript concern: it lives
 * in `aimail-transport::pull_registry`, which the pyo3 binding wraps too, so both SDKs are
 * isomorphic. This file is the thin TS half over the native registry:
 *
 * 1. exactly one process-wide registry (lazily constructed from the addon);
 * 2. `configureGroups` is the full-set diff (new keys start, removed keys stop, live keys are kept —
 *    an unchanged group is NEVER recreated); `ensureGroup` is the additive entry one-group arms use,
 *    so arming B never stops A (the two mirror the pyo3 supervisor's `configure_groups` /
 *    `ensure_group`);
 * 3. `driveGroup` runs the same advance/feed/sleep loop as `startPolling`, but through the registry,
 *    and is idempotent per key (a second arm keeps the live loop instead of opening a second stream);
 * 4. `stopGroup`/`statsGroup` act on one group only.
 *
 * Fallback: a test (or an older addon with no `PullRegistry`) may supply a prebuilt `service`, in
 * which case the legacy per-service loop runs. That is the only compatibility path; production
 * hosts always go through the registry.
 */
import {
  startPolling,
  type PollStats,
  type PullDeliveryResult,
  type RequestClient,
  type StartPollingOptions,
} from './address-code.js'
import {
  kernel,
  type KernelDelivery,
  type KernelNative,
  type KernelPullRegistry,
  type KernelPullService,
} from '../com/native.js'

/** One desired group: a stable key plus the kernel's ServiceConfig document. */
export interface PullGroupSpec {
  /** `<agent_system_id>|<gateway_url>` — the same key the kernel registry uses. */
  key: string
  /** `ServiceConfig` JSON (see `serviceConfigForClient`). */
  config: string
}

/** What a reconcile did. Arrays are sorted by the kernel. */
export interface PullConfigureReport {
  started: string[]
  stopped: string[]
  kept: string[]
  /** Present only when the kernel refused the document; nothing changed in that case. */
  error?: string
}

/** The handle `driveGroup` returns (same shape the hosts see through `AgentPullHandle`). */
export interface PullGroupHandle {
  key: string
  /** Stop this group only (idempotent). */
  stop(): void
  /** Settles when the loop exits (stats accumulated so far). */
  done: Promise<PollStats>
  /** Live counters for observability/tests. */
  stats(): PollStats
}

/** Everything `driveGroup` may need; the transport options are the same `startPolling` takes. */
export interface DriveGroupOptions {
  /** ServiceConfig JSON. Required unless `service` is given. */
  config?: string
  /** Test seam: a scripted/prebuilt kernel service (runs the legacy per-service loop). */
  service?: KernelPullService
  intervalMs?: number
  limit?: number
  mode?: StartPollingOptions['mode']
  signal?: AbortSignal
  onAuthFailure?: (status: number, streak: number) => void
  log?: (line: string) => void
  maxRounds?: number
  stats?: PollStats
}

/** The stable group key: one stream per `(AgentSystemId, gateway)`. */
export function pullGroupKey(agentSystemId: string, gatewayUrl: string): string {
  return `${String(agentSystemId ?? '').trim()}|${String(gatewayUrl ?? '').replace(/\/+$/, '')}`
}

/**
 * `startPolling` still takes a client positionally for its per-service construction. A
 * registry-backed loop supplies its service directly, so this client is never consulted; a request
 * that reached it would be a bug and answers a visible failure rather than a silent 200.
 */
const UNUSED_CLIENT: RequestClient = {
  baseUrl: '',
  request: async () => ({ status: 500, error: 'the registry-backed pull loop does not use a client' }),
}

/** A running loop (the kernel service is inside it). */
interface Driver {
  key: string
  /** Whether this loop owns a registry group (so stopping it must stop that group). */
  usesRegistry: boolean
  stopped: boolean
  done: Promise<PollStats>
  stats: PollStats
  stop(): void
  /** Remove the host-signal listener (called when the loop settles). */
  cleanup(): void
}

let native: { kernel: KernelNative; registry: KernelPullRegistry } | undefined
/** The groups we have asked the kernel to keep (the additive part of the diff). */
const configured = new Map<string, string>()
const drivers = new Map<string, Driver>()

/**
 * The process-wide registry, or `undefined` when the addon does not expose one.
 *
 * Cached against the kernel object: a test that swaps the addon (`setKernelForTests`) gets a fresh
 * registry rather than leaking groups into the next addon instance.
 */
function nativeRegistry(): KernelPullRegistry | undefined {
  let k: KernelNative
  try {
    k = kernel()
  } catch {
    return undefined // no addon: the per-service fallback is what tests use
  }
  if (native && native.kernel === k) return native.registry
  if (!k.PullRegistry) return undefined
  if (native && native.kernel !== k) {
    // A different addon object means different services; do not keep calling the old one's.
    configured.clear()
    drivers.clear()
  }
  const registry = new k.PullRegistry()
  native = { kernel: k, registry }
  return registry
}

/**
 * Make the registry hold exactly these groups.
 *
 * This is the kernel's full-set diff, mirrored from the pyo3 side: a new key starts, a key absent
 * from `groups` stops, and a live key is left untouched (its service and stream are kept, even when
 * the config string changed). Hosts that arm one group at a time use {@link ensureGroup} instead,
 * which never stops another group.
 */
export function configureGroups(groups: readonly PullGroupSpec[]): PullConfigureReport {
  const next = new Map<string, string>()
  for (const group of groups) {
    if (!group.key) throw new Error('pull group key must not be empty')
    next.set(group.key, group.config)
  }
  const registry = nativeRegistry()
  if (!registry) {
    // No registry (test addon without `PullRegistry`): the fallback loop owns its own service and
    // there is nothing process-wide to diff.
    return { started: [], stopped: [], kept: groups.map((group) => group.key) }
  }
  const raw = registry.configure(
    JSON.stringify([...next].map(([key, config]) => ({ key, config }))),
  )
  const report = JSON.parse(raw) as Partial<PullConfigureReport> & { error?: string }
  if (report.error) {
    // Same contract as the pyo3 supervisor: report refusal in the report, change nothing.
    return { started: [], stopped: [], kept: [], error: String(report.error) }
  }
  // A stopped key's loop would only see `unknown-group` on its next step; forget it here so a later
  // arm starts a fresh service.
  for (const key of report.stopped ?? []) finishDriver(key, drivers.get(key))
  configured.clear()
  for (const [key, config] of next) configured.set(key, config)
  return {
    started: report.started ?? [],
    stopped: report.stopped ?? [],
    kept: report.kept ?? [],
  }
}

/**
 * Register one group if it is not already live; never stops another group.
 *
 * `startSystemPull` arms one group per call, so it cannot use the full-set `configureGroups` (that
 * would stop every other group the process holds). This additive entry sends the union of the
 * tracked groups plus the new one — still a full-set document to the kernel, but a set that contains
 * everything already live.
 *
 * Returns `true` when the group was created, `false` when it was already tracked/live.
 */
export function ensureGroup(key: string, config: string): boolean {
  if (!key) throw new Error('pull group key must not be empty')
  if (configured.has(key)) return false
  const registry = nativeRegistry()
  if (!registry) return true // fallback: `driveGroup` builds the per-service loop
  const next = new Map(configured)
  next.set(key, config)
  const raw = registry.configure(
    JSON.stringify([...next].map(([k, c]) => ({ key: k, config: c }))),
  )
  const report = JSON.parse(raw) as Partial<PullConfigureReport> & { error?: string }
  if (report.error) throw new Error(`pull registry configure failed: ${report.error}`)
  for (const stoppedKey of report.stopped ?? []) finishDriver(stoppedKey, drivers.get(stoppedKey))
  configured.clear()
  for (const [k, c] of next) configured.set(k, c)
  return (report.started ?? []).includes(key)
}

/**
 * Run one group's loop through the shared registry.
 *
 * Idempotent per key: if a loop is already running for `key`, that same loop is returned and no
 * second service/stream is opened. A second arm after an explicit stop starts a fresh group.
 */
export function driveGroup(
  key: string,
  onEmail: (delivery: KernelDelivery) => void | Promise<void | PullDeliveryResult>,
  opts: DriveGroupOptions = {},
): PullGroupHandle {
  const existing = drivers.get(key)
  if (existing && !existing.stopped) return handleFor(existing)

  let service: KernelPullService
  let usesRegistry = false
  if (opts.service) {
    service = opts.service
  } else {
    const registry = nativeRegistry()
    if (registry) {
      if (!configured.has(key)) {
        if (!opts.config) throw new Error(`driveGroup(${key}): a ServiceConfig JSON is required`)
        ensureGroup(key, opts.config)
      }
      usesRegistry = true
      // The loop asks for `stats()` once more after its stop check, but `stop()` forgets the group
      // in the kernel (so a re-arm starts fresh). Keep the last real snapshot so `done` still
      // reports what this loop did.
      let finalStats: string | undefined
      service = {
        advance: () => registry.advance(key),
        feed: (verdictJson: string) => registry.feed(key, verdictJson),
        // Stopping the adapter stops the group; the loop also observes `stop()` at its next step.
        stop: () => {
          if (finalStats === undefined) finalStats = registry.stats(key)
          registry.stop(key)
        },
        stats: () => finalStats ?? registry.stats(key),
      }
    } else {
      if (!opts.config) throw new Error(`driveGroup(${key}): a ServiceConfig JSON is required`)
      // Fallback: the addon has no registry (or a test replaced it). Build one service exactly the
      // way `startPolling` does and run the same loop.
      service = new (kernel().PullService)(opts.config)
    }
  }

  const live: PollStats = { pulled: 0, acked: 0, errors: 0, ...(opts.stats ?? {}) }
  // The loop must wake up on `stop()` (a 30 s idle sleep would otherwise delay shutdown by up to
  // the interval). One controller combines the host's signal with the driver's own stop switch.
  const stopCtl = new AbortController()
  const hostSignal = opts.signal
  const onHostAbort = () => stopCtl.abort()
  if (hostSignal) {
    if (hostSignal.aborted) stopCtl.abort()
    else hostSignal.addEventListener('abort', onHostAbort, { once: true })
  }
  const polling: StartPollingOptions = {
    service,
    stats: live,
    signal: stopCtl.signal,
    ...(opts.maxRounds !== undefined ? { maxRounds: opts.maxRounds } : {}),
    ...(opts.intervalMs !== undefined ? { intervalMs: opts.intervalMs } : {}),
    ...(opts.limit !== undefined ? { limit: opts.limit } : {}),
    ...(opts.mode !== undefined ? { mode: opts.mode } : {}),
    ...(opts.log ? { log: opts.log } : {}),
    ...(opts.onAuthFailure ? { onAuthFailure: opts.onAuthFailure } : {}),
  }
  const rawDone = startPolling(UNUSED_CLIENT, onEmail, polling).then((final) => {
    live.pulled = final.pulled
    live.acked = final.acked
    live.errors = final.errors
    if (final.skipped !== undefined) live.skipped = final.skipped
    return live
  })
  const driver: Driver = {
    key,
    usesRegistry,
    stopped: false,
    done: rawDone,
    stats: live,
    stop: () => {
      if (driver.stopped) return
      driver.stopped = true
      // Interrupt a pending idle sleep, then stop the service at its next safe point.
      stopCtl.abort()
      service.stop()
    },
    cleanup: () => hostSignal?.removeEventListener('abort', onHostAbort),
  }
  drivers.set(key, driver)
  // The loop is over (finished, failed or stopped): forget the native group so a later arm starts a
  // fresh service instead of advancing a stopped one. A newer driver for the same key wins.
  void rawDone.then(
    () => finishDriver(key, driver),
    () => finishDriver(key, driver),
  )
  return handleFor(driver)
}

/** Stop one group only (and forget it, so a later arm starts it again). */
export function stopGroup(key: string): void {
  const driver = drivers.get(key)
  if (driver) {
    driver.stop()
    drivers.delete(key)
  }
  const registry = nativeRegistry()
  if (registry && (driver?.usesRegistry || configured.has(key))) {
    registry.stop(key)
    configured.delete(key)
  }
}

/** One group's kernel counters (the same shape the pyo3 supervisor returns). */
export interface PullGroupStats {
  delivered: number
  acked: number
  skipped: number
  failed: number
  intercepted: number
  round_errors: number
}

const EMPTY_GROUP_STATS: PullGroupStats = {
  delivered: 0,
  acked: 0,
  skipped: 0,
  failed: 0,
  intercepted: 0,
  round_errors: 0,
}

/**
 * Counters for one group, in the kernel's vocabulary.
 *
 * This is the same document the Python supervisor's `stats_group` returns, so a test or an operator
 * reads one shape on both SDKs. A scripted/per-service fallback maps the loop's `PollStats` onto it
 * (`delivered`/`acked` from acked pulls, `failed` from the loop's errors).
 */
export function statsGroup(key: string): PullGroupStats {
  const registry = nativeRegistry()
  if (registry) {
    const raw = JSON.parse(registry.stats(key)) as Partial<PullGroupStats>
    return {
      delivered: raw.delivered ?? 0,
      acked: raw.acked ?? 0,
      skipped: raw.skipped ?? 0,
      failed: raw.failed ?? 0,
      intercepted: raw.intercepted ?? 0,
      round_errors: raw.round_errors ?? 0,
    }
  }
  const driver = drivers.get(key)
  if (!driver) return { ...EMPTY_GROUP_STATS }
  return {
    ...EMPTY_GROUP_STATS,
    delivered: driver.stats.acked,
    acked: driver.stats.acked,
    skipped: driver.stats.skipped ?? 0,
    failed: driver.stats.errors,
  }
}

/** Tests only: drop the cached registry and every driver (does not stop them). */
export function resetPullSupervisorForTests(): void {
  configured.clear()
  drivers.clear()
  native = undefined
}

function handleFor(driver: Driver): PullGroupHandle {
  return {
    key: driver.key,
    stop: () => stopGroup(driver.key),
    done: driver.done,
    stats: () => ({ ...driver.stats }),
  }
}

/**
 * Forget a finished driver and its native group.
 *
 * `driver` may be undefined (a stopped key from the kernel report). Only the CURRENT driver for the
 * key is cleaned, so an old loop cannot stop a group that was just re-armed.
 */
function finishDriver(key: string, driver: Driver | undefined): void {
  if (!driver) {
    const registry = nativeRegistry()
    if (registry) registry.stop(key)
    configured.delete(key)
    return
  }
  driver.cleanup()
  if (drivers.get(key) !== driver) return
  drivers.delete(key)
  if (driver.usesRegistry) {
    const registry = nativeRegistry()
    if (registry) registry.stop(key)
    configured.delete(key)
  }
}
