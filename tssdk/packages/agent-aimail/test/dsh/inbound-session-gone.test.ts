/**
 * dsh delivery core, on the kernel's route (§9 / §9.3 / C17).
 *
 * What these tests cover has narrowed on purpose. The *choice* — direct reply vs thread vs fresh, and
 * C16's anchor refusal — is the kernel's now (`aimail-transport::service::LocalRouter`,
 * `aimail-route`), pinned by the Rust tests and the `S7-route-e1` evidence. What is left here is the
 * half only a host can do, and it is the half that used to break:
 *
 *  * place the mail in the session the kernel named (`resolution: direct | followup`);
 *  * allocate one when the kernel said `new` / `anchor-moved`;
 *  * and answer the one question the kernel cannot: **is that session still there**. The delivery
 *    attempt is the probe — live ⇒ followup, cold-but-resumable ⇒ resume, unresumable ⇒ a fresh
 *    session plus the `session-gone` record §9.3 wants.
 */
import { afterEach, beforeEach, describe, expect, it } from 'vitest'
import { promises as fs } from 'node:fs'
import * as os from 'node:os'
import * as path from 'node:path'

import { deliverInbound, deliverPulled, type KernelDelivery } from '../../src/hosts/dsh/inbound.js'
import { saveAgentConfig } from '../../src/com/config.js'
import { readLocalMeta, stampSessionMeta } from '../../src/com/meta.js'
import { aimailLogPath } from '../../src/com/log.js'
import type { AgentConfig, InboundPayload } from '../../src/com/index.js'

const SID = 'system-dsh-s7'
const EMAIL = 'agent@dsh.local'
const ROOT = '<inbound-s7@remote>'
const PARENT = '<our-outbound@local>'

let home: string
let prevHome: string | undefined

beforeEach(async () => {
  home = await fs.mkdtemp(path.join(os.tmpdir(), 'aimail-dsh-s7-'))
  prevHome = process.env.AIMAIL_HOME
  process.env.AIMAIL_HOME = home
  await saveAgentConfig(
    {
      email: EMAIL,
      gateway_url: 'http://127.0.0.1:1',
      domain: 'dsh.local',
      system_id: SID,
      host_did: 'z6MkgQB86vLpropjvzbjDknebJTW76GWSXWqCDLqthYfy1Lf',
      did_mail: 'did:key:test-mail',
      key_agreement_public_key: 'BwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwc',
      agent_id: 'agent',
    } as AgentConfig,
    SID,
  )
})

afterEach(async () => {
  if (prevHome === undefined) delete process.env.AIMAIL_HOME
  else process.env.AIMAIL_HOME = prevHome
  await fs.rm(home, { recursive: true, force: true })
})

type Agents = {
  get: (id: unknown) => unknown
  resume: (opts: unknown) => Promise<unknown>
  create: (opts: { sessionId: string }) => Promise<unknown>
}

function agent(followUps: string[]) {
  return {
    followup: (m: unknown) => {
      followUps.push(String(m).slice(0, 120))
    },
    whenIdle: async () => undefined,
  }
}

function ctxWith(agents: Agents) {
  return { get: (k: string) => (k === 'agents' ? agents : undefined) } as never
}

const target = { cfg: { system_id: SID, email: EMAIL } as AgentConfig, agentAddr: EMAIL }

const mail: InboundPayload = {
  message_id: ROOT,
  from: 'owner@remote.local',
  to: EMAIL,
  subject: 're: change request',
  body: 'approved',
}

/** The kernel's answer for one delivery: the payload it preprocessed plus the route it decided. */
function delivery(over: Partial<KernelDelivery> = {}): KernelDelivery {
  return {
    payload: mail,
    sessionId: '',
    resolution: 'new',
    threadRoot: ROOT,
    deliveryId: 1,
    email: EMAIL,
    ...over,
  }
}

async function readLog(): Promise<string> {
  return await fs.readFile(aimailLogPath(EMAIL), 'utf-8')
}

describe('deliverInbound — placing the mail in the session the kernel named', () => {
  it('a recorded session that no longer resumes gets a fresh one, stays acked, and names the redirect', async () => {
    const created: string[] = []
    const followUps: string[] = []
    const agents: Agents = {
      get: () => undefined, // not live in this process
      resume: async () => {
        throw new Error('no such session')
      },
      create: async ({ sessionId }) => {
        created.push(sessionId)
        return { agent: agent(followUps), dispose: async () => undefined }
      },
    }

    const out = await deliverInbound(ctxWith(agents), target, delivery({ sessionId: 'sess-old', resolution: 'followup' }))

    expect(out.ok).toBe(true)
    expect(created).toHaveLength(1)
    expect(created[0]).not.toBe('sess-old')
    expect(out.status).toBe('session_gone_redirected')
    expect(out.detail).toContain('session-gone')
    expect(out.detail).toContain('sess-old')
    expect(followUps).toHaveLength(1)
    // §9.4: the thread pointer moves to the session that actually took the mail.
    expect((await readLocalMeta(EMAIL, ROOT))?.session_id).toBe(created[0])
    // QA T2-4: the downgrade is readable from the dispatch log the s7 driver greps.
    const log = await readLog()
    expect(log).toContain('"reason":"session-gone"')
    expect(log).toContain('session_gone_redirected')
  })

  it('a resumable session is resumed — no new session, no redirect marker', async () => {
    const created: string[] = []
    const followUps: string[] = []
    const agents: Agents = {
      get: () => undefined,
      resume: async () => ({ agent: agent(followUps) }),
      create: async ({ sessionId }) => {
        created.push(sessionId)
        return { agent: agent(followUps), dispose: async () => undefined }
      },
    }

    const out = await deliverInbound(ctxWith(agents), target, delivery({ sessionId: 'sess-cold', resolution: 'followup' }))

    expect(out).toMatchObject({ ok: true, status: 'resumed' })
    expect(created).toHaveLength(0)
    expect(followUps).toHaveLength(1)
  })

  it('a live session is used directly (no resume round-trip)', async () => {
    const followUps: string[] = []
    const used: string[] = []
    const agents: Agents = {
      get: (id) => {
        used.push(String(id))
        return agent(followUps)
      },
      resume: async () => {
        throw new Error('must not resume a live session')
      },
      create: async ({ sessionId }) => {
        used.push(`created:${sessionId}`)
        return { agent: agent(followUps), dispose: async () => undefined }
      },
    }

    const out = await deliverInbound(ctxWith(agents), target, delivery({ sessionId: 'sess-live', resolution: 'direct' }))

    expect(out).toMatchObject({ ok: true, status: 'delivered' })
    expect(used).toEqual(['sess-live'])
  })

  it('a new thread opens a fresh session and pins the thread to it', async () => {
    const created: string[] = []
    const agents: Agents = {
      get: () => undefined,
      resume: async () => {
        throw new Error('not needed')
      },
      create: async ({ sessionId }) => {
        created.push(sessionId)
        return { agent: agent([]), dispose: async () => undefined }
      },
    }

    const out = await deliverInbound(ctxWith(agents), target, delivery({ threadRoot: '<brand-new@remote>', payload: { ...mail, message_id: '<brand-new@remote>' } }))

    expect(out).toMatchObject({ ok: true, status: 'delivered' })
    expect(created).toHaveLength(1)
    expect((await readLocalMeta(EMAIL, '<brand-new@remote>'))?.session_id).toBe(created[0])
  })

  it('the payload the kernel preprocessed is what the session receives', async () => {
    const received: string[] = []
    const agents: Agents = {
      get: () => ({
        followup: (m: unknown) => {
          const content = (m as { content?: Array<{ text?: string }> }).content
          received.push(String(content?.[0]?.text ?? ''))
        },
        whenIdle: async () => undefined,
      }),
      resume: async () => {
        throw new Error('not needed')
      },
      create: async () => {
        throw new Error('not needed')
      },
    }
    const payload = {
      ...mail,
      my_profile: 'reviewer',
      direct_message: true,
      _role_prompt: 'You are the reviewer.',
    }
    await deliverInbound(ctxWith(agents), target, delivery({ payload, sessionId: 'sess-live', resolution: 'followup' }))
    const sent = JSON.parse(received[0] ?? '{}') as Record<string, unknown>
    expect(sent.my_profile).toBe('reviewer')
    expect(sent._role_prompt).toBe('You are the reviewer.')
    expect(sent.direct_message).toBe(true)
    // The host adds only the placement target; it derives nothing.
    expect(sent.to).toBe(EMAIL)
  })
})

describe('deliverInbound — refusal must not look like delivery (T2-6)', () => {
  it('a host that cannot create the session reports ok:false so the pull loop keeps the mail pending', async () => {
    const agents: Agents = {
      get: () => undefined,
      resume: async () => {
        throw new Error('not needed')
      },
      create: async () => {
        throw new Error('dsh refused to create a session')
      },
    }

    const out = await deliverInbound(ctxWith(agents), target, delivery({ threadRoot: '<cannot-create@remote>' }))

    // ok:false ⇒ the caller (pull loop / push handler) must NOT ack: the mail stays pending instead of
    // disappearing into a session that was never created.
    expect(out.ok).toBe(false)
    expect(out.status).toBe('session_create_failed')
    expect(out.detail).toContain('refused to create')
  })
})

describe('deliverPulled — the callback the hub calls for every step', () => {
  it('writes an event:"dispatch" line with reason when a pulled mail is redirected', async () => {
    const created: string[] = []
    const agents: Agents = {
      get: () => undefined,
      resume: async () => {
        throw new Error('no such session')
      },
      create: async ({ sessionId }) => {
        created.push(sessionId)
        return { agent: agent([]), dispose: async () => undefined }
      },
    }

    const out = await deliverPulled(
      ctxWith(agents),
      target,
      delivery({ sessionId: 'sess-gone', resolution: 'followup', deliveryId: 77 }),
    )

    expect(out).toMatchObject({ ok: true, status: 'session_gone_redirected' })
    expect(created).toHaveLength(1)
    const log = await readLog()
    expect(log).toContain('"event":"dispatch"')
    expect(log).toContain('"reason":"session-gone"')
  })

  it('throws when the mail did not land, because a normal return is an ack', async () => {
    const agents: Agents = {
      get: () => undefined,
      resume: async () => {
        throw new Error('no such session')
      },
      create: async () => {
        throw new Error('refused')
      },
    }
    await expect(deliverPulled(ctxWith(agents), target, delivery({ deliveryId: 9 }))).rejects.toThrow(
      /did not deliver/,
    )
  })
})

describe('§16 C16 — the kernel already refused the foreign anchor; the host records it', () => {
  it('an anchor-moved delivery gets a fresh session and a dispatch line that names it', async () => {
    const created: string[] = []
    const followUps: string[] = []
    const agents: Agents = {
      get: () => undefined,
      resume: async () => {
        throw new Error('not needed')
      },
      create: async ({ sessionId }) => {
        created.push(sessionId)
        return { agent: agent(followUps), dispose: async () => undefined }
      },
    }

    const out = await deliverInbound(
      ctxWith(agents),
      { cfg: { system_id: SID, email: EMAIL, workspace_path: '/work/current' } as AgentConfig, agentAddr: EMAIL },
      delivery({ resolution: 'anchor-moved', sessionId: 'sess-fresh-from-kernel' }),
    )

    expect(out.ok).toBe(true)
    // The kernel names the fresh session; the host must not invent a second one when it has one.
    expect(created).toEqual(['sess-fresh-from-kernel'])
    expect(followUps).toHaveLength(1)
    const log = await readLog()
    expect(log).toContain('"anchor":"anchor-moved"')
  })
})

describe('the thread pointer is our bookkeeping, not a delivery receipt', () => {
  it('a direct delivery stamps the thread with the session that took it', async () => {
    const agents: Agents = {
      get: () => agent([]),
      resume: async () => {
        throw new Error('not needed')
      },
      create: async () => {
        throw new Error('not needed')
      },
    }
    await stampSessionMeta(EMAIL, PARENT, { sessionId: 'sess-parent' })
    await deliverInbound(ctxWith(agents), target, delivery({ sessionId: 'sess-parent', resolution: 'direct' }))
    expect((await readLocalMeta(EMAIL, ROOT))?.session_id).toBe('sess-parent')
  })
})
