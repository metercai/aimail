/**
 * The workspace witness must survive the TOOL wrapper and reach the gateway.
 *
 * `aimailAddressTool` is the agent-facing `aimail_address` entry; host adapters inject the
 * workspace path as camelCase `workspacePath`. The kernel now computes the
 * AddressWorkspaceBinding-v1 digest (lower(email) + stable HostID + canonical workspace path),
 * registers it with the ClientJoin-v2 proof, and stores it locally for pull claims.
 */
import { afterEach, beforeEach, describe, expect, it } from 'vitest'
import { writeTrustRootsFile } from '../helpers/host-roots.js'
import { createHash } from 'node:crypto'
import { promises as fs } from 'node:fs'
import { createServer, type IncomingMessage, type Server, type ServerResponse } from 'node:http'
import * as os from 'node:os'
import * as path from 'node:path'

import { aimailAddressTool } from '../../src/tools/tools.js'
import {
  getHostIdentity,
  initializeHostIdentity,
  resetHostIdentityForTests,
  setAgentHomeResolver,
} from '../../src/com/host-identity.js'
import { BINDING_FILE } from '../../src/com/contract.js'
import { setProfileDirResolver } from '../../src/com/index.js'

const EMAIL = 'pi@test.local'

let home = ''
let workspace = ''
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
  workspace = path.join(home, 'agent-workspace')
  await fs.mkdir(workspace, { recursive: true })
  prevHome = process.env.HOME
  prevAimail = process.env.AIMAIL_HOME
  process.env.HOME = home
  process.env.AIMAIL_HOME = path.join(home, 'aimail-home')
  const hostHome = path.join(home, '.pi')
  await fs.mkdir(hostHome, { recursive: true })
  setAgentHomeResolver(() => hostHome)
  resetHostIdentityForTests()
  await initializeHostIdentity(hostHome, writeTrustRootsFile(hostHome))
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
      let body: Record<string, unknown> = {}
      try {
        body = raw ? (JSON.parse(raw) as Record<string, unknown>) : {}
      } catch {
        body = { _raw: raw }
      }
      bodies.push(body)
      res.writeHead(200, { 'content-type': 'application/json' })
      res.end(JSON.stringify({
        success: true,
        system_id: 'shared_addr_sys',
        email_address: EMAIL,
        host_id: body.host_id,
        workspace_binding: body.workspace_binding,
        mapping_version: 1,
        binding_state: 'active',
        expires_at: '2099-01-01T00:00:00Z',
        manager_address: 'manager@test.local',
        did_anchor_id: 'a'.repeat(64),
              issuer_did: 'did:key:z6MkTestIssuer',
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
  setAgentHomeResolver(undefined)
  resetHostIdentityForTests()
  await fs.rm(home, { recursive: true, force: true })
})

async function activate(): Promise<Record<string, unknown>> {
  const res = await aimailAddressTool({
    action: 'bind',
    code: 'addr-1111-2222-3333',
    email: EMAIL,
    gatewayUrl: gateway,
    workspacePath: workspace,
  })
  expect(res.success, JSON.stringify(res)).toBe(true)
  expect(bodies.length).toBeGreaterThan(0)
  return bodies[0]!
}

function expectedBinding(hostId: string, canonicalWorkspace: string): string {
  return createHash('sha256')
    .update(`AddressWorkspaceBinding-v1\0${EMAIL}\0${hostId}\0${canonicalWorkspace}`)
    .digest('hex')
}

describe('aimail_address carries the stable HostID and workspace binding', () => {
  it('sends host_id + workspace_binding (ClientJoin-v2) from the camelCase workspacePath alias', async () => {
    const host = await getHostIdentity()
    const body = await activate()
    expect(body.email_address).toBe(EMAIL)
    expect(body.host_id).toBe(host.host_id)
    expect(body.workspace_binding).toBe(expectedBinding(host.host_id, await fs.realpath(workspace)))
    expect(body.anchor_id).toBeUndefined()
    expect(String(body.client_proof_signature ?? '')).not.toBe('')
    expect(String(body.client_proof_nonce ?? '')).not.toBe('')
  })

  it('persists host_id/workspace_binding/mapping_version in the binding', async () => {
    const host = await getHostIdentity()
    await activate()
    const file = path.join(
      process.env.AIMAIL_HOME!,
      'systems',
      'shared_addr_sys',
      EMAIL.replace('@', '_'),
      BINDING_FILE,
    )
    const cfg = JSON.parse(await fs.readFile(file, 'utf-8')) as Record<string, unknown>
    expect(cfg.workspace_path).toBe(workspace)
    expect(cfg.host_id).toBe(host.host_id)
    expect(cfg.workspace_binding).toBe(expectedBinding(host.host_id, await fs.realpath(workspace)))
    expect(cfg.mapping_version).toBe(1)
  })
})
