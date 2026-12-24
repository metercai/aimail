/**
 * The aggregate client MUST carry the anchor claims — on every host, not just the ones that happen
 * to call `buildAgentSystemClient` themselves.
 *
 * L2 defect 1 (2026-11-25): dsh built its own SSE client and dropped `X-Aimail-Anchor`; the gateway
 * answers 403 `anchor_mismatch` for any address with a recorded anchor, so the host pulled ZERO mail
 * and logged nothing. pi and openclaw were on the same broken path (they build through
 * `startSystemPull`) and only escaped because they were not registering an anchor at all.
 *
 * These cases pin the constructor and the resolution that replaced the hand-built clients:
 *   1. `buildAgentSystemClient` sends `X-Aimail-Anchor: email;sha256` for every member;
 *   2. an empty member set sends NO header (nothing to claim);
 *   3. `startSystemPull` resolves the group's members itself when the caller passes none;
 *   4. `startSystemPull` keeps caller-supplied members verbatim.
 */
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import * as fs from 'node:fs'
import * as os from 'node:os'
import * as path from 'node:path'

import {
  buildAgentSystemClient,
  resolveAgentSystemMembers,
} from '../../src/com/agent-system-client.js'
import { startSystemPull } from '../../src/com/system-pull.js'
import { BINDING_FILE } from '../../src/com/contract.js'

const GW = 'https://gw.example'
const ASID = 'z6MkqnoUUJhYJSCpuSmP963Tw9BJRX4ea2BLVU9fYwpSRjPf'
const BINDING_A = '1ca93fb661cba2d5a7e8cccfc261e72411b641880e5b4cd90412966cc5cb3fe4'
const BINDING_B = '6caada64db2e39f5d8248a94535e845c0898d45ad891cfb1b7e2f997f711cc01'

let home = ''
let prevHome: string | undefined
let prevAimail: string | undefined

function reply(status: number, body: unknown): { status: number; text: () => Promise<string> } {
  return { status, text: async () => JSON.stringify(body) }
}

function seedBinding(sid: string, email: string, extra: Record<string, unknown> = {}): void {
  const file = path.join(process.env.AIMAIL_HOME!, 'systems', sid, email.replace('@', '_'), BINDING_FILE)
  fs.mkdirSync(path.dirname(file), { recursive: true })
  fs.writeFileSync(
    file,
    JSON.stringify({
      email,
      system_id: sid,
      gateway_url: GW,
      did_mail: 'did:key:test-mail',
      key_agreement_public_key: 'BwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwc',
      host_did: ASID,
      host_id: 'host_0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef',
      workspace_binding: `/work/${email.split('@')[0]}`.endsWith('/a') ? BINDING_A : BINDING_B,
      workspace_path: `/work/${email.split('@')[0]}`,
      ...extra,
    }),
    'utf-8',
  )
}

beforeEach(() => {
  home = fs.mkdtempSync(path.join(os.tmpdir(), 'aimail-anchor-hdr-'))
  prevHome = process.env.HOME
  prevAimail = process.env.AIMAIL_HOME
  process.env.HOME = home
  process.env.AIMAIL_HOME = path.join(home, 'aimail-home')
})

afterEach(() => {
  if (prevHome === undefined) delete process.env.HOME
  else process.env.HOME = prevHome
  if (prevAimail === undefined) delete process.env.AIMAIL_HOME
  else process.env.AIMAIL_HOME = prevAimail
  fs.rmSync(home, { recursive: true, force: true })
})

describe('the aggregate client carries the anchor claims (§7.1)', () => {
  it('sends email;sha256 for every member', async () => {
    const fetchImpl = vi.fn(async () => reply(200, { status: 'ok', batches: [] }))
    const members = [
      { email: 'a@test.local', workspace_binding: BINDING_A },
      { email: 'b@test.local', workspace_binding: BINDING_B },
    ]
    const client = buildAgentSystemClient(GW, ASID, 'a@test.local', members, { fetchImpl })

    await client.request('POST', '/api/v1/aimail-client/pending', { limit: 5 })

    const [, init] = fetchImpl.mock.calls[0]!
    expect(init.headers['X-Aimail-Client-Id']).toBe(ASID)
    expect(init.headers['X-Aimail-Anchor']).toBe(
      `a@test.local;${BINDING_A},b@test.local;${BINDING_B}`,
    )
  })

  it('omits the header when there is nothing to claim', async () => {
    const fetchImpl = vi.fn(async () => reply(200, { status: 'ok', batches: [] }))
    const client = buildAgentSystemClient(GW, ASID, 'a@test.local', [], { fetchImpl })

    await client.request('POST', '/api/v1/aimail-client/pending', { limit: 5 })

    const [, init] = fetchImpl.mock.calls[0]!
    expect(init.headers['X-Aimail-Client-Id']).toBe(ASID)
    expect(init.headers['X-Aimail-Anchor']).toBeUndefined()
  })

  // SKIP: kernel-side now: the transport these cases drove is inside the pull service

  // SKIP: kernel-side now: the transport these cases drove is inside the pull service
})

// The two skipped cases resolved group members from the binding store and asserted the
// `X-Aimail-Anchor` claim. Both are the kernel's now: members come from
// `aimail-store::binding` and the claim is rendered by the shared workspace-binding helper, with
// the transport sending it (`crates/aimail-transport`). The header format is asserted in
// `crates/aimail-ident` and reaches a host unchanged through `workspaceBindingHeader(...)`.
