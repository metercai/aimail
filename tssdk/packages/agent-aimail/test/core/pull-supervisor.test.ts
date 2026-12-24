/**
 * The shared pull lifecycle (owner directive 2026-12-06).
 *
 * These cases pin the three properties the hosts now rely on:
 *   1. a second arm for the same `(HostDID, gateway)` key keeps the live loop — it neither
 *      stops it nor opens a second stream;
 *   2. `stop()` interrupts an idle sleep at once (the old `startSystemPull` did that through its
 *      AbortController; a supervisor that only set the kernel stop switch would hang shutdown for
 *      up to the poll interval);
 *   3. the kernel registry diff starts new groups, keeps an unchanged one and stops only a removed
 *      one (the dsh reconcile's contract).
 */
import { afterEach, beforeEach, describe, expect, it } from 'vitest'
import { scripted } from '../helpers/scripted.js'
import {
  configureGroups,
  driveGroup,
  ensureGroup,
  pullGroupKey,
  resetPullSupervisorForTests,
  statsGroup,
  stopGroup,
} from '../../src/com/pull-supervisor.js'
import { kernel, type KernelNative } from '../../src/com/native.js'

function hasRegistry(): boolean {
  try {
    return typeof (kernel() as KernelNative).PullRegistry === 'function'
  } catch {
    return false
  }
}

function config(n: number): string {
  return JSON.stringify({
    base_url: `http://gw-${n}.test`,
    did_mail: 'did:key:test-mail',
    key_agreement_public_key: 'BwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwc',
    identity: `a${n}@test.local`,
    mode: 'poll',
    interval_ms: 1000,
  })
}

const keys: string[] = []

beforeEach(() => {
  resetPullSupervisorForTests()
})

afterEach(() => {
  for (const key of keys.splice(0)) stopGroup(key)
  resetPullSupervisorForTests()
})

describe('driveGroup — one loop per group', () => {
  it('a second arm keeps the live loop instead of opening a second one', async () => {
    const key = pullGroupKey('as-sup', 'http://gw-a.test')
    keys.push(key)
    const first = driveGroup(key, () => undefined, {
      service: scripted([{ kind: 'empty' }], { interval_ms: 30_000 }),
    })
    // A second arm with a DIFFERENT service must still return the running loop: the old service is
    // the live stream, and replacing it is exactly the abrupt close this work removed.
    const second = driveGroup(key, () => undefined, {
      service: scripted([{ kind: 'mail', deliveries: [] }], { interval_ms: 30_000 }),
    })
    expect(second.done).toBe(first.done)
    first.stop()
    second.stop() // idempotent
    const stats = await first.done
    expect(stats.pulled).toBe(0)
  })

  it('stop() interrupts an idle sleep immediately', async () => {
    const key = pullGroupKey('as-sup', 'http://gw-b.test')
    keys.push(key)
    const handle = driveGroup(key, () => undefined, {
      // A real 30 s interval: without the abort, `done` would only settle after the sleep.
      service: scripted([{ kind: 'empty' }], { interval_ms: 30_000 }),
    })
    const started = Date.now()
    handle.stop()
    await handle.done
    expect(Date.now() - started).toBeLessThan(2_000)
  })
})

describe.skipIf(!hasRegistry())('the kernel registry diff', () => {
  it('starts new groups, keeps an unchanged one, and stops only the removed one', () => {
    const a = pullGroupKey('as-sup', 'http://gw-a.test')
    const b = pullGroupKey('as-sup', 'http://gw-b.test')
    keys.push(a, b)

    const first = configureGroups([
      { key: a, config: config(1) },
      { key: b, config: config(2) },
    ])
    expect([...first.started].sort()).toEqual([a, b].sort())
    expect(first.stopped).toEqual([])

    // Full-set diff (the pyo3 side has the same rule): `b` is gone, so it stops; `a` is kept.
    const second = configureGroups([{ key: a, config: config(9) }])
    expect(second.started).toEqual([])
    expect(second.stopped).toEqual([b])
    expect(second.kept).toEqual([a])

    // Removing the last group is explicit; the key is forgotten and a later configure re-starts it.
    configureGroups([])
    const third = configureGroups([{ key: a, config: config(1) }])
    expect(third.started).toEqual([a])
    // Stats keep the kernel's vocabulary (the same shape the pyo3 supervisor returns).
    expect(statsGroup(a)).toEqual({
      delivered: 0,
      acked: 0,
      skipped: 0,
      failed: 0,
      intercepted: 0,
      round_errors: 0,
    })
  })

  it('ensureGroup is additive: it starts the new key without stopping the others', () => {
    const a = pullGroupKey('as-sup', 'http://gw-a.test')
    const b = pullGroupKey('as-sup', 'http://gw-b.test')
    keys.push(a, b)
    expect(ensureGroup(a, config(1))).toBe(true)
    expect(ensureGroup(a, config(2))).toBe(false) // already live
    expect(ensureGroup(b, config(3))).toBe(true)
    // The second ensure must not have closed a: a full-set document containing only b would stop it.
    const report = configureGroups([
      { key: a, config: config(1) },
      { key: b, config: config(3) },
    ])
    expect(report.stopped).toEqual([])
    expect([...report.kept].sort()).toEqual([a, b].sort())
  })

  it('reports a bad config in the report and changes nothing', () => {
    const a = pullGroupKey('as-sup', 'http://gw-a.test')
    keys.push(a)
    expect(ensureGroup(a, config(1))).toBe(true)
    const refused = configureGroups([
      { key: a, config: config(1) },
      { key: 'broken', config: 'not json' },
    ])
    expect(refused.error).toBeTruthy()
    expect(refused.started).toEqual([])
    // `a` survived the refused document: the kernel builds new services before stopping anything.
    const after = configureGroups([{ key: a, config: config(1) }])
    expect(after.kept).toEqual([a])
    expect(after.stopped).toEqual([])
  })
})
