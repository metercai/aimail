/**
 * Transport events in the ledger (docs/qa/LOG-AUDIT-2026-11-29.md).
 *
 * A pull loop that armed and then went silent left NO evidence anywhere: `/stream` is not a
 * request/response call, so the gateway logs the frame but the client logs nothing, and the host
 * stderr is swallowed by the host. Measured 2026-11-29 on pi: the ledger showed `stream` and then
 * nothing for 120 s, which could mean "no mail" or "dead link" — indistinguishable. These events
 * make the loop's own outcome auditable per address.
 */
import { describe, it, expect, beforeEach, afterEach } from 'vitest'
import { promises as fs } from 'node:fs'
import * as os from 'node:os'
import * as path from 'node:path'
import { startPolling, type RequestClient } from '../../src/core/address-code.js'
import { aimailLogPath } from '../../src/core/log.js'

let home: string
let prevHome: string | undefined

beforeEach(async () => {
  home = await fs.mkdtemp(path.join(os.tmpdir(), 'audit-transport-'))
  prevHome = process.env.AIMAIL_HOME
  process.env.AIMAIL_HOME = home
})

afterEach(async () => {
  if (prevHome === undefined) delete process.env.AIMAIL_HOME
  else process.env.AIMAIL_HOME = prevHome
  await fs.rm(home, { recursive: true, force: true })
})

async function events(email: string): Promise<Record<string, unknown>[]> {
  const raw = await fs.readFile(aimailLogPath(email), 'utf-8').catch(() => '')
  return raw
    .split('\n')
    .filter((l) => l.trim())
    .map((l) => JSON.parse(l) as Record<string, unknown>)
}

/** Minimal client: `request` answers from a table, `streamRound` from a script. */
function fakeClient(opts: {
  streamRounds?: string[]
  batches?: Array<{ body: unknown; deliveries: Array<{ id: number; email: string; headers: unknown }> }>
  ack?: { success: boolean; acked?: number; status?: number }
}): RequestClient {
  let round = 0
  return {
    baseUrl: 'http://127.0.0.1:1',
    async request(_method, requestPath) {
      if (requestPath.endsWith('/ack')) {
        return { status: 200, acked: opts.ack?.acked ?? 1 } as never
      }
      const batches = opts.batches ?? []
      return { status: 200, batches } as never
    },
    ...(opts.streamRounds
      ? {
          async streamRound() {
            const r = opts.streamRounds![round] ?? 'stay'
            round++
            return r as never
          },
        }
      : {}),
  } as RequestClient
}

describe('transport events in the ledger', () => {
  it('records a dropped stream and the poll round that took over', async () => {
    const email = 'drop@test.local'
    const client = fakeClient({ streamRounds: ['drop'] })
    await startPolling(client, () => undefined, {
      mode: 'auto',
      intervalMs: 5,
      maxRounds: 1,
      logEmail: email,
    })
    const evs = await events(email)
    // An empty poll round logs nothing (it is just a hold); the drop is the evidence.
    expect(evs.map((e) => [e.event, e.reason])).toEqual([['stream_end', 'drop_to_poll']])
  })

  it('records the mail that a poll round delivered, and its ack', async () => {
    const email = 'poll@test.local'
    const client = fakeClient({
      batches: [{ body: { subject: 'hi' }, deliveries: [{ id: 7, email, headers: {} }] }],
    })
    await startPolling(client, () => undefined, {
      mode: 'poll',
      intervalMs: 5,
      maxRounds: 1,
      logEmail: email,
    })
    const evs = await events(email)
    expect(evs.map((e) => e.event)).toEqual(['poll_round', 'ack'])
    expect(evs[1].ids).toBe(1)
  })

  it('records a 409 as an occupied slot, not as a transport error', async () => {
    const email = 'busy@test.local'
    // 'occupied' never downgrades (no poll round), so the script must end the round for the loop to
    // terminate: one 409, then a drop that hands over to the single bounded poll round.
    const client = fakeClient({ streamRounds: ['occupied', 'drop'], batches: [] })
    await startPolling(client, () => undefined, {
      mode: 'auto',
      intervalMs: 5,
      maxRounds: 1,
      logEmail: email,
    })
    const evs = await events(email)
    expect(evs[0]).toMatchObject({ event: 'stream_end', reason: 'occupied' })
  })

  it('writes nothing to the ledger when the caller names no address (never guess)', async () => {
    const client = fakeClient({ streamRounds: ['drop'], batches: [] })
    await startPolling(client, () => undefined, { mode: 'auto', intervalMs: 5, maxRounds: 1 })
    await expect(fs.readdir(home)).resolves.toEqual([])
  })
})
