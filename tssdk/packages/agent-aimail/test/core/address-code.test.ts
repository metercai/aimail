/**
 * Address-code consumption chain (open-application plan §2.4/§2.5, slice 7).
 *
 * MockClient pins:
 * 1. activateAddressCode — lowercases the email, maps failure shapes,
 *    surfaces system_id/expires_at on success (DID-only activation).
 * 2. activateAddressCodePersist — writes a register-isomorphic
 *    agentmail.json (saveBinding field set + expires_at + manager_address),
 *    the create-if-absent agent-scope connection file (no admin key), and the
 *    discovery pointer; never clobbers an existing connection file.
 * 3. startPolling — dedup by delivery id, on_email failure stays
 *    un-acked, a rejected host answer is not acked, pull failure counts an
 *    error and continues.
 */
import { describe, it, expect, beforeEach, afterEach } from 'vitest'
import { promises as fs } from 'node:fs'
import { mkdirSync, writeFileSync } from 'node:fs'
import * as os from 'node:os'
import * as path from 'node:path'
import {
  activateAddressCode,
  activateAddressCodePersist,
  startPolling,
  type RequestClient,
} from '../../src/com/address-code.js'
import { mailPoll, scripted, statsOf } from '../helpers/scripted.js'
import type { GatewayResponse } from '../../src/com/types.js'
import { BINDING_FILE } from '../../src/com/contract.js'
import { readSystemGatewayConfig } from '../../src/com/provision.js'

class MockClient implements RequestClient {
  baseUrl = 'http://127.0.0.1:38080'
  // The aggregate surface is the only pull leg and it is addressed by AgentSystemId; a config
  // without one is a configuration stop (`no-agent-system-id`), not a pull.
  extraHeaders: Record<string, string> = { 'X-Aimail-Client-Id': 'asid_test' }
  calls: Array<{ method: string; path: string; body?: Record<string, unknown> }> = []
  /** Queued responses for the pull (list) endpoint, consumed in order. */
  responses: Array<Record<string, unknown>> = []
  /** Queued responses for the ack endpoint; default = acked:ids.length. */
  ackResponses: Array<Record<string, unknown>> = []

  request(
    method: string,
    path: string,
    body?: Record<string, unknown>,
  ): Promise<GatewayResponse> {
    this.calls.push({ method, path, body })
    if (path.endsWith('/ack')) {
      const scripted = this.ackResponses.shift()
      if (scripted) return Promise.resolve(scripted as GatewayResponse)
      const ids = (body?.ids as number[] | undefined) ?? []
      return Promise.resolve({ status: 200, acked: ids.length } as GatewayResponse)
    }
    const next = this.responses.shift() ?? { status: 200 }
    return Promise.resolve(next as GatewayResponse)
  }
}

let home: string
let prevHome: string | undefined

beforeEach(async () => {
  home = await fs.mkdtemp(path.join(os.tmpdir(), 'mail-core-addr-'))
  prevHome = process.env.AIMAIL_HOME
  process.env.AIMAIL_HOME = home
})

afterEach(async () => {
  if (prevHome === undefined) delete process.env.AIMAIL_HOME
  else process.env.AIMAIL_HOME = prevHome
  await fs.rm(home, { recursive: true, force: true })
})

describe('activateAddressCode', () => {
  it('lowercases the email and returns the activation result', async () => {
    const c = new MockClient()
    c.responses.push({
      status: 200,
      system_id: 'shared_addr_e2e',
      email_address: 'e2e-agent@e2e.local',
      expires_at: '2026-09-13T00:00:00Z',
    })
    const r = await activateAddressCode(c, 'addr-x', 'E2E-Agent@E2E.local')
    expect(c.calls[0].path).toBe('/api/v1/activate-address-code')
    expect(c.calls[0].body?.email_address).toBe('e2e-agent@e2e.local')
    expect(r.success).toBe(true)
    expect(r.system_id).toBe('shared_addr_e2e')
    expect(r.expires_at).toBe('2026-09-13T00:00:00Z')
  })

  it('maps a failed activation to success:false + status', async () => {
    const c = new MockClient()
    c.responses.push({ status: 403, error: 'pre-bound address mismatch' })
    const r = await activateAddressCode(c, 'bad', 'a@b.test')
    expect(r.success).toBe(false)
    expect(r.status).toBe(403)
    expect(r.error).toContain('pre-bound')
    // typed envelope: the stable code + behaviour hint, never retryable
    expect(r.error_code).toBe('CODE_ADDRESS_MISMATCH')
    expect(r.retryable).toBe(false)
    expect(r.hint).toBeTruthy()
  })
})

/** The stable failure classes (design 2026-11-03 §1.3). Kept independent of
 *  the implementation on purpose (gate expectation must not read product
 *  data) and identical to the Python set (test_address_code_error_envelope.py). */
const EXPECTED_ERROR_CODES = new Set([
  'NO_ACTIVATION_CONTEXT',
  'ADDRESS_CODE_UNAVAILABLE',
  'CODE_INVALID',
  'CODE_ADDRESS_MISMATCH',
  'ADDRESS_ACTIVE',
  'GATEWAY_ERROR',
  'NETWORK',
])

describe('activateAddressCode failure → typed envelope', () => {
  it.each([
    [404, 'ADDRESS_CODE_UNAVAILABLE'],
    [400, 'CODE_INVALID'],
    [403, 'CODE_ADDRESS_MISMATCH'],
    [409, 'ADDRESS_ACTIVE'],
    [500, 'GATEWAY_ERROR'],
    [0, 'NETWORK'],
  ] as Array<[number, string]>)('status %i ⇒ %s (retryable=%s)', async (status, code) => {
    const c = new MockClient()
    c.responses.push({ status, error: 'gateway said no' })
    const r = await activateAddressCode(c, 'c', 'a@b.test')
    expect(r.success).toBe(false)
    expect(r.error_code).toBe(code)
    expect(r.status).toBe(status)
    // only the network class (status 0) is retryable
    expect(r.retryable).toBe(status === 0)
    expect(r.hint).toBeTruthy()
    expect(r.error).toContain('gateway said no')
  })

  it('the emitted error-code set equals the design table (parity)', async () => {
    const statuses = [404, 400, 403, 409, 500, 0]
    const emitted = new Set<string>()
    for (const status of statuses) {
      const c = new MockClient()
      c.responses.push({ status, error: 'x' })
      const r = await activateAddressCode(c, 'c', 'a@b.test')
      emitted.add(r.error_code!)
    }
    // NO_ACTIVATION_CONTEXT is produced at the tool level (asserted in
    // address-lifecycle.test.ts); the client layer covers the other six.
    expect(emitted).toEqual(
      new Set([...EXPECTED_ERROR_CODES].filter((x) => x !== 'NO_ACTIVATION_CONTEXT')),
    )
  })

  it('a 2xx success envelope is untouched (no new required fields)', async () => {
    const c = new MockClient()
    c.responses.push({
      status: 200, system_id: 'shared_addr_x',
      email_address: 'a@b.test', expires_at: '2026-12-31T00:00:00Z',
    })
    const r = await activateAddressCode(c, 'c', 'a@b.test')
    expect(r.success).toBe(true)
    expect(r.error_code).toBeUndefined()
    expect(r.hint).toBeUndefined()
  })
})


/** A fake kernel bind for the persist tests: write the binding the kernel would write and return
 * the same JSON shape. The production path (`kernel().bindAddress`) is covered by the M2 bind
 * test and by the gateway e2e; these cases stay about the pointer/connection-file behaviour. */
function fakeBinder(act: Record<string, unknown>) {
  return (gatewayUrl: string, _code: string, _emailAddress: string, _home: string,
    agentId: string, agentSystemId: string, _workspacePath: string,
    now: string, _timeoutMs: number): string => {
    const sid = String(act.system_id)
    const email = String(act.email_address)
    const domain = email.includes('@') ? email.split('@').pop()! : ''
    const dir = path.join(home, 'systems', sid, email.replace('@', '_'))
    const cfg: Record<string, unknown> = {
      email,
      gateway_url: gatewayUrl,
      domain,
      system_id: sid,
      agent_system_id: agentSystemId,
      did_mail: 'did:key:test-mail',
      did_api: 'did:key:test-api',
      agent_id: agentId || email.split('@')[0],
      binding_source: 'activate-address-code',
      activated_at: now,
    }
    if (act.expires_at) cfg.expires_at = act.expires_at
    if (act.manager_address) cfg.manager_address = act.manager_address
    mkdirSync(dir, { recursive: true, mode: 0o700 })
    const bindingPath = path.join(dir, BINDING_FILE)
    writeFileSync(bindingPath, JSON.stringify(cfg), { mode: 0o600 })
    return JSON.stringify({
      success: true,
      system_id: sid,
      email_address: email,
      domain,
      expires_at: act.expires_at,
      manager_address: act.manager_address,
      binding_path: bindingPath,
      did_mail: 'did:key:zFake',
      did_anchor_id: 'a'.repeat(64),
    })
  }
}

describe('activateAddressCodePersist', () => {
  it('persists a register-isomorphic binding + connection file + pointer', async () => {
    const c = new MockClient()
    c.responses.push({
      status: 200,
      system_id: 'shared_addr_e2e',
      email_address: 'e2e-agent2@e2e.local',
      expires_at: '2026-09-13T00:00:00Z',
      manager_address: 'mgr@e2e.local',
    })
    const platformHome = await fs.mkdtemp(path.join(os.tmpdir(), 'plat-'))
    const r = await activateAddressCodePersist(c, 'addr-y', 'e2e-agent2@e2e.local', {
      gatewayUrl: 'http://127.0.0.1:38080',
      platformHome,
      binder: fakeBinder(c.responses[0]!),
    })
    expect(r.success).toBe(true)
    expect(r.pointer_written).toBe(true)
    // M3: the activation result carries the persisted DID binding, never an agent key.
    expect(r.did_mail).toBe('did:key:test-mail')
    expect(r.did_api).toBe('did:key:test-api')

    const cfgPath = path.join(
      home, 'systems', 'shared_addr_e2e', 'e2e-agent2_e2e.local', 'agentmail.json',
    )
    expect(r.config_path).toBe(cfgPath)
    const cfg = JSON.parse(await fs.readFile(cfgPath, 'utf8')) as Record<string, unknown>
    // register-isomorphic field set (saveBinding) + address-flow extras
    for (const k of ['email', 'gateway_url', 'domain', 'system_id', 'did_mail', 'did_api']) {
      expect(cfg[k], `missing ${k}`).toBeTruthy()
    }
    expect(cfg.agent_id).toBe('e2e-agent2')
    expect(cfg.domain).toBe('e2e.local')
    expect(cfg.expires_at).toBe('2026-09-13T00:00:00Z')
    const mode = (await fs.stat(cfgPath)).mode & 0o777
    expect(mode.toString(8)).toBe('600')

    const gw = JSON.parse(
      await fs.readFile(path.join(home, 'systems', 'shared_addr_e2e', 'aimail_gateway.json'), 'utf8'),
    ) as Record<string, unknown>
    expect(gw.gateway_url).toBe('http://127.0.0.1:38080')
    // Agent scope: connection facts only — no legacy credential field is written here.
    expect(gw.scope).toBe('agent')
    expect('admin_key' in gw).toBe(false)
    expect('api_key' in gw).toBe(false)
    expect(cfg.manager_address).toBe('mgr@e2e.local')

    const ptr = JSON.parse(
      await fs.readFile(path.join(platformHome, '.agentmail'), 'utf8'),
    ) as Record<string, unknown>
    expect(ptr.system_id).toBe('shared_addr_e2e')
    expect(ptr.email).toBe('e2e-agent2@e2e.local')
  })

  it('does not clobber an existing connection file and ignores its legacy credential fields', async () => {
    const gwDir = path.join(home, 'systems', 'shared_addr_e2e')
    await fs.mkdir(gwDir, { recursive: true })
    await fs.writeFile(
      path.join(gwDir, 'aimail_gateway.json'),
      JSON.stringify({
        gateway_url: 'http://old',
        system_name: 'keep-me',
        admin_key: 'legacy-admin',
        api_key: 'legacy-agent-key',
        webhook_url: 'http://hook.test/inbound',
        webhook_secret: 'legacy-secret',
      }),
    )
    const c = new MockClient()
    c.responses.push({
      status: 200,
      system_id: 'shared_addr_e2e',
      email_address: 'x@e2e.local',
    })
    await activateAddressCodePersist(c, 'code', 'x@e2e.local', {
      gatewayUrl: 'http://new',
      binder: fakeBinder(c.responses[0]!),
    })
    const gw = JSON.parse(
      await fs.readFile(path.join(gwDir, 'aimail_gateway.json'), 'utf8'),
    ) as Record<string, unknown>
    // Existing connection facts stay untouched (create-if-absent).
    expect(gw.gateway_url).toBe('http://old')
    expect(gw.system_name).toBe('keep-me')
    // Legacy credential fields are stripped from what the SDK reads.
    const loaded = await readSystemGatewayConfig('shared_addr_e2e')
    expect(loaded?.gateway_url).toBe('http://old')
    expect(loaded?.system_name).toBe('keep-me')
    for (const legacy of ['admin_key', 'api_key', 'webhook_url', 'webhook_secret']) {
      expect(loaded && legacy in loaded).toBe(false)
    }
  })

  it('derives gateway_url from client.baseUrl when opts.gatewayUrl is omitted', async () => {
    const c = new MockClient()
    c.baseUrl = 'http://derived.example:9999'
    c.responses.push({
      status: 200,
      system_id: 'shared_addr_e2e',
      email_address: 'e2e-derive@e2e.local',
      expires_at: '2026-12-01T00:00:00Z',
    })
    const r = await activateAddressCodePersist(c, 'code', 'e2e-derive@e2e.local', {
      binder: fakeBinder(c.responses[0]!),
    })
    expect(r.success).toBe(true)
    const cfg = JSON.parse(
      await fs.readFile(
        path.join(home, 'systems', 'shared_addr_e2e', 'e2e-derive_e2e.local', BINDING_FILE),
        'utf8',
      ),
      'utf8',
    ) as Record<string, unknown>
    expect(cfg.gateway_url).toBe(c.baseUrl)
    // The documented 7-field set (S1-09): every one present, no silent drop.
    const need = ['agent_id', 'did_mail', 'did_api', 'domain', 'email', 'expires_at', 'gateway_url', 'system_id']
    for (const k of need) expect(cfg[k], `missing ${k}`).toBeTruthy()
    const gw = JSON.parse(
      await fs.readFile(path.join(home, 'systems', 'shared_addr_e2e', 'aimail_gateway.json'), 'utf8'),
      'utf8',
    ) as Record<string, unknown>
    expect(gw.gateway_url).toBe(c.baseUrl)
  })

  it('fails explicitly (no silent 6-field binding) when no gateway_url is derivable', async () => {
    const c = new MockClient()
    c.baseUrl = ''
    c.responses.push({
      status: 200,
      system_id: 'shared_addr_e2e',
      email_address: 'x@e2e.local',
    })
    const r = await activateAddressCodePersist(c, 'code', 'x@e2e.local', {})
    expect(r.success).toBe(false)
    expect(r.error).toContain('cannot derive gateway_url')
    // Fails before the activation request: nothing on disk.
    expect(c.calls).toHaveLength(0)
    expect(await fs.readdir(path.join(home, 'systems')).catch(() => [])).toEqual([])
  })
})


describe('startPolling', () => {
  it('dedups by delivery id — same id twice is delivered once', async () => {
    const c = new MockClient()
    const service = scripted([mailPoll(7), mailPoll(7), mailPoll()])
    const got: number[] = []
    const stats = await startPolling(c, (m) => got.push(m.id), { intervalMs: 1, maxRounds: 6, service })
    expect(got).toEqual([7])
    expect(stats.pulled).toBe(1)
    expect(statsOf(service).acked).toBe(1)
  })

  it('leaves the id un-acked when onEmail throws', async () => {
    const c = new MockClient()
    const service = scripted([mailPoll(9), mailPoll()])
    const stats = await startPolling(c, () => { throw new Error('handler down') }, {
      intervalMs: 1, maxRounds: 4, service,
    })
    expect(stats.errors).toBe(1)
    expect(statsOf(service).acked).toBe(0)
  })

  it('counts a failed pull round and keeps going', async () => {
    const c = new MockClient()
    const service = scripted([{ kind: 'failed', reason: 'boom' }, { kind: 'failed', reason: 'boom' }])
    const got: unknown[] = []
    const stats = await startPolling(c, (m) => got.push(m), { intervalMs: 1, maxRounds: 4, service })
    expect(stats.errors).toBeGreaterThanOrEqual(1)
    expect(got).toHaveLength(0)
  })

  it('leaves the id un-acked when the host answers `rejected` (no workspace ⇒ not acked, §7.2)', async () => {
    const c = new MockClient()
    const service = scripted([mailPoll(11), mailPoll()])
    const stats = await startPolling(c, () => ({ status: 'rejected', detail: 'no workspace' }), {
      intervalMs: 1, maxRounds: 4, service,
    })
    expect(stats.errors).toBe(1)
    expect(statsOf(service).acked).toBe(0)
  })

  it('hands the kernel payload to the host unchanged', async () => {
    // The wire shape (a JSON string body) is decoded by the kernel before it reaches a host, so what
    // this asserts is the adapter's half: the payload arrives as the object the kernel produced,
    // with the route beside it — the host parses nothing.
    const c = new MockClient()
    const service = scripted([{
      kind: 'mail',
      deliveries: [{ id: 3, email: 'a@x', headers: {}, body: { subject: 'wire' } }],
    }])
    const got: Array<{ payload: Record<string, unknown>; sessionId: string; resolution: string }> = []
    await startPolling(c, (m) => {
      got.push(m as never)
    }, { intervalMs: 1, maxRounds: 2, service })
    expect(got[0].payload.subject).toBe('wire')
    expect(got[0].sessionId).toBe('')
    expect(got[0].resolution).toBe('new')
  })
})
