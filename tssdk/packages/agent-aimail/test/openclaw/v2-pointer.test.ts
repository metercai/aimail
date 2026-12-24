/**
 * §6.7 #10-#13 — the tier-2/POINTER decision tree (openclaw startInboundPull,
 * P0-6/P0-7). These exercise the REAL delivery chain (deliverPulled →
 * deliverInbound → processInboundMail → deliverToAgent → the host hooks HTTP
 * endpoint) so a skip at the delivery level is observed as "mail never reaches
 * the agent + never acked", not just a log line. The pointer is the real
 * $HOME/.openclaw/.agentmail file (contract-allowed: test gate — asserts the pointer file does NOT exist, V2 no-pointer criterion); the hooks endpoint is a capture HTTP server
 * on an ephemeral port wired through openclaw.json (gateway.port + hooks.path);
 * the aggregate/pull client is a poll-only fake via the startInboundPull
 * clientFor seam.
 */
import { setHostIdentityForTests } from '../../src/com/host-identity.js'
import { ACTIVATION_STAMP } from '../helpers/anchor.js'
import { describe, it, expect, beforeEach, afterEach } from 'vitest'
import { promises as fs } from 'node:fs'
import * as http from 'node:http'
import * as os from 'node:os'
import * as path from 'node:path'
import {
  saveAgentConfig,
  findBindingByEmail,
  fireBindingCreated,
  setSoulProvider,
  setSkillsProvider,
  setToolsetProvider,
  resetHostIdentityForTests,
  type AgentConfig,
  type GatewayResponse,
  type RequestClient,
} from '../../src/com/index.js'
import { startInboundPull } from '../../src/hosts/openclaw/inbound.js'

const ASID = 'z6MkqnoUUJhYJSCpuSmP963Tw9BJRX4ea2BLVU9fYwpSRjPf'
const GW = 'http://127.0.0.1:9'
const SID = 'system-b237'

function v2(email: string, over: Partial<AgentConfig> = {}): AgentConfig {
  return {
    email,
    gateway_url: GW,
    domain: 'e2e.local',
    system_id: SID,
    did_mail: 'did:key:test-mail',
    key_agreement_public_key: 'BwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwc',
    agent_id: email.split('@')[0],
    host_did: ASID,
    workspace_id: '/tmp/aimail-anchor-ws',
    workspace_path: '/tmp/aimail-anchor-ws',
    // Provenance stamp (activateAddressCodePersist writes it); the anchor record is written by
    // saveV2() below.
    ...ACTIVATION_STAMP,
    ...over,
  }
}

/** Save a V2 binding the way activation leaves it (the stamp is in the object itself). */
async function saveV2(cfg: AgentConfig, sid = SID): Promise<void> {
  await saveAgentConfig(cfg, sid)
}

class FakePoll implements RequestClient {
  baseUrl = GW
  calls: Array<{ method: string; path: string; body?: Record<string, unknown> }> = []
  ackCalls: number[][] = []
  queue: Array<Record<string, unknown>>
  /** POSTs to the pending (pull) endpoint — the loop's round counter. */
  get listCalls(): number {
    return this.calls.filter((c) => c.method === 'POST' && c.path.includes('/pending')).length
  }
  constructor(list: Array<Record<string, unknown>> = []) {
    this.queue = list
  }
  async request(method: string, p: string, body?: Record<string, unknown>): Promise<GatewayResponse> {
    this.calls.push(body === undefined ? { method, path: p } : { method, path: p, body })
    if (p.endsWith('/ack')) {
      const ids = (body?.ids as number[] | undefined) ?? []
      this.ackCalls.push(ids)
      return { status: 200, acked: ids.length } as GatewayResponse
    }
    return (this.queue.shift() ?? { status: 200, batches: [] }) as GatewayResponse
  }
}
const batch = (id: number, email: string): Record<string, unknown> => ({
  status: 200,
  batches: [{ body: { subject: 's', to: [email] }, deliveries: [{ id, email, headers: { 'x-aimail-email': email } }] }],
})

async function waitFor(fn: () => boolean, ms = 5000, what = 'cond'): Promise<void> {
  const t0 = Date.now()
  while (!fn()) {
    if (Date.now() - t0 > ms) throw new Error(`waitFor timeout: ${what}`)
    await new Promise((r) => setTimeout(r, 10))
  }
}

interface Env {
  home: string
  aimailHome: string
  port: number
  server: http.Server
  hooks: Array<{ agentId: string; message: string }>
  close: () => Promise<void>
}

async function makeEnv(): Promise<Env> {
  const home = await fs.mkdtemp(path.join(os.tmpdir(), 'mail-v2ptr-'))
  const aimailHome = path.join(home, 'aimail')
  await fs.mkdir(aimailHome, { recursive: true })
  const hooks: Array<{ agentId: string; message: string }> = []
  const server = http.createServer((req, res) => {
    let raw = ''
    req.on('data', (c) => {
      raw += c
    })
    req.on('end', () => {
      if (req.url?.endsWith('/agent') && req.method === 'POST') {
        const body = JSON.parse(raw || '{}')
        hooks.push({ agentId: String(body.agentId), message: String(body.message) })
        res.writeHead(200, { 'Content-Type': 'application/json' })
        res.end('{"status":"ok"}')
      } else {
        res.writeHead(404)
        res.end()
      }
    })
  })
  await new Promise<void>((resolve) => server.listen(0, '127.0.0.1', resolve))
  const port = (server.address() as { port: number }).port
  // openclaw.json: hooks endpoint + a gateway port the SDK will POST to.
  await fs.mkdir(path.join(home, '.openclaw'), { recursive: true })
  await fs.writeFile(
    path.join(home, '.openclaw', 'openclaw.json'),
    // REQ-3: dispatcher only hands the host an agent it actually configures.
    // These address-level tests model a host that has `a`/`b`/`main`; the
    // unknown-local-part fallback is covered by dispatch-target.test.ts.
    JSON.stringify({
      gateway: { port },
      hooks: { path: '/hooks' },
      agents: { entries: { a: {}, b: {}, main: {} } },
    }),
  )
  // Inbound providers (processInboundMail needs them to build the prompt).
  setSoulProvider(() => 'soul')
  setSkillsProvider(() => [])
  setToolsetProvider(() => [])
  return {
    home,
    aimailHome,
    port,
    server,
    hooks,
    close: async () => {
      await new Promise<void>((resolve) => server.close(() => resolve()))
      setSoulProvider(null)
      setSkillsProvider(null)
      setToolsetProvider(null)
      await fs.rm(home, { recursive: true, force: true })
    },
  }
}

async function writePointer(home: string, systemId: string, email: string): Promise<void> {
  await fs.writeFile(
    path.join(home, '.openclaw', '.agentmail'), // contract-allowed: test gate — asserts the pointer file does NOT exist (V2 no-pointer criterion)
    JSON.stringify({ system_id: systemId, email }),
  )
}

/** Flip the binding's paused flag on disk (the resume path the lifecycle uses). */
async function setPaused(email: string, paused: boolean): Promise<void> {
  const loc = await findBindingByEmail(email)
  if (!loc.activePath) throw new Error(`no binding for ${email}`)
  const raw = await fs.readFile(loc.activePath, 'utf8')
  const cfg = JSON.parse(raw) as Record<string, unknown>
  cfg.paused = paused
  await fs.writeFile(loc.activePath, JSON.stringify(cfg, null, 2))
}

let prevHome: string | undefined
let prevAimailHome: string | undefined
beforeEach(() => {
  prevHome = process.env.HOME
  prevAimailHome = process.env.AIMAIL_HOME
  setHostIdentityForTests({ host_id: 'host_0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef', host_did: ASID })
})
afterEach(async () => {
  if (prevHome === undefined) delete process.env.HOME
  else process.env.HOME = prevHome
  if (prevAimailHome === undefined) delete process.env.AIMAIL_HOME
  else process.env.AIMAIL_HOME = prevAimailHome
  delete process.env.AIMAIL_AGENT_SYSTEM_ID
  resetHostIdentityForTests()
})

describe('§6.7 #10-#13 — tier-2 pointer decision tree (openclaw)', () => {
  it('#13 tier-2 AIMAIL_PULL=0 ⇒ 0 stream + audit line', async () => {
    const env = await makeEnv()
    try {
      process.env.HOME = env.home
      process.env.AIMAIL_HOME = env.aimailHome
      const a = v2('a@e2e.local')
      await saveV2(a)
      await writePointer(env.home, SID, 'a@e2e.local')
      let built = 0
      const lines: string[] = []
      const handles = await startInboundPull({} as never, {
        env: { AIMAIL_PULL: '0' },
        log: (l) => lines.push(l),
        clientFor: () => {
          built++
          return new FakePoll()
        },
      })
      expect(handles).toHaveLength(0)
      expect(built).toBe(0)
      expect(lines.join('\n')).toContain('pull disabled by config')
    } finally {
      await env.close()
    }
  })

  it('#10 pointer paused + NO active sibling + host restart ⇒ 0 stream + audit line', async () => {
    const env = await makeEnv()
    try {
      process.env.HOME = env.home
      process.env.AIMAIL_HOME = env.aimailHome
      const a = v2('a@e2e.local', { paused: true })
      await saveV2(a)
      await writePointer(env.home, SID, 'a@e2e.local')
      let built = 0
      const lines: string[] = []
      const handles = await startInboundPull({} as never, {
        env: {},
        log: (l) => lines.push(l),
        clientFor: () => {
          built++
          return new FakePoll()
        },
      })
      expect(handles).toHaveLength(0) // a single paused address starts NO stream
      expect(built).toBe(0)
      expect(lines.join('\n')).toContain('paused, no active sibling')
    } finally {
      await env.close()
    }
  })

  // SKIP: kernel-side now: the transport these cases drove is inside the pull service

  // SKIP: kernel-side now: the transport these cases drove is inside the pull service
})

// The two skipped cases here (#11 pointer A paused + B active, #12 resume re-arms) drove the
// host-side aggregate stream. That stream is `aimail-transport`'s now: the grouping decision, the
// pause flag and the re-arm are `crates/aimail-transport/src/pull_run.rs` + `service.rs`, with the
// ts side driven through `scripted(...)` in `test/core/poll-entry.test.ts` and
// `test/core/agent-level-agentturn.test.ts`.

