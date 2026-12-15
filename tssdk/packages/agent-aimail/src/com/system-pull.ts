/**
 * One system-scoped SSE stream shared by all addresses of that system.
 *
 * This is the host-neutral transport primitive behind the SSE planner: the system/domain key observes
 * every binding in its scope, and this loop hands each delivery to the caller for recipient routing.
 *
 * Since 2026-12-06 it is a thin entry over the shared `pull-supervisor`: the group is registered in
 * the kernel's `PullRegistry` (one service per `(AgentSystemId, gateway)`) and `driveGroup` runs the
 * advance/feed loop. A second call for the same key is idempotent — it keeps the live service and
 * never re-opens the stream — which is what makes a host's periodic reconcile safe.
 */
import { GatewayClient, type GatewayFetchImpl } from './gateway.js'
import type { KernelDelivery } from '../com/native.js'
import type { AgentConfig } from './types.js'
import {
  buildAgentSystemClient,
  resolveAgentSystemMembers,
} from './agent-system-client.js'
import {
  AUTH_FATAL_STREAK,
  serviceConfigForClient,
  type PollStats,
  type PullDeliveryResult,
  type RequestClient,
} from './address-code.js'
import { PULL_HTTP_TIMEOUT_MS, type PullMode } from './pull-contract.js'
import { driveGroup, ensureGroup, pullGroupKey } from './pull-supervisor.js'

/** The kernel's delivery, passed through unchanged (see `core/kernel-step.ts`). */
export type SystemPullMail = KernelDelivery

export interface SystemPullOptions {
  systemId: string
  /** Aggregate by local AgentSystemId instead of one system/address. */
  agentSystemId?: string
  /** The gateway this group lives on (the anchor claims are scoped to it). */
  gatewayUrl: string
  /**
   * This group's bindings. Their anchors are claimed on every aggregate request (§7.1); omitted ⇒
   * resolved from the binding store for this `(agentSystemId, gatewayUrl)`.
   */
  members?: readonly Pick<AgentConfig, 'email' | 'workspace_path'>[]
  /** DID identity used for signing; defaults to systemId (a representative address in agent scope). */
  identity?: string
  onEmail: (mail: SystemPullMail) => void | Promise<void | PullDeliveryResult>
  log?: (line: string) => void
  client?: RequestClient
  /** Test seam: the kernel service (production omits it; the loop builds one). */
  serviceFor?: (gatewayUrl: string) => import('./native.js').KernelPullService | undefined
  signal?: AbortSignal
  /** Transport seam (plugin hosts without a global `fetch`): forwarded to the constructed client. */
  fetchImpl?: GatewayFetchImpl
  /**
   * Pull cadence (M3: the tier-2 / grouping callers wire their resolved
   * settings here so the stream respects AIMAIL_PULL interval/limit/mode —
   * previously the stream fell to startPolling defaults regardless).
   */
  intervalMs?: number
  limit?: number
  mode?: PullMode
  /**
   * Per-strike auth rejection (401/403) visibility (P1-B §5.2.4): the first
   * strike logs a group-failure line so a dead key is observable immediately,
   * not only when the loop goes fatal at AUTH_FATAL_STREAK.
   */
  onAuthFailure?: (status: number, streak: number) => void
}

export interface SystemPullHandle {
  identity: string
  /** The registry key this handle owns (`<asid>|<gateway>`). */
  key: string
  stop: () => void
  done: Promise<unknown>
  /** Live pull/ack/error counters (C3: evidence must match delivery). */
  stats: () => PollStats
}

export async function startSystemPull(opts: SystemPullOptions): Promise<SystemPullHandle> {
  const client = opts.client
    ?? (opts.agentSystemId
      ? buildAgentSystemClient(
          opts.gatewayUrl,
          opts.agentSystemId,
          opts.identity ?? opts.systemId,
          // Resolved HERE when the caller omits them on purpose: an aggregate request without
          // anchor claims is refused (403 `anchor_mismatch`) the moment the address has a recorded
          // anchor, and the refusal used to look like a dead key (silent zero delivery).
          opts.members ?? (await resolveAgentSystemMembers(opts.agentSystemId, opts.gatewayUrl)),
          opts.fetchImpl ? { fetchImpl: opts.fetchImpl } : {},
        )
      : new GatewayClient(opts.gatewayUrl, PULL_HTTP_TIMEOUT_MS, opts.identity ?? opts.systemId))
  // The same ServiceConfig document `startPolling` builds: one group, one kernel service.
  const config = serviceConfigForClient(client, {
    ...(opts.intervalMs !== undefined ? { intervalMs: opts.intervalMs } : {}),
    ...(opts.limit !== undefined ? { limit: opts.limit } : {}),
    ...(opts.mode !== undefined ? { mode: opts.mode } : {}),
  })
  const key = pullGroupKey(opts.agentSystemId ?? '', opts.gatewayUrl)
  const controller = new AbortController()
  const signal = opts.signal
  const onAbort = () => controller.abort()
  if (signal) {
    if (signal.aborted) controller.abort()
    else signal.addEventListener('abort', onAbort, { once: true })
  }
  // ONE construction point for the group: the supervisor diffs it against the live registry and
  // keeps an existing service untouched (never re-opens an unchanged stream).
  const seam = opts.serviceFor?.(opts.gatewayUrl ?? '')
  if (!seam) ensureGroup(key, config)
  const authFailure = opts.onAuthFailure
    ? (status: number, streak: number) => {
        opts.log?.(
          `[aimail-pull] system ${opts.systemId}: auth rejection (${status}) ` +
            `strike ${streak} of ${AUTH_FATAL_STREAK}`,
        )
        opts.onAuthFailure!(status, streak)
      }
    : undefined
  const handle = driveGroup(
    key,
    async (mail) => {
      // RETURN the host's typed result (P1-A): a skip must reach the loop or the mail would be
      // acked despite the decline.
      return opts.onEmail(mail)
    },
    {
      ...(seam ? { service: seam } : { config }),
      signal: controller.signal,
      ...(opts.intervalMs !== undefined ? { intervalMs: opts.intervalMs } : {}),
      ...(opts.limit !== undefined ? { limit: opts.limit } : {}),
      ...(opts.mode !== undefined ? { mode: opts.mode } : {}),
      ...(opts.log ? { log: opts.log } : {}),
      ...(authFailure ? { onAuthFailure: authFailure } : {}),
    },
  )
  const done = handle.done
    .catch((e: unknown) => {
      // Settle done with the error value (P1-B): an auth fatal (PullAuthError)
      // or any loop failure must be observable via `await handle.done`, not
      // silently swallowed into an undefined resolution.
      opts.log?.(`[aimail-pull] system ${opts.systemId}: ${e instanceof Error ? e.message : String(e)}`)
      return e as unknown
    })
    .finally(() => signal?.removeEventListener('abort', onAbort))
  return {
    identity: opts.systemId,
    key,
    stop: () => handle.stop(),
    done,
    stats: () => handle.stats(),
  }
}
