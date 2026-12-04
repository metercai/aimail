import { describe, expect, it } from 'vitest'
import { decideMapping, type MappingFacts, type MappingHooks } from '../../src/core/mapping'

const facts = (over: Partial<MappingFacts> = {}): MappingFacts => ({
  address: 'a@test.local',
  threadRoot: 'root-1',
  parentIds: [],
  recordedSessionId: '',
  recordedAnchor: '',
  currentAnchor: 'anchor-1',
  abandonedEdge: '',
  ...over,
})

const hooks = (over: Partial<MappingHooks> = {}): MappingHooks => ({
  useSession: () => ({ ok: false, reason: 'session-gone' }),
  canCreateSession: () => false,
  useNewSession: () => ({ ok: false, reason: 'create-unsupported' }),
  useLastSession: () => ({ ok: false, reason: 'none' }),
  ...over,
})

describe('decideMapping', () => {
  it('sends a direct reply back to the session that sent the parent', () => {
    const m = decideMapping(facts({ parentIds: ['<m1>', '<m0>'] }), (id) => (id === '<m1>' ? 's-owner' : ''), hooks({
      useSession: (id) => (id === 's-owner' ? { ok: true, sessionId: id } : { ok: false }),
    }))
    expect(m).toMatchObject({ ok: true, sessionId: 's-owner', reason: 'direct' })
  })

  it('keeps a thread in its recorded session while the anchor holds', () => {
    const m = decideMapping(facts({ recordedSessionId: 's-1', recordedAnchor: 'anchor-1' }), () => '', hooks({
      useSession: (id) => ({ ok: true, sessionId: id }),
    }))
    expect(m).toMatchObject({ ok: true, sessionId: 's-1', reason: 'followup' })
  })

  it('never reuses a session recorded under another anchor, and creates instead', () => {
    const m = decideMapping(
      facts({ recordedSessionId: 's-old', recordedAnchor: 'anchor-0', abandonedEdge: 'direct' }),
      () => '',
      hooks({ canCreateSession: () => true, useNewSession: () => ({ ok: true, sessionId: 's-new' }) }),
    )
    expect(m).toMatchObject({ ok: true, sessionId: 's-new', reason: 'anchor-moved', abandonedEdge: 'direct' })
    expect(m.attempts.some((a) => a.startsWith('anchor-moved:'))).toBe(true)
  })

  it('falls back to the last usable session when no session can be created', () => {
    const m = decideMapping(facts({ recordedSessionId: 's-gone' }), () => '', hooks({
      canCreateSession: () => false,
      useLastSession: () => ({ ok: true, sessionId: 's-last' }),
    }))
    expect(m).toMatchObject({ ok: true, sessionId: 's-last', reason: 'last-fallback' })
  })

  it('terminates with no-session-reachable and keeps every failed attempt as evidence', () => {
    const m = decideMapping(facts({ recordedSessionId: 's-gone' }), () => '', hooks())
    expect(m.ok).toBe(false)
    expect(m.reason).toBe('no-session-reachable')
    expect(m.attempts).toEqual(['followup:s-gone:session-gone', 'new:unsupported', 'last:none'])
  })

  it('lets a direct reply win even when the anchor moved', () => {
    const m = decideMapping(
      facts({ parentIds: ['<m1>'], recordedAnchor: 'anchor-0' }),
      () => 's-owner',
      hooks({ useSession: (id) => ({ ok: true, sessionId: id }) }),
    )
    expect(m).toMatchObject({ ok: true, reason: 'direct' })
  })
})
