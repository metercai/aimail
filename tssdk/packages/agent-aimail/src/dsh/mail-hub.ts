/**
 * dsh mail hub — the ONE inbound component (SSE pull only).
 *
 * - system onboarded: one stream with the system/domain key; deliveries are
 *   routed by recipient to the binding/workspace.
 * - no system (advanced shared addresses): one stream per agent key.
 * - pause/unbind: no ack (mail stays pending); resume/bind drains pending.
 *
 * No HTTP listener, no HMAC, no webhook fields, no bridge key.
 */
import { promises as fs } from 'node:fs'
import type { Context } from '@deepseek-ai/cordis'
import type { Agent } from '@deepseek-ai/dsh-agent'

import {
  isAckedInboundResult,
  listAgentConfigs,
  listSystemDirs,
  loadAgentConfig,
  type AgentConfig,
  type InboundPayload,
  type InboundResult,
} from '../core/index.js'
import { AIMAIL_HOME } from '../core/config.js'
import { anchorHeader } from '../core/anchor-id.js'
import { getAgentSystemId, setAgentHomeResolver } from '../core/agent-system-id.js'
import { logAimailEvent } from '../core/log.js'
import { isV2AgentScopeBinding } from '../core/poll-entry.js'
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
}

export interface Config {
  /** AIMAIL_PULL_MODE equivalent: auto|stream|poll. */
  mode?: string
}

interface StreamHandle {
  email: string
  gatewayUrl: string
  stop(): void
}

interface HubService {
  reconcile(): Promise<void>
  pause(email: string): Promise<void>
  resume(email: string): Promise<void>
  status(): Promise<Record<string, unknown>>
}

function sleep(ms: number, signal?: AbortSignal): Promise<void> {
  if (signal?.aborted) return Promise.resolve()
  return new Promise((resolve) => {
    const t = setTimeout(() => {
      signal?.removeEventListener('abort', onAbort)
      resolve()
    }, ms)
    ;(t as { unref?: () => void }).unref?.()
    function onAbort (): void {
      clearTimeout(t)
      resolve()
    }
    signal?.addEventListener('abort', onAbort, { once: true })
  })
}

import { kernel, type KernelPullService } from '../native.js'



/**
 * One visible line for a gateway auth refusal. The gateway deliberately logs nothing for 401/403
 * (it is the client's key/anchor problem), so without this a refused pull looks like an idle
 * mailbox — the exact blind spot that hid L2 defect 1. Since v2.5 an anchor refusal is a hard
 * refusal with three distinct codes, and each one wants a different operator action.
 */
function authFailureLine(email: string, status: number, detail = ''): string {
  if (status === 403) {
    if (detail === 'anchor_required') {
      return (
        `[agent-aimail] pull refused for ${email}: the request carried no X-Aimail-Anchor claim ` +
        '(anchor_required) — this client/binding knows no anchor; re-activate the address'
      )
    }
    if (detail === 'anchor_unregistered') {
      return (
        `[agent-aimail] pull refused for ${email}: this address was activated WITHOUT an anchor ` +
        '(anchor_unregistered) — re-activate it with an anchor (contract §7.1)'
      )
    }
    return (
      `[agent-aimail] anchor refused by gateway for ${email}: this address is registered to a ` +
      `different anchor (${detail || 'anchor_mismatch'}) — re-activate it (contract §13.3); ` +
      'mail stays pending until then'
    )
  }
  return `[agent-aimail] pull rejected by gateway for ${email}: HTTP ${status} — the key was not accepted (re-activate)`
}
export class MailHub {
  private readonly ctx: Context
  private readonly ctrl = new AbortController()
  private handles: StreamHandle[] = []
  private started = false
  private lastEventAt = ''
  private lastError = ''
  private agentSystemId = ''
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
    for (const h of this.handles) h.stop()
    this.handles = []
    this.started = false
    if (this.statusTimer) clearInterval(this.statusTimer)
    this.statusTimer = undefined
    void this.writeStatus().catch(() => undefined)
  }

  private stopAll(): void {
    for (const h of this.handles) h.stop()
    this.handles = []
  }

  async reconcile(): Promise<void> {
    this.stopAll()
    if (this.ctrl.signal.aborted) return
    const sids = await listSystemDirs()
    const bindings: AgentConfig[] = []
    for (const sid of sids) {
      bindings.push(...(await this.listBindings(sid)))
    }
    // V2: one stream per (AgentSystemId, Gateway). Only bindings owned by
    // THIS AgentSystemId may supply the aggregate credential: a V1 key (no
    // ASID row at the gateway) would 403 the whole stream, and another
    // instance's binding must never be aggregated here.
    const agentSystemId = await getAgentSystemId()
    this.agentSystemId = agentSystemId
    const v2ByGateway = new Map<string, AgentConfig[]>()
    const legacy: AgentConfig[] = []
    let activeBindings = 0
    for (const b of bindings) {
      if (b.paused === true || !b.api_key) continue
      activeBindings++
      if (!isV2AgentScopeBinding(b)) {
        // V1 binding (no agent_system_id): the per-address pull endpoints were retired
        // (gateway v1.0.20) — there is nothing to arm. Say it once, loudly, per reconcile.
        legacy.push(b)
        continue
      }
      if (b.agent_system_id !== agentSystemId) {
        // Another instance/profile owns this address. Do not pull it; the
        // owner must re-activate after an identity change (contract §5.3).
        console.error(
          `[agent-aimail] skip binding ${b.email}: agent_system_id ${b.agent_system_id} != ${agentSystemId} (re-activate)`,
        )
        continue
      }
      const gw = (b.gateway_url ?? '').replace(/\/+$/, '')
      const group = v2ByGateway.get(gw)
      if (group) group.push(b)
      else v2ByGateway.set(gw, [b])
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
    for (const [gatewayUrl, members] of v2ByGateway) {
      const rep = members[0]
      this.handles.push(this.startStream({
        email: rep.email,
        gatewayUrl,
        apiKey: rep.api_key,
        identity: rep.email,
        agentSystemId,
        // Every address of the group rides along: the gateway checks each recorded anchor (§7.1),
        // so a partial claim list is refused exactly like a missing one.
        members,
      }))
    }
    for (const b of legacy) {
      console.error(
        `[agent-aimail] V1 binding ${b.email}: per-address pull is retired — re-activate the ` +
          'address with a code to join the aggregate (contract §5.3)',
      )
    }
    await this.writeStatus()
  }

  async pause(email: string): Promise<void> {
    const found = await this.findBinding(email)
    if (found) {
      await import('../core/index.js').then((m) => m.updateAgentConfig(found.sid, email, { paused: true }))
      await this.reconcile()
    }
  }

  async resume(email: string): Promise<void> {
    const found = await this.findBinding(email)
    if (!found) return
    await import('../core/index.js').then((m) => m.updateAgentConfig(found.sid, email, { paused: false }))
    await this.reconcile()
    void this.drain(email).catch((e) => {
      this.lastError = e instanceof Error ? e.message : String(e)
    })
  }

  /**
   * Contract §8.4 status shape: mode/agentSystemId/gateways[]. The legacy
   * `streams` list stays for existing evidence readers; it contains only
   * addresses (no key/code/body).
   */
  private statusBody(): Record<string, unknown> {
    const connected = this.handles.length > 0 && !this.ctrl.signal.aborted
    const seen = new Set<string>()
    const gateways: Array<Record<string, unknown>> = []
    for (const h of this.handles) {
      if (seen.has(h.gatewayUrl)) continue
      seen.add(h.gatewayUrl)
      gateways.push({
        gatewayUrl: h.gatewayUrl,
        connected,
        lastEventAt: this.lastEventAt,
        lastError: this.lastError,
      })
    }
    return {
      mode: 'sse',
      agentSystemId: this.agentSystemId,
      connected,
      streams: this.handles.map((h) => h.email),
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
      // §9.1: route by gateway_url + recipient. A same-named address on another
      // gateway must not receive this delivery.
      if (wantGateway && (cfg.gateway_url ?? '').replace(/\/+$/, '') !== wantGateway) continue
      return { sid, cfg }
    }
    return undefined
  }


  private startStream(opts: {
    email: string
    gatewayUrl: string
    apiKey: string
    identity: string
    agentSystemId?: string
    /** This group's bindings — their anchor claims ride on every request (contract §7.1). */
    members?: readonly AgentConfig[]
  }): StreamHandle {
    const ctrl = new AbortController()
    const onAbort = (): void => ctrl.abort()
    this.ctrl.signal.addEventListener('abort', onAbort, { once: true })
    // The kernel owns transport, pacing, de-duplication and skip semantics; this loop delivers one mail
    // at a time and reports the verdict. `home` is set so the kernel resolves binding/pause/session.
    const service = this.serviceFor({
      email: opts.email,
      gateway_url: opts.gatewayUrl,
      api_key: opts.apiKey,
      agent_system_id: opts.agentSystemId ?? this.agentSystemId,
    } as AgentConfig, anchorHeader(opts.members ?? []))
    const run = async (): Promise<void> => {
      while (!ctrl.signal.aborted && !this.ctrl.signal.aborted) {
        const step = JSON.parse(service.advance()) as KernelStep
        if (step.step === 'stop') {
          if (step.fatal) {
            const line = authFailureLine(opts.email, 401)
            this.lastError = line
            console.error(line)
          }
          break
        }
        if (step.step === 'idle') {
          await sleep(step.ms ?? 0, ctrl.signal)
          continue
        }
        const recipient = String(step.email ?? opts.email).toLowerCase()
        const verdict = await this.handleDelivery(recipient, step)
        service.feed(JSON.stringify(verdict))
      }
      this.ctrl.signal.removeEventListener('abort', onAbort)
    }
    void run().catch((e) => {
      this.lastError = e instanceof Error ? e.message : String(e)
    })
    return {
      email: opts.email,
      gatewayUrl: opts.gatewayUrl,
      stop: () => {
        service.stop()
        ctrl.abort()
        this.ctrl.signal.removeEventListener('abort', onAbort)
      },
    }
  }

  /** Test/one-shot entry: deliver one payload for a binding. */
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

  private async drain(email: string): Promise<void> {
    const found = await this.findBinding(email)
    if (!found) return
    // One synchronous round: pull until the kernel asks to wait (its `Idle` is the pacing decision).
    const service = this.serviceFor(found.cfg)
    for (let steps = 0; steps < 64; steps += 1) {
      const step = JSON.parse(service.advance()) as KernelStep
      if (step.step === 'stop') {
        if (step.fatal) {
          this.lastError = authFailureLine(found.cfg.email, 401)
          console.error(this.lastError)
        }
        return
      }
      if (step.step === 'idle' || step.ms !== undefined) return
      const recipient = String(step.email ?? found.cfg.email).toLowerCase()
      const verdict = await this.handleDelivery(recipient, step)
      service.feed(JSON.stringify(verdict))
    }
  }

  /** A kernel service for one binding (home set ⇒ the kernel resolves binding/pause/session). */
  private serviceFor(cfg: AgentConfig, anchor = ''): KernelPullService {
    return new (kernel().PullService)(JSON.stringify({
      base_url: cfg.gateway_url,
      api_key: cfg.api_key,
      identity: cfg.email,
      anchor,
      limit: 20,
      mode: 'poll',
      home: AIMAIL_HOME(),
      system_id: cfg.agent_system_id ?? this.agentSystemId,
    }))
  }

  /**
   * Deliver one mail the kernel routed here, and answer for it.
   *
   * The kernel already resolved the address, the pause flag and the session, so this only does what a
   * host can: find the binding (its own store), refuse when there is no workspace, deliver, and report.
   */
  private async handleDelivery(
    recipient: string,
    step: KernelStep,
  ): Promise<{ status: string; reason?: string; detail?: string }> {
    if (!recipient) return { status: 'skipped', reason: 'unknown' }
    const found = await this.findBinding(recipient)
    if (!found) return { status: 'skipped', reason: 'unknown' } // another agent's mail: leave pending
    if (found.cfg.paused) return { status: 'skipped', reason: 'paused' }
    const result = await this.deliver(found.cfg, step, recipient)
    if (isAckedInboundResult(result)) {
      this.lastEventAt = new Date().toISOString()
      await logAimailEvent(recipient, 'ack', { ids: 1, acked: 1, transport: 'dsh-hub' })
      return { status: 'accepted' }
    }
    if (result.detail) this.lastError = `${recipient}: ${result.status}: ${result.detail}`
    return { status: 'failed', detail: result.detail ?? result.status }
  }

  private async writeStatus(): Promise<void> {
    // The kernel owns the atomic write now (unique temp, 0600 at creation, 0700 parent). It has to be
    // unique per writer: a restart overlaps the old hub's last write with the new hub's first, and a
    // shared `${p}.tmp` made the loser's rename fail with ENOENT — CI only, since local runs do not overlap.
    kernel().writePrivateText(statusPath(), JSON.stringify(this.statusBody(), null, 2) + '\n', true)
  }
}

export function apply(ctx: Context, config: Config = {}): void {
  // CR-1: derive the AgentSystemId from this DSH profile's home, not the OS
  // user's home (otherwise DSH/Pi/OpenClaw on one machine merge).
  setAgentHomeResolver(agentHome)
  const hub = new MailHub(ctx, config)
  ctx.provide('mailHub', {
    reconcile: () => hub.reconcile(),
    pause: (email: string) => hub.pause(email),
    resume: (email: string) => hub.resume(email),
    status: () => hub.status(),
  } satisfies HubService)
  ctx.effect(() => {
    void hub.start().then(() => {
      // Read-on-boot: an address binding written by an external/headless
      // activator may land just after the first reconcile. Re-arm once.
      const t = setTimeout(() => {
        void hub.reconcile().catch(() => undefined)
      }, 2_000)
      t.unref?.()
    }).catch((e) => {
      console.warn(`[aimail-hub] start failed: ${e instanceof Error ? e.message : String(e)}`)
    })
    return () => hub.dispose()
  }, 'aimail.mailHub()')
}
