/**
 * system-config — thin read helpers over `~/.aimail/systems/{sid}/`.
 *
 * Only the system list and system-level gateway facts remain for the SSE-V2 pull path; the retired
 * v1 push/CLI surface (address registration, local endpoints, address naming) is gone.
 */
import { promises as fs } from 'node:fs'

import { gatewayConfigPath, systemsRoot } from './config.js'
import { isValidSystemId } from './identifiers.js'

/** ~/.aimail/systems/{sid}/aimail_gateway.json (system-level facts). */
export interface SystemGatewayConfig {
  system_id?: string
  gateway_url?: string
  domain?: string
  system_name?: string
  manager_address?: string
  /** Pinned chain-owner AnchorProof signer (`did:key:...`) for EmailBinding anchor v2 verification. */
  attestation_trust_root?: string
  /** Residual v1 keys on disk are ignored; this interface keeps them readable, never written. */
  [k: string]: unknown
}

/** Strips retired credential/endpoint fields from an old system gateway config (new object). */
export function sanitizeSystemGatewayConfig(raw: unknown): SystemGatewayConfig {
  const cfg = (typeof raw === 'object' && raw !== null ? { ...(raw as Record<string, unknown>) } : {}) as SystemGatewayConfig
  for (const key of ['admin_key', 'api_key', 'product_code', 'system_key', 'webhook_host', 'webhook_url', 'webhook_secret']) delete cfg[key]
  return cfg as SystemGatewayConfig
}

/** Every system directory under `~/.aimail/systems` (sorted; empty when the dir is absent). */
export async function listSystemDirs(): Promise<string[]> {
  const root = systemsRoot()
  try {
    const entries = await fs.readdir(root, { withFileTypes: true })
    return entries
      .filter((e) => e.isDirectory() && isValidSystemId(e.name))
      .map((e) => e.name)
      .sort()
  } catch {
    return []
  }
}

/** Read the system gateway config. Throws when missing/unreadable. */
export async function readSystemConfig(systemId: string): Promise<SystemGatewayConfig> {
  const p = await gatewayConfigPath(systemId)
  try {
    return sanitizeSystemGatewayConfig(JSON.parse(await fs.readFile(p, 'utf-8')))
  } catch {
    throw new Error(
      `gateway config not found (aimail_gateway.json) for system ${systemId} — a system is created by ` +
        'consuming an activation code (aimail_address), it is never derived locally',
    )
  }
}
