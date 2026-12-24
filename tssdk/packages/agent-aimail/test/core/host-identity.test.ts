import { describe, expect, it } from 'vitest'
import { writeTrustRootsFile } from '../helpers/host-roots.js'
import * as os from 'node:os'
import * as fs from 'node:fs'
import * as path from 'node:path'
import {
  currentHostHome,
  getHostDid,
  getHostId,
  getHostIdentity,
  initializeHostIdentity,
  openHostIdentity,
  resetHostIdentityForTests,
  setAgentHomeResolver,
} from '../../src/com/host-identity.js'

function tempDir(prefix: string): string {
  return fs.mkdtempSync(path.join(os.tmpdir(), prefix))
}

describe('Host identity lifecycle', () => {
  it('requires an explicit initialization and then opens the same Host', async () => {
    const profile = tempDir('aimail-host-profile-')
    try {
      setAgentHomeResolver(() => profile)
      await expect(getHostIdentity()).rejects.toThrow()
      expect(fs.existsSync(path.join(profile, '.aimail-host', 'host-state.json'))).toBe(false)

      const first = await initializeHostIdentity(undefined, writeTrustRootsFile(profile))
      expect(first.host_id).toMatch(/^host_[0-9a-f]{64}$/)
      expect(first.host_did).toMatch(/^z6Mk/)
      expect(await getHostId()).toBe(first.host_id)
      expect(await getHostDid()).toBe(first.host_did)

      resetHostIdentityForTests()
      expect(await getHostIdentity()).toEqual(first)
      const opened = await openHostIdentity(profile)
      expect(opened.host_id).toBe(first.host_id)
      expect(opened.host_did).toBe(first.host_did)
    } finally {
      setAgentHomeResolver(undefined)
      resetHostIdentityForTests()
      fs.rmSync(profile, { recursive: true, force: true })
    }
  })

  it('gives different host homes different HostIDs', async () => {
    const first = tempDir('aimail-host-a-')
    const second = tempDir('aimail-host-b-')
    try {
      const a = await initializeHostIdentity(first, writeTrustRootsFile(first))
      const b = await initializeHostIdentity(second, writeTrustRootsFile(second))
      expect(a.host_id).not.toBe(b.host_id)
      expect(a.host_did).not.toBe(b.host_did)
    } finally {
      setAgentHomeResolver(undefined)
      resetHostIdentityForTests()
      fs.rmSync(first, { recursive: true, force: true })
      fs.rmSync(second, { recursive: true, force: true })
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
      resetHostIdentityForTests()
      if (prevAgentHome === undefined) delete process.env.AIMAIL_AGENT_HOME
      else process.env.AIMAIL_AGENT_HOME = prevAgentHome
      fs.rmSync(profile, { recursive: true, force: true })
    }
  })
})
