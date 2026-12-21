/**
 * dsh self-provisioning — the no-CLI closed loop.
 *
 * The dsh plugin owns its environment: it redeems a one-time system/address
 * activation code, writes the system gateway config, mints the least-privilege
 * keys it needs, and registers the default worker address. No `aimail` CLI is
 * involved.
 *
 * Contract notes:
 * - `aimail_gateway.json` is normally CLI-owned. The dsh self-provisioning
 *   path is an audited exception (see the `file-ownership-allowed` marker at
 *   the write site); the CLI remains read-only and can still read the file.
 * - Raw system keys are never returned to the model and are removed after the
 *   per-domain keys are verified.
 */
import { promises as fs } from 'node:fs'
import * as path from 'node:path'
import * as os from 'node:os'

import { GatewayClient } from './gateway.js'
import { AIMAIL_HOME, gatewayConfigPath, systemDir } from './config.js'
import { POINTER_FILE } from './contract.js'
import { kernel } from './native.js'
import { getAgentSystemId, getHostId } from './agent-system-id.js'
import { sanitizeSystemGatewayConfig } from './system-config.js'
import { assertPathWithin, isValidEmail, isValidSystemId } from './identifiers.js'

export interface ActivationPreflight {
  valid: boolean
  code_type: 'address' | 'product' | string
  scope: 'system' | 'shared' | string
  system_id?: string | undefined
  domain?: string | undefined
  system_name?: string | undefined
  email_address?: string | undefined
  manager_address?: string | undefined
  expires_at?: string | undefined
  claimed?: boolean
  is_shipped?: boolean | undefined
  error?: string | undefined
}

export interface ActivatedAddress {
  success: true
  system_id: string
  email_address: string
  manager_address?: string | undefined
  kind: string
  expires_at?: string | undefined
  /** Persisted DID binding fields written by the kernel. */
  did_mail?: string | undefined
  did_api?: string | undefined
  did_anchor_id?: string | undefined
  did_api_anchor_id?: string | undefined
  did_issuer?: string | undefined
  key_encryption_ref?: string | undefined
  binding_path?: string | undefined
}

export interface SystemGatewayConfig {
  gateway_url: string
  system_id: string
  system_name?: string | undefined
  domain?: string | undefined
  manager_address?: string | undefined
  save_raw_snapshots?: boolean
  system_home?: string
  domains?: string[]
  domain_keys?: Record<string, string>
  [k: string]: unknown
}

export class ProvisionError extends Error {
  readonly errorCode: string
  readonly retryable: boolean
  readonly hint: string
  constructor(errorCode: string, message: string, retryable = false, hint = '') {
    super(message)
    this.name = 'ProvisionError'
    this.errorCode = errorCode
    this.retryable = retryable
    this.hint = hint
  }
}

function asRecord(v: unknown): Record<string, unknown> {
  return typeof v === 'object' && v !== null ? (v as Record<string, unknown>) : {}
}

function str(v: unknown): string {
  return typeof v === 'string' ? v : ''
}

/** Unsigned public POST (activation code is the credential). */
async function publicPost(
  gatewayUrl: string,
  pathname: string,
  body: Record<string, unknown>,
  headers?: Record<string, string>,
): Promise<Record<string, unknown>> {
  const client = new GatewayClient(gatewayUrl.replace(/\/+$/, ''), 30_000)
  return asRecord(await client.request('POST', pathname, body, headers))
}

export async function preflightActivationCode(
  gatewayUrl: string,
  code: string,
): Promise<ActivationPreflight> {
  const res = await publicPost(gatewayUrl, '/api/v1/public/activation-code/preflight', { code })
  const status = Number(res.status ?? 0)
  if (status !== 200) {
    throw new ProvisionError(
      status === 0 ? 'gateway_unreachable' : 'activation_invalid',
      str(res.error) || `preflight failed (HTTP ${status})`,
      status === 0,
    )
  }
  const preflightSid = str(res.system_id)
  const preflightEmail = str(res.email_address)
  if (preflightSid && !isValidSystemId(preflightSid)) {
    return {
      valid: false,
      code_type: str(res.code_type),
      scope: str(res.scope),
      system_id: preflightSid,
      error: `preflight returned an invalid system_id: ${preflightSid}`,
    }
  }
  if (preflightEmail && !isValidEmail(preflightEmail)) {
    return {
      valid: false,
      code_type: str(res.code_type),
      scope: str(res.scope),
      email_address: preflightEmail,
      error: `preflight returned an invalid email_address: ${preflightEmail}`,
    }
  }
  return {
    valid: res.valid !== false,
    code_type: str(res.code_type),
    scope: str(res.scope),
    system_id: str(res.system_id) || undefined,
    domain: str(res.domain) || undefined,
    system_name: str(res.system_name) || undefined,
    email_address: str(res.email_address) || undefined,
    manager_address: str(res.manager_address) || undefined,
    expires_at: str(res.expires_at) || undefined,
    claimed: Boolean(res.claimed),
    is_shipped: res.is_shipped === undefined ? undefined : Boolean(res.is_shipped),
    error: str(res.error) || undefined,
  }
}

export async function activateAddressCode(opts: {
  gatewayUrl: string
  code: string
  email: string
  agentSystemId?: string
  /** Workspace path is the activation anchor source for the DID binding. */
  workspacePath?: string
}): Promise<ActivatedAddress> {
  const gatewayUrl = opts.gatewayUrl.replace(/\/+$/, '')
  const email = opts.email.trim().toLowerCase()
  const agentSystemId = String(opts.agentSystemId ?? (await getAgentSystemId())).trim()
  const hostId = await getHostId()
  const now = new Date().toISOString()
  const rawBound = await kernel().bindAddress(
    gatewayUrl,
    opts.code,
    email,
    AIMAIL_HOME(),
    '',
    agentSystemId,
    hostId,
    String(opts.workspacePath ?? ''),
    now,
    30_000,
  )
  const bound = asRecord(JSON.parse(rawBound))
  if (bound.success !== true) {
    const classified = str(bound.error_code)
    const errorCode = classified === 'NETWORK' || str(bound.code) === 'gateway_unreachable'
      ? 'gateway_unreachable'
      : (classified || str(bound.code) || 'activation_failed')
    throw new ProvisionError(
      errorCode,
      str(bound.error) || str(bound.detail) || 'activate-address-code failed',
      bound.retryable === true,
      str(bound.hint),
    )
  }
  const sid = str(bound.system_id)
  if (!sid) {
    throw new ProvisionError('activation_failed', 'kernel bind returned no system_id')
  }
  if (!isValidSystemId(sid)) {
    throw new ProvisionError('activation_failed', `kernel bind returned an invalid system_id: ${sid}`)
  }
  const emailAddress = str(bound.email_address) || email
  if (!isValidEmail(emailAddress)) {
    throw new ProvisionError('activation_failed', `kernel bind returned an invalid email_address: ${emailAddress}`)
  }
  let persisted = asRecord(undefined)
  const bindingPath = str(bound.binding_path)
  if (bindingPath) {
    try {
      assertPathWithin(systemDir(sid), bindingPath, 'binding path from activation response')
    } catch (e) {
      throw new ProvisionError(
        'activation_failed',
        e instanceof Error ? e.message : 'activation binding path escaped the system directory',
      )
    }
    try {
      persisted = asRecord(JSON.parse(await fs.readFile(bindingPath, 'utf-8')))
    } catch {
      /* the bind result still carries the core fields */
    }
  }
  return {
    success: true,
    system_id: sid,
    email_address: emailAddress,
    manager_address: str(bound.manager_address) || str(persisted.manager_address) || undefined,
    kind: 'new',
    expires_at: str(bound.expires_at) || str(persisted.expires_at) || undefined,
    did_mail: str(persisted.did_mail) || str(bound.did_mail) || undefined,
    did_api: str(persisted.did_api) || undefined,
    did_anchor_id: str(persisted.did_anchor_id) || str(bound.did_anchor_id) || undefined,
    did_api_anchor_id: str(persisted.did_api_anchor_id) || str(bound.did_api_anchor_id) || undefined,
    did_issuer: str(persisted.did_issuer) || str(bound.issuer_did) || undefined,
    key_encryption_ref: str(persisted.key_encryption_ref) || undefined,
    binding_path: bindingPath || undefined,
  }
}

export async function readSystemGatewayConfig(systemId: string): Promise<SystemGatewayConfig | undefined> {
  try {
    const raw = await fs.readFile(gatewayConfigPath(systemId), 'utf-8')
    return sanitizeSystemGatewayConfig(JSON.parse(raw)) as SystemGatewayConfig
  } catch {
    return undefined
  }
}

export function aimailHome(): string {
  return AIMAIL_HOME()
}

export function systemHome(): string {
  return (process.env.AIMAIL_SYSTEM_HOME || process.env.DSH_HOME || path.join(os.homedir(), '.dsh')).replace(/\/+$/, '')
}

export async function readAgentmailPointer(): Promise<{ system_id?: string; email?: string } | undefined> {
  try {
    return JSON.parse(await fs.readFile(path.join(systemHome(), POINTER_FILE), 'utf-8'))
  } catch {
    return undefined
  }
}
