/**
 * Task 4 contract tests: X-AIMail-Agent header, whitelist `whitelisted`
 * field, contact search `results` + ambiguous semantics.
 * Gateway answers come from a kernel stub (`test/helpers/kernel.ts`), in the REAL response shapes
 * (verified against aimail-gateway src/core/api/http.rs):
 *   - GET /whitelists/check  → {whitelisted, domain_addr, value, direction}
 *   - GET /contacts?name=    → {results: [{address, profile}]}
 *   - GET /contacts/:addr    → {address, profile} (404 if missing)
 */
import { beforeAll, beforeEach, afterAll, describe, it, expect, vi } from 'vitest'
import { promises as fs } from 'node:fs'
import * as os from 'node:os'
import * as path from 'node:path'
import { sendMail, manageContacts, contactProfile, setAgentIdentity } from '../../src/tools/tools.js'
import { GatewayClient } from '../../src/com/gateway.js'
import { stubKernel, type KernelStub } from '../helpers/kernel.js'
import { kernel, setKernelForTests } from '../../src/com/native.js'
import { cleanAddr } from '../../src/com/config.js'

const SYSTEM_ID = 'system-test'
const EMAIL = 'agent1@token.tm'
const FAKE_GATEWAY = 'http://127.0.0.1:9'

let home: string

async function writeConfig(extra: Record<string, unknown> = {}): Promise<void> {
  const cfg = {
    email: EMAIL, gateway_url: FAKE_GATEWAY, domain: 'token.tm',
    system_id: SYSTEM_ID, did_mail: 'did:key:test-mail', key_agreement_public_key: 'BwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwc', session_id: 'session-1',
    manager_address: 'boss@token.tm',
    ...extra,
  }
  const dir = path.join(home, 'systems', SYSTEM_ID, cleanAddr(EMAIL))
  await fs.mkdir(dir, { recursive: true, mode: 0o700 })
  await fs.writeFile(path.join(dir, 'agentmail.json'), JSON.stringify(cfg, null, 2) + '\n', { mode: 0o600 })
}

function stubFetch(routes: Record<string, [number, Record<string, unknown>]>): KernelStub {
  return stubKernel(routes)
}

beforeAll(async () => {
  home = await fs.mkdtemp(path.join(os.tmpdir(), 'aimail-t4-'))
  process.env.AIMAIL_HOME = home
})

beforeEach(async () => {
  await fs.rm(home, { recursive: true, force: true })
  await fs.mkdir(home, { recursive: true })
  process.env.AIMAIL_HOME = home
  await writeConfig()
  setAgentIdentity('dsh/9.9.9')
})

afterAll(async () => {
  await fs.rm(home, { recursive: true, force: true })
  delete process.env.AIMAIL_HOME
})

const ctx = { systemId: SYSTEM_ID, email: EMAIL }

describe('D4: the send carries the host identity', () => {
  // The header itself is the kernel's now (`aimail-tools::send::Envelope`: `X-AIMail-Agent`, never
  // the older `X-Aimail-Agent`), and `sendmail.test.ts` sees it on the wire because a gateway runs in
  // this process. What is left here is that the adapter hands its identity over.
  it('sendMail passes X-AIMail-Agent as an argument to the kernel', async () => {
    const seen: unknown[][] = []
    const real = kernel()
    setKernelForTests({
      ...real,
      toolSendMail: async (...args: unknown[]) => {
        seen.push(args)
        return JSON.stringify({ success: true, message_id: '<m@token.tm>', sender: EMAIL })
      },
    })
    await sendMail(ctx, { to: 'a@x', subject: 'hi', body: 'yo' })
    setKernelForTests(undefined)
    expect(seen[0]![9]).toBe('dsh/9.9.9')  // agentHeader: after baseUrl/identity/mailDir/bindingDir/configured/baseEmail/domain/persona/personaApproved
  })
})

describe('D6: manage_contacts passes its profile to the kernel and returns its answer', () => {
  // The whitelist's behaviour (which query, which status means what, the approval body) moved to
  // `aimail-tools::contacts`, where `contacts.rs` pins all four intents. What is left to test here
  // is the adapter's half: the profile it hands over, and that the kernel's JSON is the tool result.
  it('an unconfigured profile is refused by the kernel, not by a thrown error', async () => {
    const r = await manageContacts({ systemId: SYSTEM_ID }, { action: 'check', address: 'a@x' })
    expect(r).toEqual({ success: false, error: 'aimail not configured for this profile' })
  })

  it('hands the profile, the arguments and `configured` to the kernel', async () => {
    const seen: unknown[][] = []
    const real = kernel()
    setKernelForTests({
      ...real,
      toolManageContacts: async (...args: unknown[]) => {
        seen.push(args)
        return JSON.stringify({ success: true, in_contacts: true, direction: 'from', address: 'a@x' })
      },
    })
    const r = await manageContacts(ctx, {
      action: 'check', address: 'a@x', direction: 'from',
    })
    setKernelForTests(undefined)
    expect(r).toMatchObject({ success: true, in_contacts: true, direction: 'from' })
    expect(seen[0]).toEqual([
      FAKE_GATEWAY, EMAIL, 'boss@token.tm', 'check', 'a@x', 'from', '', true, 30_000,
    ])
  })

  it('the description reaches the approval request', async () => {
    const seen: unknown[][] = []
    const real = kernel()
    setKernelForTests({
      ...real,
      toolManageContacts: async (...args: unknown[]) => {
        seen.push(args)
        return JSON.stringify({ success: true, note: 'Approval request sent to manager (boss@token.tm)' })
      },
    })
    await manageContacts(ctx, { action: 'add', address: 'bob@example.com', description: 'works with us' })
    setKernelForTests(undefined)
    expect(seen[0]![6]).toBe('works with us')
  })
})

describe('D7: contact_profile name search reads `results` + ambiguous', () => {
  it('single match → address + profile', async () => {
    const { restore } = stubFetch({
      '/api/v1/contacts?': [200, {
        results: [{ address: 'alice@x', profile: 'Alice — engineering lead' }],
      }],
    })
    const r = await contactProfile(ctx, { name: 'Alice' })
    restore()
    expect(r.success).toBe(true)
    expect(r.address).toBe('alice@x')
    expect(r.profile).toBe('Alice — engineering lead')
  })

  it('multiple matches → ambiguous + candidates', async () => {
    const { restore } = stubFetch({
      '/api/v1/contacts?': [200, {
        results: [
          { address: 'a1@x', profile: 'p1' },
          { address: 'a2@x', profile: 'p2' },
        ],
      }],
    })
    const r = await contactProfile(ctx, { name: 'Alice' })
    restore()
    expect(r.success).toBe(true)
    expect(r.ambiguous).toBe(true)
    expect(r.candidates).toEqual(['a1@x', 'a2@x'])
  })

  it('no match → profile null + searched_name', async () => {
    const { restore } = stubFetch({
      '/api/v1/contacts?': [200, { results: [] }],
    })
    const r = await contactProfile(ctx, { name: 'Nobody' })
    restore()
    expect(r.success).toBe(true)
    expect(r.profile).toBeNull()
    expect(r.searched_name).toBe('Nobody')
  })

  it('address lookup 404 → profile null (not an error)', async () => {
    const { restore } = stubFetch({
      '/api/v1/contacts/': [404, { error: 'contact not found' }],
    })
    const r = await contactProfile(ctx, { address: 'ghost@x' })
    restore()
    expect(r.success).toBe(true)
    expect(r.profile).toBeNull()
  })

  it('address lookup 200 → profile value', async () => {
    const { restore } = stubFetch({
      '/api/v1/contacts/': [200, { address: 'bob@x', profile: 'Bob — ops' }],
    })
    const r = await contactProfile(ctx, { address: 'bob@x' })
    restore()
    expect(r.success).toBe(true)
    expect(r.address).toBe('bob@x')
    expect(r.profile).toBe('Bob — ops')
  })
})

describe('B1: getContactProfiles batch endpoint', () => {
  const client = new GatewayClient(FAKE_GATEWAY, 30_000)

  it('sends comma-joined addresses; maps the real gateway response shapes', async () => {
    const { calls, restore } = stubFetch({
      '/api/v1/contacts?': [200, {
        my_profile: { address: EMAIL, profile: 'Agent One — persona' },
        sender_profile: { 'a@x': 'A — sender' },
        recipients_profile: { 'b@x': 'B — recipient' },
        results: [],
      }],
    })
    const p = await client.getContactProfiles(['a@x', 'b@x'])
    restore()
    expect(p.my_profile).toEqual({ address: EMAIL, profile: 'Agent One — persona' })
    expect(p.sender_profile).toEqual({ 'a@x': 'A — sender' })
    expect(p.recipients_profile).toEqual({ 'b@x': 'B — recipient' })
    const call = calls.find(c => c.url.includes('/api/v1/contacts?'))
    expect(call?.url).toContain('addresses=a%40x%2Cb%40x')
  })

  it('empty address list → empty shapes, no request', async () => {
    const { calls, restore } = stubFetch({})
    const p = await client.getContactProfiles(['   ', '', '  '])
    restore()
    expect(p).toEqual({ my_profile: null, sender_profile: {}, recipients_profile: {} })
    expect(calls.length).toBe(0)
  })

  it('non-200 → empty shapes (caller treats as no profiles available)', async () => {
    const { restore } = stubFetch({
      '/api/v1/contacts?': [500, { error: 'internal' }],
    })
    const p = await client.getContactProfiles(['a@x'])
    restore()
    expect(p).toEqual({ my_profile: null, sender_profile: {}, recipients_profile: {} })
  })

  it('null my_profile → null (no approved persona yet)', async () => {
    const { restore } = stubFetch({
      '/api/v1/contacts?': [200, {
        my_profile: null,
        sender_profile: {},
        recipients_profile: {},
        results: [],
      }],
    })
    const p = await client.getContactProfiles(['a@x'])
    restore()
    expect(p.my_profile).toBeNull()
  })
})
