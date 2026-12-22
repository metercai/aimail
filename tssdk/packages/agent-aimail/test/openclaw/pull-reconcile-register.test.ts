import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import * as fs from 'node:fs'
import * as os from 'node:os'
import * as path from 'node:path'

const mocks = vi.hoisted(() => ({
  startInboundPull: vi.fn(async () => [] as unknown[]),
}))
vi.mock('../../src/hosts/openclaw/inbound.js', () => ({
  startInboundPull: mocks.startInboundPull,
}))

describe('openclaw resident register pull cadence', () => {
  let tmpHome: string
  const prevHome = process.env.HOME
  let mod: {
    default?: { register?: (api: unknown) => void }
    stopPullReconcile?: () => void
  } | undefined

  beforeEach(() => {
    vi.useFakeTimers()
    tmpHome = fs.mkdtempSync(path.join(os.tmpdir(), 'oc-reconcile-'))
    fs.mkdirSync(path.join(tmpHome, '.openclaw'), { recursive: true })
    fs.writeFileSync(
      path.join(tmpHome, '.openclaw', 'openclaw.json'),
      JSON.stringify({
        gateway: { mode: 'local', bind: 'loopback', port: 18789 },
        agents: { defaults: { sessionStore: { agentId: 'main' } } },
      }),
      { mode: 0o600 },
    )
    process.env.HOME = tmpHome
    process.env.AIMAIL_TRANSPORT = 'sse'
  })

  afterEach(() => {
    mod?.stopPullReconcile?.()
    mod = undefined
    vi.useRealTimers()
    if (prevHome === undefined) delete process.env.HOME
    else process.env.HOME = prevHome
    delete process.env.AIMAIL_TRANSPORT
    fs.rmSync(tmpHome, { recursive: true, force: true })
  })

  it('discovers a binding written by another process on the 5 s cadence', async () => {
    mocks.startInboundPull.mockClear()
    vi.resetModules()
    mod = (await import('../../src/hosts/openclaw/index.js')) as typeof mod
    const api = {
      registerTool: () => 1,
      registerHttpRoute() {},
      registerCommand() {},
    }
    mod!.default!.register!(api)
    await vi.advanceTimersByTimeAsync(0)
    expect(mocks.startInboundPull).toHaveBeenCalledTimes(1)
    await vi.advanceTimersByTimeAsync(5_000)
    expect(mocks.startInboundPull).toHaveBeenCalledTimes(2)
  })

  it('does not arm a timer in an embedded agent turn', async () => {
    mocks.startInboundPull.mockClear()
    const api = {
      registerTool: () => 1,
      registerHttpRoute() {},
      registerCommand() {},
    }
    const prevArgv = process.argv
    process.argv = ['node', 'openclaw', 'agent', '--local']
    try {
      vi.resetModules()
      mod = (await import('../../src/hosts/openclaw/index.js')) as typeof mod
      mod!.default!.register!(api)
      await vi.advanceTimersByTimeAsync(10_000)
    } finally {
      process.argv = prevArgv
    }
    expect(mocks.startInboundPull).not.toHaveBeenCalled()
  })
})
