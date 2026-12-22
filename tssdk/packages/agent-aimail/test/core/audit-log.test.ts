/**
 * Audit-log contract for the SDK (docs/qa/LOG-AUDIT-2026-11-29.md).
 *
 * The ledger `agentmail.log` is the surface a test or an operator judges the SDK from, so the four
 * events that used to be invisible there — stream armed, mail acked, anchor claimed — are pinned
 * here. They exist because the L2/L3 fixtures had to poll the gateway database or grep the host's
 * stderr to answer the same questions, and both of those miss the event window.
 */
import { resetAgentSystemIdForTests, setHostIdentityForTests } from '../../src/com/agent-system-id.js'
import { describe, it, expect, beforeEach, afterEach } from 'vitest'
import { promises as fs } from 'node:fs'
import * as os from 'node:os'
import * as path from 'node:path'
import {
  aimailLogPath,
  appendSystemLog,
  hostLog,
  levelAllows,
  logAimailEvent,
  logLevel,
} from '../../src/com/log.js'

let home: string
let prevHome: string | undefined
let prevLevel: string | undefined
let prevAsid: string | undefined

beforeEach(async () => {
  home = await fs.mkdtemp(path.join(os.tmpdir(), 'audit-log-'))
  prevHome = process.env.AIMAIL_HOME
  process.env.AIMAIL_HOME = home
  prevLevel = process.env.AIMAIL_LOG_LEVEL
  prevAsid = process.env.AIMAIL_AGENT_SYSTEM_ID
  setHostIdentityForTests({ host_id: 'host_0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef', host_did: 'z6MknKfAWRfKdkqysi7Qa69eypvLM63cqeVtWykeh1CNAnUV' })
})

afterEach(async () => {
  if (prevHome === undefined) delete process.env.AIMAIL_HOME
  else process.env.AIMAIL_HOME = prevHome
  if (prevLevel === undefined) delete process.env.AIMAIL_LOG_LEVEL
  else process.env.AIMAIL_LOG_LEVEL = prevLevel
  if (prevAsid === undefined) delete process.env.AIMAIL_AGENT_SYSTEM_ID
  else process.env.AIMAIL_AGENT_SYSTEM_ID = prevAsid
  resetAgentSystemIdForTests()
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

// Audit L-02: both ledger sinks keep their file private (0600) and their direct parent directory
// private (0700), including when the file/dir already exist with looser modes. Windows has no
// POSIX mode bits, so the mode assertions run on POSIX only.
describe.skipIf(process.platform === 'win32')('audit ledger permissions', () => {
  const modeOf = async (p: string): Promise<number> => (await fs.stat(p)).mode & 0o777
  const systemLogPath = (): string => path.join(home, 'logs', 'aimail-z6MknKfAWRfKdkqysi7Qa69eypvLM63cqeVtWykeh1CNAnUV.log')

  it('creates the per-address log file 0600 and its directory 0700', async () => {
    const email = 'perms@test.local'
    await logAimailEvent(email, 'ack', { ids: 1, acked: 1 })

    const p = aimailLogPath(email)
    expect(await modeOf(p)).toBe(0o600)
    expect(await modeOf(path.dirname(p))).toBe(0o700)
    const [line] = await ledgerLines(email)
    expect(line.event).toBe('ack')
  })

  it('tightens an existing loose per-address log file and directory without losing appends', async () => {
    const email = 'perms@test.local'
    const p = aimailLogPath(email)
    const dir = path.dirname(p)
    await fs.mkdir(dir, { recursive: true })
    await fs.chmod(dir, 0o755)
    const existing = JSON.stringify({ ts: '2026-01-01T00:00:00.000Z', event: 'anchor' }) + '\n'
    await fs.writeFile(p, existing, 'utf-8')
    await fs.chmod(p, 0o644)

    await logAimailEvent(email, 'ack', { ids: 1, acked: 1 })

    expect(await modeOf(p)).toBe(0o600)
    expect(await modeOf(dir)).toBe(0o700)
    const lines = await ledgerLines(email)
    expect(lines.map((l) => l.event)).toEqual(['anchor', 'ack'])
  })

  it('creates the system log file 0600 and its directory 0700', async () => {
    await appendSystemLog({ event: 'probe', ok: true })

    const p = systemLogPath()
    expect(await modeOf(p)).toBe(0o600)
    expect(await modeOf(path.dirname(p))).toBe(0o700)
    const raw = await fs.readFile(p, 'utf-8')
    const line = JSON.parse(raw.trim()) as Record<string, unknown>
    expect(line.src).toBe('sdk')
    expect(line.event).toBe('probe')
  })

  it('tightens an existing loose system log file and directory without losing appends', async () => {
    const p = systemLogPath()
    const dir = path.dirname(p)
    await fs.mkdir(dir, { recursive: true })
    await fs.chmod(dir, 0o755)
    const existing = JSON.stringify({ ts: '2026-01-01T00:00:00.000Z', src: 'sdk', event: 'anchor' }) + '\n'
    await fs.writeFile(p, existing, 'utf-8')
    await fs.chmod(p, 0o644)

    await appendSystemLog({ event: 'probe' })

    expect(await modeOf(p)).toBe(0o600)
    expect(await modeOf(dir)).toBe(0o700)
    const raw = await fs.readFile(p, 'utf-8')
    expect(raw.split('\n').filter((l) => l.trim()).length).toBe(2)
  })
})
