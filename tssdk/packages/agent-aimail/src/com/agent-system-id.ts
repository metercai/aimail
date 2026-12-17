/**
 * Stable client identity for one Agent-system instance.
 *
 * The host selector is derived from the agent home directory plus a machine hardware
 * fingerprint, and selects the kernel-generated Ed25519 client key. The public client ID is the
 * bare did:key multibase value (the `did:key:` method prefix is implicit). It is intentionally
 * NOT a Gateway system id.
 */
import { kernel } from '../com/native.js'
import { AIMAIL_HOME } from '../com/config.js'
import { promises as fs } from 'node:fs'
import * as os from 'node:os'

export interface AgentSystemIdInputs {
  /** Stable host/agent home (e.g. ~/.dsh, ~/.openclaw, ~/.pi). */
  agentHome: string
  /** Machine hardware fingerprint; must be stable for the same machine. */
  hardwareFingerprint: string
}

/** Pure derivation, exposed for tests and host-specific fingerprint seams. */
// S7-L1: the derivation is the kernel's. What stays here is the host seam: which home and which
// fingerprint to use (`AIMAIL_AGENT_HOME`, `AIMAIL_HARDWARE_FINGERPRINT`, the machine id) — that is host
// introspection, and the kernel is not allowed to do I/O for it.
export const deriveAgentSystemId = (inputs: AgentSystemIdInputs): string =>
  kernel().deriveAgentSystemId(inputs.agentHome, inputs.hardwareFingerprint)


async function readMachineId(): Promise<string> {
  for (const p of ['/etc/machine-id', '/var/lib/dbus/machine-id']) {
    try {
      const v = (await fs.readFile(p, 'utf8')).trim()
      if (v) return v
    } catch {
      /* try next */
    }
  }
  return ''
}

/**
 * Best-effort hardware fingerprint. It must not contain secrets; hostname +
 * platform + arch + machine-id is stable across restarts and distinguishes
 * machines. AIMAIL_HARDWARE_FINGERPRINT is a test/enterprise seam.
 */
export async function hardwareFingerprint(): Promise<string> {
  const override = process.env.AIMAIL_HARDWARE_FINGERPRINT?.trim()
  if (override) return override
  const machine = await readMachineId()
  return [
    os.hostname(),
    os.platform(),
    os.arch(),
    machine || 'no-machine-id',
  ].join('|')
}

let cached: string | undefined
let cachedKey = ''
let agentHomeResolver: (() => string | undefined) | undefined

/**
 * Host seam: the AgentSystemId is derived from the AGENT home (e.g.
 * ~/.dsh/profiles/web, ~/.pi, ~/.openclaw), not the OS user's home. Without
 * this, DSH + Pi + OpenClaw (and multiple DSH profiles) on one machine share
 * one identity and the Gateway aggregates their mailboxes together.
 */
export function setAgentHomeResolver(fn: (() => string | undefined) | undefined): void {
  agentHomeResolver = fn
  cached = undefined
  cachedKey = ''
}

/** Resolve the host selector from the agent home and hardware fingerprint. */
export async function currentClientSelector(): Promise<string> {
  let resolved = ''
  try {
    resolved = String(agentHomeResolver?.() ?? '').trim()
  } catch {
    /* a broken resolver degrades to the OS home, never breaks the host */
  }
  const agentHome = process.env.AIMAIL_AGENT_HOME?.trim() || resolved || os.homedir()
  return deriveAgentSystemId({
    agentHome,
    hardwareFingerprint: await hardwareFingerprint(),
  })
}

/** Cached process-level AgentSystemId (derivation is deterministic anyway). */
export async function getAgentSystemId(): Promise<string> {
  const override = process.env.AIMAIL_AGENT_SYSTEM_ID?.trim()
  if (override) return override
  const selector = await currentClientSelector()
  const cacheKey = `${AIMAIL_HOME()}\u0000${selector}`
  if (cached && cachedKey === cacheKey) return cached
  cached = kernel().ensureClientIdentity(AIMAIL_HOME(), selector)
  cachedKey = cacheKey
  return cached
}

/** Test seam: clear the process cache after changing env/resolver. */
export function resetAgentSystemIdForTests(): void {
  cached = undefined
  cachedKey = ''
}
