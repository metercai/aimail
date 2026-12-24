/**
 * Attestation trust root resolution (H-03).
 *
 * The kernel refuses to trust gateway-supplied EmailBinding anchor v2 keys unless the
 * chain-owner AnchorProof is verified against the effective root. The pin may
 * live in the address binding, in the system gateway config, or in the
 * `AIMAIL_ATTESTATION_TRUST_ROOT` environment variable; config fields win over
 * the environment. With none of them the kernel uses its compiled chain-owner
 * default — never the gateway's own root.
 */
import * as fs from 'node:fs'
import { agentConfigPath, gatewayConfigPath, systemsRoot } from './config.js'
import { isValidEmail, isValidSystemId } from './identifiers.js'
import { sanitizeSystemGatewayConfig } from './system-config.js'
import type { AgentConfig } from './types.js'

export const ATTESTATION_TRUST_ROOT_ENV = 'AIMAIL_ATTESTATION_TRUST_ROOT'

/** Same shape the kernel's bind path accepts: a did:key assertion signer, bounded. */
export function cleanAttestationTrustRoot(value: unknown): string {
  if (typeof value !== 'string') return ''
  const root = value.trim()
  if (!root || root.length > 256 || !root.startsWith('did:key:')) return ''
  return root
}

export function readSystemAttestationTrustRoot(systemId: string): string {
  if (!isValidSystemId(systemId)) return ''
  try {
    const parsed = sanitizeSystemGatewayConfig(
      JSON.parse(fs.readFileSync(gatewayConfigPath(systemId), 'utf8')),
    ) as Record<string, unknown>
    return cleanAttestationTrustRoot(parsed['attestation_trust_root'])
  } catch {
    return ''
  }
}

/**
 * Resolve the pin for one mailbox: binding field, then the system gateway
 * config, then the process environment.
 */
export function attestationTrustRootForConfig(
  cfg?: Pick<AgentConfig, 'attestation_trust_root' | 'system_id'> | null,
): string {
  const fromBinding = cleanAttestationTrustRoot(cfg?.attestation_trust_root)
  if (fromBinding) return fromBinding
  const fromSystem = cfg?.system_id ? readSystemAttestationTrustRoot(cfg.system_id) : ''
  if (fromSystem) return fromSystem
  return cleanAttestationTrustRoot(process.env[ATTESTATION_TRUST_ROOT_ENV])
}

/** Load one active binding for an address by scanning the local systems store (sync). */
export function agentConfigForIdentity(email: string): AgentConfig | undefined {
  if (!isValidEmail(email)) return undefined
  const target = email.trim().toLowerCase()
  let systems: string[] = []
  try {
    systems = fs.readdirSync(systemsRoot(), { withFileTypes: true })
      .filter((entry) => entry.isDirectory() && isValidSystemId(entry.name))
      .map((entry) => entry.name)
      .sort()
  } catch {
    return undefined
  }
  for (const sid of systems) {
    try {
      const cfg = JSON.parse(fs.readFileSync(agentConfigPath(sid, target), 'utf8')) as AgentConfig
      if (String(cfg.email ?? '').trim().toLowerCase() !== target) continue
      return { ...cfg, system_id: cfg.system_id || sid }
    } catch {
      /* absent/unreadable/invalid path — try the next system */
    }
  }
  return undefined
}

/** Resolve the pin for a pull client from its DID identity's binding. */
export function attestationTrustRootForClient(client: { identity?: string }): string {
  const identity = typeof client.identity === 'string' ? client.identity : ''
  return attestationTrustRootForConfig(agentConfigForIdentity(identity))
}

/**
 * Make the resolved pin visible to the native send path, which reads
 * `AIMAIL_ATTESTATION_TRUST_ROOT` (EmailBinding anchor v2 AnchorProof verification).
 * An absent pin is left absent; the kernel then uses its compiled default.
 */
export function syncAttestationTrustRootForNative(
  cfg?: Pick<AgentConfig, 'attestation_trust_root' | 'system_id'> | null,
): string {
  const root = attestationTrustRootForConfig(cfg)
  if (root) process.env[ATTESTATION_TRUST_ROOT_ENV] = root
  return root
}
