/**
 * H-09 regression for the DSH address lifecycle:
 *   - no-code bind must not rewrite an existing binding's workspace/anchor;
 *   - pause/resume/unbind must be performed by the session that holds the address
 *     (current workspace + this host/profile's AgentSystemId), never across addresses.
 */
import { afterEach, beforeEach, describe, expect, it } from 'vitest'
import { promises as fs } from 'node:fs'
import * as http from 'node:http'
import * as os from 'node:os'
import * as path from 'node:path'

import { runAddressTool } from '../../src/hosts/dsh/address.js'
import { saveAgentConfig, loadAgentConfig } from '../../src/com/index.js'
import { resetAgentSystemIdForTests } from '../../src/com/agent-system-id.js'
import { kernel, setKernelForTests } from '../../src/com/native.js'

let ASID = ''
const EMAIL = 'own@test.local'
const SID = 'sys-1'
let HOST_ID = ''
const WORKSPACE_BINDING = '1ca93fb661cba2d5a7e8cccfc261e72411b641880e5b4cd90412966cc5cb3fe4'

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
    agent_system_id: ASID,
    host_id: HOST_ID,
    workspace_binding: WORKSPACE_BINDING,
    did_mail: 'did:key:test-mail',
    did_api: 'did:key:test-api',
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
    kernel().ensureHostIdentity(process.env.AIMAIL_HOME, hostProfile),
  ) as { host_id: string; host_did: string }
  HOST_ID = host.host_id
  ASID = host.host_did
  resetAgentSystemIdForTests()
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
  resetAgentSystemIdForTests()
  await new Promise<void>(resolve => releaseServer.close(() => resolve()))
  await fs.rm(home, { recursive: true, force: true })
  await fs.rm(wsA, { recursive: true, force: true })
  await fs.rm(wsB, { recursive: true, force: true })
  await fs.rm(hostProfile, { recursive: true, force: true })
})

describe('DSH no-code bind (H-09)', () => {
  it('refuses to rewrite an existing binding and requires re-activation', async () => {
    const before = await readBinding()
    const ctx = makeCtx({ sA: wsA })
    const r = await runAddressTool(ctx, exec('sA'), { action: 'bind', email: EMAIL })
    expect(r['success']).toBe(false)
    expect(r['error_code']).toBe('re-activation-required')
    expect(String(r['hint'])).toMatch(/re-activate/i)
    const after = await readBinding()
    expect(after?.['workspace_path']).toBe(before?.['workspace_path'])
    expect(after?.['workspace_id']).toBe(before?.['workspace_id'])
  })

  it('normalizes action case before deciding', async () => {
    const ctx = makeCtx({ sA: wsA })
    const r = await runAddressTool(ctx, exec('sA'), { action: 'BIND', email: EMAIL })
    expect(r['success']).toBe(false)
    expect(r['error_code']).toBe('re-activation-required')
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
    await saveAgentConfig({ ...cfg!, agent_system_id: 'asid_other_host' }, SID)
    const ctx = makeCtx({ sA: wsA })
    for (const action of ['pause', 'resume', 'unbind']) {
      const r = await runAddressTool(ctx, exec('sA'), { action, email: EMAIL })
      expect(r['success'], action).toBe(false)
      const still = await readBinding()
      expect(still?.['agent_system_id'], action).toBe('asid_other_host')
    }
  })

  it('allows the owning session to pause and resume its own address', async () => {
    const ctx = makeCtx({ sA: wsA })
    const p = await runAddressTool(ctx, exec('sA'), { action: 'pause', email: EMAIL })
    expect(p['success']).toBe(true)
    expect((await readBinding())?.['paused']).toBe(true)
    const r = await runAddressTool(ctx, exec('sA'), { action: 'resume', email: EMAIL })
    expect(r['success']).toBe(true)
    expect((await readBinding())?.['paused']).toBe(false)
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
