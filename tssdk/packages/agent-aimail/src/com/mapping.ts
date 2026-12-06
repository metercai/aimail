/**
 * Where an inbound delivery lands. The host owns sessions, so the host supplies the attempts and
 * this module owns the ORDER — one implementation shared by every host, no host-specific branching.
 *
 * Contract: direct reply → original session; thread → same session; fall back to new, then last.
 * A failure drives the fallback, so no separate liveness probe can disagree with the attempt.
 */

export interface MappingFacts {
  /** The edge is stored per address: a same-named thread on another address is another record. */
  address: string
  threadRoot: string
  /** `In-Reply-To` + `References`: a direct reply is matched against the outbound index. */
  parentIds: readonly string[]
  recordedSessionId: string
  recordedAnchor: string
  currentAnchor: string
  abandonedEdge: string
}

export interface Attempt {
  ok: boolean
  sessionId?: string
  reason?: string
}

export interface MappingHooks {
  /** Idempotent: the same id twice must not create a second session or deliver the mail twice. */
  useSession(id: string): Attempt
  canCreateSession(): boolean
  useNewSession(): Attempt
  useLastSession(): Attempt
}

export type MappingReason = 'direct' | 'followup' | 'anchor-moved' | 'new' | 'last-fallback'

export interface Mapping {
  ok: boolean
  sessionId: string
  reason: MappingReason | 'no-session-reachable'
  /** The abandoned edge when the anchor moved; empty otherwise. */
  abandonedEdge: string
  /** Every attempt, in order, with its own reason: the evidence line after a terminal failure. */
  attempts: string[]
}

/**
 * `outbound` answers "which session sent the mail this one replies to" — the SDK owns that index and
 * writes it BEFORE the mail leaves the host, otherwise a fast reply arrives with no record.
 */
export function decideMapping(
  facts: MappingFacts,
  outbound: (parentId: string) => string,
  hooks: MappingHooks,
): Mapping {
  const attempts: string[] = []
  const done = (sessionId: string, reason: MappingReason): Mapping => ({
    ok: true,
    sessionId,
    reason,
    abandonedEdge: reason === 'anchor-moved' ? facts.abandonedEdge : '',
    attempts,
  })
  const trySession = (id: string, reason: MappingReason): Mapping | null => {
    const a = hooks.useSession(id)
    attempts.push(`${reason}:${id}:${a.ok ? 'ok' : (a.reason ?? 'failed')}`)
    return a.ok ? done(a.sessionId ?? id, reason) : null
  }

  // Direct reply first: an anchor change does not affect answering our own mail.
  for (const parent of facts.parentIds) {
    const id = outbound(parent)
    if (id) {
      const hit = trySession(id, 'direct')
      if (hit) return hit
      break
    }
  }
  const moved = facts.recordedAnchor !== '' && facts.recordedAnchor !== facts.currentAnchor
  if (!moved && facts.recordedSessionId) {
    const hit = trySession(facts.recordedSessionId, 'followup')
    if (hit) return hit
  } else if (moved) {
    attempts.push(`anchor-moved:${facts.recordedAnchor}->${facts.currentAnchor}:edge=${facts.abandonedEdge}`)
  }
  if (hooks.canCreateSession()) {
    const a = hooks.useNewSession()
    attempts.push(`new:${a.ok ? (a.sessionId ?? '') : (a.reason ?? 'failed')}`)
    if (a.ok) return done(a.sessionId ?? '', moved ? 'anchor-moved' : 'new')
  } else {
    attempts.push('new:unsupported')
  }
  const last = hooks.useLastSession()
  attempts.push(`last:${last.ok ? (last.sessionId ?? '') : (last.reason ?? 'failed')}`)
  if (last.ok) return done(last.sessionId ?? '', 'last-fallback')
  return { ok: false, sessionId: '', reason: 'no-session-reachable', abandonedEdge: '', attempts }
}
