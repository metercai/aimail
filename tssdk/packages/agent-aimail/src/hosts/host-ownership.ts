/**
 * Host/profile ownership guard for lifecycle operations in hosts that do not
 * carry a DSH workspace in the tool context (openclaw, pi).
 *
 * `aimail_address`'s kernel lifecycle is address-scoped: it resolves the binding
 * by email. Every active target binding must carry this host's AgentSystemId.
 * openclaw also passes the caller's host-computed workspace anchor, so two
 * agents sharing one AgentSystemId cannot operate each other's addresses (H-09
 * option A). pi is a single-address host and stays AgentSystemId-only.
 *
 * H-09 (owner 2026-12-19): OpenClaw/DSH guarantee one agent per workspace, and
 * the binding layer (kernel lifecycle + bind, DSH's host bind pre-check) now
 * enforces one active mailbox binding per canonical workspace — a second bind
 * in one workspace is refused before an activation code is spent.
 */
import { promises as fs } from 'node:fs'
import { findBindingByEmail } from '../com/address-code.js'
import { getAgentSystemId, getHostId } from '../com/agent-system-id.js'
import { isValidEmail } from '../com/identifiers.js'

const GUARDED_ACTIONS = new Set(['pause', 'resume', 'unbind', 'move'])

/** Caller identity for workspace-scoped hosts. Omit on hosts without workspace ownership. */
export interface LifecycleCaller {
  /** Host-computed workspace anchor; empty or unresolvable fails closed. */
  workspace?: string
}

async function canonicalWorkspace(workspace: string | undefined): Promise<string | undefined> {
  const raw = String(workspace ?? '').trim()
  if (!raw) return undefined
  try {
    return await fs.realpath(raw)
  } catch {
    return undefined
  }
}

function refusal(act: string, target: string, error: string): Record<string, unknown> {
  return {
    success: false,
    action: act,
    email: target,
    reason: 'not-owner',
    error_code: 'not_owner',
    retryable: false,
    error,
    hint:
      'pause/resume/unbind/move are limited to addresses owned by the calling agent/host/profile; ' +
      'cross-host, cross-profile or cross-workspace lifecycle operations are refused',
  }
}

/** Return a refusal for a lifecycle action on a binding this host/profile does not own. */
export async function denyForeignLifecycle(
  action: string,
  email: string,
  caller?: LifecycleCaller,
): Promise<Record<string, unknown> | undefined> {
  const act = String(action ?? '').trim().toLowerCase()
  if (!GUARDED_ACTIONS.has(act)) return undefined
  const target = String(email ?? '').trim().toLowerCase()
  if (!isValidEmail(target)) return undefined // the kernel's own argument validation answers
  let loc
  try {
    loc = await findBindingByEmail(target)
  } catch {
    return undefined // unreadable store — let the kernel fail closed on its own terms
  }
  const active = loc.active
  if (!active) return undefined // kernel answers not-bound
  const hostId = await getAgentSystemId()
  const boundHost = String(active.agent_system_id ?? '').trim()
  if (!boundHost || boundHost !== hostId) {
    return refusal(act, target, `${target} is not held by this host/profile (agent_system_id mismatch)`)
  }
  const stableHostId = await getHostId()
  const boundStableHost = String(active.host_id ?? '').trim()
  if (!boundStableHost || boundStableHost !== stableHostId) {
    return refusal(act, target, `${target} is not held by this host/profile (host_id mismatch)`)
  }
  if (!caller) return undefined
  const bound = await canonicalWorkspace(active.workspace_path)
  if (!bound) {
    return refusal(act, target, String(active.workspace_path ?? '').trim()
      ? `${target}'s bound workspace cannot be resolved`
      : `${target} has no workspace anchor to verify ownership`)
  }
  const mine = await canonicalWorkspace(caller.workspace)
  if (!mine) return refusal(act, target, 'this agent has no resolvable workspace — cannot verify address ownership')
  if (bound !== mine) {
    return refusal(act, target, `this agent's workspace does not hold ${target}; pause/resume/unbind/move of another agent's address is refused`)
  }
  return undefined
}
