/**
 * sendMail: what the host still owns, over the kernel's real send.
 *
 * The tool's compose-retry-record sequence is `aimail-tools::send`'s now, so a stubbed `fetch` would
 * never be called and a stubbed addon would hide the very thing under test. Instead a gateway runs
 * in this process on an ephemeral port and the kernel talks to it for real: the wire body, the local
 * meta it writes before the request, the alias, the thread summary, the snapshot and the log line
 * are all observed as they happen.
 *
 * The retry ladder (1/2/4/8 s) is asserted in `crates/aimail-tools/src/send.rs`, where a scripted
 * sender can prove it without waiting — here only the terminal and duplicate outcomes appear, and
 * both answer on the first attempt.
 */
import { beforeAll, beforeEach, afterAll, describe, it, expect } from 'vitest'
import { promises as fs } from 'node:fs'
import { createServer, type IncomingMessage, type Server, type ServerResponse } from 'node:http'
import * as os from 'node:os'
import * as path from 'node:path'
import { sendMail, setAgentIdentity } from '../../src/tools/tools.js'
import { kernel } from '../../src/com/native.js'
import { agentMailDir, saveLocalMeta } from '../../src/com/meta.js'
import { cleanAddr } from '../../src/com/config.js'
import {
  attestedAnchor,
  generateTestKey,
  makeEmailBindingVc,
} from '../helpers/email-binding-vc.js'

const SYSTEM_ID = 'system-test'
const EMAIL = 'agent1@token.tm'

let home: string
let hostProfile = ''
let hostId = ''
let hostDid = ''
let server: Server
let gateway = ''
/** Every request the kernel made, as the test wants to inspect it. */
let calls: Array<{ path: string; body: Record<string, unknown> }> = []
/** The next answer for `/api/v1/send`; the upload always answers 201. */
let sendAnswers: Array<[number, Record<string, unknown>]> = []
const issuer = generateTestKey()
const trustRoot = generateTestKey()
const prevTrustRoot = process.env.AIMAIL_ATTESTATION_TRUST_ROOT
let currentAnchor:
  {
    anchorId: string
    subjectDid: string
    email: string
    issuerDid: string
    keyAgreementPublicKey: string
  } | undefined

function readBody(req: IncomingMessage): Promise<string> {
  return new Promise((resolve, reject) => {
    let raw = ''
    req.on('data', chunk => { raw += chunk })
    req.on('end', () => resolve(raw))
    req.on('error', reject)
  })
}

async function writeConfig(extra: Record<string, unknown> = {}): Promise<void> {
  const cfg: Record<string, unknown> = {
    email: EMAIL,
    gateway_url: gateway,
    domain: 'token.tm',
    system_id: SYSTEM_ID,
    did_mail: 'did:key:test-mail',
    key_agreement_public_key: 'BwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwc',
    session_id: 'session-1',
    ...extra,
  }
  const dir = path.join(home, 'systems', SYSTEM_ID, cleanAddr(EMAIL))
  await fs.mkdir(dir, { recursive: true, mode: 0o700 })
  await fs.writeFile(path.join(dir, 'agentmail.json'), JSON.stringify(cfg, null, 2) + '\n', { mode: 0o600 })
}

/** Create the M2 signing identity through the real kernel bind path. */
async function bindIdentity(): Promise<void> {
  await kernel().bindAddress(
    // H-06: this test's attachment fixture lives under the test home, so bind that directory as
    // the mailbox workspace (the TS attachment allow-list no longer includes AIMAIL_HOME).
    gateway, 'test-code', EMAIL, home, 'agent1', hostDid, hostId, home,
    new Date().toISOString(), 30_000,
  )
}

/** Every local meta document on disk, wherever its shard is. */
async function metaDocuments(): Promise<Array<Record<string, unknown>>> {
  const base = path.join(agentMailDir(EMAIL), 'meta')
  const out: Array<Record<string, unknown>> = []
  let shards: string[] = []
  try {
    shards = await fs.readdir(base)
  } catch {
    return out
  }
  for (const shard of shards) {
    for (const file of await fs.readdir(path.join(base, shard))) {
      out.push(JSON.parse(await fs.readFile(path.join(base, shard, file), 'utf-8')) as Record<string, unknown>)
    }
  }
  return out
}

beforeAll(async () => {
  server = createServer((req: IncomingMessage, res: ServerResponse) => {
    void (async () => {
      const raw = await readBody(req)
      let body: Record<string, unknown> = {}
      try {
        body = raw ? (JSON.parse(raw) as Record<string, unknown>) : {}
      } catch {
        body = { _raw: raw }
      }
      calls.push({ path: req.url ?? '', body })
      const answer: [number, Record<string, unknown>] =
        (req.url ?? '').includes('/public/activation-code/preflight')
          ? [200, { valid: true, system_id: SYSTEM_ID }]
          : (req.url ?? '').includes('/activate-address-code')
          ? (() => {
              const anchorId = 'a'.repeat(64)
              const subjectDid = String(body['did'] ?? '')
              const email = String(body['email_address'] ?? EMAIL)
              currentAnchor = {
                anchorId, subjectDid, email, issuerDid: issuer.did,
                keyAgreementPublicKey: String(body['key_agreement_public_key'] ?? ''),
              }
              return [200, {
                success: true, system_id: SYSTEM_ID, email_address: email,
                host_id: body['host_id'], workspace_binding: body['workspace_binding'],
                mapping_version: 1, binding_state: 'active',
                did_anchor_id: anchorId, issuer_did: issuer.did,
                email_binding_vc: makeEmailBindingVc({ subjectDid, email, anchorId, issuer, subjectHost: String(body['host_id'] ?? '') }),
              }] as [number, Record<string, unknown>]
            })()
          : (req.url ?? '').startsWith('/api/v1/did/anchor/') && currentAnchor
            ? (() => {
                const url = new URL(req.url ?? '/', 'http://127.0.0.1')
                const anchorId = decodeURIComponent(url.pathname.split('/').pop() ?? '')
                const nonce = url.searchParams.get('nonce') ?? ''
                if (anchorId !== currentAnchor!.anchorId) return [404, { error: 'anchor not found' }]
                return [200, attestedAnchor(
                  currentAnchor!.anchorId, currentAnchor!.subjectDid, currentAnchor!.email,
                  currentAnchor!.issuerDid, currentAnchor!.keyAgreementPublicKey, nonce, trustRoot,
                )] as [number, Record<string, unknown>]
              })()
          : (req.url ?? '').includes('/api/v1/send')
            ? (sendAnswers.shift() ?? [200, { email_id: 'api-returned-id' }])
            : [201, { attachment_id: 'att-1' }]
      res.writeHead(answer[0], { 'content-type': 'application/json' })
      res.end(JSON.stringify(answer[1]))
    })()
  })
  await new Promise<void>(resolve => server.listen(0, '127.0.0.1', resolve))
  const address = server.address()
  gateway = `http://127.0.0.1:${typeof address === 'object' && address ? address.port : 0}`
  home = await fs.mkdtemp(path.join(os.tmpdir(), 'aimail-send-'))
  hostProfile = await fs.mkdtemp(path.join(os.tmpdir(), 'aimail-send-host-'))
  process.env.AIMAIL_HOME = home
  process.env.AIMAIL_ATTESTATION_TRUST_ROOT = trustRoot.did
  const host = JSON.parse(kernel().initializeHostIdentity(hostProfile)) as {
    host_id: string
    host_did: string
  }
  hostId = host.host_id
  hostDid = host.host_did
})

beforeEach(async () => {
  await fs.rm(home, { recursive: true, force: true })
  await fs.mkdir(home, { recursive: true })
  process.env.AIMAIL_HOME = home
  calls = []
  sendAnswers = []
  currentAnchor = undefined
  await bindIdentity()
  setAgentIdentity('dsh/9.9.9')
})

afterAll(async () => {
  await new Promise<void>(resolve => { server.close(() => resolve()) })
  await fs.rm(home, { recursive: true, force: true })
  await fs.rm(hostProfile, { recursive: true, force: true })
  delete process.env.AIMAIL_HOME
  if (prevTrustRoot === undefined) delete process.env.AIMAIL_ATTESTATION_TRUST_ROOT
  else process.env.AIMAIL_ATTESTATION_TRUST_ROOT = prevTrustRoot
})

describe('sendMail through the kernel', () => {
  const ctx = { systemId: SYSTEM_ID, email: EMAIL }

  it('writes the local meta before the request and sends exactly that Message-ID', async () => {
    const res = await sendMail(ctx, { to: ['a@x', 'b@x'], subject: 'hi', body: 'yo' })
    expect(res.success).toBe(true)

    const documents = await metaDocuments()
    expect(documents).toHaveLength(1)
    const meta = documents[0]!
    expect(String(meta.message_id)).toMatch(/^<[0-9a-f]{32}@token\.tm>$/)
    expect(meta.direction).toBe('outbound')
    expect(meta.my_aimail_addr).toBe(EMAIL)

    const sent = calls.find(c => c.path.includes('/api/v1/send'))!.body
    expect((sent.headers as Record<string, string>)['Message-ID']).toBe(meta.message_id)
    // the gateway's own id is returned, never written back over the local one
    expect(res.message_id).toBe(meta.message_id)
    expect(res.email_id).toBe('api-returned-id')
  })

  it('forwards security_level and fails closed before /send without a recipient EmailBinding v2 key', async () => {
    const res = await sendMail(ctx, { to: 'a@x', subject: 'sealed', body: 'secret', security_level: 'restricted' })
    expect(res.success).toBe(false)
    expect(String(res.code)).toBe('kem_no_key')
    expect(calls.some(c => c.path.includes('/api/v1/send'))).toBe(false)
  })

  it('sends to comma-joined and cc as a JSON array, with the host header', async () => {
    await sendMail(ctx, { to: ['a@x', 'b@x'], cc: ['c@x'], subject: 'hi', body: 'yo' })
    const sent = calls.find(c => c.path.includes('/api/v1/send'))!.body
    expect(sent.to).toBe('a@x,b@x')
    expect(sent.cc).toEqual(['c@x'])
    expect((sent.headers as Record<string, string>)['X-AIMail-Agent']).toBe('dsh/9.9.9')
  })

  it('writes an outbox snapshot by default, with the attachments it copied and uploaded', async () => {
    const attachment = path.join(home, 'report.txt')
    await fs.writeFile(attachment, 'quarterly numbers')
    const res = await sendMail(ctx, { to: 'a@x', subject: 'q3', body: 'see attach', attachments: [attachment] })
    expect(res.success, JSON.stringify(res)).toBe(true)

    const leaf = agentMailDir(EMAIL)
    const entries = await fs.readdir(leaf)
    const month = entries.find(entry => /^\d{6}$/.test(entry))!
    expect(month).toBeDefined()
    const files = await fs.readdir(path.join(leaf, month))
    const snapshotFile = files.find(file => file.startsWith('out-'))!
    const snapshot = JSON.parse(await fs.readFile(path.join(leaf, month, snapshotFile), 'utf-8')) as Record<string, unknown>
    expect(snapshot.direction).toBe('outbound')
    expect(snapshot.sender).toBe(EMAIL)
    expect(snapshot.to).toBe('a@x')
    expect(snapshot.subject).toBe('q3')
    expect(snapshot.attachment_ids).toEqual([{ id: 'att-1' }])
    expect((snapshot.attachments as string[]).length).toBe(1)

    const sent = calls.find(c => c.path.includes('/api/v1/send'))!.body
    expect(sent.attachments).toEqual([{
      attachment_id: 'att-1', filename: 'report.txt',
      content_type: 'application/octet-stream',
    }])
  })

  it('a reply takes its thread persona and reference chain from the stored meta', async () => {
    const parent = '<orig-1234@token.tm>'
    await saveLocalMeta(EMAIL, parent, '<root@token.tm>', 'persona@token.tm', 'inbound')
    const res = await sendMail(ctx, {
      to: 'persona@token.tm', subject: 're: hi', body: 'yo', message_id: parent,
    })
    expect(res.success).toBe(true)
    const sent = calls.find(c => c.path.includes('/api/v1/send'))!.body
    const headers = sent.headers as Record<string, string>
    expect(headers['In-Reply-To']).toBe(parent)
    expect(headers['References']).toBe(`<root@token.tm> ${parent}`)
    expect(sent.sender).toBe('persona@token.tm')
    expect(res.thread_bootstrapped).toBe(false)
  })

  it('a terminal failure keeps the meta, writes no snapshot and no log line', async () => {
    sendAnswers = [[422, { error: 'cc must be an array' }]]
    const res = await sendMail(ctx, { to: 'a@x', subject: 'hi', body: 'yo' })
    expect(res.success).toBe(false)
    expect(String(res.error)).toContain('Send failed (terminal, HTTP 422)')
    expect(String(res.instruction)).toContain('This is terminal')

    expect(await metaDocuments()).toHaveLength(1)
    const entries = await fs.readdir(agentMailDir(EMAIL))
    expect(entries.some(entry => /^\d{6}$/.test(entry))).toBe(false)
    const log = path.join(path.dirname(agentMailDir(EMAIL)), 'agentmail.log')
    expect(await fs.readFile(log, 'utf-8').catch(() => '')).toBe('')
  })

  it('409 duplicate_send is a success and stays out of the log', async () => {
    sendAnswers = [[409, { error: 'duplicate_send' }]]
    const res = await sendMail(ctx, { to: 'a@x', subject: 'hi', body: 'yo' })
    expect(res.success).toBe(true)
    expect(res.duplicate).toBe(true)
    const log = path.join(path.dirname(agentMailDir(EMAIL)), 'agentmail.log')
    expect(await fs.readFile(log, 'utf-8').catch(() => '')).toBe('')
  })

  it('bootstraps the thread summary for a new mail and appends the outbound log line', async () => {
    const res = await sendMail(ctx, { to: 'a@x', subject: 'hi', body: 'yo' })
    expect(res.success).toBe(true)
    expect(res.thread_bootstrapped).toBe(true)

    const log = path.join(path.dirname(agentMailDir(EMAIL)), 'agentmail.log')
    const line = (await fs.readFile(log, 'utf-8')).trim()
    const entry = JSON.parse(line) as Record<string, string>
    expect(entry.dir).toBe('outbound')
    expect(entry.from).toBe(EMAIL)
    expect(entry.to).toBe('a@x')
    expect(entry.subj).toBe('hi')
    expect(entry.email_id).toBe(String(res.message_id))
  })

  it('all attachments failing stops before the send', async () => {
    const res = await sendMail(ctx, { to: 'a@x', subject: 'hi', body: 'yo', attachments: ['/nope/missing.txt'] })
    expect(res.success).toBe(false)
    expect(res.error).toBe('Attachment resolution failed')
    expect(Array.isArray(res.details) && (res.details as string[]).length).toBe(1)
    expect(calls.some(c => c.path.includes('/api/v1/send'))).toBe(false)
  })
})
