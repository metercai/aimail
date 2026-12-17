/**
 * AIMail mailbox as a PI-Desktop plugin (plan §4 `./desktop` face).
 *
 * The host runs this file in the plugin process and gives it one global: `pi`.
 * Everything below is wiring; the routing rules live in `agent-aimail/desktop`
 * so they are testable without an Electron app.
 *
 * Two host facts shape the file:
 *
 * 1. `pi.net.fetch` answers one whole response, so the plugin cannot hold an SSE
 *    body. It pulls with `mode: 'poll'` through a `GatewayClient` whose
 *    transport is the broker — not Node's `fetch`, which the sandbox does not
 *    put in reach of the permission model.
 * 2. A mail is acknowledged only after the delivery resolved. This loop acks the
 *    ids whose delivery reported ok; a refusal is left pending for the next round.
 *    The loop runs in JS on the broker client: the kernel's own PullService does
 *    its HTTP itself, which the Electron sandbox cannot reach.
 */
import { existsSync } from 'node:fs'
import { join } from 'node:path'
import { GatewayClient } from 'agent-aimail/com'
import type { GatewayClientOptions, GatewayFetchImpl } from 'agent-aimail/com'
import {
  createDesktopDelivery,
  createDesktopInbox,
  resolveDesktopConfig,
  type DesktopInbox,
  type DesktopInboxSettings,
  type DesktopSessionItem,
} from 'agent-aimail/desktop'

/** Matches `contributes.services[].id` in manifest.json. */
const SERVICE_ID = 'inbox'
/** Native kernel bundled at the artifact root; it provides DID request signing. */
const BUNDLED_ADDON = join(__dirname, 'native', 'aimail_node.node')
if (existsSync(BUNDLED_ADDON)) process.env.AIMAIL_NATIVE_LIB = BUNDLED_ADDON
/** Upper bound for one pull request; the gateway holds for at most 50s. */
const PULL_TIMEOUT_MS = 75_000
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
    }) => Promise<{ status: number; headers: Record<string, string>; bodyText: string }>
  }
  ui: {
    showToast: (message: string, level?: 'info' | 'warn' | 'error') => Promise<void>
  }
}

let handle: { stop: () => void; done: Promise<unknown> } | null = null

/**
 * `pi.net.fetch` behind the client's transport seam.
 *
 * Header names come back lower-cased from the broker; lookups are tolerant so a
 * case-sensitive host does not make `streamProbe` misread a content type.
 */
const brokerFetch: GatewayFetchImpl = async (url, init) => {
  const res = await pi.net.fetch({
    url,
    method: init.method,
    headers: init.headers,
    ...(init.body ? { body: new TextDecoder().decode(init.body) } : {}),
    timeoutMs: PULL_TIMEOUT_MS,
    responseType: 'text',
  })
  return {
    status: res.status,
    text: async () => res.bodyText,
    headers: {
      get: (name: string) => {
        const lower = name.toLowerCase()
        for (const [key, value] of Object.entries(res.headers ?? {})) {
          if (key.toLowerCase() === lower) return value
        }
        return null
      },
    },
  }
}

async function listSessions(): Promise<readonly DesktopSessionItem[]> {
  const page = (await pi.session.list({ limit: SESSION_PAGE })) as {
    items?: DesktopSessionItem[]
  } | null
  return page?.items ?? []
}

function pullClient(config: DesktopInboxSettings): GatewayClient {
  const identity = config.address
  const agentSystemId = config.agentSystemId
  if (!identity || !agentSystemId) {
    throw new Error('address and agentSystemId are required for M3 DID pull auth')
  }
  const opts: GatewayClientOptions = {
    fetchImpl: brokerFetch,
    pendingPath: '/api/v1/aimail-client/pending',
    ackPath: '/api/v1/aimail-client/pending/ack',
    extraHeaders: { 'X-Aimail-Client-Id': agentSystemId },
  }
  return new GatewayClient(config.gatewayUrl, PULL_TIMEOUT_MS, identity, opts)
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
  const resolved = resolveDesktopConfig(await pi.plugin.getSettings())
  if (!resolved.ok) {
    ctx.log(`[aimail] not started: ${resolved.reason}`)
    await pi.ui.showToast(`AIMail: ${resolved.reason}`, 'warn')
    return
  }
  const config = resolved.config
  if (!existsSync(BUNDLED_ADDON) && !process.env.AIMAIL_NATIVE_LIB) {
    ctx.log('[aimail] not started: the bundled DID signer addon is missing')
    await pi.ui.showToast('AIMail: DID signer addon is missing; reinstall the plugin', 'error')
    return
  }
  const inbox = makeInbox(config, (line) => ctx.log(line))

  const client = pullClient(config)
  const intervalMs = Math.max(1, config.intervalSeconds ?? 30) * 1000
  const ctl = new AbortController()
  const done = (async (): Promise<unknown> => {
    while (!ctl.signal.aborted) {
      try {
        const res = await client.request('GET', client.pendingPath)
        if (res.status !== 200) {
          ctx.log(`[aimail] pending answered ${res.status}; retrying next round`)
        } else {
          const batches =
            (res as { batches?: Array<{ body?: string; deliveries?: Array<{ id: number; email?: string }> }> })
              .batches ?? []
          const acked: number[] = []
          for (const batch of batches) {
            let payload: Record<string, unknown>
            try {
              payload = JSON.parse(String(batch.body ?? '{}')) as Record<string, unknown>
            } catch {
              ctx.log('[aimail] a batch body was not JSON; left pending')
              continue
            }
            for (const delivery of batch.deliveries ?? []) {
              const outcome = await inbox.deliver({ body: payload })
              if (outcome.ok) {
                acked.push(delivery.id)
                if (config.address) {
                  ctx.log(`[aimail] ${config.address}: ${outcome.kind} → ${outcome.sessionId}`)
                }
              } else {
                // Not acked: the gateway offers it again. Acking a refused write loses the mail.
                ctx.log(`[aimail] delivery ${delivery.id} refused (${outcome.reason}); left pending`)
              }
            }
          }
          if (acked.length) await client.request('POST', client.ackPath, { ids: acked })
        }
      } catch (e) {
        ctx.log(`[aimail] pull round failed: ${e instanceof Error ? e.message : String(e)}`)
      }
      if (ctl.signal.aborted) break
      await new Promise<void>((resolve) => {
        const timer = setTimeout(resolve, intervalMs)
        ctl.signal.addEventListener('abort', () => {
          clearTimeout(timer)
          resolve()
        }, { once: true })
      })
    }
    return 'stopped'
  })()
  handle = { stop: () => ctl.abort(), done }
  void done.then((reason) => {
    ctx.log(`[aimail] pull loop settled: ${reason === undefined ? 'clean' : String(reason)}`)
    handle = null
  })
}

async function stopInbox(): Promise<void> {
  handle?.stop()
  handle = null
}

async function onLoad(): Promise<void> {
  // Registration only: the broker starts a declared service itself.
  await pi.services.register({ id: SERVICE_ID, start: startInbox, stop: stopInbox })
}

async function onUnload(): Promise<void> {
  await stopInbox()
}

// The host evaluates this file as CommonJS and mirrors these onto the plugin.
module.exports = { onLoad, onUnload }
