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

  it('accepts only current HostDIDs as client ids', () => {
    const hostDid = 'z6MktvdKuRtW7PYT2yFaS2bVHt4G2EvuRrwfKr6CvcedZEoA'
    expect(isValidClientId(hostDid)).toBe(true)
    expect(isValidClientId(`did:key:${hostDid}`)).toBe(true)
    for (const bad of [
      '',
      '.',
      '..',
      '../x',
      'a/b',
      '/abs',
      'a',
      'asid_test_0001',
      'z6MkTestClient',
      'did:key:',
      'did:web:example.com',
      'host_0000000000000000000000000000000000000000000000000000000000000000',
    ]) {
      expect(isValidClientId(bad), bad).toBe(false)
    }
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

  it('refuses to save a binding with a malformed host_did / system_id / email', async () => {
    const base = {
      email: 'a@test.local',
      gateway_url: 'http://gw.invalid',
      domain: 'test.local',
      system_id: 'sys-1',
      host_did: 'z6MkgFn8PNY7yZyh6GBJ4DbbLDWPYoJB2iVFu7phPStD9E9p',
      did_mail: 'did:key:m',
      key_agreement_public_key: 'BwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwc',
    }
    await expect(saveAgentConfig({ ...base, host_did: '../escape' }, 'sys-1')).rejects.toThrow()
    await expect(saveAgentConfig({ ...base, system_id: '../escape' }, 'sys-1')).rejects.toThrow()
    await expect(saveAgentConfig({ ...base, email: '../a@test.local' }, 'sys-1')).rejects.toThrow()
    await expect(loadAgentConfig('..', 'a@test.local')).rejects.toThrow()
    await expect(loadAgentConfig('sys-1', '../a@test.local')).rejects.toThrow()
  })
})
