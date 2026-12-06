/**
 * pi's mapping hooks. pi has no addressable sessions: mail can only be steered into the conversation
 * that is running now, so every attempt but the last one fails by design and the decision lands on
 * `useLastSession`. That is the bottom line the contract allows, not a shortfall to work around.
 *
 * The returned id is pi's own conversation id: pass it back next time and `useSession` accepts it
 * only while that same conversation is still the running one.
 */
import { randomUUID } from 'node:crypto'
import type { Attempt, MappingHooks } from '../../com/mapping'

export interface PiConversation {
  /** pi's own id for the running conversation (any stable string it can recognise again). */
  id(): string
  /** Steer a mail into the running conversation; false when there is none. */
  steer(text: string): boolean
}

export function piHooks(conversation: PiConversation, text: string): MappingHooks {
  const current = (): string => {
    try {
      return conversation.id()
    } catch {
      return ''
    }
  }
  return {
    // Only the conversation that is running can take the mail: an id from a previous process is gone
    // with that process, and pretending otherwise would route mail into a session that cannot exist.
    useSession(id: string): Attempt {
      const now = current()
      return now !== '' && id === now
        ? { ok: true, sessionId: now }
        : { ok: false, reason: 'no-addressable-session' }
    },
    // A conversation is whatever the user is running; the plugin cannot open one.
    canCreateSession(): boolean {
      return false
    },
    useNewSession(): Attempt {
      return { ok: false, reason: 'create-unsupported' }
    },
    useLastSession(): Attempt {
      const id = current()
      // A hand-off is success even when the host exposes no id: a random token says "this call took
      // the mail", which is what the ack needs. Without it pi could never acknowledge, and S3/S9 read
      // an unacknowledged delivery as a lost one.
      if (!conversation.steer(text)) return { ok: false, reason: 'no-running-conversation' }
      return { ok: true, sessionId: id !== '' ? id : randomUUID() }
    },
  }
}
