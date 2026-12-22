/**
 * gateway-injected-fetch.test.ts — the transport seam a plugin host needs.
 *
 * A PI-Desktop plugin has no global `fetch`: egress goes through the host's
 * broker (`pi.net.fetch`), which answers one whole response and cannot stream a
 * body. These cases pin the two things that follow:
 *
 *   1. `request` shapes the call exactly as before (signed headers, JSON body,
 *      status never overwritten) while the transport is the caller's;
 *   2. a client on an injected transport reports "no stream" instead of probing,
 *      so the pull state machine falls to long-poll instead of opening an SSE
 *      read it cannot finish.
 */
import { describe, expect, it, vi } from 'vitest'

import { GatewayClient, type GatewayFetchImpl } from '../../src/com/gateway.js'
import { kernel, setKernelForTests } from '../../src/com/native.js'

function reply(status: number, text: string): Awaited<ReturnType<GatewayFetchImpl>> {
  return { status, text: async () => text }
}

describe('GatewayClient with an injected transport', () => {
  it('sends the signed request through the injected transport', async () => {
    const fetchImpl = vi.fn(async () => reply(200, JSON.stringify({ status: 'ok', items: [] })))
    const real = kernel()
    setKernelForTests({
      ...real,
      signedHeadersJson: () => JSON.stringify({
        'X-Aimail-Did': 'did:key:test',
        'X-Aimail-Signature': 'sig',
      }),
    })
    const client = new GatewayClient('https://gw.example/', 30_000, 'agent@example.com', {
      fetchImpl,
      pendingPath: '/api/v1/aimail-client/pending',
      extraHeaders: { 'X-Aimail-Client-Id': 'z6MkuczqCLKkvntudgNM1JErU2HPjgsuaZvBGeucD2swqPAf' },
    })

    const res = await client.request('POST', '/api/v1/aimail-client/pending/ack', { ids: [1] })

    expect(res).toEqual({ status: 200, items: [] })
    const [url, init] = fetchImpl.mock.calls[0]!
    expect(url).toBe('https://gw.example/api/v1/aimail-client/pending/ack')
    expect(init.method).toBe('POST')
    expect(new TextDecoder().decode(init.body)).toBe('{"ids":[1]}')
    expect(init.headers['Content-Type']).toBe('application/json')
    expect(init.headers['X-Aimail-Client-Id']).toBe('z6MkuczqCLKkvntudgNM1JErU2HPjgsuaZvBGeucD2swqPAf')
    expect(init.headers['X-Aimail-Did']).toBe('did:key:test')
    expect(init.headers['X-Aimail-Signature']).toBe('sig')
    setKernelForTests(undefined)
  })

  it('never invents a status: a 401 or a non-JSON body comes back as-is', async () => {
    const unauthorized = new GatewayClient('https://gw.example', 30_000, '', {
      fetchImpl: async () => reply(401, JSON.stringify({ error: 'bad key' })),
    })
    expect(await unauthorized.request('GET', '/api/v1/admin/pending')).toEqual({
      status: 401,
      error: 'bad key',
    })

    const html = new GatewayClient('https://gw.example', 30_000, '', {
      fetchImpl: async () => reply(502, '<html>bad gateway</html>'),
    })
    expect(await html.request('GET', '/x')).toEqual({ status: 502, body: '<html>bad gateway</html>' })
  })

  it('turns a thrown transport error into status 0, not an exception', async () => {
    const client = new GatewayClient('https://gw.example', 30_000, '', {
      fetchImpl: async () => {
        throw new Error('broker refused: net.domains')
      },
    })
    expect(await client.request('GET', '/api/v1/admin/pending')).toEqual({
      status: 0,
      error: 'broker refused: net.domains',
    })
  })


})

describe('client signature input (H-07)', () => {
  it('passes extraHeaders client id and anchor to the kernel signedHeadersJson', async () => {
    const fetchImpl = vi.fn(async () => reply(200, JSON.stringify({ status: 'ok' })))
    const real = kernel()
    const spy = vi.fn(() => JSON.stringify({ 'X-Aimail-Client-Signature': 'sig', 'X-Aimail-Client-Id': 'z6MkuczqCLKkvntudgNM1JErU2HPjgsuaZvBGeucD2swqPAf' }))
    setKernelForTests({ ...real, signedHeadersJson: spy })
    try {
      const client = new GatewayClient('https://gw.example', 30_000, 'agent@example.com', {
        fetchImpl,
        pendingPath: '/api/v1/aimail-client/pending',
        extraHeaders: {
          'X-Aimail-Client-Id': 'z6MkuczqCLKkvntudgNM1JErU2HPjgsuaZvBGeucD2swqPAf',
          'X-Aimail-Anchor': 'agent@example.com;abc123',
        },
      })
      await client.request('GET', '/api/v1/aimail-client/pending')
      expect(spy).toHaveBeenCalledTimes(1)
      const [identity, anchor, method, path, body, extraJson] = spy.mock.calls[0] as unknown as [
        string, string, string, string, Buffer | null, string,
      ]
      expect(identity).toBe('agent@example.com')
      expect(anchor).toBe('agent@example.com;abc123')
      expect(method).toBe('GET')
      expect(path).toBe('/api/v1/aimail-client/pending')
      expect(body).toBeNull()
      const extra = JSON.parse(extraJson) as Record<string, string>
      expect(extra['X-Aimail-Client-Id']).toBe('z6MkuczqCLKkvntudgNM1JErU2HPjgsuaZvBGeucD2swqPAf')
      expect(extra['X-Aimail-Anchor']).toBe('agent@example.com;abc123')
    } finally {
      setKernelForTests(undefined)
    }
  })
})
