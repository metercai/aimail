/**
 * Host-facing client-key lifecycle operations.
 *
 * Protocol, signing and member updates live in the Rust kernel; this module only resolves the
 * host selector and invalidates the process cache around the FFI calls.
 */
import { kernel } from './native.js'
import { AIMAIL_HOME } from './config.js'
import { currentClientSelector, resetAgentSystemIdForTests } from './agent-system-id.js'

/** Host-driven single-system Client Rebind. The next pull reads the new local selector pointer. */
export async function rebindClient(
  gatewayUrl: string,
  timeoutMs = 30_000,
): Promise<Record<string, unknown>> {
  if (process.env.AIMAIL_AGENT_SYSTEM_ID?.trim()) {
    return { success: false, error: 'AIMAIL_AGENT_SYSTEM_ID override has no managed client key' }
  }
  const selector = await currentClientSelector()
  const result = JSON.parse(
    kernel().rebindClient(gatewayUrl, AIMAIL_HOME(), selector, timeoutMs),
  ) as Record<string, unknown>
  if (result.success) resetAgentSystemIdForTests()
  return result
}

/** Host-driven client member leave; the local binding retains its DID and mail. */
export async function leaveClientMember(
  gatewayUrl: string,
  address: string,
  systemId: string,
  timeoutMs = 30_000,
): Promise<Record<string, unknown>> {
  const selector = await currentClientSelector()
  return JSON.parse(
    kernel().leaveClientMember(gatewayUrl, address, systemId, AIMAIL_HOME(), selector, timeoutMs),
  ) as Record<string, unknown>
}
