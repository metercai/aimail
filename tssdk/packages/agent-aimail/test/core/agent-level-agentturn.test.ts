/**
 * startAgentLevel's default chain: the SDK runs the shared inbound pipeline and
 * hands the ENRICHED payload to the host's agent turn; frames the pipeline
 * consumes (ping/pong → null) never reach the turn.
 */
import { describe, it, expect, vi, beforeEach, afterEach } from 'vitest'
import { scripted } from '../helpers/scripted.js'
import { promises as fs } from 'node:fs'
import * as os from 'node:os'
import * as path from 'node:path'

const processInboundMail = vi.fn()
vi.mock('../../src/com/preprocess.js', () => ({
  processInboundMail: (...args: unknown[]) => processInboundMail(...args),
}))

import { BINDING_FILE } from '../../src/com/contract.js'
import { HOST_ID, WORKSPACE_BINDING } from '../helpers/anchor.js'
import { startAgentLevel } from '../../src/tools/agent-level.js'
import { resetHostIdentityForTests, setHostIdentityForTests } from '../../src/com/host-identity.js'

let tmp: string
let prevHome: string | undefined

beforeEach(async () => {
  tmp = await fs.mkdtemp(path.join(os.tmpdir(), 'agent-turn-'))
  prevHome = process.env.AIMAIL_HOME
  process.env.AIMAIL_HOME = path.join(tmp, 'aimail')
  setHostIdentityForTests({ host_id: 'host_0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef', host_did: 'z6MkrfbjRa6dnouruUQ1mKgFnFtTNpntjPHcy22diwpfRqwJ' })
  const dir = path.join(process.env.AIMAIL_HOME, 'systems', 'shared_addr_t', 'a_t.local')
  await fs.mkdir(dir, { recursive: true })
  await fs.writeFile(
    path.join(dir, BINDING_FILE),
    JSON.stringify({ agent_id: 'a', system_id: 'shared_addr_t', email: 'a@t.local',
      gateway_url: 'http://127.0.0.1:1', did_mail: 'did:key:test-mail', key_agreement_public_key: 'BwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwc', domain: 't.local',
      host_did: 'z6MkrfbjRa6dnouruUQ1mKgFnFtTNpntjPHcy22diwpfRqwJ', workspace_path: '/work/t',
      host_id: HOST_ID, workspace_binding: WORKSPACE_BINDING, mapping_version: 1,
      binding_source: 'activate-address-code', activated_at: '2026-11-25T10:00:00.000Z' }),
  )
  processInboundMail.mockReset()
})

afterEach(async () => {
  delete process.env.AIMAIL_AGENT_SYSTEM_ID
  resetHostIdentityForTests()
  if (prevHome === undefined) delete process.env.AIMAIL_HOME
  else process.env.AIMAIL_HOME = prevHome
  await fs.rm(tmp, { recursive: true, force: true })
})

/** One delivery on the first round, then an empty queue. */
function fakeClient() {
  let round = 0
  return {
    // Aggregate transport surface: no stream in this fake ⇒ the loop long-polls.
    baseUrl: 'http://127.0.0.1:1',
    streamPath: '/api/v1/aimail-client/pending/stream',
    pendingPath: '/api/v1/aimail-client/pending',
    ackPath: '/api/v1/aimail-client/pending/ack',
    streamRound: async () => 'drop',
    streamProbe: async () => false,
    request: async (method: string, path: string, body?: Record<string, unknown>) => {
      if (path === '/api/v1/aimail-client/pending') {
        round += 1
        if (round > 1) return { status: 200, batches: [] }
        return {
          status: 200,
          batches: [{
            body: { subject: 's' },
            deliveries: [{ id: 1, email: 'a@t.local', headers: { h: '1' } }],
          }],
        }
      }
      if (path === '/api/v1/aimail-client/pending/ack') {
        return { status: 200, acked: (body?.ids as number[] | undefined)?.length ?? 0 }
      }
      return { status: 404, error: 'unexpected ' + method + ' ' + path }
    },
  }
}

async function waitFor(pred: () => boolean, timeoutMs = 2000): Promise<void> {
  const end = Date.now() + timeoutMs
  while (Date.now() < end && !pred()) await new Promise((r) => setTimeout(r, 10))
}

describe('startAgentLevel default inbound chain', () => {
  it('hands the preprocessed envelope to the agent turn', async () => {
    const turns: Array<Record<string, unknown>> = []
    const rt = await startAgentLevel({
      onAgent: (enriched) => { turns.push(enriched as Record<string, unknown>) },
      log: () => {},
      env: { AIMAIL_PULL_MODE: 'poll' },
      serviceFor: () => scripted([{
        kind: 'mail',
        deliveries: [{ id: 1, email: 'a@t.local', headers: { h: '1' }, body: { message_id: 'm-1', subject: 's' } }],
      }]),
    })
    await waitFor(() => turns.length > 0)
    // The chain ran in the kernel: the SDK must not re-run `processInboundMail` on what it receives.
    expect(processInboundMail).not.toHaveBeenCalled()
    expect(turns[0]?.subject).toBe('s')
    expect(rt.handles).toHaveLength(1)
    for (const h of rt.handles) h.stop()
  })

  it('never calls the agent turn when the host declines the delivery', async () => {
    let called = 0
    const rt = await startAgentLevel({
      onAgent: () => { called += 1 },
      onEmail: async () => ({ status: 'skip' as const, reason: 'unknown' as const }),
      log: () => {},
      env: { AIMAIL_PULL_MODE: 'poll' },
      serviceFor: () => scripted([{
        kind: 'mail',
        deliveries: [{ id: 2, email: 'a@t.local', headers: {}, body: { subject: 's' } }],
      }]),
    })
    await new Promise((r) => setTimeout(r, 200))
    expect(called).toBe(0)
    for (const h of rt.handles) h.stop()
  })
})
