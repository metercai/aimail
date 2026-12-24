/**
 * Hot-add: the runtime starts with zero bindings (the normal state before
 * activation) and starts polling the mailbox the moment the binding is
 * persisted — no host restart, no second reload.
 */
import { describe, it, expect, vi, beforeEach, afterEach } from 'vitest'
import { promises as fs } from 'node:fs'
import * as os from 'node:os'
import * as path from 'node:path'

const processInboundMail = vi.fn(async () => null)
vi.mock('../../src/com/preprocess.js', () => ({
  processInboundMail: (...args: unknown[]) => processInboundMail(...args),
}))

import { fireBindingCreated } from '../../src/com/binding-hooks.js'
import { saveAgentConfig } from '../../src/com/config.js'
import { startAgentLevel } from '../../src/tools/agent-level.js'
import { resetHostIdentityForTests, setHostIdentityForTests } from '../../src/com/host-identity.js'
import type { AgentConfig } from '../../src/com/types.js'
import { HOST_ID, WORKSPACE_BINDING } from '../helpers/anchor.js'

let tmp: string
let prevHome: string | undefined

beforeEach(async () => {
  tmp = await fs.mkdtemp(path.join(os.tmpdir(), 'agent-hotadd-'))
  prevHome = process.env.AIMAIL_HOME
  process.env.AIMAIL_HOME = path.join(tmp, 'aimail')
  setHostIdentityForTests({ host_id: 'host_0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef', host_did: 'z6MkrfbjRa6dnouruUQ1mKgFnFtTNpntjPHcy22diwpfRqwJ' })
  await fs.mkdir(process.env.AIMAIL_HOME, { recursive: true })
})

afterEach(async () => {
  delete process.env.AIMAIL_AGENT_SYSTEM_ID
  resetHostIdentityForTests()
  if (prevHome === undefined) delete process.env.AIMAIL_HOME
  else process.env.AIMAIL_HOME = prevHome
  await fs.rm(tmp, { recursive: true, force: true })
})

/** A client whose loop parks until aborted (we only care about lifecycle). */
function idleClient() {
  return {
    started: 0,
    request: async (method: string, p: string) => {
      if (p === '/api/v1/aimail-client/pending') return { status: 200, batches: [] }
      if (p === '/api/v1/aimail-client/pending/ack') return { status: 200, acked: 0 }
      return { status: 200 }
    },
    // startPolling() in address-code.ts uses this shape check
    get startedCount() {
      return this.started
    },
  }
}

const cfg = {
  agent_id: 'hotadd',
  system_id: 'shared_addr_hot',
  email: 'hotadd@h.local',
  gateway_url: 'http://127.0.0.1:1',
  did_mail: 'did:key:test-mail',
  key_agreement_public_key: 'BwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwc',
  domain: 'h.local',
  // V2: only an HostDID group is armable now (per-address pull retired).
  host_did: 'z6MkrfbjRa6dnouruUQ1mKgFnFtTNpntjPHcy22diwpfRqwJ',
  workspace_path: '/work/hot',
  host_id: HOST_ID,
  workspace_binding: WORKSPACE_BINDING,
  mapping_version: 1,
  binding_source: 'activate-address-code',
  activated_at: '2026-11-25T10:00:00.000Z',
} as unknown as AgentConfig

describe('agent-level hot-add', () => {
  it('starts with no binding and polls the one that activation persists', async () => {
    const client = idleClient()
    const rt = await startAgentLevel({
      onAgent: () => undefined,
      clientFor: () => client as never,
      log: () => undefined,
    })

    expect(rt.handles).toEqual([])

    // The re-arm scans the DISK, so the activation's persistence step comes first.
    await saveAgentConfig(cfg, cfg.system_id)
    await fireBindingCreated(cfg)
    expect(rt.handles.length).toBe(1)
    expect(rt.handles[0]?.email).toBe('agent:z6MkrfbjRa6dnouruUQ1mKgFnFtTNpntjPHcy22diwpfRqwJ')

    // idempotent: the same binding must not start a second loop
    await fireBindingCreated(cfg)
    expect(rt.handles.length).toBe(1)

    rt.stop()
    expect(rt.handles).toEqual([])
  })
})
