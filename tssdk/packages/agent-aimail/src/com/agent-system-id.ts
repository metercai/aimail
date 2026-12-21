/**
 * Stable Client Host identity for one Agent-system instance.
 *
 * The Host home is the host adapter's profile home (e.g. ~/.dsh/profiles/web, ~/.pi,
 * ~/.openclaw). The kernel derives the stable HostID (`host_` + 64 hex) from the canonical
 * Host home and the did-sdk machine fingerprint, and stores the did-sdk SelfIdentity under
 * `AIMAIL_HOME/hosts/<HostID>/`. The current HostDID is the client key used in protocol
 * fields (`agent_system_id`, `X-Aimail-Client-Id`); rotating it leaves the HostID unchanged.
 */
import { kernel } from '../com/native.js'
import { AIMAIL_HOME } from '../com/config.js'
import * as os from 'node:os'
import * as path from 'node:path'

export interface HostIdentity {
  host_id: string
  host_did: string
}

let cached: HostIdentity | undefined
let cachedKey = ''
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
  cached = undefined
  cachedKey = ''
}

/** Resolve the host profile home (the directory whose real path seeds the HostID). */
export async function currentHostHome(): Promise<string> {
  let resolved = ''
  try {
    resolved = String(agentHomeResolver?.() ?? '').trim()
  } catch {
    /* a broken resolver degrades to the OS home, never breaks the host */
  }
  const home = process.env.AIMAIL_AGENT_HOME?.trim() || resolved || os.homedir()
  return expandHome(home)
}

/** Derive the stable HostID for a host home (diagnostics/tests; uses the kernel's collector). */
export function deriveHostId(hostHome: string): string {
  return kernel().deriveHostId(hostHome)
}

/** Resolve and cache this process's HostID + current HostDID. */
export async function getHostIdentity(): Promise<HostIdentity> {
  if (testOverride) return testOverride
  const hostHome = await currentHostHome()
  const cacheKey = `${AIMAIL_HOME()}\u0000${hostHome}`
  if (cached && cachedKey === cacheKey) return cached
  const identity = JSON.parse(
    kernel().ensureHostIdentity(AIMAIL_HOME(), hostHome),
  ) as HostIdentity
  if (!identity || typeof identity.host_id !== 'string' || typeof identity.host_did !== 'string') {
    throw new Error('kernel returned no Host identity')
  }
  cached = identity
  cachedKey = cacheKey
  return identity
}

/** Stable HostID. */
export async function getHostId(): Promise<string> {
  return (await getHostIdentity()).host_id
}

/** Current HostDID (the client id carried by protocol headers and binding fields). */
export async function getAgentSystemId(): Promise<string> {
  return (await getHostIdentity()).host_did
}

/** Test seam: pin the process identity without touching disk (pair with resetAgentSystemIdForTests). */
export function setHostIdentityForTests(identity: HostIdentity | undefined): void {
  testOverride = identity
  cached = undefined
  cachedKey = ''
}

/** Test seam: clear the process cache after changing env/resolver. */
export function resetAgentSystemIdForTests(): void {
  testOverride = undefined
  cached = undefined
  cachedKey = ''
}
