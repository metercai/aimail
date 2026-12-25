/**
 * AIMail's Host identity view.
 *
 * did-sdk's HostRuntime owns the Host state under the host adapter's profile home and exposes
 * the stable HostID plus the current HostDID. This module selects that home and wraps the
 * explicit init/open kernel calls. `host_did` is the protocol alias (bare did:key multibase).
 * Normal startup only opens; initialization is an explicit provisioning call.
 */
import { kernel } from './native.js'
import * as os from 'node:os'
import * as path from 'node:path'

export interface HostIdentity {
  host_id: string
  /** AIMail protocol alias of the current did-sdk HostDID (bare did:key multibase). */
  host_did: string
}

let testOverride: HostIdentity | undefined
let agentHomeResolver: (() => string | undefined) | undefined

function expandHome(dir: string): string {
  const value = String(dir || '').trim()
  if (value === '~') return os.homedir()
  if (value.startsWith('~/')) return path.join(os.homedir(), value.slice(2))
  return path.resolve(value)
}

/** Host seam: which agent-profile home owns this Host identity. */
export function setAgentHomeResolver(fn: (() => string | undefined) | undefined): void {
  agentHomeResolver = fn
}

/** Resolve the host profile home (the directory whose real path seeds the HostID). */
export async function currentHostHome(): Promise<string> {
  let resolved = ''
  try {
    resolved = String(agentHomeResolver?.() ?? '').trim()
  } catch {
    /* a broken resolver degrades to the env/OS home, never breaks the host */
  }
  return expandHome(process.env.AIMAIL_AGENT_HOME?.trim() || resolved || os.homedir())
}

async function selectedHome(hostHome?: string): Promise<string> {
  if (hostHome === undefined) return currentHostHome()
  const value = String(hostHome).trim()
  if (value === '') throw new Error('host home must not be empty')
  return expandHome(value)
}

function parseIdentity(raw: string): HostIdentity {
  const value = JSON.parse(raw) as Record<string, unknown>
  const host_id = String(value.host_id ?? '')
  const host_did = String(value.host_did ?? '')
  if (!host_id.startsWith('did:key:') || !host_did.startsWith('z6Mk')) {
    throw new Error('kernel returned an invalid Host identity')
  }
  return { host_id, host_did }
}

function identityAt(home: string, initialize: boolean, trustRootsFile?: string): HostIdentity {
  const raw = initialize
    ? kernel().initializeHostIdentity(home, trustRootsFile)
    : kernel().openHostIdentity(home)
  return parseIdentity(raw)
}

/**
 * Explicit provisioning: initialize a new Host in an existing host profile home.
 *
 * `trustRootsFile` is did-sdk's explicit File first-provisioning source (a JSON array of
 * did:key AnchorProof roots). Without it did-sdk's compiled bundle applies; after this call only
 * the Host's signed trust-roots document is read.
 */
export async function initializeHostIdentity(
  hostHome?: string,
  trustRootsFile?: string,
): Promise<HostIdentity> {
  return identityAt(await selectedHome(hostHome), true, trustRootsFile)
}

/** Open the existing Host in a host profile home; missing/invalid state fails closed. */
export async function openHostIdentity(hostHome?: string): Promise<HostIdentity> {
  return identityAt(await selectedHome(hostHome), false)
}

/** Whether a host profile home has a HostState document; never creates or repairs a Host. */
export async function hostInitialized(hostHome?: string): Promise<boolean> {
  return kernel().hostInitialized(await selectedHome(hostHome))
}

/** Resolve this process's HostID + current HostDID by opening the existing Host. */
export async function getHostIdentity(): Promise<HostIdentity> {
  return testOverride ?? openHostIdentity()
}

/** Stable HostID. */
export async function getHostId(): Promise<string> {
  return (await getHostIdentity()).host_id
}

/** Current HostDID alias (the client id carried by protocol headers and binding fields). */
export async function getHostDid(): Promise<string> {
  return (await getHostIdentity()).host_did
}

/** Test seam: pin the process identity without touching disk. */
export function setHostIdentityForTests(identity: HostIdentity | undefined): void {
  testOverride = identity
}

/** Test seam: clear the pinned identity after a test. */
export function resetHostIdentityForTests(): void {
  testOverride = undefined
}
