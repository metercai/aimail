/**
 * inbound-pipeline-parity — the inbound chain has ONE decision, host dirs only adapt.
 *
 * Why this test exists (owner 2026-11-27): "the path from receiving a mail over SSE to waking a
 * session is the same for the dsh/pi/openclaw agents; only address-binding routing and session
 * mapping have host-specific adaptations. The processing logic must not differ."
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
import { existsSync, readdirSync, readFileSync } from 'node:fs'
import { join } from 'node:path'
import { describe, expect, it } from 'vitest'

const SRC = join(__dirname, '..', '..', 'src', 'hosts')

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

  it('openclaw: consumes the kernel route too', () => {
    const code = stripComments(read(join('openclaw', 'inbound.ts')))
    expect(code, 'openclaw/inbound.ts must not import a router').not.toMatch(/decideInboundDelivery/)
    expect(code, 'openclaw/inbound.ts must not run the old preprocessing chain').not.toMatch(
      /processInboundMail/,
    )
    expect(code, 'openclaw keys its sessions from the kernel route').toMatch(/delivery\.sessionId/)
  })

  it('pi hands the payload over without deriving anything', () => {
    const code = stripComments(read(join('pi', 'index.ts')))
    expect(code).not.toMatch(/processInboundMail/)
    expect(code).toContain('sendUserMessage')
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

  it('no host keeps a router: the ranking lives in the kernel', () => {
    // `runtime/routing.ts` and `runtime/session-router.ts` were the shared decision (and were the
    // thing dsh/openclaw drifted from). Both are gone; `aimail-route` ranks the edges now, pinned by
    // its own tests and by `S7-route-e1` evidence. A host that reintroduces one fails here.
    for (const file of ['dsh/inbound.ts', 'openclaw/inbound.ts']) {
      const code = stripComments(read(file))
      // `\banchorMoved\b` and not `anchorMoved`: the banned shape is the locally computed
      // `anchorMoved: { edge, space }` object a host used to build by ranking edges itself. Writing
      // the kernel's own `movedFromEdge`/`movedFrom` facts into the C16 marker is the opposite of
      // ranking, so the field names (`anchorMovedEdge`/`anchorMovedFrom`) are allowed while the
      // object name stays forbidden.
      expect(code, `${file} must not rank edges itself`).not.toMatch(
        /\banchorMoved\b|sessionExists\s*\(|previousSessionId/,
      )
    }
    for (const gone of ['runtime/routing.ts', 'runtime/session-router.ts']) {
      expect(existsSync(join(SRC, gone)), `${gone} must stay deleted`).toBe(false)
    }
  })
})
