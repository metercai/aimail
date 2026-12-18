/**
 * Gateway HTTP client — mirrors Python `_GatewayClient` (aimail_tools.py).
 * Auth: DID/httpsig headers for the address's api-access DID. Board APIs may add
 * an explicit Bearer board token plus the member email query param; there is no
 * fallback credential.
 * Contract: gateway REST API + AIMail-HttpSig.
 */
import { kernel } from '../com/native.js'
import type { GatewayResponse, AttachmentSpec } from './types.js'
import {
  AGENT_SYSTEM_ACK_PATH,
  AGENT_SYSTEM_PENDING_PATH,
  AGENT_SYSTEM_STREAM_PATH,
} from './pull-contract.js'
import { isValidClientId } from './identifiers.js'

export interface GatewayClientOptions {
  /** SSE endpoint override (AgentSystemId aggregation). */
  streamPath?: string
  /** Pending/ack endpoint overrides (AgentSystemId aggregation). */
  pendingPath?: string
  ackPath?: string
  extraHeaders?: Record<string, string>
  token?: string
  /**
   * Transport override. The default is the kernel's client (`aimail-transport::http`, through the
   * addon) — the same client, envelope rules, budget and process client id the Python SDK uses. A
   * plugin sandbox has no global `fetch` and can route egress through a host broker (`pi.net.fetch`)
   * instead, which is request/response only — hence no stream support there.
   */
  fetchImpl?: GatewayFetchImpl
}

/**
 * The slice of `fetch` this client uses, narrowed to what a host broker can
 * implement: no streaming body, no `duplex`, text out.
 */
export type GatewayFetchImpl = (
  url: string,
  init: { method: string; headers: Record<string, string>; body?: Uint8Array },
) => Promise<{ status: number; text(): Promise<string>; headers?: { get(name: string): string | null } }>

/**
 * The default transport: the kernel's client, shaped as the `GatewayFetchImpl` this class already
 * speaks, so nothing above changes.
 *
 * The reply arrives normalised (the HTTP status is authoritative over the body, an array body is
 * `{data}`, a non-JSON body is `{body}`), so this adapter only turns it back into the text `request`
 * re-parses, rather than re-deciding what the envelope is.
 */
function kernelTransport(baseUrl: string, timeoutMs: number): GatewayFetchImpl {
  return async (url, init) => {
    const path = url.startsWith(baseUrl) ? url.slice(baseUrl.length) : url
    const reply = JSON.parse(
      await kernel().httpRequest(
        baseUrl,
        init.method,
        path,
        init.body ? Buffer.from(init.body) : null,
        JSON.stringify(init.headers),
        timeoutMs,
      ),
    ) as { status: number; error?: string; body?: string; [key: string]: unknown }
    const { status, error, body, ...fields } = reply
    const text = body ?? JSON.stringify(error === undefined ? fields : { ...fields, error })
    return { status, text: async () => text }
  }
}

export class GatewayClient {
  readonly baseUrl: string
  readonly timeoutMs: number
  readonly identity: string
  readonly token: string | undefined
  readonly streamPath: string
  readonly pendingPath: string
  readonly ackPath: string
  readonly extraHeaders: Record<string, string>
  /** Transport: the global `fetch` unless the caller supplied one (plugin hosts). */
  readonly fetchImpl: GatewayFetchImpl
  /** False when the transport was injected: a broker cannot stream a body. */
  readonly streamCapable: boolean

  constructor(gatewayUrl: string, timeoutMs = 30_000, identity = '', opts: GatewayClientOptions = {}) {
    this.baseUrl = gatewayUrl.replace(/\/+$/, '')
    this.timeoutMs = timeoutMs
    this.identity = identity
    this.token = opts.token
    // Aggregate-only defaults: the per-address pull endpoints are gone, so a client without
    // explicit paths speaks the one surviving transport (and must send X-Aimail-Client-Id).
    this.streamPath = opts.streamPath ?? AGENT_SYSTEM_STREAM_PATH
    this.pendingPath = opts.pendingPath ?? AGENT_SYSTEM_PENDING_PATH
    this.ackPath = opts.ackPath ?? AGENT_SYSTEM_ACK_PATH
    this.extraHeaders = opts.extraHeaders ?? {}
    this.fetchImpl = opts.fetchImpl ?? kernelTransport(this.baseUrl, this.timeoutMs)
    this.streamCapable = opts.fetchImpl === undefined
  }

  private signedHeaders(method: string, path: string, body?: Uint8Array): Record<string, string> {
    if (!this.identity) return {}
    // The kernel's client signature covers the client id and the anchor claims. Look both up in
    // `extraHeaders` (case-insensitively) and hand them to the kernel as signing input — a client
    // that only copied them into the outgoing request after signing would produce headers the
    // gateway's client-auth layer rejects (H-07). The extra headers themselves are passed as the
    // kernel's extra JSON so X-Aimail-Client-Id selects the client surface / identity, and the
    // kernel also resolves the group's current anchor claims from the binding store.
    const clientId = this.extraHeader('X-Aimail-Client-Id')
    if (clientId && !isValidClientId(clientId)) return {}
    const anchor = this.extraHeader('X-Aimail-Anchor')
    try {
      const raw = kernel().signedHeadersJson(
        this.identity,
        anchor,
        method,
        path,
        body ? Buffer.from(body) : null,
        JSON.stringify(this.extraHeaders),
      )
      const parsed = JSON.parse(raw) as Record<string, unknown>
      const out: Record<string, string> = {}
      for (const [name, value] of Object.entries(parsed)) {
        if (typeof value === 'string') out[name] = value
      }
      return out
    } catch {
      return {}
    }
  }

  private extraHeader(name: string): string {
    const wanted = name.toLowerCase()
    for (const [key, value] of Object.entries(this.extraHeaders)) {
      if (key.toLowerCase() === wanted && typeof value === 'string') return value
    }
    return ''
  }

  /** Core request — mirrors _request: JSON in/out, status never overwritten. */
  async request(
    method: string,
    path: string,
    body?: Record<string, unknown>,
    headers?: Record<string, string>,
    rawBody?: Uint8Array,
  ): Promise<GatewayResponse> {
    const url = `${this.baseUrl}${path}`
    // The client id is the kernel's (`aimail-transport::http`), one per process for both SDKs: it is
    // what the gateway's single-slot lock compares, so a per-adapter copy would be a second identity.
    const reqHeaders: Record<string, string> = { Accept: 'application/json' }

    let data: Uint8Array | undefined
    if (rawBody) {
      data = rawBody
    } else if (body !== undefined) {
      data = new TextEncoder().encode(JSON.stringify(body))
      reqHeaders['Content-Type'] = reqHeaders['Content-Type'] ?? 'application/json'
    }

    Object.assign(reqHeaders, this.signedHeaders(method, path, data))
    Object.assign(reqHeaders, this.extraHeaders)
    if (this.token) reqHeaders['Authorization'] = `Bearer ${this.token}`
    if (headers) Object.assign(reqHeaders, headers)

    try {
      const init: { method: string; headers: Record<string, string>; body?: Uint8Array } = {
        method,
        headers: reqHeaders,
        ...(data ? { body: data } : {}),
      }
      const resp = await this.fetchImpl(url, init)
      const text = await resp.text()
      const status = resp.status
      try {
        const parsed: unknown = JSON.parse(text)
        if (Array.isArray(parsed)) return { status, data: parsed }
        const obj = parsed as Record<string, unknown>
        delete obj['status']
        return { status, ...obj }
      } catch {
        return { status, body: text }
      }
    } catch (e) {
      return { status: 0, error: e instanceof Error ? e.message : String(e) }
    }
  }

  // ── Stream (SSE) — primary transport (Phase 2) ─────

  /**
   * Signed probe of the stream endpoint (the kernel owns the transport now).
   * Only the CONNECT/header phase is bounded (30s) — the body is never
   * consumed here. A streamless/old server (404/405/transport failure)
   * ⇒ false ⇒ the state machine falls to long-pull.
   */

  /**
   * One stream round: open the SSE connection, read until it ends.
   *
   * Per-read timeout = min(pingTimeoutMs, PULL_STREAM_READ_TIMEOUT_MS)
   * (default ping 30s; the server heartbeats every 15s, so a healthy
   * stream always yields a frame in the window) — the dead-link /
   * buffered-proxy detector.
   *
   * Returns 'stop' (signal aborted), 'stay' (server closed at its max
   * life — reconnect), 'drop' (connect failed / stalled — no alternative
   * transport, the caller drops straight to Poll), or 'error' (mid-stream
   * transport error — the caller applies the decision function with the
   * fail streak, bridge parity). A 401/403 connect rejection returns
   * {auth} with the REAL status (the caller's auth-fatal path — distinct
   * from a transport drop, which would mask a dead key behind retries).
   */

  // ── Send API ────────────────────────────────────────────────

  async sendMail(opts: {
    to: string
    subject?: string
    body: string
    cc?: string[]
    attachments?: AttachmentSpec[]
    inReplyTo?: string
    references?: string
    sender?: string
    messageId?: string
    headers?: Record<string, string>
  }): Promise<GatewayResponse> {
    const payload: Record<string, unknown> = { to: opts.to, markdown: opts.body }
    if (opts.sender) payload['sender'] = opts.sender
    if (opts.subject) payload['subject'] = opts.subject
    if (opts.cc) payload['cc'] = opts.cc
    if (opts.attachments) payload['attachments'] = opts.attachments
    const hdrs: Record<string, string> = {}
    if (opts.messageId) hdrs['Message-ID'] = opts.messageId
    if (opts.inReplyTo) hdrs['In-Reply-To'] = opts.inReplyTo
    if (opts.references) hdrs['References'] = opts.references
    if (opts.headers) Object.assign(hdrs, opts.headers)
    if (Object.keys(hdrs).length > 0) payload['headers'] = hdrs
    return this.request('POST', '/api/v1/send', payload)
  }

  // ── Attachment API ──────────────────────────────────────────

  async uploadAttachment(filePath: string): Promise<GatewayResponse> {
    const { promises: fsp } = await import('node:fs')
    const content = await fsp.readFile(filePath)
    const name = filePath.split('/').pop() || 'file'
    const boundary = '----AIMailBoundary'
    const pre = new TextEncoder().encode(
      `--${boundary}\r\n` +
        `Content-Disposition: form-data; name="file"; filename="${name}"\r\n` +
        'Content-Type: application/octet-stream\r\n\r\n',
    )
    const post = new TextEncoder().encode(`\r\n--${boundary}--\r\n`)
    const body = new Uint8Array(pre.length + content.length + post.length)
    body.set(pre, 0)
    body.set(content, pre.length)
    body.set(post, pre.length + content.length)
    return this.request(
      'POST',
      '/api/v1/upload',
      undefined,
      { 'Content-Type': `multipart/form-data; boundary=${boundary}` },
      body,
    )
  }

  /**
   * One attachment, as bytes.
   *
   * Through the kernel's client, like every other call: the old version used the global `fetch`
   * directly, which meant a host that brokered its egress got every request brokered *except* this one.
   */
  async downloadAttachment(attachmentId: string): Promise<Uint8Array | undefined> {
    const path = `/api/v1/attachments/${encodeURIComponent(attachmentId)}`
    try {
      const reply = await kernel().httpRequestBytes(
        this.baseUrl,
        'GET',
        path,
        null,
        JSON.stringify(this.signedHeaders('GET', path)),
        this.timeoutMs,
      )
      if (reply.status < 200 || reply.status >= 300) return undefined
      return new Uint8Array(reply.body)
    } catch {
      return undefined
    }
  }

  // ── Whitelist / contacts / state / thread-summary ───────────

  checkWhitelist(domainAddr: string, value: string, direction = 'to'): Promise<GatewayResponse> {
    const q = new URLSearchParams({ domain_addr: domainAddr, value, direction })
    return this.request('GET', `/api/v1/whitelists/check?${q}`)
  }

  setWhitelist(domainAddr: string, value: string, direction = 'to'): Promise<GatewayResponse> {
    const q = new URLSearchParams({ domain_addr: domainAddr, value })
    return this.request('PUT', `/api/v1/whitelists?${q}`, { direction })
  }

  deleteWhitelist(domainAddr: string, value: string): Promise<GatewayResponse> {
    const q = new URLSearchParams({ domain_addr: domainAddr, value })
    return this.request('DELETE', `/api/v1/whitelists?${q}`)
  }

  agentStatePut(key: string, value: string): Promise<GatewayResponse> {
    return this.request('PUT', `/api/v1/agent-state/${encodeURIComponent(key)}`, { value })
  }

  contactPut(address: string, profile: string): Promise<GatewayResponse> {
    return this.request('PUT', `/api/v1/contacts/${encodeURIComponent(address)}`, { profile })
  }

  contactGet(address: string): Promise<GatewayResponse> {
    return this.request('GET', `/api/v1/contacts/${encodeURIComponent(address)}`)
  }

  contactSearch(name: string): Promise<GatewayResponse> {
    const q = new URLSearchParams({ name })
    return this.request('GET', `/api/v1/contacts?${q}`)
  }

  /**
   * Batch profile lookup (B1): GET /api/v1/contacts?addresses=a,b,c.
   * The FIRST address is the inbound sender; the rest are recipients.
   * Returns {my_profile, sender_profile, recipients_profile} — empty
   * shapes on failure (caller treats as no profiles available), mirroring
   * Python `get_contact_profiles`.
   */
  async getContactProfiles(addresses: string[]): Promise<{
    my_profile: { address: string; profile: string } | null
    sender_profile: Record<string, string>
    recipients_profile: Record<string, string>
  }> {
    const addrs = addresses.map(a => a.trim()).filter(Boolean)
    const empty = { my_profile: null, sender_profile: {} as Record<string, string>, recipients_profile: {} as Record<string, string> }
    if (!addrs.length) return empty
    const q = new URLSearchParams({ addresses: addrs.join(',') })
    const res = await this.request('GET', `/api/v1/contacts?${q}`)
    if (res.status !== 200) return empty
    const my = res.my_profile as { address?: string; profile?: string } | null | undefined
    return {
      my_profile: my && my.profile ? { address: my.address ?? '', profile: my.profile } : null,
      sender_profile: (res.sender_profile ?? {}) as Record<string, string>,
      recipients_profile: (res.recipients_profile ?? {}) as Record<string, string>,
    }
  }

  // ── Board API (explicit board token + member email) ─────────

  private async boardRequest(method: string, path: string, memberEmail: string, body?: Record<string, unknown>): Promise<GatewayResponse> {
    const sep = path.includes('?') ? '&' : '?'
    return this.request(method, `${path}${sep}email=${encodeURIComponent(memberEmail)}`, body)
  }

  boardStatus(boardId: string, memberEmail: string): Promise<GatewayResponse> {
    return this.boardRequest('GET', `/api/v1/board/${boardId}/status`, memberEmail)
  }

  boardTaskShow(taskId: string, boardId: string, memberEmail: string): Promise<GatewayResponse> {
    return this.boardRequest('GET', `/api/v1/board/${boardId}/task/${taskId}`, memberEmail)
  }

  boardTaskList(boardId: string, memberEmail: string, status = '', assignee = ''): Promise<GatewayResponse> {
    const params = new URLSearchParams()
    if (status) params.set('status', status)
    if (assignee) params.set('assignee', assignee)
    const qs = params.toString()
    return this.boardRequest('GET', `/api/v1/board/${boardId}/tasks${qs ? `?${qs}` : ''}`, memberEmail)
  }

  boardMembers(boardId: string, memberEmail: string, email = ''): Promise<GatewayResponse> {
    const qs = email ? `?email=${encodeURIComponent(email)}` : ''
    return this.boardRequest('GET', `/api/v1/board/${boardId}/members${qs}`, memberEmail)
  }

  boardRoles(boardId: string, memberEmail: string, role = ''): Promise<GatewayResponse> {
    const qs = role ? `?role=${encodeURIComponent(role)}` : ''
    return this.boardRequest('GET', `/api/v1/board/${boardId}/roles${qs}`, memberEmail)
  }

  boardHeartbeat(boardId: string, taskId: string, memberEmail: string, note = ''): Promise<GatewayResponse> {
    return this.boardRequest(
      'POST',
      `/api/v1/board/${boardId}/task/${taskId}/heartbeat?actor=toolset`,
      memberEmail,
      { note },
    )
  }
}
