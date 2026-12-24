/**
 * dsh's host-visible reconcile is a DIFF (owner directive 2026-12-06).
 *
 * The old `reconcile()` stopped every handle and re-armed, which closed a healthy SSE; the gateway
 * treats that as an abrupt close (zero grace) and another client can take the single slot. This case
 * pins the new contract at the hub boundary: a second reconcile with the same binding does not call
 * `startAgentPull` again and does not stop the armed handle; only a binding that disappears stops it.
 */
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { promises as fs } from 'node:fs'
import * as os from 'node:os'
import * as path from 'node:path'

const h = vi.hoisted(() => {
  const starts: Array<{ stop: () => void; stopped: () => boolean }> = []
  const startAgentPull = vi.fn(async () => {
    let stopped = false
    const handle = {
      email: 'agent:as-hub',
      started: true,
      reason: 'enabled',
      intervalMs: 1000,
      limit: 20,
      gatewayUrl: 'https://gw.example',
      stop: () => {
        stopped = true
      },
      stopped: () => stopped,
      done: Promise.resolve({ pulled: 0, acked: 0, errors: 0 }),
      stats: () => ({ pulled: 0, acked: 0, errors: 0 }),
    }
    starts.push(handle)
    return [handle]
  })
  return { starts, startAgentPull }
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
import { resetHostIdentityForTests, setHostIdentityForTests } from '../../src/com/host-identity.js'

const ASID = 'z6MkfXAxXU1Fz9783i3FHv1fP1V9yLmn8fYoFwrbJLw51FAb'
let home = ''
let dsh = ''
let prevAimail: string | undefined
let prevDsh: string | undefined
let prevAsid: string | undefined

async function seedBinding(email: string, paused = false): Promise<void> {
  const file = path.join(
    process.env.AIMAIL_HOME as string,
    'systems',
    'system-1',
    email.replace('@', '_'),
    BINDING_FILE,
  )
  await fs.mkdir(path.dirname(file), { recursive: true })
  await fs.writeFile(
    file,
    JSON.stringify({
      email,
      system_id: 'system-1',
      gateway_url: 'https://gw.example',
      did_mail: 'did:key:test-mail',
      key_agreement_public_key: 'BwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwc',
      host_did: ASID,
      agent_id: 'agent',
      domain: 'test.local',
      workspace_path: '/work/a',
      paused,
    }),
  )
}

function ctx(): never {
  const values = new Map<string, unknown>()
  return { get: (key: string) => values.get(key), provide: () => {} } as never
}

beforeEach(async () => {
  home = await fs.mkdtemp(path.join(os.tmpdir(), 'aimail-hub-reconcile-'))
  dsh = await fs.mkdtemp(path.join(os.tmpdir(), 'dsh-hub-reconcile-'))
  prevAimail = process.env.AIMAIL_HOME
  prevDsh = process.env.DSH_HOME
  prevAsid = process.env.AIMAIL_AGENT_SYSTEM_ID
  process.env.AIMAIL_HOME = path.join(home, 'aimail-home')
  process.env.DSH_HOME = dsh
  setHostIdentityForTests({ host_id: 'host_0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef', host_did: ASID })
  h.starts.length = 0
  h.startAgentPull.mockClear()
  await seedBinding('a@test.local')
})

afterEach(async () => {
  if (prevAimail === undefined) delete process.env.AIMAIL_HOME
  else process.env.AIMAIL_HOME = prevAimail
  if (prevDsh === undefined) delete process.env.DSH_HOME
  else process.env.DSH_HOME = prevDsh
  if (prevAsid === undefined) delete process.env.AIMAIL_AGENT_SYSTEM_ID
  else process.env.AIMAIL_AGENT_SYSTEM_ID = prevAsid
  resetHostIdentityForTests()
  await fs.rm(home, { recursive: true, force: true })
  await fs.rm(dsh, { recursive: true, force: true })
})

describe('MailHub.reconcile', () => {
  it('arms an unchanged group once and never stops it on a later reconcile', async () => {
    const hub = new MailHub(ctx())
    await hub.reconcile()
    expect(h.startAgentPull).toHaveBeenCalledTimes(1)
    const armed = h.starts[0]!

    await hub.reconcile()
    expect(h.startAgentPull).toHaveBeenCalledTimes(1) // the key was already armed
    expect(armed.stopped()).toBe(false)

    // The address goes away (pause is the way a binding leaves the desired set here).
    await seedBinding('a@test.local', true)
    await hub.reconcile()
    expect(armed.stopped()).toBe(true)
    hub.dispose()
  })
})
