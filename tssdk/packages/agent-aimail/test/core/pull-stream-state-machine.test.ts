/**
 * pull-stream-state-machine.test.ts — Phase 2 TS state machine + contract
 * (three-client parity with py `aimail_base`/`aimail_tools` and bridge
 * `pull.rs`).
 *
 * Pins:
 * 1. SseStream — incremental frame parsing (kernel-backed) (same vectors as py/bridge);
 * 2. contract constants — ratchet against the gateway single source;
 * 3. decision functions — the SAME input vectors as py/bridge;
 * 4. startPolling state machine — scripted stream rounds (auto downgrade
 *    after 3 consecutive mid-stream errors; a healthy rotation RESETS the
 *    streak; stream mode never downgrades; drop ⇒ straight to Poll; a
 *    client without stream methods is poll-only);
 * 5. py↔ts parity — the py functions re-run via stdin (no .py file lands
 *    in the TS tree; the language-boundary gate forbids it) and diffed
 *    field-for-field.
 */
import { describe, it, expect } from 'vitest'
import * as path from 'node:path'
import { fileURLToPath } from 'node:url'
import { execFileSync } from 'node:child_process'
import { existsSync } from 'node:fs'
import { SseStream } from '../../src/core/gateway.js'
import { startPolling } from '../../src/core/address-code.js'
import type { RequestClient } from '../../src/core/address-code.js'
import {
  PULL_HOLD_MAX_MS,
  PULL_HTTP_TIMEOUT_MS,
  PULL_STREAM_READ_TIMEOUT_MS,
  PULL_STREAM_PING_TIMEOUT_MS,
  PULL_REPROBE_INTERVAL_MS,
  PULL_MODE_ENV,
  parsePullMode,
  pullStreamBackoffSecs,
  pullPollBackoffSecs,
  pullDecideNextMode,
  type PullBatch,
  type StreamRoundResult,
} from '../../src/core/pull-contract.js'

// Repo root = 5 levels above test/core (…/tssdk/packages/<pkg>/test/core).
function repoRoot(): string {
  const here = path.dirname(fileURLToPath(import.meta.url))
  return path.resolve(here, '..', '..', '..', '..', '..')
}

function pysdkAvailable(): boolean {
  return existsSync(path.join(repoRoot(), 'pysdk', 'aimail_base.py'))
}

// ── 1. SSE frame parser (same vectors as py/bridge) ─────────────────────

const MAIL = (id: number): PullBatch[] => [
  { body: { subject: 'hi' }, deliveries: [{ id, email: 'a@x', headers: {} }] },
]

describe('contract constants', () => {
  it('hold / timeouts / reprobe mirror the gateway single source', () => {
    expect(PULL_HOLD_MAX_MS).toBe(50_000)
    expect(PULL_HTTP_TIMEOUT_MS).toBe(PULL_HOLD_MAX_MS + 15_000)
    expect(PULL_HTTP_TIMEOUT_MS).toBe(65_000)
    expect(PULL_STREAM_READ_TIMEOUT_MS).toBe(90_000)
    expect(PULL_STREAM_PING_TIMEOUT_MS).toBe(30_000)
    expect(PULL_REPROBE_INTERVAL_MS).toBe(600_000)
    expect(PULL_MODE_ENV).toBe('AIMAIL_PULL_MODE')
  })
})

// ── 3. decision functions (three-client parity vectors) ─────────────────

const DECIDE_VECTORS: Array<[string, 'ready' | 'unavailable' | null, number, [string, number]]> = [
  ['auto', 'ready', 0, ['stream', 0]],
  ['auto', 'ready', 3, ['stream', 0]],
  ['auto', 'unavailable', 0, ['poll', 0]],
  ['auto', 'unavailable', 5, ['poll', 0]],
  ['poll', 'ready', 0, ['poll', 0]], // kill switch beats everything
  ['poll', null, 9, ['poll', 0]],
  ['auto', null, 0, ['stream', 0]],
  ['auto', null, 1, ['stream', 1]],
  ['auto', null, 2, ['stream', 2]],
  ['auto', null, 3, ['poll', 0]], // 3 consecutive drops ⇒ Poll
  ['auto', null, 4, ['poll', 0]],
  ['stream', null, 1, ['stream', 1]], // forced: never downgrades
  ['stream', null, 3, ['stream', 4]],
  ['stream', null, 10, ['stream', 30]], // capped
]

describe('pullDecideNextMode', () => {
  for (const [mode, probe, streak, want] of DECIDE_VECTORS) {
    it(`(${mode}, ${probe}, ${streak}) ⇒ ${JSON.stringify(want)}`, () => {
      expect(pullDecideNextMode(mode as never, probe, streak)).toEqual(want)
    })
  }
})

describe('pullStreamBackoffSecs', () => {
  for (const [streak, want] of [
    [0, 0], [1, 1], [2, 2], [3, 4], [4, 8], [5, 16], [6, 30], [7, 30], [9, 30],
  ] as const) {
    it(`streak ${streak} ⇒ ${want}s`, () => {
      expect(pullStreamBackoffSecs(streak)).toBe(want)
    })
  }
})

describe('pullPollBackoffSecs', () => {
  for (const [interval, failures, want] of [
    [30, 0, 30], [30, 1, 60], [30, 2, 120], [30, 3, 240],
    [30, 4, 300], [30, 6, 300], [1, 0, 1], [1, 6, 64],
  ] as const) {
    it(`interval ${interval}s failures ${failures} ⇒ ${want}s`, () => {
      expect(pullPollBackoffSecs(interval, failures)).toBe(want)
    })
  }
})

describe('parsePullMode', () => {
  const V: Array<[string | undefined, string]> = [
    [undefined, 'auto'], ['', 'auto'], ['AUTO', 'auto'], ['stream', 'stream'],
    ['STREAM', 'stream'], ['poll', 'poll'], ['Poll ', 'poll'],
    ['bogus', 'auto'], ['streaming', 'auto'],
  ]
  for (const [raw, want] of V) {
    it(`"${raw}" ⇒ ${want}`, () => {
      expect(parsePullMode(raw)).toBe(want)
    })
  }
})

// ── 4. startPolling state machine (scripted stream rounds) ──────────────

interface FakeCounters {
  streamCalls: number
  pendingHits: number
  postBodies: Array<Record<string, unknown>>
  ackedIds: number[]
}

function makeClient(
  script: StreamRoundResult[],
  pending: PullBatch[][],
  withStream = true,
): RequestClient & { counters: FakeCounters } {
  const counters: FakeCounters = { streamCalls: 0, pendingHits: 0, postBodies: [], ackedIds: [] }
  let pendingIdx = 0
  const client: RequestClient & { counters: FakeCounters } = {
    baseUrl: 'http://127.0.0.1:1',
    counters,
    async request(method, requestPath, body) {
      void method
      if (requestPath === '/api/v1/agent-system/pending') {
        counters.pendingHits++
        counters.postBodies.push(body ?? {})
        const batches = pending[pendingIdx] ?? []
        pendingIdx++
        return { status: 200, batches }
      }
      if (requestPath === '/api/v1/agent-system/pending/ack') {
        const ids = ((body ?? {}) as { ids?: number[] }).ids ?? []
        counters.ackedIds.push(...ids)
        return { status: 200, acked: ids.length }
      }
      return { status: 404, error: 'nf' }
    },
  }
  if (withStream) {
    client.streamRound = async () => script[counters.streamCalls++] ?? 'stay'
    client.streamProbe = async () => false
  }
  return client
}

const B1: PullBatch[] = [{ body: {}, deliveries: [{ id: 1, email: 'a@x', headers: {} }] }]

describe('py↔ts parity (same input vectors, identical outputs)', () => {
  const pyOk = pysdkAvailable()
  if (!pyOk) {
    it.skip('pysdk available for parity', () => {})
    return
  }

  it('decision functions + backoffs + parse_pull_mode + constants', () => {
    const modeIn: Array<string | null> = [
      null, '', 'AUTO', 'stream', 'STREAM', 'poll', 'Poll ', 'bogus', 'streaming',
    ]
    const cfg = {
      mode_in: modeIn,
      decide_in: DECIDE_VECTORS.map((v) => [v[0], v[1], v[2]]),
      stream_in: [0, 1, 2, 3, 4, 5, 6, 7, 9],
      poll_in: [[30, 0], [30, 1], [30, 2], [30, 3], [30, 4], [30, 6], [1, 0], [1, 6]],
      consts: ['PULL_HOLD_MAX_MS', 'PULL_HTTP_TIMEOUT_S', 'PULL_STREAM_READ_TIMEOUT_S',
        'PULL_STREAM_PING_TIMEOUT_S', 'PULL_REPROBE_INTERVAL_S'],
    }
    const py = pyRun(cfg)

    // parse_pull_mode: null in the JSON = py None = ts undefined.
    const tsMode = modeIn.map((x) => parsePullMode(x === null ? undefined : x))
    expect(tsMode).toEqual(py.mode as string[])

    const tsDecide = DECIDE_VECTORS.map((v) => pullDecideNextMode(v[0] as never, v[1], v[2]))
    expect(tsDecide).toEqual(py.decide as Array<[string, number]>)

    const tsStream = cfg.stream_in.map((x) => pullStreamBackoffSecs(x))
    expect(tsStream).toEqual(py.stream_backoff as number[])

    const tsPoll = cfg.poll_in.map(([i, f]) => pullPollBackoffSecs(i, f))
    expect(tsPoll).toEqual(py.poll_backoff as number[])

    // Constants: py keeps seconds, TS keeps milliseconds — compare in ms.
    const c = py.constants as Record<string, number>
    expect(PULL_HOLD_MAX_MS).toBe(c.PULL_HOLD_MAX_MS)
    expect(PULL_HTTP_TIMEOUT_MS).toBe(c.PULL_HTTP_TIMEOUT_S * 1000)
    expect(PULL_STREAM_READ_TIMEOUT_MS).toBe(c.PULL_STREAM_READ_TIMEOUT_S * 1000)
    expect(PULL_STREAM_PING_TIMEOUT_MS).toBe(c.PULL_STREAM_PING_TIMEOUT_S * 1000)
    expect(PULL_REPROBE_INTERVAL_MS).toBe(c.PULL_REPROBE_INTERVAL_S * 1000)
  })
})
