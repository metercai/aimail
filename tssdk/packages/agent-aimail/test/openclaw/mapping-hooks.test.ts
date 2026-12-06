import { describe, expect, it } from 'vitest'
import { decideMapping } from '../../src/com/mapping'
import { openclawHooks, openclawSessionKey, type OpenclawSessions } from '../../src/hosts/openclaw/mapping-hooks'

const facts = (over: Record<string, unknown> = {}) => ({
  address: 'a@test.local',
  threadRoot: 'root-1',
  parentIds: [] as string[],
  recordedSessionId: '',
  recordedAnchor: '',
  currentAnchor: 'anchor-1',
  abandonedEdge: '',
  ...over,
})

const sessions = (over: Partial<OpenclawSessions> = {}): OpenclawSessions => ({
  resume: () => true,
  create: (key) => key,
  steerCurrent: () => true,
  currentId: () => 'current-conv',
  persistEnabled: () => true,
  ...over,
})

describe('openclaw mapping hooks', () => {
  it('namespaces the sessionKey by address, so two addresses never share a thread', () => {
    expect(openclawSessionKey('A@test.local', 'root-1')).toBe('aimail:a@test.local:root-1')
    expect(openclawSessionKey('b@test.local', 'root-1')).not.toBe(openclawSessionKey('a@test.local', 'root-1'))
  })

  it('resumes the recorded key first (multi-address host keeps threads apart)', () => {
    const m = decideMapping(
      facts({ recordedSessionId: 'aimail:a@test.local:root-1' }),
      () => '',
      openclawHooks(sessions(), 'a@test.local', 'root-1', 'mail'),
    )
    expect(m).toMatchObject({ ok: true, sessionId: 'aimail:a@test.local:root-1', reason: 'followup' })
  })

  it('creates an address-scoped key when nothing is recorded', () => {
    const m = decideMapping(facts(), () => '', openclawHooks(sessions(), 'a@test.local', 'root-1', 'mail'))
    expect(m).toMatchObject({ ok: true, sessionId: 'aimail:a@test.local:root-1', reason: 'new' })
  })

  it('falls back to the running conversation when persistent sessions are off', () => {
    const m = decideMapping(
      facts(),
      () => '',
      openclawHooks(sessions({ persistEnabled: () => false }), 'a@test.local', 'root-1', 'mail'),
    )
    expect(m).toMatchObject({ ok: true, sessionId: 'current-conv', reason: 'last-fallback' })
    expect(m.attempts).toContain('new:unsupported')
  })

  it('terminates when neither a key nor a running conversation can take the mail', () => {
    const m = decideMapping(
      facts({ recordedSessionId: 'aimail:a@test.local:root-1' }),
      () => '',
      openclawHooks(
        sessions({ resume: () => false, persistEnabled: () => false, currentId: () => '', steerCurrent: () => false }),
        'a@test.local',
        'root-1',
        'mail',
      ),
    )
    expect(m).toMatchObject({ ok: false, reason: 'no-session-reachable' })
  })
})
