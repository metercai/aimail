/**
 * Host-facing client-key lifecycle operations.
 *
 * Protocol, signing and member updates live in the Rust kernel; this module only resolves the
 * host selector and invalidates the process cache around the FFI calls.
 */
import { kernel } from './native.js'
import { AIMAIL_HOME } from './config.js'
import { currentHostHome, resetAgentSystemIdForTests } from './agent-system-id.js'

/** Host-driven single-system Client Rebind. The stable HostID and local bindings stay in place. */
export async function rebindClient(
  gatewayUrl: string,
  timeoutMs = 30_000,
): Promise<Record<string, unknown>> {
  const hostHome = await currentHostHome()
  const result = JSON.parse(
    kernel().rebindClient(gatewayUrl, AIMAIL_HOME(), hostHome, timeoutMs),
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
  const hostHome = await currentHostHome()
  return JSON.parse(
    kernel().leaveClientMember(gatewayUrl, address, systemId, AIMAIL_HOME(), hostHome, timeoutMs),
  ) as Record<string, unknown>
}
