/**
 * Desktop broker glue (H-07 scheme A): the callback protocol between the
 * native worker and the host, and the service-config document handed to it.
 */
import { afterEach, describe, expect, it, vi } from 'vitest'

import { setKernelForTests } from '../../src/com/native.js'
import {
  desktopBrokerServiceConfig,
  startDesktopBrokerPull,
  type DesktopBrokerDeliveryEvent,
  type DesktopBrokerHttpRequest,
  type DesktopBrokerHttpReply,
} from '../../src/hosts/desktop/broker.js'

interface FakeService {
  callback?: (raw: string) => void
  resolved: Array<[number, string]>
  stopped: number
}

function fakeBroker(): { service: FakeService; ctor: unknown } {
  const service: FakeService = { resolved: [], stopped: 0 }
  class FakeBrokerPullService {
    start(callback: (raw: string) => void): void {
      service.callback = callback
    }
    resolve(id: number, json: string): void {
      service.resolved.push([id, json])
    }
    stop(): void {
      service.stopped += 1
    }
    stats(): string {
      return '{}'
    }
  }
  return { service, ctor: FakeBrokerPullService }
}

afterEach(() => {
  setKernelForTests(undefined)
  vi.unstubAllEnvs()
})

describe('desktopBrokerServiceConfig', () => {
  it('is poll-only, rooted at the host home, and forwards a host-resolved pin', () => {
    vi.stubEnv('AIMAIL_HOME', '/tmp/aimail-desktop-home')
    vi.stubEnv('AIMAIL_ATTESTATION_TRUST_ROOT', 'did:key:z6MkDesktopHostRoot')
    const json = JSON.parse(
      desktopBrokerServiceConfig({
        gatewayUrl: 'https://gw.example',
        systemId: 'sys-1',
        address: 'a@gw.example',
        agentSystemId: 'z6MkkgrixJCfiyXeodiqrc1oCfPpgyWMjYstHXzAGQC4E2Hd',
        intervalSeconds: 12,
      }),
    ) as Record<string, unknown>
    expect(json).toMatchObject({
      base_url: 'https://gw.example',
      identity: 'a@gw.example',
      agent_system_id: 'z6MkkgrixJCfiyXeodiqrc1oCfPpgyWMjYstHXzAGQC4E2Hd',
      system_id: 'sys-1',
      home: '/tmp/aimail-desktop-home',
      interval_ms: 12_000,
      limit: 20,
      mode: 'poll',
      attestation_trust_root: 'did:key:z6MkDesktopHostRoot',
    })
  })
})

describe('startDesktopBrokerPull', () => {
  it('moves one HTTP request, one delivery verdict, logs and stop through native ids', async () => {
    const fake = fakeBroker()
    setKernelForTests({
      BrokerPullService: fake.ctor as never,
    } as never)
    const logs: string[] = []
    const stops: string[] = []
    const broker = vi.fn(
      async (request: DesktopBrokerHttpRequest): Promise<DesktopBrokerHttpReply> => ({
        status: 200,
        headers: { 'content-type': 'application/json' },
        body_base64: Buffer.from(JSON.stringify({ request: request.url })).toString('base64'),
      }),
    )
    const deliveryEvent = {
      step: 'deliver',
      delivery_id: 7,
      email: 'a@gw.example',
      message_id: 'm@x',
      thread_root: 'root@x',
      payload: { body: 'hello' },
    } as DesktopBrokerDeliveryEvent
    const onDelivery = vi.fn(async () => ({ status: 'accepted', session_id: 's-1' }))
    const handle = startDesktopBrokerPull({
      serviceConfigJson: '{}',
      broker,
      onDelivery,
      onLog: (line) => logs.push(line),
      onStop: (event) => stops.push(String(event.step)),
    })

    fake.service.callback?.(
      JSON.stringify({
        kind: 'http',
        id: 1,
        method: 'POST',
        url: 'https://gw.example/api/v1/aimail-client/pending',
        headers: { Accept: 'application/json' },
        body: '{"limit":20}',
        timeout_ms: 65_000,
      }),
    )
    fake.service.callback?.(JSON.stringify({ kind: 'deliver', id: 2, event: deliveryEvent }))
    fake.service.callback?.(JSON.stringify({ kind: 'log', line: 'pull.auth_fatal' }))
    fake.service.callback?.(
      JSON.stringify({ kind: 'stop', event: { step: 'stop', reason: 'stopped', fatal: false } }),
    )
    await handle.done
    // Let the two callback Promises settle after their async callback turns.
    await new Promise((resolve) => setTimeout(resolve, 0))

    expect(broker).toHaveBeenCalledWith(
      expect.objectContaining({
        id: 1,
        method: 'POST',
        url: 'https://gw.example/api/v1/aimail-client/pending',
      }),
    )
    expect(onDelivery).toHaveBeenCalledWith(deliveryEvent)
    expect(JSON.parse(fake.service.resolved[0]![1])).toMatchObject({
      status: 200,
      headers: { 'content-type': 'application/json' },
    })
    expect(JSON.parse(fake.service.resolved[1]![1])).toEqual({
      status: 'accepted',
      session_id: 's-1',
    })
    expect(logs).toContain('pull.auth_fatal')
    expect(stops).toEqual(['stop'])
    handle.stop()
    expect(fake.service.stopped).toBe(1)
  })

  it('answers a failing broker call with an error so the kernel fails closed', async () => {
    const fake = fakeBroker()
    setKernelForTests({ BrokerPullService: fake.ctor as never } as never)
    const handle = startDesktopBrokerPull({
      serviceConfigJson: '{}',
      broker: async () => {
        throw new Error('network down')
      },
      onDelivery: async () => ({ status: 'accepted' }),
    })
    fake.service.callback?.(JSON.stringify({ kind: 'http', id: 9, method: 'POST', url: 'x' }))
    await new Promise((resolve) => setTimeout(resolve, 0))
    expect(JSON.parse(fake.service.resolved[0]![1])).toEqual({ error: 'network down' })
    handle.stop()
  })
})
