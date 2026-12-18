/**
 * AIMail mailbox as a PI-Desktop plugin (plan §4 `./desktop` face).
 *
 * The host runs this file in the plugin process and gives it one global: `pi`.
 *
 * H-07 scheme A: receiving runs through the kernel `BrokerPullService`. `pi.net.fetch`
 * only moves one whole HTTP request/response; the kernel owns sealed-envelope opening,
 * DID verification, pause/unbind routing, preprocessing and the ack decision. A mail is
 * acknowledged only after `inbox.deliver` accepts it; a refusal is fed back as `skipped`
 * (or `failed`) and stays pending for the next poll.
 */
import { existsSync } from 'node:fs'
import { join } from 'node:path'
import {
  createDesktopDelivery,
  createDesktopInbox,
  desktopBrokerServiceConfig,
  resolveDesktopConfig,
  startDesktopBrokerPull,
  type DesktopBrokerHttpReply,
  type DesktopBrokerHttpRequest,
  type DesktopBrokerPullHandle,
  type DesktopInbox,
  type DesktopInboxSettings,
  type DesktopSessionItem,
} from 'agent-aimail/desktop'

/** Matches `contributes.services[].id` in manifest.json. */
const SERVICE_ID = 'inbox'
/** Native kernel bundled at the artifact root; it owns the pull loop and signing. */
const BUNDLED_ADDON = join(__dirname, 'native', 'aimail_node.node')
/** One page of the plugin's own sessions is enough to find a thread. */
const SESSION_PAGE = 200

declare const pi: {
  plugin: {
    getId: () => string
    getSettings: () => Promise<Record<string, unknown>>
    getDataPath: () => Promise<string>
  }
  services: {
    register: (service: {
      id: string
      start: (ctx: { log: (msg: string) => void }) => Promise<void> | void
      stop?: () => Promise<void> | void
    }) => Promise<void>
  }
  session: {
    appendMessage: (input: Record<string, unknown>) => Promise<unknown>
    import: (input: Record<string, unknown>) => Promise<unknown>
    list: (input?: Record<string, unknown>) => Promise<unknown>
  }
  net: {
    fetch: (input: {
      url: string
      method?: string
      headers?: Record<string, string>
      body?: string
      timeoutMs?: number
      responseType?: 'text' | 'base64'
    }) => Promise<{
      status: number
      headers: Record<string, string>
      bodyText: string
      bodyBase64?: string
    }>
  }
  ui: {
    showToast: (message: string, level?: 'info' | 'warn' | 'error') => Promise<void>
  }
}

if (existsSync(BUNDLED_ADDON) && !process.env.AIMAIL_NATIVE_LIB) {
  process.env.AIMAIL_NATIVE_LIB = BUNDLED_ADDON
}

let active: DesktopBrokerPullHandle | null = null

function errorText(error: unknown): string {
  return error instanceof Error ? error.message : String(error)
}

async function listSessions(): Promise<readonly DesktopSessionItem[]> {
  const page = (await pi.session.list({ limit: SESSION_PAGE })) as {
    items?: DesktopSessionItem[]
  } | null
  return page?.items ?? []
}

function isAttachment(url: string): boolean {
  return url.includes('/api/v1/attachments/')
}

/**
 * `pi.net.fetch` is the whole transport (never Node's fetch): one request in, one
 * whole response out. JSON legs are base64-encoded locally for the kernel's
 * binary-safe callback protocol; attachment bytes arrive base64-encoded when the
 * host supports `responseType: 'base64'`.
 */
async function brokerFetch(request: DesktopBrokerHttpRequest): Promise<DesktopBrokerHttpReply> {
  const binary = isAttachment(request.url)
  const response = await pi.net.fetch({
    url: request.url,
    method: request.method,
    headers: request.headers,
    ...(request.body !== null ? { body: request.body } : {}),
    timeoutMs: request.timeout_ms,
    responseType: binary ? 'base64' : 'text',
  })
  const bodyBase64 = binary
    ? response.bodyBase64 ?? response.bodyText ?? ''
    : Buffer.from(response.bodyText ?? '', 'utf8').toString('base64')
  return {
    status: response.status,
    headers: response.headers ?? {},
    body_base64: bodyBase64,
  }
}

function makeInbox(config: DesktopInboxSettings, log: (line: string) => void): DesktopInbox {
  return createDesktopInbox(
    {
      delivery: createDesktopDelivery(pi),
      listSessions,
      log,
    },
    config,
  )
}

async function startInbox(ctx: { log: (msg: string) => void }): Promise<void> {
  try {
    const resolved = resolveDesktopConfig(await pi.plugin.getSettings())
    if (!resolved.ok) {
      ctx.log(`[aimail] not started: ${resolved.reason}`)
      await pi.ui.showToast(`AIMail: ${resolved.reason}`, 'warn')
      return
    }
    const config = resolved.config
    const inbox = makeInbox(config, (line) => ctx.log(line))
    let own: DesktopBrokerPullHandle | null = null
    const started = startDesktopBrokerPull({
      serviceConfigJson: desktopBrokerServiceConfig(config),
      broker: brokerFetch,
      onDelivery: async (event) => {
        const outcome = await inbox.deliver({
          body: event.payload,
          messageId: event.message_id,
          threadRoot: event.thread_root,
        })
        if (!outcome.ok) {
          ctx.log(
            `[aimail] ${event.email}: delivery refused (${outcome.reason}) — mail stays pending`,
          )
          // A skip is not an error and is not acked: the gateway offers the mail again.
          return { status: 'skipped', reason: outcome.reason }
        }
        ctx.log(`[aimail] ${event.email}: ${outcome.kind} → ${outcome.sessionId}`)
        return { status: 'accepted', detail: outcome.kind, session_id: outcome.sessionId }
      },
      onLog: (line) => ctx.log(line),
      onStop: (event) => {
        const fatal = event.fatal === true ? ' (fatal)' : ''
        ctx.log(`[aimail] pull stopped: ${String(event.reason ?? 'stopped')}${fatal}`)
        if (active === own) active = null
      },
    })
    own = started
    active = started
    ctx.log(
      `[aimail] receiving ${config.address ?? ''} on ${config.gatewayUrl} via kernel pull (poll-only)`,
    )
  } catch (error) {
    const reason = errorText(error)
    ctx.log(`[aimail] not started: ${reason}`)
    await pi.ui.showToast(`AIMail: ${reason}`, 'error')
  }
}

async function stopInbox(): Promise<void> {
  const current = active
  active = null
  current?.stop()
}

async function onLoad(): Promise<void> {
  // Registration only: the host owns the service lifecycle.
  await pi.services.register({ id: SERVICE_ID, start: startInbox, stop: stopInbox })
}

async function onUnload(): Promise<void> {
  await stopInbox()
}

// The host evaluates this file as CommonJS and mirrors these onto the plugin.
module.exports = { onLoad, onUnload }
