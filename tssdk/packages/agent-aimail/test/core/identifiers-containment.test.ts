/**
 * H-05 regression: external identifiers that become path components are validated and every
 * path helper stays under AIMAIL_HOME/systems. Activation responses are remote input.
 */
import { afterEach, beforeEach, describe, expect, it } from 'vitest'
import * as fs from 'node:fs'
import * as os from 'node:os'
import * as path from 'node:path'

import {
  systemDir,
  gatewayConfigPath,
  agentConfigPath,
  saveAgentConfig,
  loadAgentConfig,
  isValidEmail,
  isValidSystemId,
  isValidClientId,
  activateAddressCode,
  type RequestClient,
  type GatewayResponse,
} from '../../src/com/index.js'

let home = ''
let prevHome: string | undefined

beforeEach(() => {
  home = fs.mkdtempSync(path.join(os.tmpdir(), 'aimail-h05-'))
  prevHome = process.env.AIMAIL_HOME
  process.env.AIMAIL_HOME = home
  fs.mkdirSync(path.join(home, 'systems'), { recursive: true })
})

afterEach(() => {
  if (prevHome === undefined) delete process.env.AIMAIL_HOME
  else process.env.AIMAIL_HOME = prevHome
  fs.rmSync(home, { recursive: true, force: true })
})

describe('strict identifier formats', () => {
  it('rejects dots, separators and absolute paths in system ids', () => {
    for (const bad of ['', '.', '..', '../evil', 'a/b', '/tmp/x', 'a\\b', '.hidden', 'a..b']) {
      expect(isValidSystemId(bad), bad).toBe(false)
      expect(() => systemDir(bad), bad).toThrow()
      expect(() => gatewayConfigPath(bad), bad).toThrow()
    }
    expect(isValidSystemId('sys-1')).toBe(true)
    expect(isValidSystemId('shared_addr_e2e')).toBe(true)
    // The kernel rule (H-05): no trimming, alphanumeric first char, 128-character cap.
    expect(isValidSystemId(' sys-1')).toBe(false)
    expect(isValidSystemId('sys-1 ')).toBe(false)
    expect(isValidSystemId('a'.repeat(128))).toBe(true)
    expect(isValidSystemId('a'.repeat(129))).toBe(false)
  })

  it('rejects traversal in emails and refuses to build a binding path', () => {
    for (const bad of ['', '.', '..', '../x@y', 'a/b@c', 'a@..', 'a@b/c', 'A..B@c', 'a@b..c']) {
      expect(isValidEmail(bad), bad).toBe(false)
      expect(() => agentConfigPath('sys-1', bad), bad).toThrow()
    }
    expect(isValidEmail('agent@example.com')).toBe(true)
    expect(isValidEmail('name.system_name@shared')).toBe(true)
    // The kernel dot-atom rule: no trimming, _local is a valid atom, caps and labels hold.
    expect(isValidEmail('_local@example.com')).toBe(true)
    expect(isValidEmail('a!#$%&\'*+-=?^_`{|}~@example.com')).toBe(true)
    expect(isValidEmail(' agent@example.com')).toBe(false)
    expect(isValidEmail('agent@example.com ')).toBe(false)
    expect(isValidEmail(`${'a'.repeat(64)}@b.c`)).toBe(true)
    expect(isValidEmail(`${'a'.repeat(65)}@b.c`)).toBe(false)
    expect(isValidEmail(`a@${'b'.repeat(63)}.com`)).toBe(true)
    expect(isValidEmail(`a@${'b'.repeat(64)}.com`)).toBe(false)
    // path is contained under systems/<sid>
    const p = agentConfigPath('sys-1', 'a@test.local')
    expect(p.startsWith(path.join(home, 'systems', 'sys-1') + path.sep)).toBe(true)
  })

  it('rejects path separators in client / agent system ids', () => {
    for (const bad of ['', '.', '..', '../x', 'a/b', '/abs']) {
      expect(isValidClientId(bad), bad).toBe(false)
    }
    expect(isValidClientId('z6MkTestClient')).toBe(true)
    expect(isValidClientId('did:key:z6MkTestClient')).toBe(true)
    expect(isValidClientId('asid_test_0001')).toBe(true)
    // The kernel rule (H-05): bare body 1+255, total <= 263 (so 255 after the prefix).
    expect(isValidClientId('a'.repeat(256))).toBe(true)
    expect(isValidClientId('a'.repeat(257))).toBe(false)
    expect(isValidClientId(`did:key:${'a'.repeat(255)}`)).toBe(true)
    expect(isValidClientId(`did:key:${'a'.repeat(256)}`)).toBe(false)
    expect(isValidClientId('did:key:')).toBe(false)
    expect(isValidClientId(' asid')).toBe(false)
  })
})

describe('path containment', () => {
  it('refuses a system directory that is a symlink outside the store', () => {
    const outside = fs.mkdtempSync(path.join(os.tmpdir(), 'aimail-outside-'))
    try {
      fs.symlinkSync(outside, path.join(home, 'systems', 'linked'))
      expect(() => systemDir('linked')).toThrow(/outside|escapes/)
      expect(() => gatewayConfigPath('linked')).toThrow(/outside|escapes/)
    } finally {
      fs.rmSync(outside, { recursive: true, force: true })
    }
  })

  it('refuses to save a binding with a malformed agent_system_id / system_id / email', async () => {
    const base = {
      email: 'a@test.local',
      gateway_url: 'http://gw.invalid',
      domain: 'test.local',
      system_id: 'sys-1',
      agent_system_id: 'asid_ok',
      did_mail: 'did:key:m',
      did_api: 'did:key:a',
    }
    await expect(saveAgentConfig({ ...base, agent_system_id: '../escape' }, 'sys-1')).rejects.toThrow()
    await expect(saveAgentConfig({ ...base, system_id: '../escape' }, 'sys-1')).rejects.toThrow()
    await expect(saveAgentConfig({ ...base, email: '../a@test.local' }, 'sys-1')).rejects.toThrow()
    await expect(loadAgentConfig('..', 'a@test.local')).rejects.toThrow()
    await expect(loadAgentConfig('sys-1', '../a@test.local')).rejects.toThrow()
  })
})

class OneShot implements RequestClient {
  baseUrl = 'http://gw.invalid'
  constructor(private readonly response: Record<string, unknown>) {}
  async request(): Promise<GatewayResponse> {
    return this.response as GatewayResponse
  }
}

describe('activation response validation', () => {
  it('rejects a traversal system_id before anything can be persisted', async () => {
    const c = new OneShot({
      status: 200,
      system_id: '../../escaped',
      email_address: 'a@test.local',
    })
    const r = await activateAddressCode(c, 'code', 'a@test.local')
    expect(r.success).toBe(false)
    expect(r.error_code).toBe('GATEWAY_ERROR')
    expect(fs.existsSync(path.join(home, 'escaped'))).toBe(false)
  })

  it('rejects a malformed email_address in the response', async () => {
    const c = new OneShot({
      status: 200,
      system_id: 'sys-1',
      email_address: '../a@test.local',
    })
    const r = await activateAddressCode(c, 'code', 'a@test.local')
    expect(r.success).toBe(false)
    expect(r.error_code).toBe('GATEWAY_ERROR')
  })

  it('rejects a malformed input email before calling the gateway', async () => {
    let called = 0
    const c: RequestClient = {
      baseUrl: 'http://gw.invalid',
      async request() {
        called++
        return { status: 200, system_id: 'sys-1', email_address: 'a@test.local' }
      },
    }
    const r = await activateAddressCode(c, 'code', '../a@test.local')
    expect(r.success).toBe(false)
    expect(called).toBe(0)
  })
})
