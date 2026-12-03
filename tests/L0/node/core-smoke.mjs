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
import { copyFileSync, existsSync, mkdtempSync, rmSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { fileURLToPath } from 'node:url'

const REPO = fileURLToPath(new URL('../../..', import.meta.url))
const CDYLIB = join(REPO, 'rust', 'target', 'debug', 'libaimail_node.so')
const EXPECTED_ANCHOR = 'dd1281b184059ce1a45a7f0d1dd490d659d9576ac0d8ac1cb7ec447d7e0c7337'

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
if (!Array.isArray(abi) || abi[0] !== 1 || !(abi[1] >= 2)) {
  fail(`abiVersion() = ${JSON.stringify(abi)}, expected 1.x with x >= 2`)
}
console.log(`  ✓ abiVersion() = [${abi.join(', ')}]`)

const anchor = native.anchorId('Alice@Test.Local', '/work')
if (anchor !== EXPECTED_ANCHOR) {
  fail(`anchorId() = ${anchor}, expected the conformance vector ${EXPECTED_ANCHOR}`)
}
console.log('  ✓ anchorId() matches the conformance vector')

if (native.threadRoot('{"references": ["<r1>"]}', '{}') !== 'r1') {
  fail('threadRoot() did not reduce the reference to its bare id')
}
console.log('  ✓ threadRoot() reduces the reference to its bare id')

const spec = JSON.parse(native.toolSpecJson())
const tools = Array.isArray(spec) ? spec : spec.tools
if (!Array.isArray(tools) || tools.length !== 15) {
  fail(`toolSpecJson() carries ${tools?.length}, expected 15`)
}
console.log('  ✓ toolSpecJson() parses and carries 15 tools')

const signed = native.signV1('k-1', 'GET', '/api/v1/whoami', '', 1765144656000)
if (!Array.isArray(signed) || signed[1] !== '830931c09eaad5d1417f9c964ccb908fbce8da57105bcb0fbf53921fd87ed1d8') {
  fail(`signV1() = ${JSON.stringify(signed)}, expected the hmac_v1 vector`)
}
console.log('  ✓ signV1() matches the hmac_v1 vector')

// The pull handle: decisions only, driven by the host (no pending handle ⇒ the process can exit).
const session = new native.PullSession()
const start = JSON.parse(session.step('{"kind": "start", "at_ms": 0}'))
if (start.length !== 1 || start[0].effect !== 'probe') fail(`step(start) = ${JSON.stringify(start)}`)
JSON.parse(session.step('{"kind": "probe_accepted", "content_type": "text/event-stream", "at_ms": 0}'))
let effects = []
for (const [index, reason] of ['a', 'b', 'c'].entries()) {
  effects = JSON.parse(
    session.step(JSON.stringify({ kind: 'stream_dropped', reason, at_ms: (index + 1) * 1000 })),
  )
}
if (effects.length !== 1 || effects[0].effect !== 'poll') {
  fail(`three consecutive drops must demote to polling, got ${JSON.stringify(effects)}`)
}
const stop = JSON.parse(session.stop())
if (stop[0]?.effect !== 'stop' || JSON.parse(session.state()).stopped !== true) {
  fail(`stop()/state() disagree: ${JSON.stringify(stop)}`)
}
console.log('  ✓ PullSession: probe → stream → three drops demote → stop')

// The inbound service: five calls, no transport in JavaScript. `scripted` is the only test seam.
const service = native.PullService.scripted(
  JSON.stringify({ base_url: 'http://127.0.0.1:9', identity: 'a@test.local', mode: 'poll', interval_ms: 1 }),
  JSON.stringify({ polls: [{ kind: 'mail', deliveries: [
    { id: 7, email: 'a@test.local', headers: {}, body: { subject: 'hi', to: 'a@test.local' } },
  ] }] }),
)
const step = JSON.parse(service.advance())
if (step.step !== 'deliver' || step.deliveryId !== 7) {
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
