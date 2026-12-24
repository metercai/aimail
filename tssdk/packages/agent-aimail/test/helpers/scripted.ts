/**
 * The one test seam: a scripted kernel service.
 *
 * Tests used to fake the SDK's own transport (a `request` stub, a fake SSE server). Neither exists any
 * more — the loop, transport and preprocessing are the kernel's — so a test scripts what the gateway
 * would have said and the real loop runs.
 *
 * `interval_ms` is 1, not 0: the state machine clamps 0 to its 30 s default (correct for production,
 * fatal for a test).
 */
import { kernel, type KernelPullService } from '../../src/com/native.js'

export const SCRIPT_CONFIG = {
  base_url: 'http://127.0.0.1:1',
  did_mail: 'did:key:test-mail',
  key_agreement_public_key: 'BwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwc',
  identity: 'a@x',
  mode: 'poll',
  interval_ms: 1,
}

export interface ScriptPoll {
  kind: 'mail' | 'empty' | 'failed'
  deliveries?: Array<{ id: number; email?: string; headers?: unknown; body?: unknown }>
  reason?: string
  auth?: boolean
}

export function scripted(polls: ScriptPoll[], config: Record<string, unknown> = {}): KernelPullService {
  return kernel().PullService.scripted(
    JSON.stringify({ ...SCRIPT_CONFIG, ...config }),
    JSON.stringify({ polls }),
  )
}

/** One poll that delivers the given ids (bodies are minimal envelopes). */
export function mailPoll(...ids: number[]): ScriptPoll {
  return {
    kind: 'mail',
    deliveries: ids.map((id) => ({
      id,
      email: 'a@x',
      headers: {},
      body: { message_id: `m-${id}`, subject: `subject ${id}`, to: 'a@x' },
    })),
  }
}

/** The counters a test asserts on. */
export function statsOf(service: KernelPullService): {
  delivered: number
  acked: number
  skipped: number
  failed: number
  intercepted: number
  round_errors: number
} {
  return JSON.parse(service.stats()) as never
}

/**
 * The gateway's wire batches → a scripted service.
 *
 * Grouping tests build `FakePoll` queues of `{status, batches:[{body, deliveries:[{id,email}]}]}`; the
 * loop no longer reads that client, so the same fixtures are replayed through the kernel.
 */
export function scriptedFromBatches(
  rounds: Array<Array<{ batches?: Array<{ body?: unknown; deliveries?: Array<{ id: number; email?: string; headers?: unknown }> }> }>>,
): KernelPullService {
  const polls = rounds.flatMap((round) =>
    round.map((entry) => ({
      kind: 'mail' as const,
      deliveries: (entry.batches ?? []).flatMap((batch) =>
        (batch.deliveries ?? []).map((d) => ({
          id: d.id,
          email: d.email ?? '',
          headers: d.headers ?? {},
          body: batch.body ?? {},
        })),
      ),
    })),
  )
  return scripted(polls)
}
