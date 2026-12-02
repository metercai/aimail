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

import { devAddonPath, resetKernelForTests, resolveAddon } from '../src/native.js'

const DEV_ADDON = devAddonPath()
const HAVE_ADDON = existsSync(DEV_ADDON)

function probe(script: string): unknown {
  // Resolve the *built* loader from the test file (the compiled path, because the child is plain Node and
  // cannot read TypeScript). `execFileSync` only returns when the child exits — that is the exit check.
  const loader = createRequire(import.meta.url).resolve('../dist/native.js')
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
        anchor: native.anchorId('Alice@Test.Local', '/work'),
        root: native.threadRoot('{"references": "<root@x> <second@x>"}', '{}'),
        tools: (spec.tools ?? spec).length,
      }));
    `) as { abi: number[]; anchor: string; root: string; tools: number }
    // Major is the compatibility promise; the minor only ever grows additively (S7: 1.3 added the
    // pointer and board documents). Pinning the minor here would turn every additive export into a
    // test edit, which is exactly the churn the freeze's named list already prevents.
    expect(facts.abi[0]).toBe(1)
    expect(facts.abi[1]).toBeGreaterThanOrEqual(2)
    expect(facts.anchor).toBe('dd1281b184059ce1a45a7f0d1dd490d659d9576ac0d8ac1cb7ec447d7e0c7337')
    expect(facts.root).toBe('root@x')
    expect(facts.tools).toBe(15)
  })

  it('a pinned library that is missing is an error, not a fallback', () => {
    process.env.AIMAIL_NATIVE_LIB = '/nonexistent/aimail_node.node'
    resetKernelForTests()
    expect(() => resolveAddon()).toThrow(/refusing to fall back/)
  })

  it('the pull handle is drivable, and the process still exits (no pending handle)', () => {
    const facts = probe(`
      const s = new native.PullSession();
      const started = JSON.parse(s.step('{"kind": "start", "at_ms": 0}'));
      const stopped = JSON.parse(s.stop());
      process.stdout.write(JSON.stringify({
        started, stopped: stopped[0].effect, state: JSON.parse(s.state()).stopped,
      }));
    `) as { started: { effect: string }[]; stopped: string; state: boolean }
    expect(facts.started).toEqual([{ effect: 'probe' }])
    expect(facts.stopped).toBe('stop')
    expect(facts.state).toBe(true)
  })
})
