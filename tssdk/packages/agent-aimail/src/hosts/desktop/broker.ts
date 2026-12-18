/**
 * PI-Desktop host-transport bridge (H-07 scheme A).
 *
 * The kernel owns the pull loop, verification, routing and ack. PI-Desktop only
 * moves one HTTP request/response through `pi.net.fetch` and, for a verified
 * delivery, returns the verdict of its own session delivery. The native
 * `BrokerPullService` runs the worker; this module supplies the callback glue
 * and the service-config document, so neither the plugin nor a test has to
 * know the kernel's message protocol.
 */
import { attestationTrustRootForClient } from '../../com/attestation.js'
import { AIMAIL_HOME } from '../../com/config.js'
import { kernel } from '../../com/native.js'
import type { DesktopInboxSettings } from './inbox.js'

export interface DesktopBrokerHttpRequest {
  id: number
  method: string
  url: string
  headers: Record<string, string>
  body: string | null
  timeout_ms: number
}

export type DesktopBrokerHttpReply =
  | { status: number; headers?: Record<string, string>; body_base64: string }
  | { error: string }

/** The kernel's `advance_json` delivery event, as the broker forwards it. */
export interface DesktopBrokerDeliveryEvent {
  step: 'deliver'
  delivery_id: number
  email: string
  message_id: string
  session_id: string
  resolution: string
  moved_from: string
  moved_from_edge: string
  thread_root: string
  payload: Record<string, unknown>
  recipients_text: string
  ctx: Record<string, string>
  role_prompt: string
  attachments: string[]
  attachments_md: unknown[]
}

export type DesktopBrokerVerdict = Record<string, unknown>

export interface DesktopBrokerStopEvent {
  step: 'stop'
  reason?: string
  fatal?: boolean
}

export interface DesktopBrokerPullOptions {
  /** `desktopBrokerServiceConfig(settings)` or a test-owned config. */
  serviceConfigJson: string
  /** Perform one HTTP request. Throws (or returns `{error}`) on transport failure. */
  broker: (request: DesktopBrokerHttpRequest) => Promise<DesktopBrokerHttpReply>
  /** Deliver one verified mail and answer with the `feed_json` verdict vocabulary. */
  onDelivery: (
    event: DesktopBrokerDeliveryEvent,
  ) => Promise<DesktopBrokerVerdict> | DesktopBrokerVerdict
  onLog?: (line: string) => void
  onStop?: (event: DesktopBrokerStopEvent) => void
}

export interface DesktopBrokerPullHandle {
  /** Idempotent: wakes a pending request/verdict/idle wait; it never acks. */
  stop: () => void
  stats: () => string
  /** Resolves when the kernel worker emits its stop event. */
  done: Promise<void>
}

function errorText(error: unknown): string {
  return error instanceof Error ? error.message : String(error)
}

/**
 * The kernel's ServiceConfig for this host. `mode` is always poll; the native
 * constructor also forces it. The compiled chain-owner pin remains the default:
 * a host-specific pin is forwarded only when the SDK resolves one.
 */
export function desktopBrokerServiceConfig(settings: DesktopInboxSettings): string {
  let trustRoot = ''
  try {
    trustRoot = attestationTrustRootForClient({ identity: settings.address ?? '' })
  } catch {
    // An unreadable host config must not disable the compiled kernel default.
  }
  const intervalSeconds = Math.max(1, Math.round(settings.intervalSeconds ?? 30))
  return JSON.stringify({
    base_url: settings.gatewayUrl,
    identity: settings.address ?? '',
    agent_system_id: settings.agentSystemId ?? '',
    system_id: settings.systemId,
    home: AIMAIL_HOME(),
    limit: 20,
    interval_ms: intervalSeconds * 1_000,
    mode: 'poll',
    ...(trustRoot ? { attestation_trust_root: trustRoot } : {}),
  })
}

interface BrokerMessage {
  kind?: string
  id?: number
  event?: unknown
  line?: string
  method?: string
  url?: string
  headers?: Record<string, string>
  body?: string | null
  timeout_ms?: number
}

/**
 * Start the kernel's broker-backed pull worker and adapt its message protocol to
 * ordinary callbacks. Every host callback is invoked without blocking the worker;
 * its Promise answer becomes exactly one `resolve(id, …)`.
 */
export function startDesktopBrokerPull(
  options: DesktopBrokerPullOptions,
): DesktopBrokerPullHandle {
  const native = kernel()
  if (typeof native.BrokerPullService !== 'function') {
    throw new Error(
      'this AIMail kernel has no broker pull transport; install a build that includes H-07 scheme A',
    )
  }
  const service = new native.BrokerPullService(options.serviceConfigJson)
  let stopped = false
  let resolveDone: () => void = () => undefined
  const done = new Promise<void>((resolve) => {
    resolveDone = resolve
  })
  const finish = (): void => {
    if (stopped) return
    stopped = true
    resolveDone()
  }

  service.start((raw: string) => {
    let message: BrokerMessage
    try {
      message = JSON.parse(raw) as BrokerMessage
    } catch (error) {
      options.onLog?.(`[aimail] broker message was not JSON: ${errorText(error)}`)
      return
    }
    switch (message.kind) {
      case 'http': {
        const id = Number(message.id)
        const request: DesktopBrokerHttpRequest = {
          id,
          method: String(message.method ?? ''),
          url: String(message.url ?? ''),
          headers: message.headers ?? {},
          body: message.body ?? null,
          timeout_ms: Number(message.timeout_ms ?? 0),
        }
        // Start the Promise work now; the callback itself returns immediately so
        // the Node event loop can perform the async fetch.
        void Promise.resolve()
          .then(() => options.broker(request))
          .then((reply) => {
            service.resolve(id, JSON.stringify(reply))
          })
          .catch((error: unknown) => {
            service.resolve(id, JSON.stringify({ error: errorText(error) }))
          })
        break
      }
      case 'deliver': {
        const id = Number(message.id)
        const event = message.event as DesktopBrokerDeliveryEvent
        void Promise.resolve()
          .then(() => options.onDelivery(event))
          .then((verdict) => {
            service.resolve(
              id,
              JSON.stringify(verdict ?? { status: 'failed', detail: 'host returned no verdict' }),
            )
          })
          .catch((error: unknown) => {
            service.resolve(id, JSON.stringify({ status: 'failed', detail: errorText(error) }))
          })
        break
      }
      case 'log':
        options.onLog?.(String(message.line ?? ''))
        break
      case 'stop': {
        const event = (message.event ?? { step: 'stop' }) as DesktopBrokerStopEvent
        finish()
        options.onStop?.(event)
        break
      }
      default:
        options.onLog?.(`[aimail] unknown broker message kind ${String(message.kind)}`)
    }
  })

  return {
    stop() {
      service.stop()
    },
    stats: () => service.stats(),
    done,
  }
}
