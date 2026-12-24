/**
 * H-07 regression through the REAL kernel: a GatewayClient pointed at the client pull surface with
 * `X-Aimail-Client-Id` in extraHeaders obtains the client-key signature headers, with the anchor
 * claim included in the signed input. Previously extraHeaders were merged after signing and the
 * anchor/client id never reached `signedHeadersJson`, so no client signature was produced.
 */
import { afterEach, beforeEach, describe, expect, it } from 'vitest'
import { writeTrustRootsFile } from '../helpers/host-roots.js'
import { promises as fs } from 'node:fs'
import * as os from 'node:os'
import * as path from 'node:path'

import { GatewayClient } from '../../src/com/gateway.js'
import { workspaceBindingHeader } from '../../src/com/workspace-binding.js'
import { saveAgentConfig } from '../../src/com/index.js'
import { kernel } from '../../src/com/native.js'

const EMAIL = 'client@test.local'
const GW = 'https://gw.example'
const WORKSPACE_BINDING = '1ca93fb661cba2d5a7e8cccfc261e72411b641880e5b4cd90412966cc5cb3fe4'
let home = ''
let prevAimail: string | undefined

beforeEach(async () => {
  home = await fs.mkdtemp(path.join(os.tmpdir(), 'aimail-clientsig-'))
  prevAimail = process.env.AIMAIL_HOME
  process.env.AIMAIL_HOME = home
})

afterEach(async () => {
  if (prevAimail === undefined) delete process.env.AIMAIL_HOME
  else process.env.AIMAIL_HOME = prevAimail
  await fs.rm(home, { recursive: true, force: true })
})

describe('real kernel client signature (H-07)', () => {
  it('signs /api/v1/aimail-client/* with the client key and anchor claims', async () => {
    const profile = path.join(home, 'profile')
    await fs.mkdir(profile, { recursive: true })
    const host = JSON.parse(kernel().initializeHostIdentity(profile, writeTrustRootsFile(profile))) as {
      host_id: string
      host_did: string
    }
    const clientId = host.host_did
    expect(clientId).toMatch(/^z6Mk/)
    await saveAgentConfig({
      email: EMAIL,
      gateway_url: GW,
      domain: 'test.local',
      system_id: 'sys-1',
      host_did: clientId,
      host_id: host.host_id,
      workspace_binding: WORKSPACE_BINDING,
      did_mail: 'did:key:test-mail',
      key_agreement_public_key: 'BwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwc',
      agent_id: 'client',
      workspace_path: '/work/client',
    }, 'sys-1')
    const anchor = workspaceBindingHeader([{ email: EMAIL, workspace_binding: WORKSPACE_BINDING }])
    let captured: Record<string, string> | undefined
    const client = new GatewayClient(GW, 30_000, EMAIL, {
      pendingPath: '/api/v1/aimail-client/pending',
      extraHeaders: {
        'X-Aimail-Client-Id': clientId,
        'X-Aimail-Anchor': anchor,
      },
      fetchImpl: async (_url, init) => {
        captured = init.headers
        return { status: 200, text: async () => JSON.stringify({ status: 200, batches: [] }) }
      },
    })
    const res = await client.request('GET', '/api/v1/aimail-client/pending')
    expect(res.status).toBe(200)
    expect(captured).toBeDefined()
    for (const name of ['X-Aimail-Client-Signature', 'X-Aimail-Timestamp', 'X-Aimail-Nonce']) {
      expect(captured![name], name).toBeTruthy()
    }
    expect(captured!['X-Aimail-Client-Id']).toBe(clientId)
    expect(captured!['X-Aimail-Anchor']).toBe(anchor)
    // The client surface must use the client key, never an address DID signature.
    expect(captured!['X-Aimail-Did']).toBeUndefined()
    expect(captured!['X-Aimail-Signature']).toBeUndefined()
  })
})
