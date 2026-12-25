/**
 * native — the kernel addon, and the only place the addon is loaded (S7-L1, TS half).
 *
 * Why a loader instead of `require('...')` at each call site: the addon lives in three different
 * places during its life (a `target/debug` cdylib while developing, a platform sub-package inside the
 * published package, and an explicit file chosen by a test), and the *failure* has to be one
 * diagnosable message rather than an `ERR_MODULE_NOT_FOUND` from a random module. Same rule as the
 * Python side's `_ffi.py`, deliberately.
 *
 * Fail-closed rules, in order:
 *
 * 1. `AIMAIL_NATIVE_LIB` set ⇒ that path, and a missing file is an **error** (never a silent fallback
 *    to a dev build: an operator who pinned a library must not silently get another one);
 * 2. otherwise the checkout's `rust/target/debug` cdylib, when it exists;
 * 3. otherwise throw with the install hint.
 *
 * Not here on purpose: the platform sub-package names (`@aimail/node-linux-x64-gnu`, …). That is §10
 * D-1 and belongs to the packaging matrix (S8); guessing them now would bake wrong names into CI.
 *
 * The ABI major is checked here, at the same boundary that loads the addon: a native module from
 * another ABI major may be missing exports this package calls, so it must fail with one diagnosable
 * error rather than at the first unrelated call site.
 */
import { existsSync } from 'node:fs'
import { join, resolve } from 'node:path'
import { fileURLToPath } from 'node:url'
import { ABI_MAJOR } from './contract-generated.js'

/** The inbound service handle, as the addon exposes it. */
export interface KernelPullService {
  /** The next thing to do, as JSON — parse it with [`parseStep`], never by hand. */
  advance(): string
  /** The host's answer for the delivery `advance` returned (plus the session it landed in). */
  feed(verdictJson: string): void
  /** Stop at the next safe point. */
  stop(): void
  /** Counters, as JSON. */
  stats(): string
}

/**
 * The broker-backed, poll-only pull service (H-07 plan A), as the addon exposes it.
 *
 * `start` calls the callback with one JSON message per kernel event: `kind` is `http` (answer with
 * `resolve(id, {status, headers, body_base64} | {error})`), `deliver` (answer with the existing
 * `feed_json` verdict), `log` (no resolve) or `stop` (no resolve). The constructor forces
 * `mode: 'poll'`; the kernel signs/verifies/acks and only the host moves one HTTP request/response.
 * The full message protocol is documented in `rust/bindings/aimail-node/src/lib.rs`.
 */
export interface KernelBrokerPullService {
  start(callback: (messageJson: string) => void): void
  resolve(id: number, responseJson: string): void
  stop(): void
  stats(): string
}

/**
 * The shared pull-group registry, as the addon exposes it.
 *
 * The lifecycle lives in `aimail-transport::pull_registry` (the pyo3 binding wraps the same struct);
 * this interface only describes the napi boundary. `configure` is a diff: it starts new keys, stops
 * removed ones and keeps a live key untouched (never re-opening its stream).
 */
export interface KernelPullRegistry {
  /** Diff the desired groups; answers `{started, stopped, kept}` as JSON (or `{error}`). */
  configure(groupsJson: string): string
  /** The next step for one group, as JSON (unknown keys answer a non-fatal `stop`). */
  advance(key: string): string
  /** The host's verdict for one group's delivery. */
  feed(key: string, verdictJson: string): void
  /** Stop (and forget) one group. */
  stop(key: string): void
  /** One group's counters, as JSON. */
  stats(key: string): string
  /** Every live group key, sorted. */
  keys(): string[]
}

/** Check the addon's ABI pair before exposing it to any caller. */
export function assertKernelAbi(abi: unknown): void {
  if (
    !Array.isArray(abi)
    || abi.length < 2
    || typeof abi[0] !== 'number'
    || typeof abi[1] !== 'number'
  ) {
    throw new Error(
      `AIMail native returned an invalid ABI version ${JSON.stringify(abi)}; ` +
        `this SDK expects ABI ${ABI_MAJOR}.x. Rebuild the addon with ` +
        '`cargo build -p aimail-node` or reinstall the package.',
    )
  }
  if (abi[0] !== ABI_MAJOR) {
    throw new Error(
      `AIMail native ABI major is ${abi[0]} (ABI ${abi[0]}.${abi[1]}), this SDK expects ` +
        `ABI ${ABI_MAJOR}.x. Install the addon matching this package or rebuild it with ` +
        '`cargo build -p aimail-node`.',
    )
  }
}

/** The kernel surface the addon exposes today (S6c). Grows with the FFI, never shrinks silently. */
export interface KernelNative {
  /** `[major, minor]` — callers compare the major (rule F5). */
  abiVersion(): [number, number]
  /** Feature bits as `name=value` strings (F24); all `false` in M1. */
  capabilities(): string[]
  /** `X-Aimail-Anchor` value for `[[email, workspace_binding], …]`. */
  workspaceBindingHeader(bindings: string[][]): string
  /**
   * DID-signed HTTP headers for one request, JSON object. The kernel resolves the address binding
   * under `AIMAIL_HOME`, signs with its api-access DID, and merges the optional extra headers.
   */
  signedHeadersJson(
    identity: string,
    anchor: string,
    method: string,
    path: string,
    body: Buffer | null,
    extraJson: string,
  ): string
  /** Thread root of one delivery (JSON in, JSON args). */
  threadRoot(payloadJson: string, headersJson: string): string
  /** Deterministic hermes `chat_id`. */
  chatId(root: string, anchor: string): string
  /** H-05: the canonical `system_id` predicate (single path segment, no traversal, no trimming). */
  isValidSystemId(value: string): boolean
  /** H-05: the canonical client reference predicate (`host_did` / `X-Aimail-Client-Id`). */
  isValidClientRef(value: string): boolean
  /** H-05: the canonical address predicate (dot-atom local part, DNS labels, no trimming). */
  isValidEmail(value: string): boolean
  /** H-05: the address directory name (non `[A-Za-z0-9_.-]` → `_`, `.`/`..`/empty → `unnamed`). */
  addressDirName(address: string): string
  /** `Message-ID` → file-name-safe key (strip brackets, replace unsafe chars, dot-only → `unnamed`). */
  sanitizeMessageId(messageId: string): string
  /** Explicitly initialize a new Host in an existing host home; returns the identity JSON. */
  initializeHostIdentity(hostHome: string, trustRootsFile?: string): string
  /** Open an existing Host in a host home; never creates state. Returns the identity JSON. */
  openHostIdentity(hostHome: string): string
  /** Whether a Host is initialized for this host home. */
  hostInitialized(hostHome: string): boolean
  leaveClientMember(gatewayUrl: string, address: string, systemId: string, home?: string, hostHome?: string, timeoutMs?: number): string
  /** The binding file path for one address, as the layout decides it. */
  bindingPath(home: string, systemId: string, address: string): string
  /** Write one binding file through the kernel (`0700` parent, `0600` at creation, atomic rename). */
  writeBindingJson(home: string, systemId: string, address: string, jsonText: string): string
  /**
   * The binding admission verdict as JSON: scope (`v1`/`v2`/`agent_scope`), provenance
   * (`{ok, reason}`), and `groupable` / `armable` (`{ok, code, detail}` refusal tokens).
   * `refusedByGateway` is the adapter's in-process fact, passed in rather than remembered by the kernel.
   */
  bindingVerdictJson(jsonText: string, hostDid: string, refusedByGateway: boolean): string
  /** One binding document by address as JSON, `null` when absent (corrupt throws). */
  readBindingJson(home: string, systemId: string, address: string): string | null
  /** Every binding under one system as a JSON array, sorted by path. */
  scanBindingsJson(home: string, systemId: string): string
  /** Ensure a private directory exists (`0700`). */
  ensurePrivateDir(path: string): void
  /** Write a private file (`0700` parent, `0600` at creation, atomic rename). */
  writePrivateText(path: string, text: string, ensureDir: boolean): void
  /** The system pointer at an explicit path, or `null` when absent/unusable (it is a cache). */
  pointerReadJson(path: string): string | null
  /** Write a system pointer (`0700` parent, `0600` at creation, atomic rename). */
  pointerWriteJson(path: string, systemId: string, email: string): string
  /** The board credential file for one address: `<home>/systems/<sid>/<addr>/board_creds.json`. */
  boardCredsPath(home: string, systemId: string, address: string): string
  /** The board token this agent holds, or `null` when it has not joined. */
  boardCredentialToken(
    home: string,
    systemId: string,
    address: string,
    boardId: string,
  ): string | null
  /** Merge one board credential in (other boards and unknown keys survive). */
  boardUpsertCredential(
    home: string,
    systemId: string,
    address: string,
    boardId: string,
    gatewayUrl: string,
    token: string,
  ): string
  /**
   * Release the SDK's board resources from `sourceDir` into `targetDir` (H-10), as JSON
   * `{"copied":n,"updated":n,"skipped":n}`. The content-hash decision (copy / skip / upgrade /
   * never overwrite a user-edited file) and its manifest are the kernel's, not the adapter's.
   */
  releaseResourceDir(sourceDir: string, targetDir: string): string
  /** Index one mail for local search (idempotent on `mid`); returns the row count for that `mid`. */
  searchIndexRow(mailDir: string, rowJson: string): number
  /** Search one mailbox; the answer is the contract object (`{success,count,results[],note?}`). */
  searchMailJson(mailDir: string, optionsJson: string): string
  /** Write attachment bytes (paths `0700`, file `0600` at creation, atomic). Returns the path. */
  attachmentSaveBytes(
    mailDir: string,
    yyyymm: string,
    messageId: string,
    fileName: string,
    bytes: Buffer,
  ): string
  /** Copy a local file into the attachment directory under `fileName`. Returns the path. */
  attachmentCopyFrom(
    mailDir: string,
    yyyymm: string,
    messageId: string,
    fileName: string,
    source: string,
  ): string
  /** The sharded relative path of a message's local meta (`meta/<xx>/<key>.json`). */
  metaRelPath(messageId: string): string | null
  /** The shared tool spec, byte for byte. */
  toolSpecJson(): string
  /**
   * `email_summary`: the stored summary for the thread a message belongs to.
   *
   * `addressDir` is the address's mail directory; the kernel resolves the thread from the local
   * meta and reads the thread document, so both SDKs agree on which file a summary lives in.
   */
  toolEmailSummary(addressDir: string, messageId: string): string
  /** `set_email_summary`: store, or clear (empty summary) one thread's summary. `summaryJson` is
   * the JSON-encoded value so the crate — not a coerced string — decides what a bad type means. */
  toolSetEmailSummary(addressDir: string, messageId: string, summaryJson: string, at: string): string
  /**
   * `aimail_address`: the mailbox lifecycle (bind / pause / resume / unbind / move), answered as
   * `{value, added?, removed?}` — the two document slots are what the host's hot-add and hot-stop
   * hooks are for.
   */
  toolAimailAddress(
    action: string,
    email: string,
    code: string,
    gatewayUrl: string,
    home: string,
    profileDir: string,
    addressModel: string,
    hostDid: string,
    hostId: string,
    workspacePath: string,
    envGatewayUrl: string,
    now: string,
    timeoutMs: number,
  ): Promise<string>
  /**
   * Bind one address: pending key + AimailBind-v1 proof + activation HTTP + adoption + binding.
   * Returns the kernel's JSON result.
   */
  bindAddress(
    gatewayUrl: string,
    code: string,
    email: string,
    home: string,
    agentId: string,
    hostDid: string,
    hostId: string,
    workspacePath: string,
    now: string,
    timeoutMs: number,
  ): Promise<string>
  /**
   * `send_mail`: the whole tool — resolve and upload the attachments, compose, retry, record.
   *
   * A Promise because the addon does the work on a worker thread (uploads read files, the retry
   * ladder sleeps). `attachmentsJson` holds the references as the model wrote them, `rootsJson` the
   * workspace roots a bare filename is searched under.
   */
  toolSendMail(
    baseUrl: string,
    identity: string,
    mailDir: string,
    bindingDir: string,
    configured: boolean,
    baseEmail: string,
    domain: string,
    persona: string,
    personaApproved: boolean,
    agentHeader: string,
    replyTo: string,
    toJson: string,
    ccJson: string,
    subject: string,
    body: string,
    attachmentsJson: string,
    rootsJson: string,
    cwd: string,
    saveSnapshots: boolean,
    now: string,
    nowUnix: number,
    timeoutMs: number, securityLevel?: string,
  ): Promise<string>
  /**
   * `manage_contacts`: the whitelist tool, answered as JSON.
   *
   * A Promise because the addon makes the request on a worker thread. The crate decides what is
   * asked and what the answer means; the adapter hands its profile over.
   */
  toolManageContacts(
    baseUrl: string,
    identity: string,
    managerAddress: string,
    action: string,
    address: string,
    direction: string,
    description: string,
    configured: boolean,
    timeoutMs: number,
  ): Promise<string>
  /**
   * One ledger line, rendered from the contract's template (`pull.reconcile`, `pull.skip`, …).
   *
   * A host chooses *where* a line goes, never *what* it says: the templates are the ledger's
   * byte-level contract and the fixtures on both sides assert them.
   */
  ledgerLine(name: string, fieldsJson: string): string
  /**
   * One gateway request, answered as the reply JSON `aimail._core.http_request` returns
   * (`{status, …fields}`, plus `error` / `body`). A Promise, because the addon makes the call on a
   * worker thread: a double answering from a server in this process keeps the event loop free.
   */
  httpRequest(
    baseUrl: string,
    method: string,
    path: string,
    body: Buffer | null,
    headersJson: string,
    timeoutMs: number,
  ): Promise<string>
  /** The same request as `{status, body}` — bytes stay bytes, and a body `status` stays data. */
  httpRequestBytes(
    baseUrl: string,
    method: string,
    path: string,
    body: Buffer | null,
    headersJson: string,
    timeoutMs: number,
  ): Promise<{ status: number; body: Buffer }>
  /** The pull loop handle (`step` / `stop` / `state`). */
  /**
   * The inbound service (S7-L3 final shape): config in, `advance`/`feed`/`stop`/`stats` out.
   *
   * `scripted` builds the same loop over a scripted link — the only test seam.
   */
  PullService: {
    new (configJson: string): KernelPullService
    scripted(configJson: string, scriptJson: string): KernelPullService
  }
  /** Broker-backed pull service (H-07): same config as `PullService`, forced to `mode: 'poll'`. */
  BrokerPullService: {
    new (configJson: string): KernelBrokerPullService
  }
  /**
   * The shared pull-group registry. Optional: an older addon has only `PullService`, in which case
   * the supervisor falls back to one service per loop (tests keep working).
   */
  PullRegistry?: new () => KernelPullRegistry
}

/**
 * The directory this module runs from.
 *
 * A normal import sees a `file:` URL. The PI-Desktop plugin is bundled with esbuild `format: cjs`,
 * where `import.meta.url` is not a URL at all (it becomes `'.'`), so `new URL('.', ...)` throws
 * "Invalid URL" inside the artifact the gate is supposed to judge. Fall back to the working
 * directory there: the walk-up in `devAddonPath` still finds the checkout's `rust/target/debug`,
 * and an installed plugin supplies `AIMAIL_NATIVE_LIB`.
 */
function moduleDir(): string {
  const metaUrl = typeof import.meta !== 'undefined' ? import.meta.url : undefined
  if (typeof metaUrl === 'string' && metaUrl.startsWith('file:')) {
    return fileURLToPath(new URL('.', metaUrl))
  }
  return process.cwd()
}

/** The addon file this checkout would load, when it has been built. */
export function devAddonPath(): string {
  // Walk up until `rust/target/debug` exists rather than counting directory levels: this module is
  // loaded from `src/com/` by vitest and from `dist/com/` by an installed package, and a wrong count
  // silently turns a real check into "skipped" (which it did, once).
  const names = ['libaimail_node.so', 'libaimail_node.dylib', 'aimail_node.dll']
  let dir = moduleDir()
  for (let depth = 0; depth < 8; depth += 1) {
    const debug = join(dir, 'rust', 'target', 'debug')
    if (existsSync(debug)) {
      for (const name of names) {
        // `resolve` because `require` needs a normalized absolute path: a `..` segment in a path that
        // came from walking up is accepted by `existsSync` and rejected by the loader.
        const candidate = resolve(debug, name)
        if (existsSync(candidate)) return candidate
      }
      return resolve(debug, names[0])
    }
    const parent = join(dir, '..')
    if (parent === dir) break
    dir = parent
  }
  return join(dir, 'rust', 'target', 'debug', names[0])
}

/** The platform triple the packaged addon is named after (`linux-x64-gnu`, `darwin-arm64`, …). */
export function platformTriple(): string {
  const { platform, arch } = process
  if (platform === 'linux') {
    // glibc reports a runtime version; musl (Alpine) does not. Read defensively: the report's shape
    // is Node's, not ours, and a missing field must not turn into a crash at load time.
    const report = process.report?.getReport() as
      | { header?: { glibcVersionRuntime?: string } }
      | undefined
    const libc = report?.header?.glibcVersionRuntime ? 'gnu' : 'musl'
    return `linux-${arch}-${libc}`
  }
  if (platform === 'darwin') return `darwin-${arch}`
  if (platform === 'win32') return `win32-${arch}-msvc`
  return `${platform}-${arch}`
}

/** `dist/native/aimail_node.<triple>.node`, next to this module (works from src and from dist). */
export function packagedAddonPath(): string {
  return join(moduleDir(), 'native', `aimail_node.${platformTriple()}.node`)
}

/**
 * The addon a sibling platform package ships.
 *
 * npm cannot tag one tarball per platform, so the native half is published as
 * `@meterwei/agent-aimail-<os>-<arch>` and declared in `optionalDependencies`; npm installs only
 * the one matching this host. This walks up to the nearest `node_modules` that has it, which is
 * the only way the main package can reach a dependency it does not bundle.
 */
export function platformPackageAddonPath(): string {
  const triple = platformTriple()
  const platform = triple.replace(/-gnu$/, '').replace(/-msvc$/, '')
  // The platform packages ship under @aimail (the published split). @meterwei is the retired
  // scope, kept as a fallback for installs that predate the rename — measured: linux-arm64
  // looked only under @meterwei, found nothing, and the bind died on a missing addon.
  const scopes = ['@aimail', '@meterwei']
  let dir = moduleDir()
  for (let depth = 0; depth < 10; depth += 1) {
    for (const scope of scopes) {
      const rel = join('node_modules', scope, `agent-aimail-${platform}`, 'dist', 'com', 'native',
                       `aimail_node.${triple}.node`)
      const candidate = join(dir, rel)
      if (existsSync(candidate)) return candidate
    }
    const parent = join(dir, '..')
    if (parent === dir) break
    dir = parent
  }
  return ''
}

/** Resolve the addon path, or throw with a message that says what to do about it. */
export function resolveAddon(): string {
  const pinned = process.env.AIMAIL_NATIVE_LIB
  if (pinned) {
    if (!existsSync(pinned)) {
      throw new Error(
        `AIMAIL_NATIVE_LIB points at ${pinned}, which does not exist — refusing to fall back to a ` +
          'different library: a pinned kernel must be the kernel that runs',
      )
    }
    return pinned
  }
  // The packaged addon: `dist/native/aimail_node.<triple>.node`, put there by `scripts/build-native.mjs`
  // at build time. One package per platform, so the file name — not a guess — decides which binary
  // runs, and every host on this platform resolves the same one.
  const packaged = packagedAddonPath()
  if (existsSync(packaged)) return packaged
  // Installed from the registry: the main package is code-only and the binary lives in the
  // platform sub-package npm picked for this host.
  const fromPlatform = platformPackageAddonPath()
  if (fromPlatform) return fromPlatform
  const dev = devAddonPath()
  if (existsSync(dev)) return dev
  throw new Error(
    `the aimail kernel addon is not available (looked for AIMAIL_NATIVE_LIB, ${packaged} and ${dev}). ` +
      'In a checkout run `cargo build -p aimail-node`; in an installed package install the ' +
      'matching @meterwei/agent-aimail-<platform> package (or reinstall agent-aimail).',
  )
}

let cached: KernelNative | undefined

/**
 * Replace (or restore, with `undefined`) the addon object — **tests only**.
 *
 * The kernel owns the transport now, so a test that wants gateway answers without a gateway has two
 * honest options: a scripted link *inside* the kernel (`PullService.scripted`, for the loop) or this,
 * one fake object at the loader boundary, where the code under test still calls `kernel()` exactly as
 * production does. A transport override threaded through the tool API would be a production seam no
 * host asked for; this one cannot be reached except by a test that imports it.
 */
export function setKernelForTests(next: KernelNative | undefined): void {
  cached = next
}

/** Load (once) and return the kernel addon. */
export function kernel(): KernelNative {
  if (cached) return cached
  const path = resolveAddon()
  // `process.dlopen` rather than `require(path)`: Node's CJS loader only treats a file as a native addon
  // when it ends in `.node`, and the dev build is a `libaimail_node.so` (cargo's own name). Requiring that
  // path hands the ELF to the *JavaScript* parser — "Invalid or unexpected token" — which reads like a
  // broken build rather than a wrong loader. `dlopen` is exactly what the loader does for `.node`, so the
  // published sub-package (which is a `.node` file) and the dev cdylib go through the same call.
  const holder = { exports: {} as unknown } as { exports: unknown }
  process.dlopen(holder as unknown as NodeModule, path)
  const loaded = holder.exports as KernelNative
  assertKernelAbi(loaded.abiVersion?.())
  cached = loaded
  return cached
}

/** Test seam: forget the loaded addon (so a test can point `AIMAIL_NATIVE_LIB` elsewhere). */
export function resetKernelForTests(): void {
  cached = undefined
}

/**
 * The kernel's `advance()` answer, parsed once for every host.
 *
 * It lives here, next to the surface it parses, rather than in `core/`: this module *is* the addon's
 * description, and a host reading a step should not need to know which folder the parser is in.
 *
 * Why this exists: the addon prints the step as JSON with **snake_case** keys (`session_id`,
 * `thread_root`, `delivery_id`, …), and three hosts each declared their own inline camelCase type
 * over it. Those declarations were not just wrong — they were silently wrong: reading
 * `step.sessionId` off a snake_case object yields `undefined`, so a delivery id reached the hub as
 * `0` and the session the kernel routed to never travelled back through `feed`. One parser, one
 * shape, and a test that fails if the two ever drift again.
 */

/** One delivery the kernel routed: the preprocessed payload plus where it belongs. */
export interface KernelDelivery {
  /** The gateway's delivery id (what `feed` acknowledges). */
  id: number
  /** The address the gateway delivered to (a hub can serve several). */
  email: string
  /** The preprocessed payload — persona, recipients, profiles, thread, attachments, role prompt. */
  payload: Record<string, unknown>
  /** The session the kernel decided (`""` when it has no store to decide with). */
  sessionId: string
  /** `new` | `direct` | `followup` | the anchor was abandoned */
  resolution: string
  /** The abandoned anchor, when `resolution` says one was (`""` otherwise). */
  movedFrom: string
  /** The edge that was abandoned (`direct` / `thread`), for the `anchor-moved` evidence marker. */
  movedFromEdge: string
  /** The thread root the kernel resolved. */
  threadRoot: string
  /** Attachments that were saved locally, as absolute paths. */
  attachments: string[]
  /** The markdown twins of those attachments. */
  attachmentsMd: unknown[]
  /** Template context (`{{KEY}}` values). */
  ctx: Record<string, string>
  /** The role prompt, already rendered. */
  rolePrompt: string
  /** The recipients line the kernel flattened. */
  recipientsText: string
  /** The message id, without brackets. */
  messageId: string
}

/** One step of the loop. */
export type KernelStep =
  | { step: 'deliver'; delivery: KernelDelivery }
  | { step: 'idle'; ms: number }
  | { step: 'stop'; reason: string; fatal: boolean }

/** Parse one `advance()` answer. */
export function parseStep(json: string): KernelStep {
  const raw = JSON.parse(json) as Record<string, unknown>
  const text = (key: string): string => {
    const value = raw[key]
    return typeof value === 'string' ? value : ''
  }
  if (raw['step'] === 'idle') {
    const ms = typeof raw['ms'] === 'number' ? raw['ms'] : 0
    return { step: 'idle', ms }
  }
  if (raw['step'] === 'stop') {
    return { step: 'stop', reason: text('reason'), fatal: raw['fatal'] === true }
  }
  return {
    step: 'deliver',
    delivery: {
      id: typeof raw['delivery_id'] === 'number' ? raw['delivery_id'] : 0,
      email: text('email'),
      payload: (raw['payload'] ?? {}) as Record<string, unknown>,
      sessionId: text('session_id'),
      resolution: text('resolution') || 'new',
      movedFrom: text('moved_from'),
      movedFromEdge: text('moved_from_edge'),
      threadRoot: text('thread_root'),
      attachments: Array.isArray(raw['attachments']) ? (raw['attachments'] as string[]) : [],
      attachmentsMd: Array.isArray(raw['attachments_md']) ? (raw['attachments_md'] as unknown[]) : [],
      ctx: (raw['ctx'] ?? {}) as Record<string, string>,
      rolePrompt: text('role_prompt'),
      recipientsText: text('recipients_text'),
      messageId: text('message_id'),
    },
  }
}
