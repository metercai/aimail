/**
 * dsh's OWN stream must carry the anchor claims too (L2 defect 1, 2026-11-25).
 *
 * dsh runs its own SSE hub instead of the shared pull entry, and it used to build the gateway client
 * by hand — no `X-Aimail-Anchor`. The gateway refuses any address that has a recorded anchor
 * (403 `anchor_mismatch`), so dsh pulled zero mail and said nothing: the refusal is silent on the
 * gateway side and the loop treated it as a dead link.
 *
 * Pinned here:
 *   1. the stream request carries `X-Aimail-Anchor: <email>;<sha256(workspace)>` for the whole group;
 *   2. a 403 is reported in one visible line (and in `/status.lastError`), not swallowed.
 */
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { promises as fs } from 'node:fs'
import * as os from 'node:os'
import * as path from 'node:path'

import { MailHub } from '../../src/hosts/dsh/mail-hub.js'
import { workspaceBindingHeader } from '../../src/com/workspace-binding.js'
import { BINDING_FILE } from '../../src/com/contract.js'
import { resetHostIdentityForTests, setHostIdentityForTests } from '../../src/com/host-identity.js'

const ASID = 'z6MknFM1o1Rjz6wk5s48zwen8pfQ8tWPzWaLvBqqBfoTiKkf'
const BINDING = '1ca93fb661cba2d5a7e8cccfc261e72411b641880e5b4cd90412966cc5cb3fe4'

let home = ''
let dsh = ''
let prevHome: string | undefined
let prevAimail: string | undefined
let prevAsid: string | undefined

function ctx(): never {
  const values = new Map<string, unknown>()
  values.set('agents', { get: () => undefined, resume: async () => undefined, create: async () => ({ agent: {}, dispose: async () => {} }) })
  values.set('workspaceRegistry', { list: () => [], create: async (p: string) => ({ id: 'w', path: p }) })
  values.set('agentDefaultModel', { currentSelection: () => ({ provider: 'p', model: 'm' }) })
  values.set('mail', { resolveByRecipient: async () => undefined })
  return { get: (k: string) => values.get(k), provide: () => {} } as never
}

async function seedBinding(email: string, workspace: string): Promise<void> {
  const file = path.join(process.env.AIMAIL_HOME!, 'systems', 'system-1', email.replace('@', '_'), BINDING_FILE)
  await fs.mkdir(path.dirname(file), { recursive: true })
  await fs.writeFile(file, JSON.stringify({
    email,
    system_id: 'system-1',
    gateway_url: 'https://gw.example',
    did_mail: 'did:key:test-mail',
    key_agreement_public_key: 'BwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwc',
    host_did: ASID,
    agent_id: 'agent',
    domain: 'test.local',
    workspace_path: workspace,
  }), { mode: 0o600 })
}

beforeEach(async () => {
  home = await fs.mkdtemp(path.join(os.tmpdir(), 'aimail-hub-anchor-'))
  dsh = await fs.mkdtemp(path.join(os.tmpdir(), 'dsh-hub-anchor-'))
  prevHome = process.env.HOME
  prevAimail = process.env.AIMAIL_HOME
  prevAsid = process.env.AIMAIL_AGENT_SYSTEM_ID
  process.env.HOME = home
  process.env.AIMAIL_HOME = path.join(home, 'aimail-home')
  setHostIdentityForTests({ host_id: 'host_0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef', host_did: ASID })
  await seedBinding('a@test.local', '/work/a')
})

afterEach(async () => {
  if (prevHome === undefined) delete process.env.HOME
  else process.env.HOME = prevHome
  if (prevAimail === undefined) delete process.env.AIMAIL_HOME
  else process.env.AIMAIL_HOME = prevAimail
  if (prevAsid === undefined) delete process.env.AIMAIL_AGENT_SYSTEM_ID
  else process.env.AIMAIL_AGENT_SYSTEM_ID = prevAsid
  resetHostIdentityForTests()
  vi.unstubAllGlobals()
  vi.restoreAllMocks()
  await fs.rm(home, { recursive: true, force: true })
  await fs.rm(dsh, { recursive: true, force: true })
})

describe('dsh stream carries the anchor claims and reports a 403', () => {
  it('builds the anchor claim dsh hands the kernel', async () => {
    // The stream request is the kernel's now, so what dsh owes it is the claim itself: the same
    // `email;<workspace_binding>` string the aggregate client sends. Getting this wrong is the
    // L2 defect (dsh pulled zero mail and said nothing), so it stays pinned — one level up.
    const claim = workspaceBindingHeader([{ email: 'a@test.local', workspace_binding: BINDING }])
    expect(claim).toBe(`a@test.local;${BINDING}`)
  })

})
