/**
 * BrokerPullService (H-07 plan A) through the REAL native addon.
 *
 * What needs proving here that a Rust-only test cannot: the worker thread reaches JS through a
 * ThreadsafeFunction, HTTP requests and delivery verdicts are answered asynchronously by id, a
 * 401 stops the loop fatally, nothing probes or opens a stream even when the config asks for
 * `sse`, and `stop()` while a request is pending returns without hanging or acking.
 */
import { createPrivateKey, sign as ed25519Sign } from 'node:crypto'
import { existsSync } from 'node:fs'
import { mkdir, mkdtemp, readdir, readFile, rm, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { fileURLToPath } from 'node:url'

import { describe, expect, it } from 'vitest'

import {
  devAddonPath,
  kernel,
  type KernelBrokerPullService,
} from '../../src/com/native.js'
import { BINDING_FILE } from '../../src/com/contract.js'

const DEV_ADDON = devAddonPath()
const HAVE_ADDON = existsSync(DEV_ADDON) || Boolean(process.env.AIMAIL_NATIVE_LIB)

function brokerAvailable(): boolean {
  if (!HAVE_ADDON) return false
  try {
    return typeof (kernel() as { BrokerPullService?: unknown }).BrokerPullService === 'function'
  } catch {
    return false
  }
}

/** One callback message from the kernel worker. */
interface BrokerMessage {
  kind: 'http' | 'deliver' | 'log' | 'stop'
  id?: number
  event?: Record<string, unknown>
  method?: string
  url?: string
  headers?: Record<string, string>
  body?: string | null
  timeout_ms?: number
  line?: string
}

type Predicate = (message: BrokerMessage) => boolean

function withTimeout<T>(promise: Promise<T>, ms: number, label: string): Promise<T> {
  return new Promise<T>((resolve, reject) => {
    const timer = setTimeout(() => reject(new Error(`timed out waiting for ${label}`)), ms)
    promise.then(
      (value) => {
        clearTimeout(timer)
        resolve(value)
      },
      (error: unknown) => {
        clearTimeout(timer)
        reject(error)
      },
    )
  })
}

/** Records every callback message and lets a test await the next message matching a predicate. */
class Collector {
  readonly messages: BrokerMessage[] = []
  private readonly pending: BrokerMessage[] = []
  private readonly waiters: Array<{ predicate: Predicate; resolve: (message: BrokerMessage) => void }> = []

  attach(service: KernelBrokerPullService): void {
    service.start((raw: string) => {
      const message = JSON.parse(raw) as BrokerMessage
      this.messages.push(message)
      const index = this.waiters.findIndex((waiter) => waiter.predicate(message))
      if (index >= 0) {
        const waiter = this.waiters.splice(index, 1)[0]!
        waiter.resolve(message)
      } else {
        this.pending.push(message)
      }
    })
  }

  next(predicate: Predicate, label: string): Promise<BrokerMessage> {
    const index = this.pending.findIndex(predicate)
    if (index >= 0) {
      return Promise.resolve(this.pending.splice(index, 1)[0]!)
    }
    return withTimeout(
      new Promise<BrokerMessage>((resolve) => {
        this.waiters.push({ predicate, resolve })
      }),
      10_000,
      label,
    )
  }
}

function config(overrides: Record<string, unknown> = {}): string {
  return JSON.stringify({
    base_url: 'https://gw.example',
    identity: 'a@test.local',
    agent_system_id: 'z6MktvdKuRtW7PYT2yFaS2bVHt4G2EvuRrwfKr6CvcedZEoA',
    // Deliberately asks for a stream: the broker constructor must force poll.
    mode: 'sse',
    interval_ms: 1,
    timeout_ms: 1234,
    ...overrides,
  })
}

function httpAnswer(status: number, body: unknown): string {
  return JSON.stringify({
    status,
    headers: { 'content-type': 'application/json' },
    body_base64: Buffer.from(JSON.stringify(body)).toString('base64'),
  })
}

// Deterministic valid-mail fixture (sender seed 0x07 x32, trust-root seed 0x05 x32), matching
// `rust/crates/aimail-engine/tests/broker_pull.rs`:
//   did:key:z6MkvDqGT54cXesYGvABpF1UapVNwjCqRcafi4Px6Thv5T3Z (sender)
//   did:key:z6MkmtWtY63GQVBrpMyRJWEzsnxfsGkemu6CtMDwGTv4RYj2 (trust root / anchor attestor)
const VALID_DID_SIGNATURE =
  'DID-Signature: v=1; did="did:key:z6MkvDqGT54cXesYGvABpF1UapVNwjCqRcafi4Px6Thv5T3Z"; ' +
  't=1765144656; s=ype-awHXunz9hqwsoiLuMca760JnBQZ4oGZ4169-7UgNXAzzGVdPIzAXM5S5nSlVP2uhR8_M5Z_zGMevrB4yBQ; ' +
  'vc="chain:anchor-1"; bh="sha256:e798ffc913a0fb0d8eeb3d6b79a1bbfa3911d02408cb5a5e809a747b715bce48"; ' +
  'rh="sha256:dd2b2dbfae40dee4b1bc3572a46302d5ffb1dd1e7d6d32e0e6fab321f9daf151"'
const TRUST_ROOT_DID = 'did:key:z6MkmtWtY63GQVBrpMyRJWEzsnxfsGkemu6CtMDwGTv4RYj2'
const TRUST_ROOT_SEED = Buffer.from('05'.repeat(32), 'hex')
const ANCHOR_PAYLOAD_HASH =
  'blake2b:27e9ce175fd96c83db40c66d2781cf632d1aaf6b3c2505642f6629755409053b'
const ISSUER_DID = 'did:web:gw.test'
const VALID_BATCH_BODY = {
  message_id: 'm-valid@test.local',
  subject: 'budget',
  from: 'boss@corp.test',
  to: 'a@test.local',
  body: 'hello\nworld',
  did: {
    signature: VALID_DID_SIGNATURE,
    body_signed: 'hello\nworld',
    rcpt_to_raw: ['a@test.local'],
    rcpt_cc_raw: [],
    attachments: [],
    gateway_time: 1765144666,
  },
}

/** The attested-anchor response, signing the per-request nonce with the pinned trust root. */
function anchorAnswer(nonce: string): string {
  const anchorJson = JSON.stringify({
    anchor_id: 'anchor-1',
    anchor_type: { kind: 'EmailBinding' },
    submitter_id: 1,
    issuer_did: ISSUER_DID,
    delegated_by_did: null,
    payload_hash: ANCHOR_PAYLOAD_HASH,
    revoked: false,
    created_at: 1,
    valid_until: 0,
  })
  const attestedAt = 1_700_000_000
  const input = `AnchorAttestation-v1\n${nonce}\n${attestedAt}\n${anchorJson}`
  const pkcs8Prefix = Buffer.from('302e020100300506032b657004220420', 'hex')
  const key = createPrivateKey({
    key: Buffer.concat([pkcs8Prefix, TRUST_ROOT_SEED]),
    format: 'der',
    type: 'pkcs8',
  })
  const signature = ed25519Sign(null, Buffer.from(input), key).toString('hex')
  return JSON.stringify({
    anchor_json: anchorJson,
    proof: {
      version: 1,
      nonce,
      attested_at: attestedAt,
      signer: TRUST_ROOT_DID,
      signature,
    },
  })
}

async function tsFiles(dir: string): Promise<string[]> {
  const entries = await readdir(dir, { withFileTypes: true })
  const files: string[] = []
  for (const entry of entries) {
    const path = join(dir, entry.name)
    if (entry.isDirectory()) files.push(...(await tsFiles(path)))
    else if (entry.name.endsWith('.ts')) files.push(path)
  }
  return files
}

describe.skipIf(!brokerAvailable())('BrokerPullService over the real addon', () => {
  it('is poll-only and a 401 stops the loop fatally without an ack', async () => {
    const native = kernel()
    const service = new native.BrokerPullService(config())
    const collector = new Collector()
    collector.attach(service)

    const first = await collector.next(
      (message) => message.kind === 'http',
      'the first HTTP request',
    )
    expect(first.method).toBe('POST')
    expect(first.url).toBe('https://gw.example/api/v1/aimail-client/pending')
    expect(first.url).not.toContain('/pending/stream')
    expect(first.timeout_ms).toBe(1234)
    expect(JSON.parse(first.body ?? 'null')).toEqual({ limit: 20, timeout_ms: 50_000 })
    expect(first.headers?.['Accept']).toBe('application/json')
    expect(first.headers?.['Content-Type']).toBe('application/json')
    expect(first.headers?.['X-Aimail-Client']).toMatch(/^[0-9a-f]{32}$/)
    expect(first.headers?.['X-Aimail-Client-Id']).toBe('z6MktvdKuRtW7PYT2yFaS2bVHt4G2EvuRrwfKr6CvcedZEoA')

    service.resolve(first.id!, httpAnswer(401, { error: 'unauthorized' }))

    const stop = await collector.next((message) => message.kind === 'stop', 'the stop event')
    expect(stop.event).toMatchObject({ step: 'stop', reason: 'auth-fatal', fatal: true })
    const requests = collector.messages.filter((message) => message.kind === 'http')
    expect(requests).toHaveLength(1)
    expect(requests.every((message) => message.method === 'POST')).toBe(true)
    expect(
      requests.every((message) => message.url?.endsWith('/api/v1/aimail-client/pending')),
    ).toBe(true)
    expect(collector.messages.some((message) => message.kind === 'deliver')).toBe(false)
    expect(JSON.parse(service.stats())).toMatchObject({ delivered: 0, acked: 0 })
    service.stop()
  })

  it('stop() while an HTTP request is pending wakes the worker without hanging or acking', async () => {
    const native = kernel()
    const service = new native.BrokerPullService(config())
    const collector = new Collector()
    collector.attach(service)

    const first = await collector.next(
      (message) => message.kind === 'http',
      'the first HTTP request',
    )
    // Deliberately never answer it.
    const started = Date.now()
    service.stop()
    const stop = await collector.next(
      (message) => message.kind === 'stop',
      'the stop event after stop()',
    )
    expect(Date.now() - started).toBeLessThan(5_000)
    expect(stop.event).toMatchObject({ step: 'stop', reason: 'stopped', fatal: false })

    // A late answer has no waiter: it cannot deliver, feed or ack anything.
    service.resolve(
      first.id!,
      httpAnswer(200, {
        batches: [
          {
            body: { subject: 'late' },
            deliveries: [{ id: 99, email: 'a@test.local', headers: {} }],
          },
        ],
      }),
    )
    service.stop()
    expect(collector.messages.some((message) => message.kind === 'deliver')).toBe(false)
    expect(
      collector.messages.some(
        (message) => message.kind === 'http' && message.url?.endsWith('/pending/ack'),
      ),
    ).toBe(false)
    expect(JSON.parse(service.stats())).toMatchObject({ delivered: 0, acked: 0 })
  })

  it('answers a delivery by id and acks only after the host accepted it', async () => {
    const native = kernel()
    const service = new native.BrokerPullService(config())
    const collector = new Collector()
    collector.attach(service)

    const poll = await collector.next(
      (message) => message.kind === 'http' && message.url?.endsWith('/pending') === true,
      'the pending poll',
    )
    service.resolve(
      poll.id!,
      httpAnswer(200, {
        batches: [
          {
            body: { subject: 'hi', to: 'a@test.local' },
            deliveries: [{ id: 7, email: 'a@test.local', headers: {} }],
          },
        ],
      }),
    )

    const deliver = await collector.next(
      (message) => message.kind === 'deliver',
      'the delivery',
    )
    expect(deliver.event).toMatchObject({ step: 'deliver', delivery_id: 7 })
    expect(
      collector.messages.some(
        (message) => message.kind === 'http' && message.url?.endsWith('/pending/ack'),
      ),
    ).toBe(false)

    service.resolve(deliver.id!, JSON.stringify({ status: 'accepted' }))
    const ack = await collector.next(
      (message) => message.kind === 'http' && message.url?.endsWith('/pending/ack') === true,
      'the ack request',
    )
    expect(JSON.parse(ack.body ?? 'null')).toEqual({ ids: [7] })
    service.resolve(ack.id!, httpAnswer(200, { acked: 1 }))

    const stopped = collector.next((message) => message.kind === 'stop', 'the stop event')
    service.stop()
    const stop = await stopped
    expect(stop.event).toMatchObject({ step: 'stop', reason: 'stopped', fatal: false })
    expect(JSON.parse(service.stats())).toMatchObject({ delivered: 1, acked: 1 })
  })

  it('rejects an unknown delivery verdict without feeding it or acking', async () => {
    const native = kernel()
    const service = new native.BrokerPullService(config())
    const collector = new Collector()
    collector.attach(service)

    const poll = await collector.next(
      (message) => message.kind === 'http' && message.url?.endsWith('/pending') === true,
      'the pending poll',
    )
    service.resolve(
      poll.id!,
      httpAnswer(200, {
        batches: [
          {
            body: { subject: 'hi', to: 'a@test.local' },
            deliveries: [{ id: 8, email: 'a@test.local', headers: {} }],
          },
        ],
      }),
    )
    const deliver = await collector.next(
      (message) => message.kind === 'deliver',
      'the delivery',
    )
    service.resolve(deliver.id!, JSON.stringify({ status: 'not-a-verdict' }))

    const stop = await collector.next((message) => message.kind === 'stop', 'the stop event')
    expect(stop.event).toMatchObject({ step: 'stop', reason: 'stopped', fatal: false })
    const requests = collector.messages.filter((message) => message.kind === 'http')
    expect(requests.some((message) => message.url?.endsWith('/pending/ack'))).toBe(false)
    expect(JSON.parse(service.stats())).toMatchObject({ delivered: 0, acked: 0 })
    service.stop()
  })

  it('stop() while a delivery verdict is pending wakes the worker and never acks', async () => {
    const native = kernel()
    const service = new native.BrokerPullService(config())
    const collector = new Collector()
    collector.attach(service)

    const poll = await collector.next(
      (message) => message.kind === 'http' && message.url?.endsWith('/pending') === true,
      'the pending poll',
    )
    service.resolve(
      poll.id!,
      httpAnswer(200, {
        batches: [
          {
            body: { subject: 'hi', to: 'a@test.local' },
            deliveries: [{ id: 12, email: 'a@test.local', headers: {} }],
          },
        ],
      }),
    )
    const deliver = await collector.next(
      (message) => message.kind === 'deliver',
      'the delivery',
    )
    expect(deliver.event).toMatchObject({ step: 'deliver', delivery_id: 12 })

    // Never answer the delivery; stop() must wake the kernel's verdict wait.
    const started = Date.now()
    service.stop()
    const stop = await collector.next(
      (message) => message.kind === 'stop',
      'the stop event after stop()',
    )
    expect(Date.now() - started).toBeLessThan(5_000)
    expect(stop.event).toMatchObject({ step: 'stop', reason: 'stopped', fatal: false })

    // A late "accepted" verdict has no waiter and cannot feed or ack the mail.
    service.resolve(deliver.id!, JSON.stringify({ status: 'accepted' }))
    expect(
      collector.messages.some(
        (message) => message.kind === 'http' && message.url?.endsWith('/pending/ack'),
      ),
    ).toBe(false)
    expect(JSON.parse(service.stats())).toMatchObject({ delivered: 0, acked: 0 })
  })

  it('stop() wakes an idle wait promptly', async () => {
    const native = kernel()
    const service = new native.BrokerPullService(config({ interval_ms: 60_000 }))
    const collector = new Collector()
    collector.attach(service)

    const poll = await collector.next(
      (message) => message.kind === 'http' && message.url?.endsWith('/pending') === true,
      'the pending poll',
    )
    service.resolve(poll.id!, httpAnswer(200, { batches: [] }))
    // Give the worker time to enter the long idle sleep, then stop.
    await new Promise((resolve) => setTimeout(resolve, 50))
    const started = Date.now()
    service.stop()
    const stop = await collector.next(
      (message) => message.kind === 'stop',
      'the stop event after an idle wake',
    )
    expect(Date.now() - started).toBeLessThan(5_000)
    expect(stop.event).toMatchObject({ step: 'stop', reason: 'stopped', fatal: false })
    expect(collector.messages.some((message) => message.kind === 'deliver')).toBe(false)
  })

  it('carries parallel attachment requests through the ThreadsafeFunction by id', async () => {
    const native = kernel()
    const home = await mkdtemp(join(tmpdir(), 'aimail-broker-pull-'))
    try {
      const bindingDir = join(home, 'systems', 'sys-1', 'a_test.local')
      await mkdir(bindingDir, { recursive: true })
      await writeFile(
        join(bindingDir, BINDING_FILE),
        JSON.stringify({
          email: 'a@test.local',
          gateway_url: 'https://gw.example',
          system_id: 'sys-1',
        }),
      )
      const service = new native.BrokerPullService(
        config({ home, identity: 'a@test.local', system_id: 'sys-1', month: '202612' }),
      )
      const collector = new Collector()
      collector.attach(service)

      const poll = await collector.next(
        (message) => message.kind === 'http' && message.url?.endsWith('/pending') === true,
        'the pending poll',
      )
      service.resolve(
        poll.id!,
        httpAnswer(200, {
          batches: [
            {
              body: {
                message_id: '<m-node@test.local>',
                subject: 'two attachments',
                attachments: [
                  { attachment_id: 'a1', filename: 'one.bin' },
                  { attachment_id: 'a2', filename: 'two.bin' },
                ],
              },
              deliveries: [{ id: 21, email: 'a@test.local', headers: {} }],
            },
          ],
        }),
      )

      // Both attachment downloads are in flight before either is answered: a serial transport
      // would never deliver the second callback and this wait would time out.
      const attachment = (message: BrokerMessage): boolean =>
        message.kind === 'http' && message.url?.includes('/api/v1/attachments/') === true
      const first = await collector.next(attachment, 'the first attachment request')
      const second = await collector.next(attachment, 'the second attachment request')
      expect(first.id).not.toBe(second.id)
      const one = Buffer.from([0xff, 0x00, 0xfe, 0x7f, 0x80, 0x01])
      const two = Buffer.from([0x10, 0x20, 0x30, 0x40, 0x50])
      const answers = new Map<string, string>([
        ['a1', one.toString('base64')],
        ['a2', two.toString('base64')],
      ])
      for (const request of [second, first]) {
        const id = request.url?.split('/').pop() ?? ''
        service.resolve(
          request.id!,
          JSON.stringify({ status: 200, headers: {}, body_base64: answers.get(id) }),
        )
      }

      const deliver = await collector.next(
        (message) => message.kind === 'deliver',
        'the delivery after the attachments',
      )
      expect(deliver.event).toMatchObject({ step: 'deliver', delivery_id: 21 })
      const saved = deliver.event?.attachments as string[]
      expect(saved).toHaveLength(2)
      expect(saved.some((path) => path.endsWith('/one.bin'))).toBe(true)
      expect(saved.some((path) => path.endsWith('/two.bin'))).toBe(true)
      expect(await readFile(saved.find((path) => path.endsWith('/one.bin'))!)).toEqual(one)

      service.resolve(deliver.id!, JSON.stringify({ status: 'accepted' }))
      const ack = await collector.next(
        (message) => message.kind === 'http' && message.url?.endsWith('/pending/ack') === true,
        'the ack request',
      )
      expect(JSON.parse(ack.body ?? 'null')).toEqual({ ids: [21] })
      service.resolve(ack.id!, httpAnswer(200, { acked: 1 }))
      const stopped = collector.next((message) => message.kind === 'stop', 'the stop event')
      service.stop()
      const stop = await stopped
      expect(stop.event).toMatchObject({ step: 'stop', reason: 'stopped', fatal: false })
      expect(JSON.parse(service.stats())).toMatchObject({ delivered: 1, acked: 1 })
    } finally {
      await rm(home, { recursive: true, force: true })
    }
  })

  it('verifies a valid signed mail and its anchor lookup through the broker host, then acks', async () => {
    const native = kernel()
    const gw = 'http://127.0.0.1:9'
    const home = await mkdtemp(join(tmpdir(), 'aimail-broker-valid-'))
    try {
      const bindingDir = join(home, 'systems', 'sys-1', 'a_test.local')
      await mkdir(bindingDir, { recursive: true })
      await writeFile(
        join(bindingDir, BINDING_FILE),
        JSON.stringify({
          email: 'a@test.local',
          gateway_url: gw,
          system_id: 'sys-1',
        }),
      )
      const service = new native.BrokerPullService(
        config({
          base_url: gw,
          home,
          identity: 'a@test.local',
          system_id: 'sys-1',
          month: '202612',
          attestation_trust_root: TRUST_ROOT_DID,
        }),
      )
      const collector = new Collector()
      collector.attach(service)

      const poll = await collector.next(
        (message) => message.kind === 'http' && message.url?.endsWith('/pending') === true,
        'the pending poll',
      )
      service.resolve(
        poll.id!,
        httpAnswer(200, {
          batches: [
            {
              body: VALID_BATCH_BODY,
              deliveries: [{ id: 31, email: 'a@test.local', headers: {} }],
            },
          ],
        }),
      )

      // The production verifier's anchor fetch must be one broker callback, not a socket.
      const anchor = await collector.next(
        (message) =>
          message.kind === 'http' &&
          message.url?.includes('/api/v1/did/anchor/anchor-1?nonce=') === true,
        'the anchor lookup through the broker',
      )
      expect(anchor.method).toBe('GET')
      expect(anchor.url?.startsWith(`${gw}/api/v1/did/anchor/anchor-1?nonce=`)).toBe(true)
      expect(anchor.headers?.['Accept']).toBe('application/json')
      expect(anchor.headers?.['X-Aimail-Client']).toMatch(/^[0-9a-f]{32}$/)
      const nonce = anchor.url!.split('nonce=')[1]!
      expect(nonce.length).toBeGreaterThan(0)
      service.resolve(
        anchor.id!,
        JSON.stringify({
          status: 200,
          headers: {},
          body_base64: Buffer.from(anchorAnswer(nonce)).toString('base64'),
        }),
      )

      const profiles = await collector.next(
        (message) =>
          message.kind === 'http' && message.url?.includes('/api/v1/contacts?addresses=') === true,
        'the profile lookup through the broker',
      )
      service.resolve(profiles.id!, httpAnswer(200, {}))

      const deliver = await collector.next(
        (message) => message.kind === 'deliver',
        'the delivery of the valid signed mail',
      )
      expect(deliver.event).toMatchObject({ step: 'deliver', delivery_id: 31 })
      expect(
        (deliver.event?.payload as Record<string, unknown> | undefined)?.['subject'],
      ).toBe('budget')
      service.resolve(deliver.id!, JSON.stringify({ status: 'accepted' }))

      const ack = await collector.next(
        (message) => message.kind === 'http' && message.url?.endsWith('/pending/ack') === true,
        'the ack through the broker',
      )
      expect(JSON.parse(ack.body ?? 'null')).toEqual({ ids: [31] })
      service.resolve(ack.id!, httpAnswer(200, { acked: 1 }))

      const stopped = collector.next((message) => message.kind === 'stop', 'the stop event')
      service.stop()
      await stopped
      expect(JSON.parse(service.stats())).toMatchObject({
        delivered: 1,
        acked: 1,
        dropped: 0,
      })
      const urls = collector.messages
        .filter((message) => message.kind === 'http')
        .map((message) => message.url ?? '')
      expect(urls.some((url) => url.includes('/pending/stream'))).toBe(false)
      expect(urls.some((url) => url.includes('/api/v1/did/anchor/anchor-1?nonce='))).toBe(true)
    } finally {
      await rm(home, { recursive: true, force: true })
    }
  })

  it('is chosen only by the desktop host; other host paths keep PullService/PullRegistry', async () => {
    const src = fileURLToPath(new URL('../../src/', import.meta.url))
    const hostFiles = (await tsFiles(join(src, 'hosts'))).filter(
      (file) => !file.includes(`${join('hosts', 'desktop')}`),
    )
    const sharedPullFiles = [
      'com/system-pull.ts',
      'com/pull-supervisor.ts',
      'com/address-code.ts',
      'com/poll-entry.ts',
    ].map((relative) => join(src, relative))
    const scanned = [...hostFiles, ...sharedPullFiles]
    expect(scanned.length).toBeGreaterThan(10)
    for (const file of scanned) {
      const text = await readFile(file, 'utf8')
      expect(text, file).not.toContain('BrokerPullService')
      expect(text, file).not.toContain('startDesktopBrokerPull')
    }
    // The desktop bridge is the one host that opts in.
    expect(await readFile(join(src, 'hosts', 'desktop', 'broker.ts'), 'utf8')).toContain(
      'BrokerPullService',
    )
    // The existing transport exports are unchanged and still drive the other hosts.
    const native = kernel()
    expect(typeof native.PullService).toBe('function')
    expect(typeof native.PullRegistry).toBe('function')
    const supervisor = await readFile(join(src, 'com', 'pull-supervisor.ts'), 'utf8')
    expect(supervisor).toContain('PullRegistry')
    expect(supervisor).toContain('PullService')
  })
})
