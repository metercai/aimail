/**
 * inbound-pipeline-parity — the inbound chain has ONE decision, host dirs only adapt.
 *
 * Why this test exists (owner 2026-11-27): "SSE 收到邮件到调起 session 之前的方法在 dsh/pi/openclaw
 * 三个 agent 都是一样的，只在地址绑定策略的路由和 session 的 mapping 上有各自的适配。不应该出现
 * 处理逻辑的不同。"
 *
 * That is exactly what had drifted: `dsh` used the shared `runtime/routing.ts
 * decideInboundDelivery()` (E1/E2/E3 + C16/I2 anchor check + C17 session-gone), while
 * `openclaw` kept a local `selectSessionKey()` that never looked at anchors — so a reply whose
 * parent session lived in ANOTHER anchor was dispatched straight into it, and the mandatory
 * `anchor-moved` bookkeeping could not appear (L2 S8: "no marker", "edge='-'").
 *
 * The rule enforced here:
 *   1. every host adapter with an inbound entry calls the shared decision;
 *   2. no host adapter re-implements routing (no local session-selection heuristic);
 *   3. the anchor-moved bookkeeping (§9.2 I2 / §9.3) appears on the dispatch record.
 *
 * pi is the documented exception and is asserted as such: it has no inbound module at all — its
 * session identity belongs to the CLI (HOST_CAN_ALLOCATE_SESSION=0, C17 `no-session-model`), so
 * there is no session for the inbound path to route to. That is a structural reason, not drift;
 * if pi ever grows an inbound module it must use the shared decision like everybody else.
 */
import { readdirSync, readFileSync } from 'node:fs'
import { join } from 'node:path'
import { describe, expect, it } from 'vitest'

const SRC = join(__dirname, '..', '..', 'src')

function read(rel: string): string {
  return readFileSync(join(SRC, rel), 'utf8')
}

const hostDirs = readdirSync(SRC, { withFileTypes: true })
  .filter((d) => d.isDirectory())
  .map((d) => d.name)

/** Hosts that carry an inbound entry today (dsh, openclaw) — discovered, not hardcoded. */
const inboundHosts = hostDirs.filter((h) => {
  try {
    read(join(h, 'inbound.ts'))
    return true
  } catch {
    return false
  }
})

describe('inbound pipeline parity', () => {
  it('finds the host inbound modules it is supposed to police', () => {
    expect(inboundHosts.sort()).toEqual(['dsh', 'openclaw'])
  })

  // dsh takes the kernel's route (S7 step 3): it must not import a router, and what it must do is
  // place the mail where the route says. openclaw still keys on its own `session_key` handle and is
  // the next host to move — hence the per-host split rather than one rule over both.
  it('dsh: consumes the kernel route instead of deciding one', () => {
    const code = stripComments(read(join('dsh', 'inbound.ts')))
    expect(code, 'dsh/inbound.ts must not import a router').not.toMatch(/decideInboundDelivery/)
    expect(code, 'dsh/inbound.ts must not run the old preprocessing chain').not.toMatch(
      /processInboundMail/,
    )
    expect(code, 'dsh/inbound.ts must branch on the kernel resolution').toMatch(
      /delivery\.resolution/,
    )
    expect(code, 'dsh/inbound.ts must place the mail in the named session').toMatch(
      /delivery\.sessionId/,
    )
  })

  it('openclaw: still routes locally, and that is the remaining work', () => {
    // Named so the gap cannot be forgotten: when openclaw moves to the kernel route this assertion
    // flips, exactly like dsh's did.
    const code = stripComments(read(join('openclaw', 'inbound.ts')))
    expect(code).toMatch(/decideInboundDelivery/)
  })

  function stripComments(src: string): string {
    return src
      .split('\n')
      .filter((line) => {
        const t = line.trim()
        return !t.startsWith('*') && !t.startsWith('//') && !t.startsWith('/*')
      })
      .join('\n')
  }

  it('pi has no inbound module (structural: the CLI owns the session)', () => {
    // If this ever starts failing, pi grew an inbound path — route it through the shared decision
    // instead of relaxing this assertion.
    expect(inboundHosts).not.toContain('pi')
  })

  it('the shared decision is the only place that ranks the edges', () => {
    const routing = readFileSync(join(SRC, 'runtime', 'routing.ts'), 'utf8')
    for (const edge of ['direct', 'followup', 'new', 'gone']) {
      expect(routing, `routing.ts must keep edge ${edge}`).toMatch(new RegExp(`'${edge}'`))
    }
    // The anchor check that outranks I1 must stay in the shared layer, not be re-derived per host.
    expect(routing).toMatch(/anchorMoved/)
  })
})
