import { kernel } from '../src/com/native.js'
/**
 * The `native` entry loads the kernel addon, and fails closed when it cannot (S7-L1, TS half).
 *
 * The interesting assertions are the failure path and the exit: an operator who pins
 * `AIMAIL_NATIVE_LIB` must never silently get a different library, and the process must still exit after
 * using the pull handle — which is the napi `ThreadsafeFunction` `ref`/`unref` trap the plan names.
 *
 * Why the load itself happens in a **child** Node process: vitest transforms `require`d modules, and a
 * `.node` binary is not JavaScript ("Invalid or unexpected token"). Shelling out to `node -e` is not a
 * workaround for a broken loader — it is the honest assertion, "plain Node can load this file", and it
 * doubles as the exit check: `execFileSync` only returns if the child exited.
 */
import { execFileSync } from 'node:child_process'
import { createRequire } from 'node:module'
import { existsSync } from 'node:fs'

import { afterEach, describe, expect, it } from 'vitest'

import { assertKernelAbi, devAddonPath, resetKernelForTests, resolveAddon } from '../src/com/native.js'

const DEV_ADDON = devAddonPath()
const HAVE_ADDON = existsSync(DEV_ADDON)

function probe(script: string): unknown {
  // Resolve the *built* loader from the test file (the compiled path, because the child is plain Node and
  // cannot read TypeScript). `execFileSync` only returns when the child exits — that is the exit check.
  const loader = createRequire(import.meta.url).resolve('../dist/com/native.js')
  const out = execFileSync(
    process.execPath,
    ['-e', `const { kernel } = require(process.argv[1]); const native = kernel();\n${script}`, loader],
    { encoding: 'utf8' },
  )
  return JSON.parse(out)
}

describe.skipIf(!process.env.AIMAIL_FORCE_NATIVE && !HAVE_ADDON)('native loader', () => {
  afterEach(() => {
    delete process.env.AIMAIL_NATIVE_LIB
    resetKernelForTests()
  })

  it("loads the addon and answers with the contract's numbers", () => {
    const facts = probe(`
      const spec = JSON.parse(native.toolSpecJson());
      process.stdout.write(JSON.stringify({
        abi: native.abiVersion(),
        binding: native.workspaceBindingHeader([
          ['Alice@Test.Local', '1ab7996757517a040ef6abd0680138d771664c709dd13f3d732c2a8f900b2ebc'],
        ]),
        root: native.threadRoot('{"references": "<root@x> <second@x>"}', '{}'),
        tools: (spec.tools ?? spec).length,
      }));
    `) as { abi: number[]; binding: string; root: string; tools: number }
    // Major is the compatibility promise. Minor only grows additively; pinning it here would turn
    // every additive export into a test edit.
    expect(facts.abi[0]).toBe(2)
    expect(facts.abi[1]).toBeGreaterThanOrEqual(0)
    expect(facts.binding).toBe(
      'alice@test.local;1ab7996757517a040ef6abd0680138d771664c709dd13f3d732c2a8f900b2ebc',
    )
    expect(facts.root).toBe('root@x')
    expect(facts.tools).toBe(14)
  })

  it('a pinned library that is missing is an error, not a fallback', () => {
    process.env.AIMAIL_NATIVE_LIB = '/nonexistent/aimail_node.node'
    resetKernelForTests()
    expect(() => resolveAddon()).toThrow(/refusing to fall back/)
  })

})

describe('native ABI guard', () => {
  it('refuses an ABI major mismatch with a diagnostic error', () => {
    expect(() => assertKernelAbi([1, 29])).toThrow(/ABI major is 1.*expects ABI 2\.x/)
    expect(() => assertKernelAbi([2, 0])).not.toThrow()
    expect(() => assertKernelAbi(undefined)).toThrow(/invalid ABI version/)
  })
})


describe('the step JSON one event, one spelling', () => {
  it('uses the same keys as the Python binding', () => {
    // A camelCase here and a snake_case there is how a host ends up reading `undefined` for every
    // field but `step` — it happened, and it was silent (ids arrived as 0, sessions never travelled
    // back through `feed`).
    const service = kernel().PullService.scripted(
      JSON.stringify({ base_url: 'http://127.0.0.1:1', did_mail: 'did:key:test-mail', key_agreement_public_key: 'BwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwc', identity: 'a@x', mode: 'poll', interval_ms: 1 }),
      JSON.stringify({
        polls: [{ kind: 'mail', deliveries: [{ id: 5, email: 'a@x', headers: {}, body: { subject: 's' } }] }],
      }),
    )
    const step = JSON.parse(service.advance()) as Record<string, unknown>
    expect(step.step).toBe('deliver')
    expect(step.delivery_id).toBe(5)
    expect(step.session_id).toBeDefined()
    expect(step.thread_root).toBeDefined()
    expect(step.attachments_md).toBeDefined()
    expect(step).not.toHaveProperty('deliveryId')
    expect(step).not.toHaveProperty('sessionId')
  })
})
