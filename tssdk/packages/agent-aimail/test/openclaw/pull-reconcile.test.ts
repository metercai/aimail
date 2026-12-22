import { afterEach, describe, expect, it, vi } from 'vitest'
import { startPullReconcile } from '../../src/hosts/openclaw/pull-reconcile.js'

describe('openclaw resident pull reconcile cadence', () => {
  afterEach(() => {
    vi.useRealTimers()
  })

  it('runs on the cadence and stops', async () => {
    vi.useFakeTimers()
    const tick = vi.fn(async () => undefined)
    const stop = startPullReconcile(tick, 1000)
    await vi.advanceTimersByTimeAsync(3500)
    expect(tick).toHaveBeenCalledTimes(3)
    stop()
    await vi.advanceTimersByTimeAsync(3000)
    expect(tick).toHaveBeenCalledTimes(3)
  })

  it('does not overlap an in-flight tick', async () => {
    vi.useFakeTimers()
    let release: (() => void) | undefined
    const gate = new Promise<void>((resolve) => {
      release = resolve
    })
    const tick = vi.fn(() => gate)
    const stop = startPullReconcile(tick, 1000)
    await vi.advanceTimersByTimeAsync(3000)
    expect(tick).toHaveBeenCalledTimes(1)
    release?.()
    await vi.advanceTimersByTimeAsync(1000)
    expect(tick).toHaveBeenCalledTimes(2)
    stop()
  })
})
