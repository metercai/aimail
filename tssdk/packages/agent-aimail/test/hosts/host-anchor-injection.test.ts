/**
 * H-09 regression: openclaw/pi normalize `action` and replace every model-supplied workspace
 * spelling with the host anchor on bind. A case-mismatched action used to skip injection; a
 * snake_case workspace_path used to beat the camelCase host anchor in the handler wrapper.
 */
import { resetHostIdentityForTests, setHostIdentityForTests } from '../../src/com/host-identity.js'
import { afterEach, beforeEach, describe, expect, it } from 'vitest'
import * as fs from 'node:fs'
import * as os from 'node:os'
import * as path from 'node:path'

import { createMailTools } from '../../src/hosts/openclaw/tools.js'
import { buildPiTools } from '../../src/hosts/pi/tools.js'
import { piAnchor } from '../../src/hosts/pi/identity.js'
import { BINDING_FILE } from '../../src/com/contract.js'
import { kernel, setKernelForTests } from '../../src/com/native.js'

let temp = ''
let prevHome: string | undefined
let prevAimail: string | undefined
let prevAsid: string | undefined
let calls: unknown[][] = []
const HOST_ID = 'host_0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef'

function stubToolAddress(): void {
  const real = kernel()
  setKernelForTests({
    ...real,
    toolAimailAddress: async (...args: unknown[]) => {
      calls.push(args)
      return JSON.stringify({ value: { success: false, reason: 'stub-not-bound' } })
    },
  })
}

beforeEach(() => {
  temp = fs.mkdtempSync(path.join(os.tmpdir(), 'aimail-anchor-inject-'))
  prevHome = process.env.HOME
  prevAimail = process.env.AIMAIL_HOME
  prevAsid = process.env.AIMAIL_AGENT_SYSTEM_ID
  process.env.HOME = temp
  process.env.AIMAIL_HOME = path.join(temp, 'aimail-home')
  setHostIdentityForTests({ host_id: HOST_ID, host_did: 'z6MkrX7ZF5Fi9oPu7nvb9956TjNaAUSDxNvG5ByzkDdDeFA5' })
  calls = []
  stubToolAddress()
})

afterEach(() => {
  setKernelForTests(undefined)
  if (prevHome === undefined) delete process.env.HOME
  else process.env.HOME = prevHome
  if (prevAimail === undefined) delete process.env.AIMAIL_HOME
  else process.env.AIMAIL_HOME = prevAimail
  if (prevAsid === undefined) delete process.env.AIMAIL_AGENT_SYSTEM_ID
  else process.env.AIMAIL_AGENT_SYSTEM_ID = prevAsid
  resetHostIdentityForTests()
  fs.rmSync(temp, { recursive: true, force: true })
})

describe('openclaw bind anchor injection', () => {
  it('normalizes BIND and discards model workspace_path/workspacePath', async () => {
    const anchor = path.join(temp, 'openclaw-workspace')
    const tools = createMailTools({ agentId: 'main' } as never, () => anchor)
    const tool = tools.find((t) => t.name === 'aimail_address')!
    await tool.execute('call-1', {
      action: 'BIND',
      email: 'victim@test.local',
      code: 'addr-1',
      workspace_path: '/tmp/attacker',
      workspacePath: '/tmp/attacker-camel',
    })
    expect(calls.length).toBe(1)
    const args = calls[0]!
    expect(args[0]).toBe('bind')
    expect(args[9]).toBe(anchor)
  })
})

describe('pi bind anchor injection', () => {
  it('normalizes BIND and discards model workspace_path/workspacePath', async () => {
    const tools = buildPiTools()
    const tool = tools.find((t) => t.name === 'aimail_address')!
    await tool.execute('call-2', {
      action: 'BiNd',
      email: 'victim@test.local',
      code: 'addr-2',
      workspace_path: '/tmp/attacker',
      workspacePath: '/tmp/attacker-camel',
    }, undefined, {})
    expect(calls.length).toBe(1)
    const args = calls[0]!
    expect(args[0]).toBe('bind')
    expect(args[9]).toBe(piAnchor())
  })
})

function seedBinding(email: string, hostDid: string, workspacePath?: string): void {
  const dir = path.join(process.env.AIMAIL_HOME as string, 'systems', 'sys-1', email.replace('@', '_'))
  fs.mkdirSync(dir, { recursive: true })
  const binding: Record<string, unknown> = {
    email,
    gateway_url: 'https://gw.example',
    domain: 'test.local',
    system_id: 'sys-1',
    host_did: hostDid,
    host_id: HOST_ID,
    did_mail: 'did:key:test-mail',
    key_agreement_public_key: 'BwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwc',
    agent_id: 'agent',
  }
  if (workspacePath !== undefined) binding['workspace_path'] = workspacePath
  fs.writeFileSync(path.join(dir, BINDING_FILE), JSON.stringify(binding))
}

function makeWorkspace(name: string): string {
  const dir = path.join(temp, name)
  fs.mkdirSync(dir, { recursive: true })
  return dir
}

function openclawAddressTool(workspace: string) {
  return createMailTools({ agentId: 'agent' } as never, () => workspace)
    .find((t) => t.name === 'aimail_address')!
}

describe('openclaw/pi lifecycle ownership guard (H-09)', () => {
  it('refuses pause/unbind on a binding owned by another host/profile', async () => {
    seedBinding('foreign@test.local', 'z6MkvMmdE9sCnUgVpdnC3YV8haGfiXWVqxrQEBYmGr5kmxDA', makeWorkspace('foreign-ws'))
    const openclaw = createMailTools({ agentId: 'main' } as never, () => path.join(temp, 'ws'))
    const ocTool = openclaw.find((t) => t.name === 'aimail_address')!
    for (const action of ['PAUSE', 'RESUME', 'UNBIND']) {
      const out = await ocTool.execute('call-oc', { action, email: 'foreign@test.local' }) as {
        details: Record<string, unknown>
      }
      expect(out.details['success'], action).toBe(false)
      expect(out.details['error_code'], action).toBe('not_owner')
    }
    const pi = buildPiTools()
    const piTool = pi.find((t) => t.name === 'aimail_address')!
    for (const action of ['pause', 'resume', 'unbind']) {
      const out = await piTool.execute('call-pi', { action, email: 'foreign@test.local' }, undefined, {})
      expect(out.details['success'], action).toBe(false)
      expect(out.details['error_code'], action).toBe('not_owner')
    }
    // the guard must answer before the kernel lifecycle is invoked
    expect(calls.length).toBe(0)
  })

  it('lets this host/profile reach the kernel for its own binding', async () => {
    seedBinding('own@test.local', 'z6MkrX7ZF5Fi9oPu7nvb9956TjNaAUSDxNvG5ByzkDdDeFA5', makeWorkspace('pi-ws'))
    const pi = buildPiTools()
    const piTool = pi.find((t) => t.name === 'aimail_address')!
    await piTool.execute('call-own', { action: 'pause', email: 'own@test.local' }, undefined, {})
    expect(calls.length).toBe(1)
    expect((calls[0] as unknown[])[9]).toBe(piAnchor())
  })

  it('passes the host workspace on every lifecycle action, not only bind', async () => {
    const ws = makeWorkspace('ws-lifecycle')
    seedBinding('own-life@test.local', 'z6MkrX7ZF5Fi9oPu7nvb9956TjNaAUSDxNvG5ByzkDdDeFA5', ws)
    const tool = openclawAddressTool(ws)
    for (const action of ['pause', 'resume', 'unbind']) {
      await tool.execute('call-life', { action, email: 'own-life@test.local' })
    }
    expect(calls.length).toBe(3)
    for (const args of calls) {
      expect((args as unknown[])[9]).toBe(ws)
    }
  })
})

describe('openclaw per-agent workspace ownership (H-09 option A)', () => {
  it('isolates two agents that share one HostDID but use different workspaces', async () => {
    const wsA = makeWorkspace('ws-a')
    const wsB = makeWorkspace('ws-b')
    seedBinding('a@test.local', 'z6MkrX7ZF5Fi9oPu7nvb9956TjNaAUSDxNvG5ByzkDdDeFA5', wsA)
    seedBinding('b@test.local', 'z6MkrX7ZF5Fi9oPu7nvb9956TjNaAUSDxNvG5ByzkDdDeFA5', wsB)
    const toolA = openclawAddressTool(wsA)
    const toolB = openclawAddressTool(wsB)

    // Each agent reaches the kernel for its own binding (pointed at its own workspace).
    await toolA.execute('call-a-own', { action: 'pause', email: 'a@test.local' })
    await toolB.execute('call-b-own', { action: 'pause', email: 'b@test.local' })
    expect(calls.length).toBe(2)

    // Neither can operate the other's binding, even supplying the target's workspace.
    for (const action of ['pause', 'resume', 'unbind', 'move']) {
      const deniedForA = await toolA.execute('call-a-cross', {
        action,
        email: 'b@test.local',
        workspace_path: wsB,
        workspacePath: wsB,
      }) as { details: Record<string, unknown> }
      expect(deniedForA.details['success'], `A ${action}`).toBe(false)
      expect(deniedForA.details['error_code'], `A ${action}`).toBe('not_owner')
      const deniedForB = await toolB.execute('call-b-cross', {
        action,
        email: 'a@test.local',
        workspace_path: wsA,
        workspacePath: wsA,
      }) as { details: Record<string, unknown> }
      expect(deniedForB.details['success'], `B ${action}`).toBe(false)
      expect(deniedForB.details['error_code'], `B ${action}`).toBe('not_owner')
    }
    expect(calls.length).toBe(2)
  })

  it('compares canonical workspace paths (realpath)', async () => {
    const ws = makeWorkspace('ws-canonical')
    fs.mkdirSync(path.join(ws, 'nested'))
    const nonCanonical = `${ws}${path.sep}nested${path.sep}..`
    seedBinding('canonical-bound@test.local', 'z6MkrX7ZF5Fi9oPu7nvb9956TjNaAUSDxNvG5ByzkDdDeFA5', nonCanonical)
    seedBinding('canonical-caller@test.local', 'z6MkrX7ZF5Fi9oPu7nvb9956TjNaAUSDxNvG5ByzkDdDeFA5', ws)
    await openclawAddressTool(ws).execute('call-bound', { action: 'pause', email: 'canonical-bound@test.local' })
    await openclawAddressTool(nonCanonical).execute('call-caller', { action: 'pause', email: 'canonical-caller@test.local' })
    expect(calls.length).toBe(2)
  })

  it('fails closed when the target or caller workspace cannot be verified', async () => {
    const ws = makeWorkspace('ws-fail-closed')
    const missing = path.join(temp, 'missing-workspace')
    seedBinding('no-anchor@test.local', 'z6MkrX7ZF5Fi9oPu7nvb9956TjNaAUSDxNvG5ByzkDdDeFA5')
    seedBinding('empty-anchor@test.local', 'z6MkrX7ZF5Fi9oPu7nvb9956TjNaAUSDxNvG5ByzkDdDeFA5', '')
    seedBinding('missing-anchor@test.local', 'z6MkrX7ZF5Fi9oPu7nvb9956TjNaAUSDxNvG5ByzkDdDeFA5', missing)
    seedBinding('valid@test.local', 'z6MkrX7ZF5Fi9oPu7nvb9956TjNaAUSDxNvG5ByzkDdDeFA5', ws)
    const tool = openclawAddressTool(ws)
    for (const email of ['no-anchor@test.local', 'empty-anchor@test.local', 'missing-anchor@test.local']) {
      const out = await tool.execute('call-target-fail', { action: 'pause', email }) as {
        details: Record<string, unknown>
      }
      expect(out.details['success'], email).toBe(false)
      expect(out.details['error_code'], email).toBe('not_owner')
    }
    const lostWorkspace = openclawAddressTool(missing)
    const out = await lostWorkspace.execute('call-caller-fail', { action: 'pause', email: 'valid@test.local' }) as {
      details: Record<string, unknown>
    }
    expect(out.details['success']).toBe(false)
    expect(out.details['error_code']).toBe('not_owner')
    expect(calls.length).toBe(0)
  })
})
