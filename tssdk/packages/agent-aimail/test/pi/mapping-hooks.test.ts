import { describe, expect, it } from 'vitest'
import { decideMapping } from '../../src/com/mapping'
import { piHooks, type PiConversation } from '../../src/hosts/pi/mapping-hooks'

const facts = (over: Record<string, unknown> = {}) => ({
  address: 'pi@test.local',
  threadRoot: 'root-1',
  parentIds: [] as string[],
  recordedSessionId: '',
  recordedAnchor: '',
  currentAnchor: 'anchor-1',
  abandonedEdge: '',
  ...over,
})

const conversation = (id: string, steered = true): PiConversation => ({
  id: () => id,
  steer: () => steered,
})

describe('pi mapping hooks', () => {
  it('lands on the running conversation when nothing recorded can be recalled', () => {
    const m = decideMapping(facts(), () => '', piHooks(conversation('conv-7'), 'mail'))
    expect(m).toMatchObject({ ok: true, sessionId: 'conv-7', reason: 'last-fallback' })
  })

  it('reuses the recorded id only while that same conversation runs', () => {
    const same = decideMapping(facts({ recordedSessionId: 'conv-7' }), () => '', piHooks(conversation('conv-7'), 'mail'))
    expect(same).toMatchObject({ ok: true, sessionId: 'conv-7', reason: 'followup' })
    const other = decideMapping(facts({ recordedSessionId: 'conv-7' }), () => '', piHooks(conversation('conv-8'), 'mail'))
    expect(other).toMatchObject({ ok: true, sessionId: 'conv-8', reason: 'last-fallback' })
  })

  it('never claims it can create a conversation, and reports the failure when none is running', () => {
    const none = piHooks({ id: () => '', steer: () => false }, 'mail')
    expect(none.canCreateSession()).toBe(false)
    expect(none.useNewSession().ok).toBe(false)
    const m = decideMapping(facts(), () => '', none)
    expect(m).toMatchObject({ ok: false, reason: 'no-session-reachable' })
    expect(m.attempts).toContain('last:no-running-conversation')
  })
})
