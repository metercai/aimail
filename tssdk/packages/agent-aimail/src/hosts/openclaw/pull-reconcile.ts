/**
 * Resident-host binding discovery cadence.
 *
 * The OpenClaw gateway is long-lived, while `openclaw agent --local` (the process that
 * runs `aimail_address`) is short-lived and deliberately does not own a pull stream.
 * Binding-created hooks only fire in the process that wrote the binding, so the
 * resident gateway must re-read local bindings on a cadence. This mirrors DSH's
 * MailHub cadence and DeerFlow's runtime timer.
 *
 * The Gateway releases the automatic welcome only after the first successful
 * claim-bearing pull (`welcome_ready`). Without this cadence a binding created by the
 * short-lived agent process never gets a pull and no welcome is queued.
 */
export const PULL_RECONCILE_INTERVAL_MS = 5_000

/**
 * Run `tick` on an unref'd interval. Never overlaps ticks; a rejected tick does not
 * stop the cadence (the host caller logs its own error). Returns the stop function.
 */
export function startPullReconcile(
  tick: () => void | Promise<void>,
  intervalMs = PULL_RECONCILE_INTERVAL_MS,
): () => void {
  let busy = false
  const timer = setInterval(() => {
    if (busy) return
    busy = true
    void Promise.resolve()
      .then(tick)
      .catch(() => undefined)
      .finally(() => {
        busy = false
      })
  }, intervalMs)
  const unref = (timer as unknown as { unref?: () => void }).unref
  if (typeof unref === 'function') unref.call(timer)
  return () => clearInterval(timer)
}
