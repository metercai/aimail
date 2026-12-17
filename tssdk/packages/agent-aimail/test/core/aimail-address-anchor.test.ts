/**
 * The anchor must survive the TOOL wrapper and reach the gateway (L2 defect 3, 2026-11-25).
 *
 * `aimailAddressTool` is the agent-facing `aimail_address` entry; host adapters inject the anchor on
 * it. pi and openclaw inject the camelCase `workspacePath`, while the wrapper only forwarded the
 * snake_case `workspace_path` — so the anchor was silently dropped, the activation carried no
 * `anchor_id`, and the gateway had nothing to enforce for that address.
 *
 * The lifecycle itself is `aimail-tools::lifecycle`'s now and the activation request is made by the
 * kernel, so a stubbed `httpRequest` would never be called. A gateway runs in this process instead:
 * the request body is observed where it is actually sent, which is the only place that proves the
 * anchor made it.
 */
import { afterEach, beforeEach, describe, expect, it } from 'vitest'
import { promises as fs } from 'node:fs'
import { createServer, type IncomingMessage, type Server, type ServerResponse } from 'node:http'
import * as os from 'node:os'
import * as path from 'node:path'

import { aimailAddressTool } from '../../src/tools/tools.js'
import { anchorId } from '../../src/com/anchor-id.js'
import { BINDING_FILE } from '../../src/com/contract.js'
import { setProfileDirResolver } from '../../src/com/index.js'

const EMAIL = 'pi@test.local'
const ANCHOR = '/home/u/.pi/agent'

let home = ''
let prevHome: string | undefined
let prevAimail: string | undefined
let server: Server
let gateway = ''
let bodies: Array<Record<string, unknown>> = []

function readBody(req: IncomingMessage): Promise<string> {
  return new Promise((resolve, reject) => {
    let raw = ''
    req.on('data', chunk => { raw += chunk })
    req.on('end', () => resolve(raw))
    req.on('error', reject)
  })
}

beforeEach(async () => {
  home = await fs.mkdtemp(path.join(os.tmpdir(), 'aimail-anchor-tool-'))
  prevHome = process.env.HOME
  prevAimail = process.env.AIMAIL_HOME
  process.env.HOME = home
  process.env.AIMAIL_HOME = path.join(home, 'aimail-home')
  setProfileDirResolver(() => path.join(home, '.pi'))
  bodies = []
  server = createServer((req, res) => {
    void (async () => {
      const raw = await readBody(req)
      if ((req.url ?? '').includes('/public/activation-code/preflight')) {
        res.writeHead(200, { 'content-type': 'application/json' })
        res.end(JSON.stringify({ valid: true, system_id: 'shared_addr_sys' }))
        return
      }
      try {
        bodies.push(raw ? (JSON.parse(raw) as Record<string, unknown>) : {})
      } catch {
        bodies.push({ _raw: raw })
      }
      res.writeHead(200, { 'content-type': 'application/json' })
      res.end(JSON.stringify({
        system_id: 'shared_addr_sys',
        email_address: EMAIL,
        expires_at: '2099-01-01T00:00:00Z',
        manager_address: 'manager@test.local',
        did_anchor_id: 'a'.repeat(64),
        did_api_anchor_id: 'b'.repeat(64),
        issuer_did: 'did:web:test.local',
      }))
    })()
  })
  await new Promise<void>(resolve => server.listen(0, '127.0.0.1', resolve))
  const address = server.address()
  gateway = `http://127.0.0.1:${typeof address === 'object' && address ? address.port : 0}`
})

afterEach(async () => {
  await new Promise<void>(resolve => { server.close(() => resolve()) })
  if (prevHome === undefined) delete process.env.HOME
  else process.env.HOME = prevHome
  if (prevAimail === undefined) delete process.env.AIMAIL_HOME
  else process.env.AIMAIL_HOME = prevAimail
  setProfileDirResolver(undefined)
  await fs.rm(home, { recursive: true, force: true })
})

async function activate(): Promise<Record<string, unknown>> {
  const res = await aimailAddressTool({
    action: 'bind',
    code: 'addr-1111-2222-3333',
    email: EMAIL,
    gatewayUrl: gateway,
    // The adapter-injected alias (pi passes `piAnchor()` here).
    workspacePath: ANCHOR,
  })
  expect(res.success).toBe(true)
  expect(bodies.length).toBeGreaterThan(0)
  return bodies[0]!
}

describe('aimail_address keeps the injected anchor', () => {
  it('sends anchor_id from the camelCase workspacePath alias', async () => {
    const body = await activate()
    expect(body.email_address).toBe(EMAIL)
    expect(body.anchor_id).toBe(anchorId(EMAIL, ANCHOR))
  })

  it('persists the same anchor in the binding (pull side hashes the same value)', async () => {
    await activate()
    const file = path.join(
      process.env.AIMAIL_HOME!,
      'systems',
      'shared_addr_sys',
      EMAIL.replace('@', '_'),
      BINDING_FILE,
    )
    const cfg = JSON.parse(await fs.readFile(file, 'utf-8')) as Record<string, unknown>
    expect(cfg.workspace_path).toBe(ANCHOR)
    // The header the pull sends must reproduce the hash the gateway stored.
    expect(anchorId(String(cfg.email), String(cfg.workspace_path))).toBe(anchorId(EMAIL, ANCHOR))
  })
})
