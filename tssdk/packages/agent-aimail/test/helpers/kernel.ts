/**
 * Answer the kernel's gateway calls from a route table — the seam `vi.stubGlobal('fetch', …)` used to
 * be, moved to where the transport lives now.
 *
 * Why the seam moved at all: `fetch` is no longer how this SDK reaches a gateway (`aimail-transport::http`
 * is), so a stubbed global is simply never called, and the test sits waiting on a socket instead of
 * failing with an assertion. Replacing the *addon object* keeps every assertion the tests were written
 * for — which headers, which body, which path — while the code under test talks to `kernel()` exactly
 * as it does in production.
 *
 * A reply is the same `{status, …fields}` JSON the kernel itself produces: the HTTP status stays
 * authoritative over the body, which is what `GatewayClient.request` re-parses.
 */
import { setKernelForTests, kernel, type KernelNative } from '../../src/com/native.js'

/** One call the code under test made, as the tests want to inspect it. */
export interface KernelCall {
  method: string
  path: string
  /** `base_url + path`, so a test that asserted on a full URL still can. */
  url: string
  /** The JSON body, when the call carried one (an upload's multipart body is not JSON). */
  body?: Record<string, unknown>
  headers: Record<string, string>
}

export interface KernelStub {
  calls: KernelCall[]
  /** Put the real addon back. */
  restore(): void
  /** The calls whose path contains `route`. */
  callsFor(route: string): KernelCall[]
}

/** One route's answer: a fixed reply, or one chosen per call (a retry counter, say). */
export type KernelReply =
  | [number, Record<string, unknown>]
  | ((call: KernelCall) => [number, Record<string, unknown>])

/** Routes matched by substring on the path. */
export type KernelRoutes = Record<string, KernelReply>

/** Every call is reported before it is answered, for tests that collect request bodies. */
export type KernelObserver = (call: KernelCall) => void

const ok = (fields: Record<string, unknown>, status: number): string =>
  JSON.stringify({ ...fields, status })

/**
 * Replace the addon with one that answers from `routes`; unmatched paths answer `200 {}`.
 *
 * `httpRequestBytes` answers `{status: 404, body: empty}`: no test here downloads an attachment, and a
 * stub that returned bytes would hide a download that should not be happening.
 */
export function stubKernel(routes: KernelRoutes = {}, observe?: KernelObserver): KernelStub {
  const calls: KernelCall[] = []
  const real: KernelNative = kernel()
  const routeFor = (path: string, call: KernelCall): [number, Record<string, unknown>] => {
    for (const [route, reply] of Object.entries(routes)) {
      if (!path.includes(route)) continue
      return typeof reply === 'function' ? reply(call) : reply
    }
    return [200, {}]
  }
  setKernelForTests({
    ...real,
    httpRequest: async (baseUrl, method, path, body, headersJson) => {
      const call: KernelCall = {
        method,
        path,
        url: `${baseUrl}${path}`,
        body: jsonBody(body),
        headers: JSON.parse(headersJson) as Record<string, string>,
      }
      calls.push(call)
      observe?.(call)
      const [status, fields] = routeFor(path, call)
      return ok(fields, status)
    },
    httpRequestBytes: async () => ({ status: 404, body: Buffer.alloc(0) }),
  })
  return {
    calls,
    restore: () => setKernelForTests(undefined),
    callsFor: (route) => calls.filter((call) => call.path.includes(route)),
  }
}

/**
 * A request body as JSON, or `undefined` when it is not JSON at all — an upload is multipart, and
 * parsing it here would throw inside the stub instead of answering the call.
 */
function jsonBody(buffer?: Buffer | null): Record<string, unknown> | undefined {
  if (!buffer) return undefined
  try {
    return JSON.parse(buffer.toString('utf8')) as Record<string, unknown>
  } catch {
    return undefined
  }
}
