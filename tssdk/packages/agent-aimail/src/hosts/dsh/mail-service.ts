/**
 * dsh-aimail mail service — provides ctx.mail to this bundle's tools/inbound
 * entries. Thin dsh binding over the platform-neutral @aimail/mail resolvers
 * (sessionId/email/recipient → agentmail.json → AgentConfig).
 *
 * Identity = agentmail.json only; the AIMAIL_SYSTEM_ID env narrows scope.
 *
 * No auto-bind on a resolve miss (owner 2026-11-25: a binding exists only because an
 * activation code was consumed), so a miss simply rethrows the unbound error for the caller.
 */
import { activateHost } from '../activate.js'
import type { Context } from '@deepseek-ai/cordis'
import {
  resolveByRecipient,
  resolveByEmail,
  resolveBySessionId,
  type MailToolCtx,
} from '../../tools/mail/index.js'
import {
  hasAnySystem,
  listAgentConfigs,
  listSystemDirs,
  releaseAllSystems,
  type AgentConfig, packageResourcesRoot} from '../../com/index.js'
import * as path from 'node:path'
import { promises as fs } from 'node:fs'


export const name = 'mail'
export const inject = []

/** The ctx.mail service surface (consumed by the tools + inbound entries). */
export interface MailService {
  /** Optional explicit system scope (AIMAIL_SYSTEM_ID); empty = scan all. */
  readonly systemId: string
  /** Resolve config for a dsh session id (uuid). Throws when unbound. */
  resolveConfig(sessionId: string): Promise<AgentConfig>
  /** Resolve a tool context for a session id. Throws when unbound. */
  resolveCtx(sessionId: string): Promise<MailToolCtx>
  /** Resolve config by the agent's registered email. Throws when unbound. */
  resolveByEmail(email: string): Promise<AgentConfig>
  /** Inbound recipient routing: exact match → persona-strip fallback. */
  resolveByRecipient(email: string): Promise<AgentConfig | undefined>
}

/** Legacy once-guard kept only for the `agent-aimail/mail-service` public surface; the
 *  auto-bind it guarded was removed 2026-11-25, so nothing arms it any more. */
const _autoBindAttempted = new Set<string>()

/** Reset the legacy once-guard (kept for the package subpath's public surface). */
export function resetAutoBindOnce(): void {
  _autoBindAttempted.clear()
}

// No default-agent binding at startup (owner 2026-11-25: no automatic default binding;
// every address is activated with a code).
// A binding exists only because an activation CODE was consumed (`aimail_address` →
// `activateAddressCode`), which is also where the address ↔ workspace mapping is written. The old
// `ensureDefaultAgentBinding()` — once-guard, pointer write, "default workspace" patch-up — went with
// that rule.

export function apply(ctx: Context, config: { systemId?: string } = {}): void {
  const systemId = config.systemId ?? process.env.AIMAIL_SYSTEM_ID ?? ''
  // SDK-shipped board resources (role prompts/souls) → local config dir,
  // so a dsh-only machine (no Python SDK/CLI) still gets them. Idempotent;
  // never overwrites user-personalized files.
  try {
    releaseAllSystems(path.join(packageResourcesRoot(), 'board'))
  } catch (e) {
    // non-fatal (resources are seeds, can be re-released explicitly), but never silent
    console.error(`[agent-aimail] board resource release failed: ${String(e)}`)
  }
  // Install readiness (system activation + a binding) is the mail hub's job:
  // it reconciles the pull entry against the bindings that exist. Startup never
  // creates one, and there is no inbound listener whose port could signal
  // readiness (the listener was retired 2026-11-25).

  /**
   * Stable address ↔ workspace mapping: a new inbound session is created with
   * the binding's workspace as its cwd. Resolve that binding from the
   * workspace, NOT from a persisted session_id (session ids are disposable and
   * must never drift into the binding file).
   */
  const resolveByWorkspace = async (sessionId: string): Promise<AgentConfig | undefined> => {
    const cwd = (ctx.get('sessions') as { get(id: string): { header?: { cwd?: string } } | undefined } | undefined)
      ?.get(sessionId)?.header?.cwd
    if (!cwd) return undefined
    let target: string
    try {
      target = await fs.realpath(cwd)
    } catch {
      target = path.resolve(cwd)
    }
    const sids = systemId ? [systemId] : await listSystemDirs()
    let found: AgentConfig | undefined
    let claimedBy: string | undefined
    for (const sid of sids) {
      let configs: AgentConfig[]
      try {
        configs = await listAgentConfigs(sid)
      } catch {
        continue
      }
      for (const cfg of configs) {
        if (!cfg.workspace_path) continue
        let real: string
        try {
          real = await fs.realpath(cfg.workspace_path)
        } catch {
          continue
        }
        if (real !== target) continue
        const email = String(cfg.email ?? '').trim().toLowerCase()
        if (claimedBy && claimedBy !== email) {
          // Migrated/pre-fix data can still have two active mailboxes in one workspace. Never pick
          // the first: one workspace holds one mailbox (owner 2026-12-19, H-09).
          throw new Error(
            `workspace ${target} has more than one active mailbox binding (${claimedBy}, ${email}); ` +
              'one workspace holds one mailbox — unbind or move one of them',
          )
        }
        claimedBy = email
        if (cfg.did_mail && cfg.key_agreement_public_key && !cfg.paused) found = cfg
      }
    }
    return found
  }

  const resolveOrAutoBindSession = async (sessionId: string): Promise<AgentConfig> => {
    if (!sessionId) throw new Error('no session id to resolve aimail config')
    try {
      return await resolveBySessionId(sessionId, { systemId })
    } catch (e) {
      if (!hasAnySystem()) throw e
      // New inbound sessions carry no session_id by design. Resolve their
      // address through the stable workspace mapping before any auto-bind.
      const byWorkspace = await resolveByWorkspace(sessionId)
      if (byWorkspace) return byWorkspace
      // Startup/tool resolution must never invent a mailbox (contract §5.1).
      throw e
    }
  }

  const service: MailService = {
    systemId,
    resolveConfig: (sessionId) => resolveOrAutoBindSession(sessionId),
    resolveCtx: async (sessionId) => {
      const cfg = await resolveOrAutoBindSession(sessionId)
      const cwd = (ctx.get('sessions') as { get(id: string): { header?: { cwd?: string } } | undefined } | undefined)?.get(sessionId)?.header?.cwd
      return { systemId: cfg.system_id, email: cfg.email, sessionId, ...(cwd ? { workspacePath: cwd } : {}) }
    },
    resolveByEmail: (email) => resolveByEmail(email),
    resolveByRecipient: (email) => resolveByRecipient(email),
  }
  ctx.provide('mail', service)
  // SSE: startup only opens streams for bindings that already exist — nudge the
  // hub to reconcile. Nothing is bound here (an activation code creates bindings).
  // SSE contract: startup only opens streams for existing bindings.
  const hub = ctx.get('mailHub') as { reconcile?: () => Promise<void> } | undefined
  if (hub?.reconcile) void hub.reconcile().catch(() => undefined)
}

// Host identification (#5): dsh loads this bundle's entries; assert the
// environment once (all three dsh entries share the dsh host).
activateHost('dsh')
