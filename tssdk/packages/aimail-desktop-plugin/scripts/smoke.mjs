/**
 * H-07 scheme A smoke for the PI-Desktop plugin bundle.
 *
 * The old JS pending/ack loop is gone. This test loads the real bundle with a
 * fake `pi` and proves the replacement reaches the kernel broker path:
 *   - the service registers and starts a poll;
 *   - `pi.net.fetch` receives the kernel's signed pending request (no stream);
 *   - a 401 is handed back to the kernel and stops the group fatally;
 *   - no session append/import/list happens and nothing is acked.
 *
 * The kernel/native tests cover delivery, ack ordering, tamper/verification and
 * broker failures. The real PI-Desktop host still owns permissions, sandbox and
 * service supervision; this smoke pins the wiring between the host API shape
 * and the SDK's broker bridge.
 *
 * Usage: node scripts/smoke.mjs     (after `node scripts/build.mjs`)
 */
import { mkdtempSync, rmSync } from 'node:fs'
import { createRequire } from 'node:module'
import { tmpdir } from 'node:os'
import { dirname, join, resolve } from 'node:path'
import { fileURLToPath } from 'node:url'

const root = resolve(dirname(fileURLToPath(import.meta.url)), '..')
const require = createRequire(import.meta.url)

function failure(message) {
  console.error(`smoke: FAIL — ${message}`)
  process.exit(1)
}

function waitFor(predicate, label, ms = 8000) {
  return new Promise((resolveWait, reject) => {
    const started = Date.now()
    const timer = setInterval(() => {
      if (predicate()) {
        clearInterval(timer)
        resolveWait()
      } else if (Date.now() - started > ms) {
        clearInterval(timer)
        reject(new Error(`timed out waiting for ${label}`))
      }
    }, 20)
  })
}

async function main() {
  const home = mkdtempSync(join(tmpdir(), 'aimail-pi-smoke-'))
  process.env.AIMAIL_HOME = home
  delete process.env.AIMAIL_ATTESTATION_TRUST_ROOT
  let service
  const calls = {
    fetch: 0,
    fetchInputs: [],
    list: 0,
    append: 0,
    import: 0,
    toast: [],
    log: [],
    register: 0,
  }
  const pi = {
    plugin: {
      getId: () => 'aimail.pi-desktop',
      getSettings: async () => ({
        gatewayUrl: 'https://gw.example',
        systemId: 'sys-1',
        address: 'smoke@test.local',
        hostDid: 'z6MkgBP4vw43KWg2aFubmxLMWojscZguXcyXXPxcD4f8FXv1',
        intervalSeconds: 30,
      }),
      getDataPath: async () => home,
    },
    services: {
      register: async (registered) => {
        calls.register += 1
        service = registered
      },
    },
    session: {
      list: async () => {
        calls.list += 1
        return { items: [] }
      },
      appendMessage: async () => {
        calls.append += 1
        return {}
      },
      import: async () => {
        calls.import += 1
        return {}
      },
    },
    net: {
      fetch: async (input) => {
        calls.fetch += 1
        calls.fetchInputs.push(input)
        return {
          status: 401,
          headers: { 'content-type': 'application/json' },
          bodyText: JSON.stringify({ error: 'unauthorized' }),
        }
      },
    },
    ui: {
      showToast: async (message, level) => {
        calls.toast.push({ message, level })
      },
    },
  }
  globalThis.pi = pi
  delete require.cache[require.resolve(join(root, 'dist/main.js'))]
  const bundle = require(join(root, 'dist/main.js'))
  if (typeof bundle.onLoad !== 'function' || typeof bundle.onUnload !== 'function') {
    failure('the bundle must export onLoad and onUnload')
  }

  try {
    await bundle.onLoad()
    if (calls.register !== 1 || !service || service.id !== 'inbox') {
      failure('onLoad must register the inbox service exactly once')
    }
    await service.start({ log: (line) => calls.log.push(line) })
    await waitFor(() => calls.fetch >= 1, 'the broker HTTP request')
    await waitFor(
      () => calls.log.some((line) => /pull stopped/i.test(line)),
      'the kernel auth-fatal stop',
    )
    await bundle.onUnload()

    const first = calls.fetchInputs[0]
    if (calls.fetch !== 1) failure(`expected one poll request, saw ${calls.fetch}`)
    if (!first || first.method !== 'POST') failure(`poll method was not POST: ${JSON.stringify(first)}`)
    if (!String(first.url).endsWith('/api/v1/aimail-client/pending')) {
      failure(`the first request was not the kernel pending poll: ${first.url}`)
    }
    if (String(first.url).includes('/stream')) failure('the broker requested an SSE stream')
    if (calls.list || calls.append || calls.import) {
      failure(`a 401 must not touch sessions: ${JSON.stringify(calls)}`)
    }
    if (!calls.log.some((line) => /receiving .*kernel pull/i.test(line))) {
      failure(`the service did not report kernel receive startup: ${JSON.stringify(calls.log)}`)
    }
    if (!calls.log.some((line) => /auth-fatal/i.test(line))) {
      failure(`the fatal auth stop must be visible in the log: ${JSON.stringify(calls.log)}`)
    }
    const body = JSON.parse(String(first.body ?? 'null'))
    if (body.limit !== 20 || typeof body.timeout_ms !== 'number') {
      failure(`the poll body is not the kernel's: ${String(first.body)}`)
    }
    console.log('smoke: ok — kernel broker poll; 401 stops without session I/O or ack')
  } finally {
    await bundle.onUnload()
    rmSync(home, { recursive: true, force: true })
  }
}

await main()
