/**
 * H-03 regression: ServiceConfig carries the pinned attestation trust root with priority
 * AgentConfig binding > system gateway config > environment, and the native send call sees the
 * resolved value through process.env; an absent pin stays absent (the kernel uses its default).
 */
import { afterEach, beforeEach, describe, expect, it } from 'vitest'
import { promises as fs } from 'node:fs'
import * as os from 'node:os'
import * as path from 'node:path'

import { serviceConfigForClient, type RequestClient } from '../../src/com/address-code.js'
import { ATTESTATION_TRUST_ROOT_ENV, saveAgentConfig } from '../../src/com/index.js'
import { sendMail, setAgentIdentity } from '../../src/tools/tools.js'
import { kernel, setKernelForTests } from '../../src/com/native.js'

const SID = 'sys-1'
const EMAIL = 'pin@test.local'
const BINDING_ROOT = 'did:key:z6MkBindingRoot'
const SYSTEM_ROOT = 'did:key:z6MkSystemRoot'
const ENV_ROOT = 'did:key:z6MkEnvRoot'

let home = ''
let prevEnv: string | undefined
let sendCallEnv: string | undefined

function client(): RequestClient {
  return {
    baseUrl: 'https://gw.example',
    identity: EMAIL,
    extraHeaders: { 'X-Aimail-Client-Id': 'z6MkgQB86vLpropjvzbjDknebJTW76GWSXWqCDLqthYfy1Lf' },
    async request() {
      return { status: 200 }
    },
  }
}

beforeEach(async () => {
  home = await fs.mkdtemp(path.join(os.tmpdir(), 'aimail-attest-'))
  prevEnv = process.env.AIMAIL_HOME
  process.env.AIMAIL_HOME = home
  process.env[ATTESTATION_TRUST_ROOT_ENV] = ENV_ROOT
  setAgentIdentity('dsh/1.0')
})

afterEach(async () => {
  if (prevEnv === undefined) delete process.env.AIMAIL_HOME
  else process.env.AIMAIL_HOME = prevEnv
  delete process.env[ATTESTATION_TRUST_ROOT_ENV]
  setKernelForTests(undefined)
  await fs.rm(home, { recursive: true, force: true })
})

describe('serviceConfigForClient attestation_trust_root (H-03)', () => {
  it('prefers the AgentConfig binding over the system config and environment', async () => {
    await saveAgentConfig({
      email: EMAIL, gateway_url: 'https://gw.example', domain: 'test.local', system_id: SID,
      did_mail: 'did:key:m', key_agreement_public_key: 'BwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwc', attestation_trust_root: BINDING_ROOT,
    }, SID)
    const gwDir = path.join(home, 'systems', SID)
    await fs.mkdir(gwDir, { recursive: true })
    await fs.writeFile(path.join(gwDir, 'aimail_gateway.json'), JSON.stringify({ attestation_trust_root: SYSTEM_ROOT })) // file-ownership-allowed: temporary test home, simulating the CLI-owned system config fixture
    const cfg = JSON.parse(serviceConfigForClient(client())) as Record<string, unknown>
    expect(cfg['attestation_trust_root']).toBe(BINDING_ROOT)
  })

  it('falls back to the system gateway config before the environment', async () => {
    await saveAgentConfig({
      email: EMAIL, gateway_url: 'https://gw.example', domain: 'test.local', system_id: SID,
      did_mail: 'did:key:m', key_agreement_public_key: 'BwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwc',
    }, SID)
    const gwDir = path.join(home, 'systems', SID)
    await fs.mkdir(gwDir, { recursive: true })
    await fs.writeFile(path.join(gwDir, 'aimail_gateway.json'), JSON.stringify({ attestation_trust_root: SYSTEM_ROOT })) // file-ownership-allowed: temporary test home, simulating the CLI-owned system config fixture
    const cfg = JSON.parse(serviceConfigForClient(client())) as Record<string, unknown>
    expect(cfg['attestation_trust_root']).toBe(SYSTEM_ROOT)
  })

  it('uses AIMAIL_ATTESTATION_TRUST_ROOT when no config carries a pin', async () => {
    await saveAgentConfig({
      email: EMAIL, gateway_url: 'https://gw.example', domain: 'test.local', system_id: SID,
      did_mail: 'did:key:m', key_agreement_public_key: 'BwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwc',
    }, SID)
    const cfg = JSON.parse(serviceConfigForClient(client())) as Record<string, unknown>
    expect(cfg['attestation_trust_root']).toBe(ENV_ROOT)
  })

  it('omits the field when no pin exists (kernel then uses its compiled root)', async () => {
    delete process.env[ATTESTATION_TRUST_ROOT_ENV]
    const cfg = JSON.parse(serviceConfigForClient(client())) as Record<string, unknown>
    expect('attestation_trust_root' in cfg).toBe(false)
  })
})

describe('native send attestation env sync (H-03)', () => {
  async function stubSend(): Promise<void> {
    const real = kernel()
    setKernelForTests({
      ...real,
      toolSendMail: async () => {
        sendCallEnv = process.env[ATTESTATION_TRUST_ROOT_ENV]
        return JSON.stringify({ success: true, message_id: '<m@test.local>', sender: EMAIL })
      },
    })
  }

  it('syncs the binding pin to process.env before the native send call', async () => {
    await saveAgentConfig({
      email: EMAIL, gateway_url: 'https://gw.example', domain: 'test.local', system_id: SID,
      did_mail: 'did:key:m', key_agreement_public_key: 'BwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwc', agent_id: 'pin',
      attestation_trust_root: BINDING_ROOT,
    }, SID)
    await stubSend()
    sendCallEnv = undefined
    await sendMail({ systemId: SID, email: EMAIL }, { to: 'a@x', subject: 's', body: 'b' })
    expect(sendCallEnv).toBe(BINDING_ROOT)
  })

  it('leaves the env unset when no pin is configured anywhere', async () => {
    await saveAgentConfig({
      email: EMAIL, gateway_url: 'https://gw.example', domain: 'test.local', system_id: SID,
      did_mail: 'did:key:m', key_agreement_public_key: 'BwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwc', agent_id: 'pin',
    }, SID)
    delete process.env[ATTESTATION_TRUST_ROOT_ENV]
    await stubSend()
    sendCallEnv = 'sentinel'
    await sendMail({ systemId: SID, email: EMAIL }, { to: 'a@x', subject: 's', body: 'b' })
    expect(sendCallEnv).toBeUndefined()
  })
})
