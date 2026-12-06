/**
 * openclaw's mapping hooks. Unlike pi, a sessionKey can be targeted AND namespaced per address, so
 * this host is multi-address: two addresses of one host keep their own threads instead of colliding
 * in the one conversation pi can only steer into.
 *
 * Attempts, not probes: `useSession` resumes the key, `useNewSession` creates one, `useLastSession`
 * is the bottom line (the running agent conversation) exactly like pi's.
 */
import type { Attempt, MappingHooks } from '../../com/mapping'

export interface OpenclawSessions {
  /** Resume the named sessionKey with this mail; false when the host cannot place it there. */
  resume(sessionKey: string, text: string): boolean
  /** Create a fresh session and place the mail in it; null when this host may not create one. */
  create(sessionKey: string, text: string): string | null
  /** Steer into the conversation that is running now; false when there is none. */
  steerCurrent(text: string): boolean
  /** The running conversation's own id, or '' when nothing is running. */
  currentId(): string
  /** Whether persistent sessions are enabled for this host right now. */
  persistEnabled(): boolean
}

/**
 * A sessionKey carries the address: that is what makes the namespace per address rather than per
 * process, and it is why a reply can be routed back to the address that owns the thread.
 */
export function openclawSessionKey(address: string, threadRoot: string, seq = 0): string {
  const addr = address.trim().toLowerCase()
  const root = threadRoot.trim()
  return seq > 0 ? `aimail:${addr}:${root}:${seq}` : `aimail:${addr}:${root}`
}

export function openclawHooks(sessions: OpenclawSessions, address: string, threadRoot: string, text: string): MappingHooks {
  return {
    useSession(id: string): Attempt {
      return sessions.resume(id, text) ? { ok: true, sessionId: id } : { ok: false, reason: 'session-not-resumable' }
    },
    canCreateSession(): boolean {
      return sessions.persistEnabled()
    },
    useNewSession(): Attempt {
      if (!sessions.persistEnabled()) return { ok: false, reason: 'create-unsupported' }
      for (let seq = 0; seq < 100; seq += 1) {
        const key = openclawSessionKey(address, threadRoot, seq)
        if (sessions.create(key, text) !== null) return { ok: true, sessionId: key }
      }
      return { ok: false, reason: 'create-exhausted' }
    },
    // The bottom line shared with pi: the running agent conversation, which needs no sessionKey.
    useLastSession(): Attempt {
      const id = ((): string => {
        try {
          return sessions.currentId()
        } catch {
          return ''
        }
      })()
      if (id === '' || !sessions.steerCurrent(text)) return { ok: false, reason: 'no-running-conversation' }
      return { ok: true, sessionId: id }
    },
  }
}
