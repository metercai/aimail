/**
 * H-06 TS side: the attachment allow-list passed to the kernel is the bound workspace only (or the
 * process cwd when the binding has none). `AIMAIL_HOME` must never be a workspace root, because it
 * contains the local key material.
 */
import { afterEach, beforeEach, describe, expect, it } from 'vitest'
import { promises as fs } from 'node:fs'
import * as os from 'node:os'
import * as path from 'node:path'

import { sendMail, setAgentIdentity } from '../../src/tools/tools.js'
import { saveAgentConfig } from '../../src/com/index.js'
import { kernel, setKernelForTests } from '../../src/com/native.js'

const SID = 'sys-1'
const EMAIL = 'sender@test.local'
let home = ''
let workspace = ''
let prevHome: string | undefined
let calls: unknown[][] = []

beforeEach(async () => {
  home = await fs.mkdtemp(path.join(os.tmpdir(), 'aimail-roots-'))
  workspace = await fs.mkdtemp(path.join(os.tmpdir(), 'aimail-roots-ws-'))
  prevHome = process.env.AIMAIL_HOME
  process.env.AIMAIL_HOME = path.join(home, 'aimail-home')
  setAgentIdentity('dsh/1.0')
  calls = []
  const real = kernel()
  setKernelForTests({
    ...real,
    toolSendMail: async (...args: unknown[]) => {
      calls.push(args)
      return JSON.stringify({ success: true, message_id: '<m@test.local>', sender: EMAIL })
    },
  })
  await saveAgentConfig({
    email: EMAIL,
    gateway_url: 'https://gw.example',
    domain: 'test.local',
    system_id: SID,
    did_mail: 'did:key:test-mail',
    key_agreement_public_key: 'BwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwc',
    agent_id: 'sender',
    workspace_path: workspace,
  }, SID)
})

afterEach(async () => {
  setKernelForTests(undefined)
  if (prevHome === undefined) delete process.env.AIMAIL_HOME
  else process.env.AIMAIL_HOME = prevHome
  await fs.rm(home, { recursive: true, force: true })
  await fs.rm(workspace, { recursive: true, force: true })
})

describe('send_mail workspace roots (H-06)', () => {
  it('passes only the bound workspace to the kernel, never AIMAIL_HOME', async () => {
    await sendMail({ systemId: SID, email: EMAIL }, {
      to: 'a@x', subject: 's', body: 'b', attachments: ['secret.txt'],
    })
    expect(calls.length).toBe(1)
    const roots = JSON.parse(String(calls[0]![16])) as string[]
    expect(roots).toEqual([workspace])
    expect(roots).not.toContain(process.env.AIMAIL_HOME)
  })

  it('falls back to process.cwd() when the binding has no workspace', async () => {
    await saveAgentConfig({
      email: EMAIL,
      gateway_url: 'https://gw.example',
      domain: 'test.local',
      system_id: SID,
      did_mail: 'did:key:test-mail',
      key_agreement_public_key: 'BwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwc',
      agent_id: 'sender',
    }, SID)
    await sendMail({ systemId: SID, email: EMAIL }, {
      to: 'a@x', subject: 's', body: 'b', attachments: ['secret.txt'],
    })
    const roots = JSON.parse(String(calls[0]![16])) as string[]
    expect(roots).toEqual([process.cwd()])
    expect(roots).not.toContain(process.env.AIMAIL_HOME)
  })
})
