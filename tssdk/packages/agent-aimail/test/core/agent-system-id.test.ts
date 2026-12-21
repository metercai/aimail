import { describe, expect, it } from 'vitest'
import * as os from 'node:os'
import * as fs from 'node:fs'
import * as path from 'node:path'
import {
  currentHostHome,
  deriveHostId,
  getAgentSystemId,
  getHostId,
  getHostIdentity,
  resetAgentSystemIdForTests,
  setAgentHomeResolver,
} from '../../src/com/agent-system-id.js'

function tempDir(prefix: string): string {
  return fs.mkdtempSync(path.join(os.tmpdir(), prefix))
}

describe('Host identity derivation', () => {
  it('returns a stable HostID and HostDID for one host home', async () => {
    const profile = tempDir('aimail-host-profile-')
    const aimailHome = tempDir('aimail-host-home-')
    const prevHome = process.env.AIMAIL_HOME
    const prevAgentHome = process.env.AIMAIL_AGENT_HOME
    const prevFp = process.env.AIMAIL_HARDWARE_FINGERPRINT
    process.env.AIMAIL_HOME = aimailHome
    delete process.env.AIMAIL_AGENT_HOME
    process.env.AIMAIL_HARDWARE_FINGERPRINT = 'host-test-machine'
    try {
      setAgentHomeResolver(() => profile)
      const first = await getHostIdentity()
      expect(first.host_id).toMatch(/^host_[0-9a-f]{64}$/)
      expect(first.host_did).toMatch(/^z6Mk/)
      expect(await getHostId()).toBe(first.host_id)
      expect(await getAgentSystemId()).toBe(first.host_did)
      expect(deriveHostId(profile)).toBe(first.host_id)
      resetAgentSystemIdForTests()
      expect(await getHostIdentity()).toEqual(first)
    } finally {
      setAgentHomeResolver(undefined)
      resetAgentSystemIdForTests()
      if (prevHome === undefined) delete process.env.AIMAIL_HOME
      else process.env.AIMAIL_HOME = prevHome
      if (prevAgentHome === undefined) delete process.env.AIMAIL_AGENT_HOME
      else process.env.AIMAIL_AGENT_HOME = prevAgentHome
      if (prevFp === undefined) delete process.env.AIMAIL_HARDWARE_FINGERPRINT
      else process.env.AIMAIL_HARDWARE_FINGERPRINT = prevFp
      fs.rmSync(profile, { recursive: true, force: true })
      fs.rmSync(aimailHome, { recursive: true, force: true })
    }
  })

  it('derives different HostIDs for different host homes', async () => {
    const first = tempDir('aimail-host-a-')
    const second = tempDir('aimail-host-b-')
    const aimailHome = tempDir('aimail-host-home-')
    const prevHome = process.env.AIMAIL_HOME
    const prevFp = process.env.AIMAIL_HARDWARE_FINGERPRINT
    process.env.AIMAIL_HOME = aimailHome
    delete process.env.AIMAIL_AGENT_HOME
    process.env.AIMAIL_HARDWARE_FINGERPRINT = 'host-test-machine'
    try {
      setAgentHomeResolver(() => first)
      const a = await getHostIdentity()
      resetAgentSystemIdForTests()
      setAgentHomeResolver(() => second)
      const b = await getHostIdentity()
      expect(a.host_id).not.toBe(b.host_id)
      expect(a.host_did).not.toBe(b.host_did)
    } finally {
      setAgentHomeResolver(undefined)
      resetAgentSystemIdForTests()
      if (prevHome === undefined) delete process.env.AIMAIL_HOME
      else process.env.AIMAIL_HOME = prevHome
      if (prevFp === undefined) delete process.env.AIMAIL_HARDWARE_FINGERPRINT
      else process.env.AIMAIL_HARDWARE_FINGERPRINT = prevFp
      fs.rmSync(first, { recursive: true, force: true })
      fs.rmSync(second, { recursive: true, force: true })
      fs.rmSync(aimailHome, { recursive: true, force: true })
    }
  })

  it('rekeys a lost Host key under the same stable HostID', async () => {
    const profile = tempDir('aimail-host-profile-')
    const aimailHome = tempDir('aimail-host-home-')
    const prevHome = process.env.AIMAIL_HOME
    const prevAgentHome = process.env.AIMAIL_AGENT_HOME
    const prevFp = process.env.AIMAIL_HARDWARE_FINGERPRINT
    process.env.AIMAIL_HOME = aimailHome
    delete process.env.AIMAIL_AGENT_HOME
    process.env.AIMAIL_HARDWARE_FINGERPRINT = 'host-rekey-machine'
    try {
      setAgentHomeResolver(() => profile)
      const first = await getHostIdentity()
      const keysDir = path.join(aimailHome, 'hosts', first.host_id, 'did', 'keys')
      const keyDirs = fs
        .readdirSync(keysDir, { withFileTypes: true })
        .filter((entry) => entry.isDirectory())
        .map((entry) => entry.name)
      expect(keyDirs.length).toBeGreaterThan(0)
      for (const keyDir of keyDirs) {
        fs.rmSync(path.join(keysDir, keyDir, 'seed'))
      }
      resetAgentSystemIdForTests()
      const recovered = await getHostIdentity()
      expect(recovered.host_id).toBe(first.host_id)
      expect(recovered.host_did).not.toBe(first.host_did)
      expect(recovered.host_did).toMatch(/^z6Mk/)
    } finally {
      setAgentHomeResolver(undefined)
      resetAgentSystemIdForTests()
      if (prevHome === undefined) delete process.env.AIMAIL_HOME
      else process.env.AIMAIL_HOME = prevHome
      if (prevAgentHome === undefined) delete process.env.AIMAIL_AGENT_HOME
      else process.env.AIMAIL_AGENT_HOME = prevAgentHome
      if (prevFp === undefined) delete process.env.AIMAIL_HARDWARE_FINGERPRINT
      else process.env.AIMAIL_HARDWARE_FINGERPRINT = prevFp
      fs.rmSync(profile, { recursive: true, force: true })
      fs.rmSync(aimailHome, { recursive: true, force: true })
    }
  })

  it('uses the agent home resolver for the host profile home', async () => {
    const profile = tempDir('aimail-host-profile-')
    const prevAgentHome = process.env.AIMAIL_AGENT_HOME
    delete process.env.AIMAIL_AGENT_HOME
    try {
      setAgentHomeResolver(() => profile)
      expect(await currentHostHome()).toBe(profile)
    } finally {
      setAgentHomeResolver(undefined)
      resetAgentSystemIdForTests()
      if (prevAgentHome === undefined) delete process.env.AIMAIL_AGENT_HOME
      else process.env.AIMAIL_AGENT_HOME = prevAgentHome
      fs.rmSync(profile, { recursive: true, force: true })
    }
  })
})
