/**
 * H-09 regression for the DSH address lifecycle:
 *   - no-code bind must not rewrite an existing binding's workspace/anchor;
 *   - pause/resume/unbind must be performed by the session that holds the address
 *     (current workspace + this host/profile's HostDID), never across addresses.
 */
import { afterEach, beforeEach, describe, expect, it } from 'vitest'
import { writeTrustRootsFile } from '../helpers/host-roots.js'
import { promises as fs } from 'node:fs'
import * as http from 'node:http'
import * as os from 'node:os'
import * as path from 'node:path'

import { runAddressTool } from '../../src/hosts/dsh/address.js'
import { agentConfigPath, saveAgentConfig, loadAgentConfig } from '../../src/com/index.js'
import { resetHostIdentityForTests } from '../../src/com/host-identity.js'
import { kernel, setKernelForTests } from '../../src/com/native.js'

let ASID = ''
const EMAIL = 'own@test.local'
const SID = 'sys-1'
let HOST_ID = ''
const WORKSPACE_BINDING = '1ab7996757517a040ef6abd0680138d771664c709dd13f3d732c2a8f900b2ebc'

let home = ''
let wsA = ''
let wsB = ''
let gatewayUrl = ''
let releaseServer: http.Server
let hostProfile = ''
let prevHome: string | undefined
let prevAimail: string | undefined
let prevAgentHome: string | undefined
let prevAsid: string | undefined
let hubCalls: string[] = []

function makeCtx(sessions: Record<string, string>): never {
  const values = new Map<string, unknown>()
  values.set('sessions', { get: (id: string) => sessions[id] ? { header: { cwd: sessions[id] } } : undefined })
  values.set('workspaceRegistry', {
    list: () => [],
    create: async (p: string) => ({ id: 'w', path: p }),
  })
  values.set('mailHub', {
    reconcile: async () => { hubCalls.push('reconcile') },
    resume: async () => { hubCalls.push('resume') },
  })
  return { get: (key: string) => values.get(key), provide: () => {} } as never
}

function exec(sessionId: string): { agent: { id: string } } {
  return { agent: { id: sessionId } }
}

async function seedBinding(over: Record<string, unknown> = {}): Promise<void> {
  await saveAgentConfig({
    email: EMAIL,
    gateway_url: gatewayUrl,
    domain: 'test.local',
    system_id: SID,
    host_did: ASID,
    host_id: HOST_ID,
    workspace_binding: WORKSPACE_BINDING,
    mapping_version: 1,
    binding_source: 'activate-address-code',
    activated_at: '2026-12-20T00:00:00.000Z',
    did_mail: 'did:key:test-mail',
    key_agreement_public_key: 'BwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwc',
    agent_id: 'own',
    workspace_id: 'w',
    workspace_path: wsA,
    workspace_title: 'wsA',
    paused: false,
    ...over,
  } as never, SID)
}

async function readBinding(): Promise<Record<string, unknown> | undefined> {
  try {
    return await loadAgentConfig(SID, EMAIL)
  } catch {
    return undefined
  }
}

beforeEach(async () => {
  home = await fs.mkdtemp(path.join(os.tmpdir(), 'aimail-dsh-addr-'))
  wsA = await fs.mkdtemp(path.join(os.tmpdir(), 'aimail-ws-a-'))
  wsB = await fs.mkdtemp(path.join(os.tmpdir(), 'aimail-ws-b-'))
  hostProfile = await fs.mkdtemp(path.join(os.tmpdir(), 'aimail-dsh-profile-'))
  prevHome = process.env.HOME
  prevAimail = process.env.AIMAIL_HOME
  prevAgentHome = process.env.AIMAIL_AGENT_HOME
  prevAsid = process.env.AIMAIL_AGENT_SYSTEM_ID
  process.env.HOME = home
  process.env.AIMAIL_HOME = path.join(home, 'aimail-home')
  process.env.AIMAIL_AGENT_HOME = hostProfile
  const host = JSON.parse(
    kernel().initializeHostIdentity(hostProfile, writeTrustRootsFile(hostProfile)),
  ) as { host_id: string; host_did: string }
  HOST_ID = host.host_id
  ASID = host.host_did
  resetHostIdentityForTests()
  releaseServer = http.createServer((req, res) => {
    req.resume()
    req.on('end', () => {
      res.writeHead(200, { 'content-type': 'application/json' })
      res.end(JSON.stringify({
        status: 'released',
        binding_state: 'unbound',
        mapping_version: 1,
      }))
    })
  })
  await new Promise<void>(resolve => releaseServer.listen(0, '127.0.0.1', resolve))
  const address = releaseServer.address()
  gatewayUrl = `http://127.0.0.1:${typeof address === 'object' && address ? address.port : 0}`
  hubCalls = []
  await seedBinding()
})

afterEach(async () => {
  if (prevHome === undefined) delete process.env.HOME
  else process.env.HOME = prevHome
  if (prevAimail === undefined) delete process.env.AIMAIL_HOME
  else process.env.AIMAIL_HOME = prevAimail
  if (prevAgentHome === undefined) delete process.env.AIMAIL_AGENT_HOME
  else process.env.AIMAIL_AGENT_HOME = prevAgentHome
  if (prevAsid === undefined) delete process.env.AIMAIL_AGENT_SYSTEM_ID
  else process.env.AIMAIL_AGENT_SYSTEM_ID = prevAsid
  resetHostIdentityForTests()
  await new Promise<void>(resolve => releaseServer.close(() => resolve()))
  await fs.rm(home, { recursive: true, force: true })
  await fs.rm(wsA, { recursive: true, force: true })
  await fs.rm(wsB, { recursive: true, force: true })
  await fs.rm(hostProfile, { recursive: true, force: true })
})

describe('DSH no-code bind (H-09)', () => {
  it('returns already_bound without rewriting the existing binding', async () => {
    const before = await readBinding()
    const ctx = makeCtx({ sA: wsA })
    const r = await runAddressTool(ctx, exec('sA'), { action: 'bind', email: EMAIL })
    expect(r['success'], JSON.stringify(r)).toBe(true)
    expect(r['reason']).toBe('already_bound')
    expect(r['gateway_calls']).toBe(0)
    const after = await readBinding()
    expect(after?.['workspace_path']).toBe(before?.['workspace_path'])
    expect(after?.['workspace_id']).toBe(before?.['workspace_id'])
  })

  it('normalizes action case before deciding', async () => {
    const ctx = makeCtx({ sA: wsA })
    const r = await runAddressTool(ctx, exec('sA'), { action: 'BIND', email: EMAIL })
    expect(r['success'], JSON.stringify(r)).toBe(true)
    expect(r['reason']).toBe('already_bound')
  })

  it('returns already_bound only from the workspace that owns the binding', async () => {
    const before = await readBinding()
    const ctx = makeCtx({ sA: wsA, sB: wsB })
    const r = await runAddressTool(ctx, exec('sB'), { action: 'bind', email: EMAIL })
    expect(r['success']).toBe(false)
    expect(r['error_code']).toBe('not_owner')
    expect(await readBinding()).toEqual(before)
  })
})

describe('DSH lifecycle ownership (H-09)', () => {
  it('refuses pause/resume/unbind from a session in another workspace', async () => {
    const ctx = makeCtx({ sA: wsA, sB: wsB })
    for (const action of ['pause', 'resume', 'unbind']) {
      const r = await runAddressTool(ctx, exec('sB'), { action, email: EMAIL })
      expect(r['success'], action).toBe(false)
      expect(r['error_code'], action).toBe('not_owner')
      const cfg = await readBinding()
      expect(cfg, action).toBeDefined()
      expect(cfg?.['paused'], action).toBe(false)
    }
    expect(hubCalls).toEqual([])
  })

  it('fails closed when the caller has no session/workspace', async () => {
    const ctx = makeCtx({ sA: wsA })
    for (const action of ['pause', 'resume', 'unbind']) {
      const r = await runAddressTool(ctx, {}, { action, email: EMAIL })
      expect(r['success'], action).toBe(false)
      expect(r['error_code'], action).toBe('workspace_invalid')
    }
  })

  it('refuses lifecycle operations on a same-workspace binding owned by another host/profile', async () => {
    // replace the binding with a foreign host's binding anchored at the same workspace
    const cfg = await loadAgentConfig(SID, EMAIL)
    await saveAgentConfig({ ...cfg!, host_did: 'z6MkvMmdE9sCnUgVpdnC3YV8haGfiXWVqxrQEBYmGr5kmxDA' }, SID)
    const ctx = makeCtx({ sA: wsA })
    for (const action of ['pause', 'resume', 'unbind']) {
      const r = await runAddressTool(ctx, exec('sA'), { action, email: EMAIL })
      expect(r['success'], action).toBe(false)
      const still = await readBinding()
      expect(still?.['host_did'], action).toBe('z6MkvMmdE9sCnUgVpdnC3YV8haGfiXWVqxrQEBYmGr5kmxDA')
    }
  })

  it('allows the owning session to pause and resume its own address', async () => {
    const ctx = makeCtx({ sA: wsA })
    const p = await runAddressTool(ctx, exec('sA'), { action: 'pause', email: EMAIL })
    expect(p['success']).toBe(true)
    expect((await readBinding())?.['paused']).toBe(true)
    const r = await runAddressTool(ctx, exec('sA'), { action: 'resume', email: EMAIL })
    expect(r['success']).toBe(true)
    expect((await readBinding())?.['paused']).toBeUndefined()
  })

  it('allows the owning session to unbind its own address', async () => {
    const ctx = makeCtx({ sA: wsA })
    const r = await runAddressTool(ctx, exec('sA'), { action: 'unbind', email: EMAIL })
    expect(r['success'], JSON.stringify(r)).toBe(true)
    expect(await readBinding()).toBeUndefined()
  })
})

describe('DSH workspace uniqueness (H-09 owner 2026-12-19)', () => {
  it('refuses a second address in one workspace before any gateway call or code spend', async () => {
    const real = kernel()
    let httpCalls = 0
    let bindCalls = 0
    setKernelForTests({
      ...real,
      httpRequest: async () => {
        httpCalls += 1
        return JSON.stringify({ status: 0, error: 'stub: no gateway call expected' })
      },
      bindAddress: async () => {
        bindCalls += 1
        return JSON.stringify({ success: false, error: 'stub: no activation expected' })
      },
    })
    try {
      const ctx = makeCtx({ sA: wsA })
      const r = await runAddressTool(ctx, exec('sA'), {
        action: 'bind',
        email: 'second@test.local',
        code: 'addr-second',
        gateway_url: 'http://127.0.0.1:9',
      })
      expect(r['success']).toBe(false)
      expect(r['error_code']).toBe('workspace_in_use')
      expect(r['existing_email']).toBe(EMAIL)
      expect(String(r['hint'])).toMatch(/activation code was not consumed/i)
      expect(httpCalls).toBe(0)
      expect(bindCalls).toBe(0)
      expect(await loadAgentConfig(SID, 'second@test.local')).toBeUndefined()
    } finally {
      setKernelForTests(undefined)
    }
  })
})

describe('DSH new-system migration cleanup', () => {
  it('archives the old local binding without calling the Gateway owner release', async () => {
    const real = kernel()
    const oldPath = agentConfigPath(SID, EMAIL)
    const sid2 = 'sys-9'
    const old = await loadAgentConfig(SID, EMAIL)
    expect(old).toBeDefined()
    const newPath = await saveAgentConfig({ ...old!, system_id: sid2 }, sid2)
    expect(newPath).toBe(agentConfigPath(sid2, EMAIL))

    let aimailToolCalls = 0
    let releaseRequests = 0
    setKernelForTests({
      ...real,
      httpRequest: async (_baseUrl, _method, requestPath) => {
        if (requestPath.includes('/public/activation-code/preflight')) {
          return JSON.stringify({
            status: 200,
            valid: true,
            code_type: 'address',
            email_address: EMAIL,
            system_id: sid2,
          })
        }
        if (requestPath.includes('/address/workspace-binding/release')) {
          releaseRequests += 1
        }
        return JSON.stringify({ status: 500, error: `unexpected gateway call: ${requestPath}` })
      },
      toolAimailAddress: async (...args: unknown[]) => {
        void args
        aimailToolCalls += 1
        return JSON.stringify({
          value: { success: false, reason: 'stub: migration must not call aimail_address' },
        })
      },
      bindAddress: async () => JSON.stringify({
        success: true,
        system_id: sid2,
        email_address: EMAIL,
        binding_path: newPath,
      }),
    })
    try {
      const ctx = makeCtx({ sA: wsA })
      const r = await runAddressTool(ctx, exec('sA'), {
        action: 'bind',
        email: EMAIL,
        code: 'addr-migrate',
        gateway_url: 'http://preflight.invalid',
      })
      expect(r['success'], JSON.stringify(r)).toBe(true)
      expect(r['system_id']).toBe(sid2)
      expect(r['old_binding_archived']).toBe(`${oldPath}.unbound`)
      await expect(fs.access(oldPath)).rejects.toThrow()
      await expect(fs.access(`${oldPath}.unbound`)).resolves.toBeUndefined()
      expect(await loadAgentConfig(sid2, EMAIL)).toBeDefined()
      expect(aimailToolCalls).toBe(0)
      expect(releaseRequests).toBe(0)
    } finally {
      setKernelForTests(undefined)
    }
  })

  it('reports a validated local cleanup failure without pretending success', async () => {
    const real = kernel()
    const oldPath = agentConfigPath(SID, EMAIL)
    const sid2 = 'sys-9'
    const old = await loadAgentConfig(SID, EMAIL)
    const newPath = await saveAgentConfig({ ...old!, system_id: sid2 }, sid2)
    await fs.mkdir(`${oldPath}.unbound`) // a directory cannot be replaced by the binding file

    let aimailToolCalls = 0
    setKernelForTests({
      ...real,
      httpRequest: async (_baseUrl, _method, requestPath) => {
        if (requestPath.includes('/public/activation-code/preflight')) {
          return JSON.stringify({
            status: 200,
            valid: true,
            code_type: 'address',
            email_address: EMAIL,
            system_id: sid2,
          })
        }
        return JSON.stringify({ status: 500, error: `unexpected gateway call: ${requestPath}` })
      },
      toolAimailAddress: async () => {
        aimailToolCalls += 1
        return JSON.stringify({ value: { success: false, reason: 'stub: no migration unbind' } })
      },
      bindAddress: async () => JSON.stringify({
        success: true,
        system_id: sid2,
        email_address: EMAIL,
        binding_path: newPath,
      }),
    })
    try {
      const ctx = makeCtx({ sA: wsA })
      const r = await runAddressTool(ctx, exec('sA'), {
        action: 'bind',
        email: EMAIL,
        code: 'addr-migrate',
        gateway_url: 'http://preflight.invalid',
      })
      expect(r['success']).toBe(false)
      expect(r['error_code']).toBe('local_cleanup_failed')
      expect(String(r['hint'])).toMatch(/Gateway mapping is authoritative/)
      expect(String(r['error'])).toContain(oldPath)
      expect(String(r['error'])).toContain('rename-failed')
      await expect(fs.access(oldPath)).resolves.toBeUndefined()
      expect(await loadAgentConfig(sid2, EMAIL)).toBeDefined()
      expect(aimailToolCalls).toBe(0)
    } finally {
      setKernelForTests(undefined)
    }
  })
})

describe('DSH activation error propagation', () => {
  it('surfaces WORKSPACE_BINDING_CONFLICT with the not-consumed hint', async () => {
    const real = kernel()
    const NEW_EMAIL = 'second@test.local'
    let bindCalls = 0
    setKernelForTests({
      ...real,
      httpRequest: async (_baseUrl, _method, requestPath) => {
        if (requestPath.includes('/public/activation-code/preflight')) {
          return JSON.stringify({
            status: 200,
            valid: true,
            code_type: 'address',
            email_address: NEW_EMAIL,
            system_id: 'sys-9',
          })
        }
        return JSON.stringify({ status: 500, error: `unexpected gateway call: ${requestPath}` })
      },
      bindAddress: async () => {
        bindCalls += 1
        return JSON.stringify({
          success: false,
          error: 'workspace_binding_conflict',
          error_code: 'WORKSPACE_BINDING_CONFLICT',
          hint: 'the activation code was NOT consumed; the owner must unbind and re-activate',
          retryable: false,
          status: 409,
        })
      },
    })
    try {
      const ctx = makeCtx({ sA: wsA, sB: wsB })
      const r = await runAddressTool(ctx, exec('sB'), {
        action: 'bind',
        email: NEW_EMAIL,
        code: 'addr-conflict',
        gateway_url: 'http://preflight.invalid',
      })
      expect(r['success']).toBe(false)
      expect(r['error_code']).toBe('WORKSPACE_BINDING_CONFLICT')
      expect(String(r['hint'])).toMatch(/NOT consumed/)
      expect(String(r['hint'])).toMatch(/unbind/)
      expect(bindCalls).toBe(1)
      expect(await loadAgentConfig(SID, NEW_EMAIL)).toBeUndefined()
    } finally {
      setKernelForTests(undefined)
    }
  })
})
