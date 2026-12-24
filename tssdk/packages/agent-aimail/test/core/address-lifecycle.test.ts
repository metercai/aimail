/**
 * `aimailAddress(action=...)` lifecycle — the single agent-facing entry
 * (parity: pysdk `aimail_address`). Hermetic: loopback stand-in gateway,
 * scratch HOME/AIMAIL_HOME.
 *
 * Mirrors the G-domain acceptance lines:
 * - bind: active + no code = 0 gateway calls, file untouched, pointer (re)written;
 *   a supplied code always reaches the Gateway;
 * - archived + no code = code_required (no local restore);
 * - bind ③ cloud: one gateway call, register-isomorphic persist;
 * - pause/resume: local flag only (0 gateway calls); resume re-fires the
 *   in-process hot-add hook;
 * - unbind: Gateway release, then archive (key bytes survive, 0600) + pointer cleared only on
 *   email match; a failed release retains the local binding;
 * - no local trace + no code ⇒ not-bound (never guessed);
 * - bad action / missing email ⇒ explicit failure.
 */
import { describe, it, expect, beforeEach, afterEach } from 'vitest'
import { writeTrustRootsFile } from '../helpers/host-roots.js'
import { promises as fs } from 'node:fs'
import * as http from 'node:http'
import * as os from 'node:os'
import * as path from 'node:path'
import { aimailAddressTool } from '../../src/tools/tools.js'
import {
  archiveLocalBinding,
  setProfileDirResolver,
  BINDING_ARCHIVED_SUFFIX,
} from '../../src/com/address-code.js'
import { onBindingCreated } from '../../src/com/binding-hooks.js'
import { POINTER_FILE, BINDING_FILE } from '../../src/com/contract.js'
import {
  initializeHostIdentity,
  resetHostIdentityForTests,
  setHostIdentityForTests,
} from '../../src/com/host-identity.js'

const SID = 'shared_addr_ts123'
const ADDR = 'ts-agent@e2e.local'

let home: string
let workspace: string
let prevHome: string | undefined
let prevAimail: string | undefined
let prevGwUrl: string | undefined
let prevAimailAgentHome: string | undefined

/** Loopback stand-in for POST /api/v1/activate-address-code. */
function startGateway(body: Record<string, unknown> = {}, status = 200) {
  const seen: Array<{ path: string; body: Record<string, unknown> }> = []
  const srv = http.createServer((req, res) => {
    const chunks: Buffer[] = []
    req.on('data', (c: Buffer) => chunks.push(c))
    req.on('end', () => {
      let parsed: Record<string, unknown> = {}
      try {
        parsed = JSON.parse(Buffer.concat(chunks).toString('utf8') || '{}') as Record<string, unknown>
      } catch {
        parsed = {}
      }
      if ((req.url ?? '').includes('/public/activation-code/preflight')) {
        const preflight = Buffer.from(JSON.stringify({ valid: true, system_id: SID }))
        res.writeHead(200, { 'Content-Type': 'application/json', 'Content-Length': String(preflight.length) })
        res.end(preflight)
        return
      }
      seen.push({ path: req.url ?? '', body: parsed })
      let responseBody: Record<string, unknown> = body
      if ((req.url ?? '').includes('/address/workspace-binding/release')) {
        responseBody = {
          status: 'released',
          email_address: parsed.email_address,
          host_id: parsed.host_id,
          workspace_binding: parsed.workspace_binding,
          binding_state: 'unbound',
          mapping_version: 1,
          ...body,
        }
      } else if ((req.url ?? '').includes('/activate-address-code')) {
        responseBody = {
          success: true,
          host_id: parsed.host_id,
          workspace_binding: parsed.workspace_binding,
          mapping_version: 1,
          binding_state: 'active',
          ...body,
        }
      }
      const payload = Buffer.from(JSON.stringify(responseBody))
      res.writeHead(status, { 'Content-Type': 'application/json', 'Content-Length': String(payload.length) })
      res.end(payload)
    })
  })
  return new Promise<{ url: string; seen: typeof seen; close: () => Promise<void> }>((resolve) => {
    srv.listen(0, '127.0.0.1', () => {
      const port = (srv.address() as { port: number }).port
      resolve({
        url: `http://127.0.0.1:${port}`,
        seen,
        close: () => new Promise<void>((r) => srv.close(() => r())),
      })
    })
  })
}

const ok = {
  system_id: SID,
  email_address: ADDR,
  expires_at: '2026-12-31T00:00:00Z',
  did_anchor_id: 'a'.repeat(64),
  issuer_did: 'did:web:test.local',
}

/** The active binding path under the scratch home. */
function bindingPath(): string {
  return path.join(process.env.AIMAIL_HOME!, 'systems', SID,
    `${ADDR.split('@')[0]}_e2e.local`, BINDING_FILE)
}

async function sha256(p: string): Promise<string> {
  // crypto-free: a stable byte fingerprint is enough for an unchanged-file assertion
  const buf = await fs.readFile(p)
  let h = 0
  for (const b of buf) h = (h * 31 + b) >>> 0
  return `${buf.length}:${h}`
}

beforeEach(async () => {
  home = await fs.mkdtemp(path.join(os.tmpdir(), 'mail-core-lifecycle-'))
  workspace = path.join(home, 'workspace')
  await fs.mkdir(workspace, { recursive: true })
  prevHome = process.env.HOME
  prevAimail = process.env.AIMAIL_HOME
  prevGwUrl = process.env.AIMAIL_GW_URL
  prevAimailAgentHome = process.env.AIMAIL_AGENT_HOME
  process.env.HOME = home
  process.env.AIMAIL_HOME = path.join(home, 'aimail-home')
  setProfileDirResolver(undefined)
  const hostProfile = path.join(home, 'host-profile')
  await fs.mkdir(hostProfile, { recursive: true })
  process.env.AIMAIL_AGENT_HOME = hostProfile
  resetHostIdentityForTests()
  await initializeHostIdentity(hostProfile, writeTrustRootsFile(hostProfile))
})

afterEach(async () => {
  if (prevHome === undefined) delete process.env.HOME
  else process.env.HOME = prevHome
  if (prevAimail === undefined) delete process.env.AIMAIL_HOME
  else process.env.AIMAIL_HOME = prevAimail
  if (prevGwUrl === undefined) delete process.env.AIMAIL_GW_URL
  else process.env.AIMAIL_GW_URL = prevGwUrl
  if (prevAimailAgentHome === undefined) delete process.env.AIMAIL_AGENT_HOME
  else process.env.AIMAIL_AGENT_HOME = prevAimailAgentHome
  setProfileDirResolver(undefined)
  resetHostIdentityForTests()
  await fs.rm(home, { recursive: true, force: true })
})

describe('aimailAddress — input validation', () => {
  it('bad-action is explicit', async () => {
    const r = await aimailAddressTool({ action: 'destroy', email: ADDR })
    expect(r.success).toBe(false)
    expect(r.reason).toBe('bad-action')
  })

  it('missing-email is explicit', async () => {
    const r = await aimailAddressTool({ action: 'bind' })
    expect(r.success).toBe(false)
    expect(r.reason).toBe('missing-email')
  })
})

describe('aimailAddress — bind', () => {
  it('③ cloud activation: one gateway call, binding persists, pointer lands', async () => {
    const gw = await startGateway(ok)
    try {
      const pf = path.join(home, 'pf')
      const r = await aimailAddressTool({
        action: 'bind', workspacePath: workspace, code: 'addr-ts', email: ADDR, gateway_url: gw.url, profile_home: pf,
      })
      expect(r.success, JSON.stringify(r)).toBe(true)
      expect(r.system_id).toBe(SID)
      expect(gw.seen).toHaveLength(1)
      expect(gw.seen[0].path).toBe('/api/v1/activate-address-code')
      expect(gw.seen[0].body).toMatchObject({ code: 'addr-ts', email_address: ADDR })

      const bp = bindingPath()
      const cfg = JSON.parse(await fs.readFile(bp, 'utf8')) as Record<string, unknown>
      expect(cfg.did_mail).toBeTruthy()
      expect(cfg.key_agreement_public_key).toBeTruthy()
      expect((await fs.stat(bp)).mode & 0o777).toBe(0o600)

      const ptr = path.join(pf, POINTER_FILE)
      expect(JSON.parse(await fs.readFile(ptr, 'utf8'))).toEqual({ system_id: SID, email: ADDR })
    } finally {
      await gw.close()
    }
  })

  it('① idempotent: second bind = 0 gateway calls, file untouched, pointer (re)written', async () => {
    const gw = await startGateway(ok)
    try {
      const pf = path.join(home, 'pf')
      const first = await aimailAddressTool({
        action: 'bind', workspacePath: workspace, code: 'addr-ts', email: ADDR, gateway_url: gw.url, profile_home: pf,
      })
      expect(first.success, JSON.stringify(first)).toBe(true)
      const hash1 = await sha256(bindingPath())

      // simulate a deleted pointer → the bind must self-heal it
      await fs.unlink(path.join(pf, POINTER_FILE))

      const second = await aimailAddressTool({
        action: 'bind', workspacePath: workspace, email: ADDR, profile_home: pf,
      })
      expect(second.success).toBe(true)
      expect(second.reason).toBe('already_bound')
      expect(second.gateway_calls).toBe(0)
      // exactly one gateway call for the whole session (the first bind)
      expect(gw.seen).toHaveLength(1)
      expect(await sha256(bindingPath())).toBe(hash1)
      expect(second.pointer_written).toBe(true)
      expect(second.pointer_path).toBe(path.join(pf, POINTER_FILE))
    } finally {
      await gw.close()
    }
  })

  it('① a supplied code with an existing binding goes to the Gateway (renewal/key rotation)', async () => {
    const gw = await startGateway(ok)
    try {
      const first = await aimailAddressTool({ action: 'bind', workspacePath: workspace, code: 'addr-1', email: ADDR, gateway_url: gw.url })
      expect(first.success, JSON.stringify(first)).toBe(true)
      const r = await aimailAddressTool({
        action: 'bind', workspacePath: workspace, code: 'addr-2', email: ADDR, gateway_url: gw.url,
      })
      expect(r.success, JSON.stringify(r)).toBe(true)
      expect(r.reason).toBe('activated')
      expect(gw.seen).toHaveLength(2)
      expect(gw.seen[1].path).toBe('/api/v1/activate-address-code')
    } finally {
      await gw.close()
    }
  })

  it('② an archived binding is never restored without a code', async () => {
    const gw = await startGateway(ok)
    try {
      await aimailAddressTool({ action: 'bind', workspacePath: workspace, code: 'addr-ts', email: ADDR, gateway_url: gw.url })
      const unbound = await aimailAddressTool({ action: 'unbind', email: ADDR, workspacePath: workspace })
      expect(unbound.success, JSON.stringify(unbound)).toBe(true)
      expect(gw.seen).toHaveLength(2) // activation + owner release

      const pf = path.join(home, 'pf')
      const r = await aimailAddressTool({ action: 'bind', workspacePath: workspace, email: ADDR, profile_home: pf })
      expect(r.success).toBe(false)
      expect(r.reason).toBe('code_required')
      expect(r.error_code).toBe('CODE_REQUIRED')
      expect(gw.seen).toHaveLength(2)
    } finally {
      await gw.close()
    }
  })

  it('no local trace + no code ⇒ not-bound + NO_ACTIVATION_CONTEXT envelope', async () => {
    const r = await aimailAddressTool({ action: 'bind', workspacePath: workspace, email: ADDR })
    expect(r.success).toBe(false)
    expect(r.reason).toBe('not-bound')
    // typed envelope: stable code + behaviour hint, never retryable
    expect(r.error_code).toBe('NO_ACTIVATION_CONTEXT')
    expect(r.retryable).toBe(false)
    expect(r.hint).toBeTruthy()
  })

  it('no local trace + code but no gateway URL ⇒ gateway-url-required', async () => {
    const r = await aimailAddressTool({ action: 'bind', workspacePath: workspace, code: 'addr-x', email: ADDR })
    expect(r.success).toBe(false)
    expect(r.reason).toBe('gateway-url-required')
  })

  it('gateway URL falls back to AIMAIL_GW_URL', async () => {
    const gw = await startGateway(ok)
    try {
      process.env.AIMAIL_GW_URL = gw.url
      const r = await aimailAddressTool({ action: 'bind', workspacePath: workspace, code: 'addr-ts', email: ADDR })
      expect(r.success, JSON.stringify(r)).toBe(true)
      expect(gw.seen).toHaveLength(1)
    } finally {
      await gw.close()
    }
  })

  it('the profile-dir resolver owns the pointer when profileHome is omitted', async () => {
    const gw = await startGateway(ok)
    try {
      const pf = path.join(home, 'resolved')
      setProfileDirResolver(() => pf)
      const r = await aimailAddressTool({ action: 'bind', workspacePath: workspace, code: 'addr-ts', email: ADDR, gateway_url: gw.url })
      expect(r.success, JSON.stringify(r)).toBe(true)
      expect(r.pointer_written).toBe(true)
      expect(r.pointer_path).toBe(path.join(pf, POINTER_FILE))
    } finally {
      await gw.close()
    }
  })

  it('an explicit profileHome wins over the resolver', async () => {
    const gw = await startGateway(ok)
    try {
      setProfileDirResolver(() => path.join(home, 'resolver-should-lose'))
      const explicit = path.join(home, 'explicit')
      const r = await aimailAddressTool({
        action: 'bind', workspacePath: workspace, code: 'addr-ts', email: ADDR, gateway_url: gw.url, profile_home: explicit,
      })
      expect(r.success, JSON.stringify(r)).toBe(true)
      expect(r.pointer_path).toBe(path.join(explicit, POINTER_FILE))
    } finally {
      await gw.close()
    }
  })

  it('no resolver + no explicit home ⇒ no pointer side effect (binding still lands)', async () => {
    const gw = await startGateway(ok)
    try {
      const r = await aimailAddressTool({ action: 'bind', workspacePath: workspace, code: 'addr-ts', email: ADDR, gateway_url: gw.url })
      expect(r.success, JSON.stringify(r)).toBe(true)
      expect(r.pointer_written).toBe(false)
      expect(r.pointer_path).toBe('')
    } finally {
      await gw.close()
    }
  })
})

describe('aimailAddress — pause / resume', () => {
  async function bindViaCode (url: string): Promise<void> {
    const r = await aimailAddressTool({ action: 'bind', workspacePath: workspace, code: 'addr-ts', email: ADDR, gateway_url: url })
    expect(r.success, JSON.stringify(r)).toBe(true)
  }

  it('pause flips the local flag only; idempotent; unbind-then-pause ⇒ not-bound', async () => {
    const gw = await startGateway(ok)
    try {
      await bindViaCode(gw.url)
      const bp = bindingPath()

      const p1 = await aimailAddressTool({ action: 'pause', email: ADDR, workspacePath: workspace })
      expect(p1.success).toBe(true)
      expect(p1.reason).toBe('paused')
      expect(gw.seen).toHaveLength(1) // pause made no gateway call

      let cfg = JSON.parse(await fs.readFile(bp, 'utf8')) as Record<string, unknown>
      expect(cfg.paused).toBe(true)

      const p2 = await aimailAddressTool({ action: 'pause', email: ADDR, workspacePath: workspace })
      expect(p2.success).toBe(true)
      expect(p2.reason).toBe('already-paused')

      const un = await aimailAddressTool({ action: 'unbind', email: ADDR, workspacePath: workspace })
      expect(un.success).toBe(true)
      expect(un.reason).toBe('archived')

      const p3 = await aimailAddressTool({ action: 'pause', email: ADDR, workspacePath: workspace })
      expect(p3.success).toBe(false)
      expect(p3.reason).toBe('not-bound')
    } finally {
      await gw.close()
    }
  })

  it('resume clears the flag (0 gateway calls) and re-fires the hot-add hook', async () => {
    const gw = await startGateway(ok)
    try {
      let hotAdds = 0
      const off = onBindingCreated(async () => { hotAdds++ })
      try {
        await bindViaCode(gw.url)
        const afterBind = hotAdds // the bind persist chain already fired once
        expect(afterBind).toBe(1)

        await aimailAddressTool({ action: 'pause', email: ADDR, workspacePath: workspace })
        const r = await aimailAddressTool({ action: 'resume', email: ADDR, workspacePath: workspace })
        expect(r.success, JSON.stringify(r)).toBe(true)
        expect(r.reason).toBe('resumed')
        expect(hotAdds).toBe(afterBind + 1) // the resume re-fired the hook
        expect(gw.seen).toHaveLength(1) // resume made no gateway call

        const cfg = JSON.parse(await fs.readFile(bindingPath(), 'utf8')) as Record<string, unknown>
        expect(cfg.paused).toBeUndefined()

        const r2 = await aimailAddressTool({ action: 'resume', email: ADDR, workspacePath: workspace })
        expect(r2.success).toBe(true)
        expect(r2.reason).toBe('already-active')
      } finally {
        off()
      }
    } finally {
      await gw.close()
    }
  })

  it('pause/resume on a missing binding ⇒ not-bound', async () => {
    const r = await aimailAddressTool({ action: 'resume', email: ADDR, workspacePath: workspace })
    expect(r.success).toBe(false)
    expect(r.reason).toBe('not-bound')
  })

  it('lifecycle requires the current workspace and Host identity', async () => {
    const gw = await startGateway(ok)
    try {
      await bindViaCode(gw.url)
      const bp = bindingPath()
      const before = await sha256(bp)
      const otherWorkspace = path.join(home, 'other-workspace')
      await fs.mkdir(otherWorkspace, { recursive: true })

      for (const action of ['pause', 'resume', 'unbind'] as const) {
        const r = await aimailAddressTool({ action, email: ADDR, workspacePath: otherWorkspace })
        expect(r.success, action).toBe(false)
        expect(r.reason, action).toBe('not-owner')
        expect(r.error_code, action).toBe('WORKSPACE_MISMATCH')
        expect(await sha256(bp), action).toBe(before)
        await expect(fs.access(bp + BINDING_ARCHIVED_SUFFIX)).rejects.toThrow()
      }
      const noCode = await aimailAddressTool({ action: 'bind', email: ADDR, workspacePath: otherWorkspace })
      expect(noCode.success).toBe(false)
      expect(noCode.error_code).toBe('WORKSPACE_MISMATCH')
      expect(gw.seen).toHaveLength(1)

      setHostIdentityForTests({
        host_id: 'host_ffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff',
        host_did: 'z6Mknkm1figyGzeG2WUHoiF7C2vucmdisY3sp1pbeMcbcgyH',
      })
      try {
        const foreign = await aimailAddressTool({ action: 'pause', email: ADDR, workspacePath: workspace })
        expect(foreign.success).toBe(false)
        expect(foreign.reason).toBe('not-owner')
        expect(foreign.error_code).toBe('HOST_ID_MISMATCH')
        expect(await sha256(bp)).toBe(before)
      } finally {
        setHostIdentityForTests(undefined)
        resetHostIdentityForTests()
      }
    } finally {
      await gw.close()
    }
  })
})

describe('aimailAddress — unbind', () => {
  it('local archive helper validates the rename and refuses a colliding target', async () => {
    const gw = await startGateway(ok)
    try {
      await aimailAddressTool({
        action: 'bind', workspacePath: workspace, code: 'addr-ts', email: ADDR, gateway_url: gw.url,
      })
      const bp = bindingPath()
      const archived = bp + BINDING_ARCHIVED_SUFFIX
      await fs.mkdir(archived)
      const blocked = await archiveLocalBinding(SID, ADDR)
      expect(blocked.success).toBe(false)
      expect(blocked.reason).toBe('rename-failed')
      await expect(fs.access(bp)).resolves.toBeUndefined()

      await fs.rm(archived, { recursive: true, force: true })
      const archivedResult = await archiveLocalBinding(SID, ADDR)
      expect(archivedResult.success).toBe(true)
      expect(archivedResult.reason).toBe('archived')
      await expect(fs.access(bp)).rejects.toThrow()
      await expect(fs.access(archived)).resolves.toBeUndefined()
    } finally {
      await gw.close()
    }
  })

  it('archives (key bytes survive, 0600), clears the matching pointer, idempotent', async () => {
    const gw = await startGateway(ok)
    try {
      const pf = path.join(home, 'pf')
      await aimailAddressTool({
        action: 'bind', workspacePath: workspace, code: 'addr-ts', email: ADDR, gateway_url: gw.url, profile_home: pf,
      })
      expect(gw.seen).toHaveLength(1)

      const r = await aimailAddressTool({ action: 'unbind', email: ADDR, workspacePath: workspace, profile_home: pf })
      expect(r.success, JSON.stringify(r)).toBe(true)
      expect(r.reason).toBe('archived')
      expect(gw.seen).toHaveLength(2)
      expect(gw.seen[1].path).toBe('/api/v1/address/workspace-binding/release')
      expect(r.pointer_cleared).toBe(true)

      // active file gone, archive present with the key intact
      await expect(fs.access(bindingPath())).rejects.toThrow()
      const arc = bindingPath() + BINDING_ARCHIVED_SUFFIX
      const cfg = JSON.parse(await fs.readFile(arc, 'utf8')) as Record<string, unknown>
      expect(cfg.did_mail).toBeTruthy()
      expect(cfg.key_agreement_public_key).toBeTruthy()
      expect((await fs.stat(arc)).mode & 0o777).toBe(0o600)
      await expect(fs.access(path.join(pf, POINTER_FILE))).rejects.toThrow()

      // second unbind: no active binding ⇒ not-bound + the archive hint;
      // the archive is never destroyed (parity: py aimail_address unbind)
      const r2 = await aimailAddressTool({ action: 'unbind', email: ADDR, workspacePath: workspace, profile_home: pf })
      expect(r2.success).toBe(false)
      expect(r2.reason).toBe('not-bound')
      expect(String(r2.error)).toContain('an archived binding exists')
      await expect(fs.access(arc)).resolves.toBeUndefined()
    } finally {
      await gw.close()
    }
  })

  it('never clears a pointer that belongs to another mailbox', async () => {
    const gw = await startGateway(ok)
    try {
      const pf = path.join(home, 'pf')
      await aimailAddressTool({
        action: 'bind', workspacePath: workspace, code: 'addr-ts', email: ADDR, gateway_url: gw.url, profile_home: pf,
      })
      // overwrite the pointer with a FOREIGN mailbox (the profile now "is" someone else)
      const foreign = { system_id: 'shared_addr_other', email: 'other@e2e.local' }
      await fs.writeFile(path.join(pf, POINTER_FILE), JSON.stringify(foreign, null, 2) + '\n', { mode: 0o600 })

      const r = await aimailAddressTool({ action: 'unbind', email: ADDR, workspacePath: workspace, profile_home: pf })
      expect(r.success).toBe(true)
      expect(r.reason).toBe('archived')
      expect(r.pointer_cleared).toBe(false)
      expect(JSON.parse(await fs.readFile(path.join(pf, POINTER_FILE), 'utf8'))).toEqual(foreign)
    } finally {
      await gw.close()
    }
  })

  it('move refuses locally and names re-activation as the way to re-anchor', async () => {
    // §13.3 + §7.1 (2026-11-25): the gateway holds the anchor identifier registered at activation
    // and refuses pulls that present a different one, so a local "move" would brick the address
    // (anchor_mismatch forever). The tool therefore refuses and explains what actually moves it.
    const gw = await startGateway(ok)
    try {
      await aimailAddressTool({ action: 'bind', workspacePath: workspace, code: 'addr-ts', email: ADDR, gateway_url: gw.url })
      const target = path.join(home, 'new-workspace')
      await fs.mkdir(target, { recursive: true })
      const before = JSON.parse(await fs.readFile(bindingPath(), 'utf8')) as Record<string, string>
      const r = await aimailAddressTool({ action: 'move', email: ADDR, workspace_path: target })
      expect(r.success).toBe(false)
      expect(r.reason).toBe('re-activation-required')
      expect(String(r.error)).toMatch(/re-activation/)
      // the binding is untouched — no half-moved state
      const after = JSON.parse(await fs.readFile(bindingPath(), 'utf8')) as Record<string, string>
      expect(after.workspace_path).toBe(before.workspace_path)
    } finally {
      await gw.close()
    }
  })

  it('a foreign email in the binding dir is refused as not-bound at the tool level (discovery filter)', async () => {
    const gw = await startGateway(ok)
    try {
      await aimailAddressTool({ action: 'bind', workspacePath: workspace, code: 'addr-ts', email: ADDR, gateway_url: gw.url })
      const bp = bindingPath()
      const foreign = {
        email: 'impostor@e2e.local', gateway_url: 'http://x', domain: 'e2e.local',
        system_id: SID, did_mail: 'did:key:test-mail', key_agreement_public_key: 'BwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwc', agent_id: 'impostor',
      }
      await fs.writeFile(bp, JSON.stringify(foreign, null, 2) + '\n', { mode: 0o600 })
      const r = await aimailAddressTool({ action: 'unbind', email: ADDR, workspacePath: workspace })
      expect(r.success).toBe(false)
      expect(r.reason).toBe('not-bound')
      // the foreign binding is untouched
      expect((JSON.parse(await fs.readFile(bp, 'utf8')) as { did_mail: string }).did_mail).toBe('did:key:test-mail')
    } finally {
      await gw.close()
    }
  })
})
