/**
 * H-09 regression: the hub's stream group belongs to THIS DSH profile's identity.
 *
 * A shared AIMAIL_HOME may hold V2 bindings of other DSH profiles, pi and openclaw. The old
 * reconcile picked the first active V2 binding in the global systems scan and used its
 * agent_system_id, so this host could arm a stream for another host's identity. The group must
 * come from this host's own selector and every foreign binding must be skipped.
 */
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { promises as fs } from 'node:fs'
import * as os from 'node:os'
import * as path from 'node:path'

const h = vi.hoisted(() => {
  const calls: Array<Record<string, unknown>> = []
  const starts: Array<{ stop: () => void }> = []
  const startAgentPull = vi.fn(async (opts: Record<string, unknown>) => {
    calls.push(opts)
    const handle = {
      email: 'agent:test',
      started: true,
      reason: 'enabled',
      intervalMs: 1000,
      limit: 20,
      gatewayUrl: String(opts['gatewayUrl'] ?? ''),
      stop: () => undefined,
      stopped: () => false,
      done: Promise.resolve({ pulled: 0, acked: 0, errors: 0 }),
      stats: () => ({ pulled: 0, acked: 0, errors: 0 }),
    }
    starts.push(handle)
    return [handle]
  })
  return { calls, starts, startAgentPull }
})

vi.mock('../../src/com/index.js', async (importOriginal) => {
  const actual = await importOriginal<typeof import('../../src/com/index.js')>()
  return {
    ...actual,
    startAgentPull: h.startAgentPull as unknown as typeof actual.startAgentPull,
  }
})

import { MailHub } from '../../src/hosts/dsh/mail-hub.js'
import { BINDING_FILE } from '../../src/com/contract.js'
import { resetAgentSystemIdForTests, setHostIdentityForTests } from '../../src/com/agent-system-id.js'

const OWN = 'z6MkkXJ5XYwQLprcuQv17dEtMmDRU4nXuY5FteoHr7DN7mfh'
const FOREIGN = 'z6MkjqjiaREHgVUB1o5raBNTBbK6veh1Ywy5V98cs8H3K8cJ'
const GW = 'https://gw.example'
let home = ''
let dsh = ''
let prevAimail: string | undefined
let prevDsh: string | undefined
let prevAsid: string | undefined

async function seedBinding(systemId: string, email: string, asid: string): Promise<void> {
  const file = path.join(
    process.env.AIMAIL_HOME as string,
    'systems',
    systemId,
    email.replace('@', '_'),
    BINDING_FILE,
  )
  await fs.mkdir(path.dirname(file), { recursive: true })
  await fs.writeFile(file, JSON.stringify({
    email,
    system_id: systemId,
    gateway_url: GW,
    did_mail: 'did:key:test-mail',
    did_api: 'did:key:test-api',
    agent_system_id: asid,
    agent_id: 'agent',
    domain: 'test.local',
    workspace_path: '/work/a',
  }))
}

function ctx(): never {
  const values = new Map<string, unknown>()
  return { get: (key: string) => values.get(key), provide: () => {} } as never
}

beforeEach(async () => {
  home = await fs.mkdtemp(path.join(os.tmpdir(), 'aimail-hub-iso-'))
  dsh = await fs.mkdtemp(path.join(os.tmpdir(), 'dsh-hub-iso-'))
  prevAimail = process.env.AIMAIL_HOME
  prevDsh = process.env.DSH_HOME
  prevAsid = process.env.AIMAIL_AGENT_SYSTEM_ID
  process.env.AIMAIL_HOME = path.join(home, 'aimail-home')
  process.env.DSH_HOME = dsh
  setHostIdentityForTests({ host_id: 'host_0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef', host_did: OWN })
  h.calls.length = 0
  h.starts.length = 0
  h.startAgentPull.mockClear()
})

afterEach(async () => {
  if (prevAimail === undefined) delete process.env.AIMAIL_HOME
  else process.env.AIMAIL_HOME = prevAimail
  if (prevDsh === undefined) delete process.env.DSH_HOME
  else process.env.DSH_HOME = prevDsh
  if (prevAsid === undefined) delete process.env.AIMAIL_AGENT_SYSTEM_ID
  else process.env.AIMAIL_AGENT_SYSTEM_ID = prevAsid
  resetAgentSystemIdForTests()
  await fs.rm(home, { recursive: true, force: true })
  await fs.rm(dsh, { recursive: true, force: true })
})

describe('MailHub host/profile isolation (H-09)', () => {
  it('skips a foreign first V2 binding and groups only this host\'s own address', async () => {
    // The foreign binding sorts first globally; the old code would have adopted its ASID.
    await seedBinding('system-a', 'foreign@test.local', FOREIGN)
    await seedBinding('system-z', 'own@test.local', OWN)
    const hub = new MailHub(ctx())
    await hub.reconcile()
    expect(h.startAgentPull).toHaveBeenCalledTimes(1)
    const opts = h.calls[0]!
    const pool = opts['pool'] as Array<{ email: string; agent_system_id: string }>
    expect(pool.map((m) => m.email)).toEqual(['own@test.local'])
    expect(pool.every((m) => m.agent_system_id === OWN)).toBe(true)
    const status = await hub.status()
    expect(status['agentSystemId']).toBe(OWN)
    expect(status['streams']).toEqual(['own@test.local'])
    hub.dispose()
  })

  it('arms nothing when only another host/profile owns V2 bindings', async () => {
    await seedBinding('system-a', 'foreign@test.local', FOREIGN)
    const hub = new MailHub(ctx())
    await hub.reconcile()
    expect(h.startAgentPull).not.toHaveBeenCalled()
    const status = await hub.status()
    expect(status['agentSystemId']).toBe(OWN)
    expect(status['streams']).toEqual([])
    expect(status['connected']).toBe(false)
    hub.dispose()
  })

  it('does not adopt a malformed agent_system_id from a binding', async () => {
    await seedBinding('system-a', 'own@test.local', OWN)
    await seedBinding('system-b', 'bad@test.local', '../escape')
    const hub = new MailHub(ctx())
    await hub.reconcile()
    const opts = h.calls[0]!
    const pool = opts['pool'] as Array<{ email: string; agent_system_id: string }>
    expect(pool.map((m) => m.email)).toEqual(['own@test.local'])
    expect(pool.every((m) => m.agent_system_id === OWN)).toBe(true)
    hub.dispose()
  })
})
