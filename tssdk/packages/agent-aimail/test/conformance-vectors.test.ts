/**
 * I5 — the TypeScript SDK recomputes the shared conformance vectors itself.
 *
 * `cargo xtask vectors` proves the *kernel* matches the vectors. It says nothing about what
 * `agent-aimail` — the package users install today — actually produces. This suite closes that:
 * the same JSON under `rust/crates/aimail-conformance/vectors/` is executed here with the TS
 * implementation, so a drift between Rust, Python and TypeScript becomes one failing case with a
 * vector name instead of a bug report months later (M1 remediation R1-d, §7 G-I5).
 *
 * Coverage is declared, not discovered: every vector file is either executed here or listed in
 * `DECLARED_GAPS` with a reason and the layer that will cover it, and every known per-case
 * deviation is listed in `DECLARED_CASE_GAPS`. A new file or a new case fails this suite until
 * someone decides, and a declaration that starts passing fails too (it must be deleted, not
 * left rotting).
 */
import { readFileSync, readdirSync } from 'node:fs'
import * as path from 'node:path'
import { fileURLToPath } from 'node:url'

import { describe, expect, it } from 'vitest'

import { deriveAgentSystemId } from '../src/core/agent-system-id.js'
import { anchorHeader, anchorId } from '../src/core/anchor-id.js'
import { computeApiSignature } from '../src/core/api-signature.js'
import * as gen from '../src/core/contract-generated.js'
import { normalizeMessageId, threadRoot, type RoutingPayload } from '../src/runtime/session-router.js'

const HERE = path.dirname(fileURLToPath(import.meta.url))
const VECTORS = path.resolve(HERE, '../../../../rust/crates/aimail-conformance/vectors')

interface Case {
  kind?: string
  name?: string
  [key: string]: unknown
}

function load(name: string): Record<string, unknown> {
  return JSON.parse(readFileSync(path.join(VECTORS, name), 'utf8')) as Record<string, unknown>
}

function cases(name: string): Case[] {
  const data = load(name)
  const list = data.cases
  return Array.isArray(list) ? (list as Case[]) : []
}

/** Vector files this suite recomputes with the shipped TypeScript. */
const COVERED: Record<string, string> = {
  'hmac_v1.json': 'v1 API signature (src/core/api-signature.ts)',
  'ident.json': 'anchor/thread identity (core/anchor-id.ts, core/agent-system-id.ts, runtime/session-router.ts)',
  'did_constants.json': 'mail-layer wire constants (src/core/contract-generated.ts)',
}

/** Vector files NOT recomputed here yet — reason + the layer that will cover them. */
const DECLARED_GAPS: Record<string, string> = {
  'tools.json':
    'L5: the 15 tool semantics still live in src/core/tools.ts; the TS side recomputes them here ' +
    'once R5-L5 moves the semantics behind the kernel',
  'preprocess_enrich.json':
    'S5: src/core/preprocess.ts keeps the pipeline inline (parseAimailPersona is exported, the ' +
    'recipients/template/ctx trio is not), so a TS replay would cover one kind of four. Declared ' +
    'until R5-L4 moves the enrichment behind the kernel; the persona half is already pinned by ' +
    'test/core/inbound-pipeline-parity.test.ts',
  'pull_timing.json':
    'S4/S7: the pull loop judgement moved to aimail-transport::pull_machine; src/core/address-code.ts ' +
    'still runs its own loop, so a TS replay would assert against a different implementation. Replayed ' +
    'on the Rust side today, and here once S7 replaces the SDK loop with a kernel call',
  'slot_policy.json':
    'L3: the slot decision table belongs to aimail-transport::slot; the TS side has the backoff ' +
    'numbers (core/pull-contract.ts) but no slot state machine',
  'entry_results.json':
    'M2: entry-side header parsing is DID mail-layer behaviour; no SDK implementation before the M2 trust loop',
  'sealed_refuse.json':
    'M2: sealed-v1 refusal is DID mail-layer behaviour; no SDK implementation before M2',
}

/**
 * Known per-case deviations (`<file>#<index>`). Each one is a measured difference between the
 * shipped TS and the shared vector — declared so the gate can be green while the fix is
 * scheduled, and forced to disappear once it is fixed (a stale declaration fails).
 */
const DECLARED_CASE_GAPS: Record<string, string> = {
  'ident.json#11':
    'thread_root with payload.in_reply_to empty and only an "In-Reply-To" HEADER: v2/thread.py and ' +
    'the kernel read headers case-insensitively; runtime/session-router.ts reads the lower-case key ' +
    'only. Fixed by deleting threadRoot in R5-L1 (the SDK calls the kernel instead), not by growing ' +
    'the adapter now — the ts-runtime size ratchet only allows decreases',
  'ident.json#12':
    'thread_root with empty References and only a "Message-ID" header: same root cause as #11 — the ' +
    'TS rule has no Message-ID header fallback. Same owner: R5-L1',
}

/**
 * Kinds this language does not implement at all (coverage gap, not a deviation): the vector
 * still runs on the Rust and Python sides, so the case is not unowned — it is unowned *here*.
 */
const DECLARED_KIND_GAPS: Record<string, string> = {
  chat_id:
    'the hermes host session key is derived in v2/thread.py only (deerflow/desktop use their own ' +
    'ids); no TypeScript implementation exists, so nothing can be recomputed on this side',
}

describe('I5 conformance vectors (TypeScript side)', () => {
  it('every vector file has an executor or a declared gap', () => {
    const files = readdirSync(VECTORS)
      .filter((f) => f.endsWith('.json'))
      .sort()
    expect(files.length).toBeGreaterThan(0)
    const unknown = files.filter((f) => !(f in COVERED) && !(f in DECLARED_GAPS))
    expect(unknown, 'add an executor here (I5) or declare the gap with a reason').toEqual([])
    expect(Object.keys(COVERED).filter((f) => !files.includes(f))).toEqual([])
    expect(Object.keys(DECLARED_GAPS).filter((f) => !files.includes(f))).toEqual([])
    for (const [name, why] of Object.entries(DECLARED_GAPS)) {
      console.log(`[I5-ts] GAP ${name}: ${why}`)
    }
  })

  it('hmac_v1.json — v1 signature recomputed by src/core/api-signature.ts', () => {
    const list = cases('hmac_v1.json')
    expect(list.length).toBeGreaterThan(0)
    list.forEach((c, i) => {
      const key = String(c.key ?? '')
      const got = computeApiSignature(
        key,
        String(c.method),
        String(c.path),
        String(c.body_utf8 ?? ''),
        Number(c.timestamp_ms),
      )
      const want = (c.expected ?? {}) as { timestamp?: string; signature?: string }
      const actual = { timestamp: got?.timestamp ?? null, signature: got?.signature ?? null }
      expect(
        actual,
        `hmac_v1.json case #${i}: expected ${JSON.stringify(want)}, got ${JSON.stringify(actual)}`,
      ).toEqual({ timestamp: want.timestamp ?? null, signature: want.signature ?? null })
    })
  })

  it('ident.json — identity recomputed by the TS implementations', () => {
    const list = cases('ident.json')
    expect(list.length).toBeGreaterThan(0)
    list.forEach((c, i) => {
      const kind = String(c.kind ?? '')
      if (kind in DECLARED_KIND_GAPS) {
        console.log(`[I5-ts] GAP ident.json (kind ${kind}): ${DECLARED_KIND_GAPS[kind]}`)
        return
      }
      const key = `ident.json#${i}`
      const declared = DECLARED_CASE_GAPS[key]
      const actual = computeIdentCase(c, i)
      if (declared !== undefined) {
        // A declared deviation must still deviate; otherwise the declaration is stale.
        expect(
          actual,
          `${key} is declared deviating (${declared}) but now matches — delete the declaration`,
        ).not.toEqual(c.expected)
        console.log(`[I5-ts] GAP ${key} (${kind}): ${declared}`)
        return
      }
      expect(
        actual,
        `${key} (${kind}): expected ${JSON.stringify(c.expected)}, got ${JSON.stringify(actual)}`,
      ).toEqual(c.expected)
    })
    for (const key of Object.keys(DECLARED_CASE_GAPS)) {
      const file = key.split('#')[0]!
      const list = cases(file)
      const index = Number(key.split('#')[1])
      expect(index, `${key} points past the end of ${file} — delete the declaration`).toBeLessThan(list.length)
    }
  })

  it('did_constants.json — the generated TS shim equals the wire values', () => {
    const consts = (load('did_constants.json').constants ?? {}) as Record<string, unknown>
    const shim = gen as unknown as Record<string, unknown>
    for (const [name, want] of Object.entries(consts)) {
      expect(name in shim, `contract-generated.ts has no ${name} — re-run \`cargo xtask gen\``).toBe(true)
      const actual = shim[name]
      const ok = Array.isArray(want) ? JSON.stringify(actual) === JSON.stringify(want) : actual === want
      expect(ok, `did_constants.json ${name}: expected ${JSON.stringify(want)}, got ${JSON.stringify(actual)}`).toBe(true)
    }
  })
})

function computeIdentCase(c: Case, index: number): unknown {
  switch (c.kind) {
    case 'anchor_id':
      return anchorId(String(c.email), String(c.anchor))
    case 'anchor_header':
      return anchorHeader(c.bindings as never)
    case 'asid':
      return deriveAgentSystemId({ agentHome: String(c.home), hardwareFingerprint: String(c.fingerprint) })
    case 'thread_root':
      // The SDK's own rule is `normalizeMessageId(threadRoot(...))` — routing.ts and both inbound
      // adapters apply exactly this pair, so the vector is checked against what ships.
      return normalizeMessageId(
        threadRoot((c.payload ?? {}) as RoutingPayload, (c.headers ?? {}) as Record<string, unknown>),
      )
    case 'chat_id':
      throw new Error(
        `ident.json#${index}: chat_id is the hermes host session key (v2/thread.py); ` +
          'no TypeScript implementation exists, so it cannot be recomputed here',
      )
    default:
      throw new Error(`ident.json#${index}: no TS executor for kind ${String(c.kind)}`)
  }
}
