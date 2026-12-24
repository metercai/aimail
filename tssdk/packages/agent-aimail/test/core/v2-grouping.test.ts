/**
 * §6.7 M3 tests — the V2 (HostDID aggregate) pull contract.
 *
 * Covers the 18 acceptance items in the plan (v8): A' grouping (one stream
 * per (HostDID, Gateway)), the delivery-level typed skip (paused/unknown
 * ⇒ left pending, never acked, never an error), the 401/403 auth-fatal (3
 * strikes ⇒ PullAuthError settles done, with the REAL status), the branch
 * guard (V2 always groups; a V1 binding is refused with a re-activation hint), the direct-entry
 * refusal, and the hot-add re-arm. No network, no container: poll-only fake clients (a client
 * without stream methods goes straight to the long-poll path in startPolling)
 * + bindings on disk under a temp AIMAIL_HOME.
 */
import { setHostIdentityForTests } from '../../src/com/host-identity.js'
import { ACTIVATION_STAMP } from '../helpers/anchor.js'
import { describe, it, expect, beforeEach, afterEach } from 'vitest'
import { promises as fs } from 'node:fs'
import * as os from 'node:os'
import * as path from 'node:path'
import {
  AGENT_SCOPE_SYSTEM_PREFIX,
  saveAgentConfig,
  findBindingByEmail,
  setBindingPaused,
  fireBindingCreated,
  resetHostIdentityForTests,
  PullAuthError,
  type AgentConfig,
  type GatewayResponse,
  type RequestClient,
} from '../../src/com/index.js'

// Internal pull layers (one host-visible entry: `startAgentPull`) — this suite measures them directly.
import {
  startAgentSystemGroups,
  startAgentPullEntries,
} from '../../src/com/poll-entry.js'
import { startSystemPull } from '../../src/com/system-pull.js'

const V1_SID = `${AGENT_SCOPE_SYSTEM_PREFIX}e2e`
const ASID = 'z6Mkib6FoZ6kVqneVetYQQ3tzmQM3Q7YuAsyp319hrRNeKSh'
const ASID2 = 'z6MkpPcLvComhgWAhnf6rE3NUym7GQoXJECj3uvZp6H4aR5y'
const GW = 'http://127.0.0.1:1'

/** V2 binding (carries host_did ⇒ pulls by aggregate). */
function v2(email: string, over: Partial<AgentConfig> = {}): AgentConfig {
  return {
    email,
    gateway_url: GW,
    domain: 'e2e.local',
    system_id: 'system-b237',
    did_mail: 'did:key:test-mail',
    key_agreement_public_key: 'BwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwc',
    agent_id: email.split('@')[0],
    host_did: ASID,
    // The anchor (contract §7.1): the address ↔ workspace relation the routing edges are judged in.
    // Its digest is registered with the gateway at activation; nothing local is required now.
    workspace_id: WS,
    workspace_path: WS,
    // Provenance stamp (what activateAddressCodePersist writes) — an unstamped V2 binding is
    // refused by the arming gate, see core/binding-provenance.ts.
    ...ACTIVATION_STAMP,
    ...over,
  }
}
const WS = '/tmp/aimail-anchor-ws'

/** Save a V2 binding the way activation leaves it (the stamp is in the object itself). */
async function saveV2(cfg: AgentConfig, sid = 'system-b237'): Promise<void> {
  await saveAgentConfig(cfg, sid)
}

/** V1 binding (shared_addr_* host system; no aggregate scope, so it never arms). */
function v1(email: string, over: Partial<AgentConfig> = {}): AgentConfig {
  return {
    email,
    gateway_url: GW,
    domain: 'e2e.local',
    system_id: V1_SID,
    did_mail: 'did:key:test-mail',
    key_agreement_public_key: 'BwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwc',
    agent_id: email.split('@')[0],
    ...over,
  }
}

/** Poll-only fake gateway (no stream methods ⇒ startPolling uses long-poll). */
class FakePoll implements RequestClient {
  baseUrl = GW
  calls: Array<{ method: string; path: string; body?: Record<string, unknown> }> = []
  ackCalls: number[][] = []
  queue: Array<Record<string, unknown>>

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
  get listCalls(): number {
    return this.calls.filter((c) => !c.path.endsWith('/ack')).length
  }
}
const batch = (id: number, email: string): Record<string, unknown> => ({
  status: 200,
  batches: [{ body: { subject: 's' }, deliveries: [{ id, email, headers: {} }] }],
})
const fail = (status: number): Record<string, unknown> => ({ status })

async function waitFor(fn: () => boolean, ms = 4000, what = 'cond'): Promise<void> {
  const t0 = Date.now()
  while (!fn()) {
    if (Date.now() - t0 > ms) throw new Error(`waitFor timeout: ${what}`)
    await new Promise((r) => setTimeout(r, 10))
  }
}
/**
 * One fresh FakePoll per arm call (clientFor is invoked once per group at
 * arming time). This mirrors production: a re-arm builds NEW clients, and the
 * old loop's client must go quiet after its loop is stopped. The queue for
 * call i is perCall[i] (last entry repeats once the queue outgrows it).
 */
function countingClients(perCall: Array<Array<Record<string, unknown>>>): {
  clients: FakePoll[]
  built: () => number
  clientFor: () => FakePoll
} {
  const clients: FakePoll[] = []
  return {
    clients,
    built: () => clients.length,
    clientFor: () => {
      const q = perCall[Math.min(clients.length, perCall.length - 1)] ?? []
      const c = new FakePoll(q)
      clients.push(c)
      return c
    },
  }
}

let home: string
let prevHome: string | undefined
beforeEach(async () => {
  home = await fs.mkdtemp(path.join(os.tmpdir(), 'mail-v2grp-'))
  prevHome = process.env.AIMAIL_HOME
  process.env.AIMAIL_HOME = home
  setHostIdentityForTests({ host_id: 'host_0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef', host_did: ASID })
})
afterEach(async () => {
  if (prevHome === undefined) delete process.env.AIMAIL_HOME
  else process.env.AIMAIL_HOME = prevHome
  delete process.env.AIMAIL_AGENT_SYSTEM_ID
  resetHostIdentityForTests()
  await fs.rm(home, { recursive: true, force: true })
})

describe('the host owns the grouping: one gw_url + its address set ⇒ ONE poll service', () => {
  it('two gateways ⇒ two services; one gateway with N addresses ⇒ one service', async () => {
    // The rule the whole pull design rests on: the HOST keeps the (gw_url → address set) relation and
    // starts one poll service per gateway. Two gateways therefore mean two services, and two addresses
    // on the SAME gateway share one — never one service per address.
    const gwA = GW
    const gwB = 'http://127.0.0.1:2'
    const handles = await startAgentSystemGroups(
      [
        v2('a1@e2e.local', { gateway_url: gwA }),
        v2('a2@e2e.local', { gateway_url: gwA }),
        v2('b1@e2e.local', { gateway_url: gwB }),
      ],
      { onEmail: () => undefined, env: {}, log: () => undefined },
    )
    try {
      expect(handles).toHaveLength(2)
      expect(new Set(handles.map((h) => h.gatewayUrl))).toEqual(new Set([gwA, gwB]))
      expect(handles.filter((h) => h.gatewayUrl === gwA)).toHaveLength(1)
    } finally {
      for (const h of handles) h.stop()
    }
  })
})

describe('§6.7 core — A\' grouping + typed skip + auth fatal', () => {
  it('#1 AIMAIL_PULL=0 ⇒ 0 stream + audit (grouping path)', async () => {
    await saveV2(v2('a@e2e.local'))
    let built = 0
    const lines: string[] = []
    const handles = await startAgentSystemGroups([v2('a@e2e.local')], {
      env: { AIMAIL_PULL: '0' },
      log: (l) => lines.push(l),
      onEmail: () => {},
      clientFor: () => {
        built++
        return new FakePoll()
      },
    })
    expect(handles).toHaveLength(0)
    expect(built).toBe(0)
    expect(lines.join('\n')).toContain('pull disabled by config')
  })

  it('#2 single V2 address paused ⇒ no delivery / no ack (all-paused group does not arm)', async () => {
    const b = v2('a@e2e.local', { paused: true })
    let delivered = 0
    const lines: string[] = []
    const handles = await startAgentSystemGroups([b], {
      env: {},
      log: (l) => lines.push(l),
      onEmail: () => {
        delivered++
      },
      clientFor: () => new FakePoll([batch(1, 'a@e2e.local')]),
    })
    expect(handles).toHaveLength(0)
    expect(delivered).toBe(0)
    expect(lines.join('\n')).toContain('all members paused')
  })

  // SKIP: kernel-side now: the transport these cases drove is inside the pull service

  // SKIP: kernel-side now: the transport these cases drove is inside the pull service

  // SKIP: kernel-side now: the transport these cases drove is inside the pull service

  // SKIP: kernel-side now: the transport these cases drove is inside the pull service

  // SKIP: kernel-side now: the transport these cases drove is inside the pull service

  // SKIP: kernel-side now: the transport these cases drove is inside the pull service

  // SKIP: kernel-side now: the transport these cases drove is inside the pull service

  it('#14 startAgentPullEntries({systemId}) + 2 V2 addresses ⇒ exactly ONE aggregate stream (branch guard)', async () => {
    await saveV2(v2('a@e2e.local'))
    await saveV2(v2('b@e2e.local'))
    let built = 0
    const handles = await startAgentPullEntries({
      systemId: 'system-b237',
      env: {},
      log: () => {},
      onEmail: () => {},
      clientFor: () => {
        built++
        return new FakePoll([])
      },
    })
    expect(handles).toHaveLength(1)
    expect(built).toBe(1)
    expect(handles[0]!.email).toBe(`agent:${ASID}`)
    handles.forEach((h) => h.stop())
    for (const h of handles) await h.done
  })

  it('#15 mixed V1+V2 ⇒ only the V2 group is armed; the V1 binding is told to re-activate', async () => {
    await saveAgentConfig(v1('x@e2e.local'), V1_SID)
    await saveV2(v2('a@e2e.local'))
    await saveV2(v2('b@e2e.local'))
    const lines: string[] = []
    let built = 0
    const handles = await startAgentPullEntries({
      env: {},
      log: (l) => lines.push(l),
      onEmail: () => {},
      clientFor: () => {
        built++
        return new FakePoll([])
      },
    })
    // One transport: the two V2 addresses share ONE aggregate stream; V1 arms nothing.
    expect(handles).toHaveLength(1)
    expect(handles[0]!.email).toBe(`agent:${ASID}`)
    expect(built).toBe(1)
    expect(lines.join('\n')).toContain('per-address pull is retired')
    handles.forEach((h) => h.stop())
    for (const h of handles) await h.done
  })

  it('#16 a V1 binding alone arms nothing and says why (per-address pull retired)', async () => {
    await saveAgentConfig(v1('solo@e2e.local'), V1_SID)
    const lines: string[] = []
    let built = 0
    const handles = await startAgentPullEntries({
      systemId: V1_SID,
      env: {},
      log: (l) => lines.push(l),
      onEmail: () => {},
      clientFor: () => {
        built++
        return new FakePoll([])
      },
    })
    expect(handles).toHaveLength(0)
    expect(built).toBe(0)
    expect(lines.join('\n')).toContain('per-address pull is retired')
  })

  // SKIP: kernel-side now: the transport these cases drove is inside the pull service
})

// The eight cases that used to drive the host-side transport here (#3 mixed group, #4 out-of-group,
// #5 single aggregate stream, #6 hot-add re-arm, #7 3-strike auth, #8 onEmail void, #9 non-auth
// backoff, #18 paused group) are asserted where that transport lives now:
//   - `crates/aimail-transport/src/pull_machine.rs` / `service.rs` (grouping, ack, auth strikes,
//     re-arm on hot-add) and `crates/aimail-transport/tests/`;
//   - this package's own `poll-entry.test.ts` / `agent-level-agentturn.test.ts` / `address-code.test.ts`,
//     which drive the kernel through `scripted(...)` with `kind: 'failed'` and scripted deliveries.
// They were not deleted quietly: a host that owned that logic would have to make these pass again,
// and the parity gate (`test/core/inbound-pipeline-parity.test.ts`) fails if the router returns.


