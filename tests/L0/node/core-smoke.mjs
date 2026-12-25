#!/usr/bin/env node
/**
 * core-smoke.mjs — load the Node addon the way `require('agent-aimail/native')` would (S6c).
 *
 * Same shape as the Python `core-smoke.py`: no napi CLI, no packaging step, no network — copy the
 * cdylib to a `.node` name, `createRequire` it, and check the facts a release would break. napi's own
 * build tooling is for publishing; L0 needs the answer in a second, on every commit.
 *
 * What it catches: an addon that links but does not register (napi symbol mismatch), an ABI pair the
 * JS side disagrees with, a rename nobody propagated, a panicking `napi::Result`, and a pull handle
 * whose `step()` returns something the host cannot act on.
 */
import { createRequire } from 'node:module'
import { copyFileSync, existsSync, mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { fileURLToPath } from 'node:url'

const REPO = fileURLToPath(new URL('../../..', import.meta.url))
const CANDIDATES = ['libaimail_node.so', 'libaimail_node.dylib', 'aimail_node.dll', 'libaimail_node.dll'].map((name) => join(REPO, 'rust', 'target', 'debug', name))
const CDYLIB = CANDIDATES.find((path) => existsSync(path)) ?? CANDIDATES[0]
const EXPECTED_BINDING = '1ab7996757517a040ef6abd0680138d771664c709dd13f3d732c2a8f900b2ebc'

function fail(message) {
  console.error(`[node-smoke] FAIL: ${message}`)
  process.exit(1)
}

if (!existsSync(CDYLIB)) {
  fail(`no addon at ${CDYLIB} — run \`cargo build -p aimail-node\` first (the L0 rust step does)`)
}

const staging = mkdtempSync(join(tmpdir(), 'aimail-node-smoke-'))
const addon = join(staging, 'aimail_node.node')
copyFileSync(CDYLIB, addon)
const require = createRequire(import.meta.url)

let native
try {
  native = require(addon)
} catch (error) {
  fail(`loading the addon raised ${error}`)
}

const abi = native.abiVersion()
if (!Array.isArray(abi) || abi[0] !== 2 || abi[1] !== 0) {
  fail(`abiVersion() = ${JSON.stringify(abi)}, expected [2, 0]`)
}
console.log(`  ✓ abiVersion() = [${abi.join(', ')}]`)

const REMOVED_NODE_EXPORTS = [
  'anchorId', 'anchorHeader', 'deriveHostDID', 'ensureClientIdentity', 'toolRoleCalibrator',
  'deriveHostId', 'ensureHostIdentity', 'rebindClient',
]
for (const name of REMOVED_NODE_EXPORTS) {
  if (name in native) fail(`removed ABI export ${name} is still present`)
}
console.log('  ✓ removed legacy ABI exports are absent')

for (const name of ['initializeHostIdentity', 'openHostIdentity']) {
  if (typeof native[name] !== 'function') fail(`missing Host lifecycle export ${name}`)
}
console.log('  ✓ explicit Host lifecycle exports are present')

const binding = native.workspaceBindingHeader([['Alice@Test.Local', EXPECTED_BINDING]])
if (binding !== `alice@test.local;${EXPECTED_BINDING}`) {
  fail(`workspaceBindingHeader() = ${binding}, expected the conformance vector`)
}
console.log('  ✓ workspaceBindingHeader() matches the conformance vector')

if (native.threadRoot('{"references": ["<r1>"]}', '{}') !== 'r1') {
  fail('threadRoot() did not reduce the reference to its bare id')
}
console.log('  ✓ threadRoot() reduces the reference to its bare id')

if (native.isValidSystemId('sys-1') !== true || native.isValidSystemId('a..b') !== false) {
  fail('isValidSystemId() does not answer the canonical H-05 rule')
}
if (native.isValidClientRef('z6Mkib6FoZ6kVqneVetYQQ3tzmQM3Q7YuAsyp319hrRNeKSh') !== true || native.isValidClientRef('../x') !== false) {
  fail('isValidClientRef() does not answer the canonical H-05 rule')
}
if (native.isValidEmail('agent@example.com') !== true || native.isValidEmail(' a@example.com') !== false) {
  fail('isValidEmail() does not answer the canonical H-05 rule')
}
if (native.addressDirName('agent@example.com') !== 'agent_example.com' || native.addressDirName('.') !== 'unnamed') {
  fail('addressDirName() does not answer the kernel directory-name rule')
}
if (native.sanitizeMessageId('<m@test.local>') !== 'm_test.local' || native.sanitizeMessageId('..') !== 'unnamed') {
  fail('sanitizeMessageId() does not answer the kernel Message-ID rule')
}
const bindingVerdict = JSON.parse(native.bindingVerdictJson(
  JSON.stringify({
  email: 'agent@example.com', gateway_url: 'https://gw.test', domain: 'example.com', system_id: 'system-1',
  host_did: 'z6MkgBP4vw43KWg2aFubmxLMWojscZguXcyXXPxcD4f8FXv1',
  host_id: 'did:key:z6MkrFPxiAh899gsyv9BrVvTXgnYxWX2sPy1nGG8Bipi6mU9',
  workspace_binding: '1ab7996757517a040ef6abd0680138d771664c709dd13f3d732c2a8f900b2ebc',
  mapping_version: 1, did_mail: 'did:key:test-mail',
  key_agreement_public_key: 'BwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwc',
  agent_id: 'agent', binding_source: 'activate-address-code', activated_at: '2026-11-25T10:00:00Z',
}),
  '',
  false,
))
if (bindingVerdict.v2 !== true || bindingVerdict.v1 !== false || bindingVerdict.agent_scope !== true
  || bindingVerdict.provenance?.ok !== true || bindingVerdict.groupable?.ok !== true || bindingVerdict.armable?.ok !== true) {
  fail(`bindingVerdictJson() = ${JSON.stringify(bindingVerdict)}, expected a valid V2 agent-scope verdict`)
}
console.log('  ✓ H-05 identifier/message-id exports answer the canonical rules')

// H-10: the board-resource release rule (content-hash manifest, copy/skip/upgrade, never overwrite
// a personalization) is one kernel export both SDKs call. Use a scratch directory, never the host.
{
  const root = mkdtempSync(join(tmpdir(), 'aimail-release-smoke-'))
  try {
    const source = join(root, 'source')
    const target = join(root, 'target')
    mkdirSync(source)
    writeFileSync(join(source, 'probe.md'), 'smoke\n')
    const first = JSON.parse(native.releaseResourceDir(source, target))
    if (first.copied !== 1 || first.updated !== 0 || first.skipped !== 0) {
      fail(`releaseResourceDir() first = ${JSON.stringify(first)}, expected one copy`)
    }
    const second = JSON.parse(native.releaseResourceDir(source, target))
    if (second.copied !== 0 || second.updated !== 0 || second.skipped !== 1) {
      fail(`releaseResourceDir() second = ${JSON.stringify(second)}, expected one skip`)
    }
  } finally {
    rmSync(root, { recursive: true, force: true })
  }
}
console.log('  ✓ releaseResourceDir(): copies once, skips the identical second release')

const spec = JSON.parse(native.toolSpecJson())
const tools = Array.isArray(spec) ? spec : spec.tools
if (!Array.isArray(tools) || tools.length !== 14) {
  fail(`toolSpecJson() carries ${tools?.length}, expected 14`)
}
console.log('  ✓ toolSpecJson() parses and carries 14 tools')

const signed = native.signV1('k-1', 'GET', '/api/v1/whoami', '', 1765144656000)
if (!Array.isArray(signed) || signed[1] !== '830931c09eaad5d1417f9c964ccb908fbce8da57105bcb0fbf53921fd87ed1d8') {
  fail(`signV1() = ${JSON.stringify(signed)}, expected the hmac_v1 vector`)
}
console.log('  ✓ signV1() matches the hmac_v1 vector')

// The pull handle: decisions only, driven by the host (no pending handle ⇒ the process can exit).
// The inbound service: five calls, no transport in JavaScript. `scripted` is the only test seam.
const service = native.PullService.scripted(
  JSON.stringify({ base_url: 'http://127.0.0.1:9', identity: 'a@test.local', host_did: 'z6MkqEsTeawEG37U6BJz49QhSzL6nYKA8KPgsn99zRVzXjNn', mode: 'poll', interval_ms: 1 }),
  JSON.stringify({ polls: [{ kind: 'mail', deliveries: [
    { id: 7, email: 'a@test.local', headers: {}, body: { subject: 'hi', to: 'a@test.local' } },
  ] }] }),
)
const step = JSON.parse(service.advance())
if (step.step !== 'deliver' || step.delivery_id !== 7) {
  fail(`PullService.advance() did not deliver: ${JSON.stringify(step)}`)
}
if (step.payload?.subject !== 'hi') {
  fail(`PullService delivered an unprocessed payload: ${JSON.stringify(step)}`)
}
service.feed(JSON.stringify({ status: 'accepted' }))
const after = JSON.parse(service.advance())
if (after.step !== 'idle' && after.step !== 'stop') {
  fail(`PullService.advance() after the round: ${JSON.stringify(after)}`)
}
const serviceStats = JSON.parse(service.stats())
if (serviceStats.delivered !== 1 || serviceStats.acked !== 1) {
  fail(`PullService.stats() = ${JSON.stringify(serviceStats)}`)
}
console.log('  ✓ PullService: scripted poll → deliver → feed → ack, five calls, no transport in JS')

rmSync(staging, { recursive: true, force: true })
console.log('[L0] node smoke: ok')
