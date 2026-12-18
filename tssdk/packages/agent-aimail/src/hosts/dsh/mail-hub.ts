/**
 * dsh mail hub — the ONE inbound component. It no longer drives a pull loop of its own: the stream
 * comes from `startAgentPull` (the same entry the other hosts call) and this class only routes a
 * delivery to a session/workspace, reports status, and answers pause/resume/unbind.
 */
import { promises as fs } from 'node:fs'
import type { Context } from '@deepseek-ai/cordis'
import type { Agent } from '@deepseek-ai/dsh-agent'

import {
  isAckedInboundResult,
  isValidClientId,
  listAgentConfigs,
  listSystemDirs,
  loadAgentConfig,
  pullGroupKey,
  type AgentConfig,
  type InboundPayload,
  startAgentPull,
  type AgentPullHandle,
  type InboundResult,
  type PullDeliveryResult,
} from '../../com/index.js'
import { getAgentSystemId, setAgentHomeResolver } from '../../com/agent-system-id.js'
import { logAimailEvent } from '../../com/log.js'
import { isV2AgentScopeBinding } from '../../com/poll-entry.js'
import { deliverInbound, installDshInboundProviders, toInboundResult } from './inbound.js'
import { agentHome, statusPath } from './workspace.js'
/** One step of the kernel's pull service, as `advance()` prints it. */
interface KernelStep {
  step: string
  ms?: number
  fatal?: boolean
  email?: string
  payload?: unknown
  session_id?: string
  resolution?: string
  thread_root?: string
  delivery_id?: number
  moved_from?: string
  moved_from_edge?: string
}

export interface Config {
  /** AIMAIL_PULL_MODE equivalent: auto|stream|poll. */
  mode?: string
}


interface HubService {
  reconcile(): Promise<void>
  pause(email: string): Promise<void>
  resume(email: string): Promise<void>
  status(): Promise<Record<string, unknown>>
}

/**
 * One `(AgentSystemId, gateway)` group this hub has armed.
 *
 * The lifecycle (service ownership, diff, idempotent re-arm) is the shared supervisor's; this record
 * is dsh's own bookkeeping for status and for knowing which keys are currently armed. It is not a
 * second lifecycle: an unchanged key is never stopped or re-opened by a reconcile.
 */
interface ArmedGroup {
  handles: AgentPullHandle[]
  gatewayUrl: string
  agentSystemId: string
  /** The addresses this group serves (status/audit only). */
  members: string[]
}


import { kernel } from '../../com/native.js'



/**
 * One visible line for a gateway auth refusal. The gateway deliberately logs nothing for 401/403
 * (it is the client's key/anchor problem), so without this a refused pull looks like an idle
 * mailbox — the exact blind spot that hid L2 defect 1. Since v2.5 an anchor refusal is a hard
 * refusal with three distinct codes, and each one wants a different operator action.
 */
function authFailureLine(email: string, status: number, detail = ''): string {
  if (status === 403) {
    if (detail === 'anchor_required') return `[agent-aimail] pull refused for ${email}: no X-Aimail-Anchor claim (anchor_required) — re-activate the address`
    if (detail === 'anchor_unregistered') return `[agent-aimail] pull refused for ${email}: activated WITHOUT an anchor (anchor_unregistered) — re-activate with one (§7.1)`
    return `[agent-aimail] anchor refused for ${email}: registered to a different anchor (${detail || 'anchor_mismatch'}) — re-activate (§13.3); mail stays pending`
  }
  return `[agent-aimail] pull rejected for ${email}: HTTP ${status} — the key was not accepted (re-activate)`
}
export class MailHub {
  private readonly ctx: Context
  private readonly ctrl = new AbortController()
  /** Armed groups, keyed like the kernel registry: `<agentSystemId>|<gateway>`. */
  private readonly armed = new Map<string, ArmedGroup>()
  private started = false
  private lastEventAt = ''
  private lastError = ''
  private agentSystemId = ''
  private memberAddresses: string[] = []
  private statusTimer: NodeJS.Timeout | undefined

  constructor(ctx: Context, _config: Config = {}) {
    this.ctx = ctx
  }

  private agents(): {
    get(id: string): Agent | undefined
    resume(opts: unknown): Promise<{ agent: Agent }>
    create(opts: { sessionId: string; meta?: { cwd?: string }; agentOptions?: unknown }): Promise<{ agent: Agent; dispose(): Promise<void> }>
  } {
    const agents = this.ctx.get('agents') as never
    if (!agents) throw new Error('mail-hub requires ctx.agents')
    return agents
  }

  private agentOptions(): unknown {
    return (this.ctx.get('agentDefaultModel') as { currentSelection?(): unknown } | undefined)?.currentSelection?.()
  }

  async start(): Promise<void> {
    if (this.started) return
    this.started = true
    // SOUL/skills providers + the activation skill staging used to live in the `inbound` plugin,
    // which `cordis.patch.yml` never mounts — so on a shipped dsh the prompt rendered without SOUL
    // and skills were never enumerated. They belong to the host boot, i.e. here.
    installDshInboundProviders()
    await this.reconcile()
    this.statusTimer = setInterval(() => void this.writeStatus().catch(() => undefined), 30_000)
    this.statusTimer.unref?.()
  }

  dispose(): void {
    this.ctrl.abort()
    this.stopArmed()
    this.started = false
    if (this.statusTimer) clearInterval(this.statusTimer)
    this.statusTimer = undefined
    void this.writeStatus().catch(() => undefined)
  }

  /** Stop every armed group — host shutdown only; a reconcile never calls this. */
  private stopArmed(): void {
    for (const group of this.armed.values()) {
      for (const handle of group.handles) handle.stop()
    }
    this.armed.clear()
    this.memberAddresses = []
  }

  /**
   * Diff the desired `(AgentSystemId, gateway)` groups against the armed ones.
   *
   * A key that is still desired is left ALONE: the shared supervisor keeps its live service and its
   * loop, so a reconcile never closes an unchanged SSE. That is the difference between surviving a
   * periodic tick and the gateway seeing an abrupt close (zero grace) — which is what let another
   * client take the single stream slot (measured: dsh S9 probe 200 while pi/openclaw held it).
   * Only a new key starts and only a removed key stops.
   */
  async reconcile(): Promise<void> {
    if (this.ctrl.signal.aborted) {
      this.stopArmed()
      return
    }
    const sids = await listSystemDirs()
    const bindings: AgentConfig[] = []
    for (const sid of sids) {
      bindings.push(...(await this.listBindings(sid)))
    }
    // V2: one stream per (AgentSystemId, Gateway). The group belongs to THIS host/profile, so its
    // identity comes from this process's persistent host selector (getAgentSystemId) — never from
    // whichever V2 binding happens to be first in the shared global systems directory. Picking a
    // foreign binding's agent_system_id (H-09) would arm a stream for another host's/mailbox's
    // identity and could pull/ack mail that belongs to it. A binding whose agent_system_id is not
    // this host's — or is malformed — is skipped and must be re-activated by its owner.
    const derivedAgentSystemId = await getAgentSystemId()
    if (!isValidClientId(derivedAgentSystemId)) {
      console.error(
        `[agent-aimail] this profile's agent_system_id is invalid (${JSON.stringify(derivedAgentSystemId)}); no stream will arm`,
      )
    }
    const agentSystemId = isValidClientId(derivedAgentSystemId) ? derivedAgentSystemId : ''
    this.agentSystemId = agentSystemId
    const v2ByGateway = new Map<string, AgentConfig[]>()
    const legacy: AgentConfig[] = []
    let activeBindings = 0
    for (const b of bindings) {
      if (b.paused === true || !b.did_mail || !b.did_api) continue
      activeBindings++
      if (!isV2AgentScopeBinding(b)) {
        // V1 binding (no agent_system_id): the per-address pull endpoints were retired
        // (gateway v1.0.20) — there is nothing to arm. Say it once, loudly, per reconcile.
        legacy.push(b)
        continue
      }
      if (!isValidClientId(b.agent_system_id) || b.agent_system_id !== agentSystemId) {
        // Another instance/profile owns this address. Do not pull it; the
        // owner must re-activate after an identity change (contract §5.3).
        console.error(
          `[agent-aimail] skip binding ${b.email}: agent_system_id ${b.agent_system_id} != ${agentSystemId} or invalid (re-activate)`,
        )
        continue
      }
      const gw = (b.gateway_url ?? '').replace(/\/+$/, '')
      const group = v2ByGateway.get(gw)
      if (group) group.push(b)
      else v2ByGateway.set(gw, [b])
    }
    const desired = new Map<string, { gatewayUrl: string; members: AgentConfig[] }>()
    for (const [gatewayUrl, members] of v2ByGateway) {
      desired.set(pullGroupKey(agentSystemId, gatewayUrl), { gatewayUrl, members })
    }
    const streams = v2ByGateway.size + legacy.length
    console.error(kernel().ledgerLine('pull.reconcile', JSON.stringify({
      streams,
      bindings: activeBindings,
    })))
    // Audit (same event the fixtures judge): one ledger line per gathered binding, so "was the
    // stream armed for THIS address" no longer needs a stderr grep.
    for (const members of v2ByGateway.values()) {
      for (const b of members) {
        const addr = String(b.email ?? '').toLowerCase()
        if (addr) {
          await logAimailEvent(addr, 'stream', {
            streams,
            bindings: activeBindings,
            transport: 'sse',
            gateway: String(b.gateway_url ?? ''),
          })
        }
      }
    }
    // 1. Stop a group only when it is no longer desired.
    for (const key of [...this.armed.keys()]) {
      if (desired.has(key)) continue
      const group = this.armed.get(key)
      if (group) for (const handle of group.handles) handle.stop()
      this.armed.delete(key)
    }
    // 2. Start only a group that is not armed yet. An armed key is untouched (no stop, no re-open).
    for (const [key, group] of desired) {
      const armed = this.armed.get(key)
      if (armed) {
        // Keep the live service; refresh only dsh's bookkeeping (a new address may have joined the
        // group, and status/audit should name it without touching the stream).
        armed.members = group.members
          .map((m) => String(m.email ?? '').toLowerCase())
          .filter(Boolean)
        continue
      }
      const members = group.members
      const rep = members[0]
      // The ONE pull entry — the same code path pi / openclaw run: the shared admission gate
      // (agent scope + provenance + gateway-refusal + AIMAIL_PULL/settings) and supervisor own the
      // service, loop, pacing, skip/ack verdicts and group lifecycle. This host decides only where
      // a delivery lands. Passing the explicit member pool keeps dsh's no-pointer multi-address
      // scan while preventing a second copy of the arm/no-arm rules.
      const handles = await startAgentPull({
        pool: members,
        signal: this.ctrl.signal,
        log: (line: string) => console.error(line), // or a dead loop looks like an idle mailbox
        // A rejected key must be visible: `done` swallows the auth fatal, so without this the stream
        // dies with no line at all (the deleted `startStream` printed one).
        onAuthFailure: (status: number) => {
          console.error((this.lastError = authFailureLine(rep.email, status)))
        },
        // The loop hands a `KernelDelivery` (camelCase); this host's chain reads the snake_case names
        // `advance()` prints. Map them field by field — a cast dropped session_id/thread_root, which
        // silently created a new session for every reply in a thread.
        onEmail: async (_cfg, mail) =>
          this.handleDelivery(String(mail.email ?? rep.email).toLowerCase(), {
            step: 'deliver',
            payload: mail.payload,
            session_id: mail.sessionId,
            resolution: mail.resolution,
            thread_root: mail.threadRoot,
            delivery_id: mail.id,
            moved_from: mail.movedFrom,
            moved_from_edge: mail.movedFromEdge,
          }),
      })
      if (handles.length === 0) {
        // The shared admission gate refused every member (no provenance, paused, or the gateway
        // already rejected the key). Do not mark the group armed: status must not claim a stream
        // that was never started, and a later re-activation may make it armable again.
        console.error(
          `[agent-aimail] mail hub: agent:${agentSystemId} gw=${group.gatewayUrl} produced no armable handle — not armed`,
        )
        continue
      }
      this.armed.set(key, {
        handles,
        gatewayUrl: group.gatewayUrl,
        agentSystemId,
        members: members
          .map((m) => String(m.email ?? '').toLowerCase())
          .filter(Boolean),
      })
    }
    for (const b of legacy) {
      console.error(
        `[agent-aimail] V1 binding ${b.email}: per-address pull is retired — re-activate the ` +
          'address with a code to join the aggregate (contract §5.3)',
      )
    }
    this.memberAddresses = [...new Set([...this.armed.values()].flatMap((group) => group.members))]
    await this.writeStatus()
  }

  async pause(email: string): Promise<void> {
    const found = await this.findBinding(email)
    if (found) {
      await import('../../com/index.js').then((m) => m.updateAgentConfig(found.sid, email, { paused: true }))
      await this.reconcile()
    }
  }

  async resume(email: string): Promise<void> {
    const found = await this.findBinding(email)
    if (!found) return
    await import('../../com/index.js').then((m) => m.updateAgentConfig(found.sid, email, { paused: false }))
    await this.reconcile()
  }

  /** Contract §8.4: mode/agentSystemId/gateways[]; `streams` lists addresses only (no key/body). */
  private statusBody(): Record<string, unknown> {
    const connected = this.armed.size > 0 && !this.ctrl.signal.aborted
    const seen = new Set<string>()
    const gateways: Array<Record<string, unknown>> = []
    for (const group of this.armed.values()) {
      const gw = group.gatewayUrl
      if (seen.has(gw)) continue
      seen.add(gw)
      gateways.push({
        gatewayUrl: gw,
        connected,
        lastEventAt: this.lastEventAt,
        lastError: this.lastError,
      })
    }
    return {
      mode: 'stream',
      agentSystemId: this.agentSystemId,
      connected,
      streams: this.memberAddresses,
      gateways,
      lastEventAt: this.lastEventAt,
      lastError: this.lastError,
    }
  }

  async status(): Promise<Record<string, unknown>> {
    return this.statusBody()
  }

  private async listBindings(sid: string): Promise<AgentConfig[]> {
    return await listAgentConfigs(sid)
  }

  private async findBinding(email: string, gatewayUrl?: string): Promise<{ sid: string; cfg: AgentConfig } | undefined> {
    const target = email.toLowerCase()
    const wantGateway = (gatewayUrl ?? '').replace(/\/+$/, '')
    for (const sid of await listSystemDirs()) {
      const cfg = await loadAgentConfig(sid, target)
      if (!cfg) continue
      // Only this host/profile's binding can answer a lifecycle/delivery lookup. A same-email
      // binding owned by another profile must not be paused/resumed or delivered by this hub.
      if (this.agentSystemId && String(cfg.agent_system_id ?? '').trim() !== this.agentSystemId) continue
      // §9.1: route by gateway_url + recipient. A same-named address on another
      // gateway must not receive this delivery.
      if (wantGateway && (cfg.gateway_url ?? '').replace(/\/+$/, '') !== wantGateway) continue
      return { sid, cfg }
    }
    return undefined
  }


  private async sessionInWorkspace(sessionId: string, workspacePath: string): Promise<boolean> {
    const cwd = (this.ctx.get('sessions') as { get(id: string): { header?: { cwd?: string } } | undefined } | undefined)
      ?.get(sessionId)?.header?.cwd
    if (!cwd) return true // no session record (cold) — the binding workspace is authoritative
    try {
      return (await fs.realpath(cwd)) === workspacePath
    } catch {
      return false
    }
  }

  async deliverOne(cfg: AgentConfig, step: KernelStep, recipient: string): Promise<InboundResult> {
    return await this.deliver(cfg, step, recipient)
  }

  private async workspaceFor(cfg: AgentConfig): Promise<{ id: string; path: string; title?: string } | undefined> {
    if (cfg.workspace_path) {
      try {
        const real = await fs.realpath(cfg.workspace_path)
        const stat = await fs.stat(real)
        if (stat.isDirectory()) return { id: cfg.workspace_id ?? '', path: real, ...(cfg.workspace_title ? { title: cfg.workspace_title } : {}) }
      } catch {
        /* fall through to default */
      }
    }
    // Contract §7.2: no workspace ⇒ do NOT ack; never invent a default.
    return undefined
  }

  private async deliver(cfg: AgentConfig, step: KernelStep, recipient: string): Promise<InboundResult> {
    if (typeof step.payload !== 'object' || step.payload === null) {
      return { status: 'rejected', detail: 'payload is not an object' }
    }
    // REQ-2: workspace preflight BEFORE the heavy inbound pipeline. The pipeline writes
    // meta/snapshots/FTS and downloads attachments, so doing it first would leave dirty side effects
    // even though the delivery is not acked.
    const workspace = await this.workspaceFor(cfg)
    if (!workspace) {
      const detail = `no workspace for ${recipient}`
      this.lastError = detail
      return { status: 'rejected', detail }
    }
    // ONE delivery implementation (§9 E1/E2/E3 + C16 + C17 live in `deliverInbound`). Before this
    // the hub had its own weaker router: thread-level reuse only, no direct-reply edge, and no
    // dispatch line — so the shipped dsh path could not honour E1 and the s7/s8 evidence had no
    // producer. The workspace and the agents service are resolved HERE (realpath of the binding's
    // workspace), so the anchor has a single source of truth.
    const out = await deliverInbound(
      this.ctx,
      { cfg, agentAddr: recipient },
      {
        payload: step.payload as InboundPayload,
        sessionId: step.session_id ?? '',
        resolution: step.resolution ?? 'new',
        threadRoot: step.thread_root ?? '',
        ...(step.delivery_id === undefined ? {} : { deliveryId: step.delivery_id }),
        movedFrom: step.moved_from ?? '',
        movedFromEdge: step.moved_from_edge ?? '',
      },
      {
        workspace: { id: workspace.id, path: workspace.path },
        agents: this.agents(),
        agentOptions: this.agentOptions(),
        sessionExists: (id: string) => this.sessionInWorkspace(id, workspace.path),
      },
    )
    const result = toInboundResult(out)
    if (result.status === 'rejected' && out.detail) this.lastError = out.detail
    return result
  }

  /**
   * Deliver one mail the kernel routed here, and answer for it.
   *
   * The kernel already resolved the address, the pause flag and the session, so this only does what a
   * host can: find the binding (its own store), refuse when there is no workspace, deliver, and report.
   */
  /**
   * Deliver one mail the kernel routed here and answer in the KERNEL's vocabulary — `accepted`,
   * `rejected`, or `skip` + reason. The hub used to answer `accepted`/`failed`/`skipped`: the same
   * words in a different language, which `feed()` cannot read.
   */
  private async handleDelivery(
    recipient: string,
    step: KernelStep,
  ): Promise<PullDeliveryResult> {
    if (!recipient) return { status: 'skip', reason: 'unknown' }
    const found = await this.findBinding(recipient)
    if (!found) return { status: 'skip', reason: 'unknown' } // another agent's mail: leave pending
    if (found.cfg.paused) return { status: 'skip', reason: 'paused' }
    const result = await this.deliver(found.cfg, step, recipient)
    if (isAckedInboundResult(result)) {
      this.lastEventAt = new Date().toISOString()
      return { status: 'accepted' }
    }
    if (result.detail) this.lastError = `${recipient}: ${result.status}: ${result.detail}`
    return { status: 'rejected', detail: result.detail ?? result.status }
  }

  private async writeStatus(): Promise<void> {
    // The kernel owns the atomic write (unique temp, 0600, 0700 parent); a shared `${p}.tmp` made the
    // loser's rename fail with ENOENT when a restart overlapped two writers.
    kernel().writePrivateText(statusPath(), JSON.stringify(this.statusBody(), null, 2) + '\n', true)
  }
}

export function apply(ctx: Context, config: Config = {}): void {
  // CR-1: derive the AgentSystemId from this DSH profile's home, not the OS
  // user's home (otherwise DSH/Pi/OpenClaw on one machine merge).
  setAgentHomeResolver(agentHome)
  const hub = new MailHub(ctx, config)
  ctx.provide('mailHub', {
    // The host calls this on a cadence (measured 2026-12-05: dsh re-opened the stream every ~31 s).
    // `reconcile()` is now a diff: unchanged groups are kept, so the live SSE is never closed by a
    // tick. The shared supervisor owns the service, so a second arm for a key cannot open a second
    // stream either.
    reconcile: () => hub.reconcile(),
    pause: (email: string) => hub.pause(email),
    resume: (email: string) => hub.resume(email),
    status: () => hub.status(),
  } satisfies HubService)
  ctx.effect(() => {
    void hub.start().then(() => {
      // Read-on-boot: an address binding written by an external/headless activator may land just
      // after the first reconcile. This is a diff, so it starts only what appeared and leaves every
      // live group alone.
      const t = setTimeout(() => {
        void hub.reconcile().catch(() => undefined)
      }, 2_000)
      t.unref?.()
    }).catch((e) => {
      console.warn(`[aimail-hub] start failed: ${e instanceof Error ? e.message : String(e)}`)
    })
    // The host reconcile cadence: one aggregate stream per (AgentSystemId, Gateway) must cover
    // every bound address. Without this, a second binding written by an external activator (the
    // S4 direct helper) stayed out of the pull until a process restart (measured 2026-12-06:
    // max_bindings=2 but no "from 2" reconcile line, S4 GAP). reconcile() is a diff and keeps live
    // streams, so the cadence never closes a healthy connection.
    const cadence = setInterval(() => {
      void hub.reconcile().catch(() => undefined)
    }, 5_000)
    cadence.unref?.()
    return () => {
      clearInterval(cadence)
      hub.dispose()
    }
  }, 'aimail.mailHub()')
}
