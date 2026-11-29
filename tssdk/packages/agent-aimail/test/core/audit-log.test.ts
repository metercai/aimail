/**
 * Audit-log contract for the SDK (docs/qa/LOG-AUDIT-2026-11-29.md).
 *
 * The ledger `agentmail.log` is the surface a test or an operator judges the SDK from, so the four
 * events that used to be invisible there — stream armed, mail acked, anchor claimed — are pinned
 * here. They exist because the L2/L3 fixtures had to poll the gateway database or grep the host's
 * stderr to answer the same questions, and both of those miss the event window.
 */
import { describe, it, expect, beforeEach, afterEach } from 'vitest'
import { promises as fs } from 'node:fs'
import * as os from 'node:os'
import * as path from 'node:path'
import { aimailLogPath, hostLog, levelAllows, logAimailEvent, logLevel } from '../../src/core/log.js'

let home: string
let prevHome: string | undefined
let prevLevel: string | undefined

beforeEach(async () => {
  home = await fs.mkdtemp(path.join(os.tmpdir(), 'audit-log-'))
  prevHome = process.env.AIMAIL_HOME
  process.env.AIMAIL_HOME = home
  prevLevel = process.env.AIMAIL_LOG_LEVEL
})

afterEach(async () => {
  if (prevHome === undefined) delete process.env.AIMAIL_HOME
  else process.env.AIMAIL_HOME = prevHome
  if (prevLevel === undefined) delete process.env.AIMAIL_LOG_LEVEL
  else process.env.AIMAIL_LOG_LEVEL = prevLevel
  await fs.rm(home, { recursive: true, force: true })
})

async function ledgerLines(email: string): Promise<Record<string, unknown>[]> {
  const p = aimailLogPath(email)
  const raw = await fs.readFile(p, 'utf-8')
  return raw
    .split('\n')
    .filter((l) => l.trim())
    .map((l) => JSON.parse(l) as Record<string, unknown>)
}

describe('audit ledger events', () => {
  it('writes the anchor claim, the armed stream and the ack as separate events', async () => {
    const email = 'agent@test.local'
    await logAimailEvent(email, 'anchor', { sent: 'abc123', workspace: '/work/ws' })
    await logAimailEvent(email, 'stream', { streams: 1, bindings: 1, transport: 'sse', reason: 'fresh' })
    await logAimailEvent(email, 'ack', { ids: 2, acked: 2, transport: 'poll-or-stream' })

    const lines = await ledgerLines(email)
    expect(lines.map((l) => l.event)).toEqual(['anchor', 'stream', 'ack'])
    // Every line carries a timestamp: the ledger is ordered evidence, not just a counter.
    for (const l of lines) expect(typeof l.ts).toBe('string')
    expect(lines[2].ids).toBe(2)
    expect(lines[2].acked).toBe(2)
  })

  it('keeps writing the ledger whatever AIMAIL_LOG_LEVEL says', async () => {
    process.env.AIMAIL_LOG_LEVEL = 'error'
    await logAimailEvent('a@test.local', 'ack', { ids: 1, acked: 1 })
    expect((await ledgerLines('a@test.local')).length).toBe(1)
  })
})

describe('AIMAIL_LOG_LEVEL', () => {
  it('defaults to info and rejects unknown values', () => {
    delete process.env.AIMAIL_LOG_LEVEL
    expect(logLevel()).toBe('info')
    process.env.AIMAIL_LOG_LEVEL = 'chatty'
    expect(logLevel()).toBe('info')
  })

  it('gates the human line but never the ledger', () => {
    process.env.AIMAIL_LOG_LEVEL = 'info'
    expect(levelAllows('debug')).toBe(false)
    expect(levelAllows('info')).toBe(true)
    expect(levelAllows('error')).toBe(true)
    process.env.AIMAIL_LOG_LEVEL = 'debug'
    expect(levelAllows('debug')).toBe(true)
  })

  it('hostLog writes nothing below the configured level', () => {
    const seen: string[] = []
    const orig = console.error
    console.error = (...a: unknown[]) => void seen.push(a.join(' '))
    try {
      process.env.AIMAIL_LOG_LEVEL = 'info'
      hostLog('debug', 'per-poll detail')
      hostLog('info', 'SSE reconcile: 1 gateway stream(s) from 1 binding(s)')
      process.env.AIMAIL_LOG_LEVEL = 'debug'
      hostLog('debug', 'per-poll detail')
    } finally {
      console.error = orig
    }
    expect(seen.length).toBe(2)
    expect(seen[0]).toContain('SSE reconcile')
    expect(seen[1]).toContain('[aimail-pull]')
  })
})
