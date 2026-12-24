/**
 * H-09 (owner 2026-12-19): one canonical workspace holds one active mailbox binding.
 *
 * OpenClaw binds through the kernel lifecycle, so the second address in an occupied workspace is
 * refused there — before any activation request, leaving the activation code unspent.
 */
import { setHostIdentityForTests } from '../../src/com/host-identity.js'
import { afterEach, beforeEach, describe, expect, it } from 'vitest'
import * as fs from 'node:fs'
import * as http from 'node:http'
import type { AddressInfo } from 'node:net'
import * as os from 'node:os'
import * as path from 'node:path'

import { createMailTools } from '../../src/hosts/openclaw/tools.js'
import { resetHostIdentityForTests, saveAgentConfig } from '../../src/com/index.js'

const ASID = 'z6MkfiFpqVxLZfiCPa5DSisV57fnw8waL9rEWH6skD12aPpv'
const SID = 'system-1'
const FIRST = 'first@test.local'

let temp = ''
let workspace = ''
let gateway = ''
let requests = 0
let server: http.Server
let prevHome: string | undefined
let prevAimail: string | undefined
let prevAsid: string | undefined

beforeEach(async () => {
  temp = fs.mkdtempSync(path.join(os.tmpdir(), 'aimail-workspace-unique-'))
  workspace = path.join(temp, 'workspace')
  fs.mkdirSync(workspace)
  server = http.createServer((_req, res) => {
    requests += 1
    res.writeHead(500, { 'Content-Type': 'application/json' })
    res.end('{"error":"unexpected gateway call"}')
  })
  await new Promise<void>((resolve) => server.listen(0, '127.0.0.1', resolve))
  gateway = `http://127.0.0.1:${(server.address() as AddressInfo).port}`
  prevHome = process.env.HOME
  prevAimail = process.env.AIMAIL_HOME
  prevAsid = process.env.AIMAIL_AGENT_SYSTEM_ID
  process.env.HOME = temp
  process.env.AIMAIL_HOME = path.join(temp, 'aimail')
  setHostIdentityForTests({ host_id: 'host_0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef', host_did: ASID })
  requests = 0
  await saveAgentConfig({
    email: FIRST,
    gateway_url: gateway,
    domain: 'test.local',
    system_id: SID,
    host_did: ASID,
    did_mail: 'did:key:test-mail',
    key_agreement_public_key: 'BwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwc',
    agent_id: 'first',
    workspace_id: 'w',
    workspace_path: workspace,
  } as never, SID)
})

afterEach(async () => {
  if (prevHome === undefined) delete process.env.HOME
  else process.env.HOME = prevHome
  if (prevAimail === undefined) delete process.env.AIMAIL_HOME
  else process.env.AIMAIL_HOME = prevAimail
  if (prevAsid === undefined) delete process.env.AIMAIL_AGENT_SYSTEM_ID
  else process.env.AIMAIL_AGENT_SYSTEM_ID = prevAsid
  resetHostIdentityForTests()
  await new Promise<void>((resolve) => server.close(() => resolve()))
  fs.rmSync(temp, { recursive: true, force: true })
})

describe('openclaw workspace uniqueness (H-09 owner 2026-12-19)', () => {
  it('refuses a second address in one workspace before any gateway call', async () => {
    const tool = createMailTools({ agentId: 'agent' } as never, () => workspace)
      .find((t) => t.name === 'aimail_address')!
    const out = await tool.execute('call-1', {
      action: 'bind',
      email: 'second@test.local',
      code: 'addr-second',
      gateway_url: gateway,
    }) as { details: Record<string, unknown> }
    expect(out.details['success']).toBe(false)
    expect(out.details['error_code']).toBe('WORKSPACE_IN_USE')
    expect(out.details['existing_email']).toBe(FIRST)
    expect(String(out.details['hint'])).toMatch(/NOT consumed/)
    expect(requests).toBe(0)
  })
})
