/**
 * dsh address binding (`aimail_address`) — workspace-scoped, no manager.
 *
 * Two cases:
 *   B1: a system is onboarded → a local-domain address. The address code is still
 *       the only precondition; the system config contributes nothing but the
 *       gateway_url (it no longer registers anything on the agent's behalf).
 *   B2: no system → a shared-domain address with an address code (advanced
 *       gateways only).
 *
 * Lifecycle is bind/pause/resume/unbind/move; move requires re-activation
 * because the gateway keeps the anchor recorded at activation. A new valid code
 * re-binds with the gateway's renewal/rotation semantics.
 */
import type { Context } from '@deepseek-ai/cordis'
import { promises as fs } from 'node:fs'

import {
  activateAddressCode,
  preflightActivationCode,
  ProvisionError,
} from '../../com/provision.js'
import { AIMAIL_HOME, aimailAddress, archiveLocalBinding, loadAgentConfig, listSystemDirs, saveAgentConfig, isValidEmail } from '../../com/index.js'
import type { AgentConfig } from '../../com/index.js'
import { currentWorkspacePath, ensureWorkspace } from './workspace.js'
import { getAgentSystemId, getHostId } from '../../com/agent-system-id.js'
import { kernel } from '../../com/native.js'
import { findExistingSystem } from './system-core.js'

interface Args {
  action?: string
  email?: string
  code?: string
  gateway_url?: string
  manager?: string
  workspace_path?: string
}

interface HubService {
  reconcile?(): void | Promise<void>
  resume?(email: string): void | Promise<void>
}

function fail(
  errorCode: string,
  error: string,
  retryable = false,
  hint = error,
): Record<string, unknown> {
  return { success: false, error_code: errorCode, error, retryable, hint }
}

export async function findBinding(email: string): Promise<{ sid: string; cfg: AgentConfig } | undefined> {
  const target = email.trim().toLowerCase()
  const hostId = await getAgentSystemId()
  const stableHostId = await getHostId()
  for (const sid of await listSystemDirs()) {
    const cfg = await loadAgentConfig(sid, target)
    // Only this host/profile's own bindings are visible to its lifecycle tool. A same-email
    // binding under another host/profile must not be paused, unbound or re-anchored from here.
    if (
      cfg
      && String(cfg.agent_system_id ?? '').trim() === hostId
      && String(cfg.host_id ?? '').trim() === stableHostId
    ) return { sid, cfg }
  }
  return undefined
}


function workspaceRef(path: string, id: string, title?: string): { id: string; path: string; title?: string } {
  return { id, path, ...(title ? { title } : {}) }
}

/**
 * H-09 (owner 2026-12-19): one canonical workspace holds one active mailbox binding. Return the
 * address already holding this workspace, or the first claim whose path cannot be resolved
 * (fail closed rather than guess). The target address itself never conflicts.
 */
async function workspaceClaim(
  email: string,
  workspace: string,
): Promise<{ email: string; unresolvable: boolean } | undefined> {
  let mine: string
  try {
    mine = await fs.realpath(workspace)
  } catch {
    return undefined // currentWorkspacePath/ensureWorkspace already canonicalized it
  }
  // The kernel's own binding scan (all systems, active files only) is the same view the
  // lifecycle/bind guard sees; a corrupt or partial file is skipped there, never fatal.
  const docs = JSON.parse(kernel().scanBindingsJson(AIMAIL_HOME(), '')) as AgentConfig[]
  for (const cfg of docs) {
    const other = String(cfg.email ?? '').trim().toLowerCase()
    const claimed = String(cfg.workspace_path ?? '').trim()
    if (!other || other === email || !claimed) continue
    let real: string
    try {
      real = await fs.realpath(claimed)
    } catch {
      return { email: other, unresolvable: true }
    }
    if (real === mine) return { email: other, unresolvable: false }
  }
  return undefined
}

/**
 * The caller hold check for lifecycle operations (audit H-09).
 *
 * The actor is the current DSH session. It must (a) exist, (b) run in the
 * binding's canonical workspace, and (c) belong to this host/profile's
 * AgentSystemId. A missing session/workspace or a different address's binding
 * fails closed — a prompt-injected mail must not be able to pause or unbind
 * another mailbox from an unrelated conversation.
 */
async function verifyCallerOwns(
  ctx: Context,
  exec: { agent?: { id?: string } | null },
  found: { sid: string; cfg: AgentConfig },
  email: string,
): Promise<{ ok: true; workspace: string } | { ok: false; errorCode: string; error: string }> {
  const sessionId = String(exec.agent?.id ?? '')
  if (!sessionId) {
    return { ok: false, errorCode: 'workspace_invalid', error: 'no session id — cannot verify address ownership' }
  }
  const current = await currentWorkspacePath(ctx, sessionId).catch(() => '')
  if (!current) {
    return {
      ok: false,
      errorCode: 'workspace_invalid',
      error: 'no current workspace for this session — cannot verify address ownership',
    }
  }
  const hostId = await getAgentSystemId()
  const stableHostId = await getHostId()
  const boundHost = String(found.cfg.agent_system_id ?? '').trim()
  if (!boundHost || boundHost !== hostId) {
    return {
      ok: false,
      errorCode: 'not_owner',
      error: `${email} is not held by this host/profile (agent_system_id mismatch)`,
    }
  }
  const boundStableHost = String(found.cfg.host_id ?? '').trim()
  if (!boundStableHost || boundStableHost !== stableHostId) {
    return {
      ok: false,
      errorCode: 'not_owner',
      error: `${email} is not held by this host/profile (host_id mismatch)`,
    }
  }
  const bound = String(found.cfg.workspace_path ?? '').trim()
  if (!bound) {
    return { ok: false, errorCode: 'not_owner', error: `${email} has no workspace anchor to verify ownership` }
  }
  let boundReal = ''
  try {
    boundReal = await fs.realpath(bound)
  } catch {
    return { ok: false, errorCode: 'not_owner', error: `${email}'s bound workspace no longer exists` }
  }
  if (boundReal !== current) {
    return {
      ok: false,
      errorCode: 'not_owner',
      error: `this session's workspace does not hold ${email}; pausing, resuming or unbinding another address is refused`,
    }
  }
  return { ok: true, workspace: current }
}

export async function runAddressTool(
  ctx: Context,
  exec: { agent?: { id?: string } | null },
  rawArgs: unknown,
): Promise<Record<string, unknown>> {
  const args = (rawArgs ?? {}) as Args
  const action = String(args.action ?? 'bind').trim().toLowerCase()
  const email = String(args.email ?? '').trim().toLowerCase()
  if (!isValidEmail(email)) return fail('bad_args', 'email is required and must be a valid address')
  if (args.manager) return fail('bad_args', 'address binding does not accept manager')
  if (!['bind', 'pause', 'resume', 'unbind', 'move'].includes(action)) {
    return fail('bad_args', 'action must be bind|pause|resume|unbind|move')
  }

  const found = await findBinding(email)
  if (action === 'unbind') {
    if (!found) return fail('not-bound', `no binding for ${email}`)
    const owner = await verifyCallerOwns(ctx, exec, found, email)
    if (!owner.ok) return fail(owner.errorCode, owner.error)
    const r = await aimailAddress({ action: 'unbind', email, workspacePath: owner.workspace })
    // §13.2: re-arm with the remaining addresses (or stop the stream when
    // this was the only one) — no host restart required.
    const hub = ctx.get('mailHub') as HubService | undefined
    void hub?.reconcile?.()
    return r as unknown as Record<string, unknown>
  }
  if (action === 'move') {
    if (!found) return fail('not-bound', `no binding for ${email}`)
    const owner = await verifyCallerOwns(ctx, exec, found, email)
    if (!owner.ok) return fail(owner.errorCode, owner.error)
    const target = String(args.workspace_path ?? '').trim()
    if (!target) return fail('bad_args', 'workspace_path is required for move')
    // §13.3 + §7.1: the gateway holds the anchor identifier registered at activation and refuses a
    // pull that presents a different one, so a "move" that only rewrote local state would brick the
    // address (anchor_mismatch). An anchor change therefore goes through re-activation.
    void target
    return fail(
      're-activation-required',
      `this address is bound to ${String(found.cfg.workspace_path ?? '').trim() || '(no anchor)'} ` +
        'and the gateway keeps that anchor; moving it requires re-activation (a new address code)',
    )
  }
  if (action === 'pause' || action === 'resume') {
    if (!found) return fail('not-bound', `no binding for ${email}`)
    const owner = await verifyCallerOwns(ctx, exec, found, email)
    if (!owner.ok) return fail(owner.errorCode, owner.error)
    const paused = action === 'pause'
    const r = await aimailAddress({ action, email, workspacePath: owner.workspace })
    if (!r.success) return r as unknown as Record<string, unknown>
    const hub = ctx.get('mailHub') as HubService | undefined
    if (paused) void hub?.reconcile?.()
    else void hub?.resume?.(email)
    return {
      ...(r as unknown as Record<string, unknown>),
      success: true,
      scope: 'address',
      email,
      system_id: found.sid,
      workspace: found.cfg.workspace_path
        ? workspaceRef(found.cfg.workspace_path, found.cfg.workspace_id ?? '', found.cfg.workspace_title)
        : undefined,
      paused,
      mode: paused ? 'pause' : 'resume',
    }
  }

  const code = String(args.code ?? '').trim()
  const sessionId = String(exec.agent?.id ?? '')
  if (!sessionId) return fail('workspace_invalid', 'no session id — cannot resolve the current workspace')
  if (!code && found) {
    // Idempotent already_bound, but only from the session/workspace that owns the binding.
    const owner = await verifyCallerOwns(ctx, exec, found, email)
    if (!owner.ok) return fail(owner.errorCode, owner.error)
    const r = await aimailAddress({ action: 'bind', email, workspacePath: owner.workspace })
    return r as unknown as Record<string, unknown>
  }
  const workspacePath = await currentWorkspacePath(ctx, sessionId).catch((e: unknown) => {
    throw e
  })
  const workspace = await ensureWorkspace(ctx, workspacePath)
  const system = await findExistingSystem()
  const gatewayUrlArg = String(args.gateway_url ?? '').replace(/\/+$/, '')

  // V2: the addres code is the ONLY activation prerequisite. There is no
  // local system/domain/key registration path (§3.1/§14): a system config may
  // only supply the gateway URL, never an admin/domain key.
  if (!code) {
    return fail(
      'code_required',
      'an address activation code is required to bind this address; system/domain keys are not an activation path',
    )
  }

  const gw = gatewayUrlArg || String(system?.cfg.gateway_url ?? '').replace(/\/+$/, '')
  if (!gw) return fail('bad_args', 'gateway_url is required to redeem an address activation code')
  // H-09 (owner 2026-12-19): refuse a second address in an occupied workspace BEFORE preflight or
  // activation — no gateway call and no code is consumed. This host binds through the activation
  // primitive directly, so the kernel lifecycle guard alone would run too late for DSH.
  const claim = await workspaceClaim(email, workspace.path)
  if (claim) {
    return {
      ...fail(
        'workspace_in_use',
        claim.unresolvable
          ? `cannot verify that this workspace is free: ${claim.email} claims a workspace path that cannot be resolved; one workspace holds one mailbox — unbind or move that binding (moving requires re-activation) before binding ${email}; the activation code was not consumed`
          : `this workspace already holds ${claim.email}; one workspace holds one mailbox — unbind or move ${claim.email} (moving requires re-activation) before binding ${email}; the activation code was not consumed`,
      ),
      existing_email: claim.email,
    }
  }
  let pre
  try {
    pre = await preflightActivationCode(gw, code)
  } catch (e) {
    if (e instanceof ProvisionError) {
      return fail(e.errorCode, e.message, e.retryable, e.hint || e.message)
    }
    throw e
  }
  if (!pre.valid || pre.claimed) return fail('activation_invalid', pre.error ?? 'activation code is invalid or already claimed')
  if (pre.code_type !== 'address') return fail('wrong_tool', 'this is not an address activation code')
  if (pre.email_address && pre.email_address.toLowerCase() !== email) {
    return fail('activation_invalid', `activation code is bound to ${pre.email_address}`)
  }

  let act
  try {
    act = await activateAddressCode({
      gatewayUrl: gw,
      code,
      email,
      agentSystemId: await getAgentSystemId(),
      // The workspace is the anchor source the kernel records at activation.
      workspacePath: workspace.path,
    })
  } catch (e) {
    if (e instanceof ProvisionError) {
      return fail(e.errorCode, e.message, e.retryable, e.hint || e.message)
    }
    throw e
  }

  const persisted = await loadAgentConfig(act.system_id, email)
  if (!persisted) return fail('activation_failed', 'activation wrote no DID binding')
  const next: AgentConfig = {
    ...persisted,
    workspace_id: workspace.id,
    workspace_path: workspace.path,
    ...(workspace.title ? { workspace_title: workspace.title } : {}),
    paused: false,
    ...(act.manager_address ? { manager_address: act.manager_address } : {}),
    ...(act.expires_at ? { expires_at: act.expires_at } : {}),
  }
  await saveAgentConfig(next, act.system_id)
  const hub = ctx.get('mailHub') as HubService | undefined
  // Re-activation/migration: the new activation is authoritative for the Gateway mapping. Retire
  // only the stale local file (no owner release: that would target the mapping just created).
  let oldBindingArchived = ''
  if (found && found.sid !== act.system_id) {
    const cleanup = await archiveLocalBinding(found.sid, email)
    if (!cleanup.success) {
      void hub?.reconcile?.()
      return fail(
        'local_cleanup_failed',
        `the new ${act.system_id} binding is active, but the old local binding ${
          cleanup.path || '(unknown path)'
        } could not be archived (${cleanup.reason})`,
        false,
        'the Gateway mapping is authoritative; resolve the stale local binding before using the old system again',
      )
    }
    oldBindingArchived = cleanup.archived ?? ''
  }
  void hub?.reconcile?.()
  return {
    success: true,
    scope: 'address',
    email,
    system_id: act.system_id,
    workspace,
    mode: 'code',
    kind: act.kind,
    paused: false,
    ...(act.expires_at ? { expires_at: act.expires_at } : {}),
    ...(oldBindingArchived ? { old_binding_archived: oldBindingArchived } : {}),
  }
}
