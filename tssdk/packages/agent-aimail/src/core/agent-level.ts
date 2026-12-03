/**
 * Agent-level runtime — scenario 1 (address-code mailbox, no CLI, no adapter).
 *
 * The prompt-driven path needs three things a host must not hand-roll: the
 * agent-level toolset, the skill file, and the pull loop that feeds the host's
 * inbound processing. They live here so every TypeScript host calls the same,
 * tested code. Python counterpart: `python/aimail/aimail_agent.py`.
 *
 * Board tools ARE part of the toolset: an address-code mailbox can be a board
 * MEMBER — the invite mail carries its token and the inbound chain stores it
 * (board_creds.json), after which the board routes accept the Bearer token.
 * Creating a board is not an agent-level action (the address-code product
 * grants 0 boards), so the tools are member-scope only.
 */
import { promises as fs } from 'node:fs'
import { existsSync, mkdirSync, readFileSync, writeFileSync } from 'node:fs'
import { packageResourcesRoot } from './resources-root.js'
import * as path from 'node:path'


import { AGENT_SKILL_NAME } from './contract.js'
import { AGENT_TOOL_NAMES } from './agent-tools.js'
import {
} from './preprocess.js'
import { onBindingCreated } from './binding-hooks.js'
import {
  startAgentPullEntries,
  stopAgentPullEntries,
  isV2AgentScopeBinding,
  type AgentPullHandle,
  type StartAgentPullEntryOptions,
  type AgentPullOverrides,
  type PulledMail,
  type StartAgentPullEntriesOptions,
} from './poll-entry.js'
import { AGENT_TOOL_DEFS, type MailToolDef } from './tool-registry.js'
import type { AgentConfig, EnrichedPayload } from './types.js'

/** Tools that are meaningful for an agent-level mailbox (member-scope board). */
export { AGENT_TOOL_NAMES }

const AGENT_TOOL_SET: ReadonlySet<string> = new Set(AGENT_TOOL_NAMES)

/**
 * The agent-level toolset, ready to register with the host: same entries as
 * `AGENT_TOOL_DEFS` (name/description/parameters/handler), filtered to the tools an
 * address-code mailbox can actually execute.
 */
export function agentTools(): MailToolDef[] {
  return AGENT_TOOL_DEFS.filter((tool) => AGENT_TOOL_SET.has(tool.name))
}

export interface InstallAgentSkillResult {
  path: string
  installed: boolean
}

/**
 * Copy the shipped skill into `<skillsDir>/<skill name>/SKILL.md`.
 * Idempotent: rewrites only when the content differs.
 */
export async function installAgentSkill(
  skillsDir: string,
  opts: { subdir?: string } = {},
): Promise<InstallAgentSkillResult> {
  const subdir = opts.subdir ?? AGENT_SKILL_NAME
  const src = path.join(packageResourcesRoot(), 'skills', 'SKILL.md')
  const text = await fs.readFile(src, 'utf-8')
  const dest = path.join(skillsDir, subdir, 'SKILL.md')
  let same = false
  try {
    same = (await fs.readFile(dest, 'utf-8')) === text
  } catch {
    same = false
  }
  if (!same) {
    await fs.mkdir(path.dirname(dest), { recursive: true })
    await fs.writeFile(dest, text)
  }
  return { path: dest, installed: !same }
}

/** Separate address-activation skill; never overwrite the mail skill. */
export const ACTIVATION_SKILL_NAME = 'agentmail-activation'

export async function installActivationSkill(
  skillsDir: string,
): Promise<InstallAgentSkillResult> {
  const src = path.join(packageResourcesRoot(), 'skills', 'activation', 'SKILL.md')
  const text = await fs.readFile(src, 'utf-8')
  const dest = path.join(skillsDir, ACTIVATION_SKILL_NAME, 'SKILL.md')
  let same = false
  try {
    same = (await fs.readFile(dest, 'utf-8')) === text
  } catch {
    same = false
  }
  if (!same) {
    await fs.mkdir(path.dirname(dest), { recursive: true })
    await fs.writeFile(dest, text)
  }
  return { path: dest, installed: !same }
}

/** Synchronous variant for host startup functions that are not async. */
export function installActivationSkillSync(skillsDir: string): InstallAgentSkillResult {
  const src = path.join(packageResourcesRoot(), 'skills', 'activation', 'SKILL.md')
  const text = readFileSync(src, 'utf-8')
  const dest = path.join(skillsDir, ACTIVATION_SKILL_NAME, 'SKILL.md')
  const same = existsSync(dest) && readFileSync(dest, 'utf-8') === text
  if (!same) {
    mkdirSync(path.dirname(dest), { recursive: true })
    writeFileSync(dest, text)
  }
  return { path: dest, installed: !same }
}

export interface AgentLevelOptions {
  /** Test seam: scripted kernel service per binding. */
  serviceFor?: (cfg: AgentConfig) => import('../native.js').KernelPullService | undefined
  /** When given, install the shipped skill there before starting the loop. */
  skillsDir?: string | undefined
  /**
   * Your agent turn. The default inbound chain runs the SDK's shared pipeline
   * (`processInboundMail` — the same chain push feeds) and hands the enriched
   * payload here; ping/pong frames are consumed by the pipeline and never
   * reach this callback.
   */
  onAgent?: ((enriched: EnrichedPayload, cfg: AgentConfig, mail: PulledMail) => void | Promise<void>) | undefined
  /**
   * Raw-delivery escape hatch: replaces the whole inbound chain with your own
   * (no preprocessing).
   */
  onEmail?: ((cfg: AgentConfig, mail: PulledMail) => void | Promise<void>) | undefined
  env?: NodeJS.ProcessEnv | undefined
  overrides?: AgentPullOverrides | undefined
  log?: ((line: string) => void) | undefined
  /** Test seam: build the request client for a binding. */
  clientFor?: StartAgentPullEntriesOptions['clientFor'] | undefined
}

export interface AgentLevelRuntime {
  /**
   * Live list: grows when a binding is activated while this process runs
   * (hot-add) — the host does not restart.
   */
  handles: AgentPullHandle[]
  tools: MailToolDef[]
  skill?: InstallAgentSkillResult | undefined
  /** Unregister the hot-add hook and stop every loop (idempotent). */
  stop: () => void
}

/**
 * Start the agent-level runtime: optional skill install + toolset + pull loop.
 * Never opens a port: each pulled mail is handed to the inbound processing
 * inside this process.
 */
export async function startAgentLevel(
  opts: AgentLevelOptions = {},
): Promise<AgentLevelRuntime> {
  const skill = opts.skillsDir ? await installAgentSkill(opts.skillsDir) : undefined
  const deliver =
    opts.onEmail ??
    (async (cfg: AgentConfig, mail: PulledMail) => {
      // The kernel already ran the inbound chain (preprocess → attachments → route) and handed over an
      // envelope; re-running it here would enrich twice and re-derive the address it just resolved.
      const enriched = (mail.body ?? {}) as EnrichedPayload
      if (enriched === null) return
      // 2026-11-02 L3: meta + snapshot + FTS index now happen INSIDE
      // processInboundMail (step 14c, mirror Python store_inbound_message) —
      // the former explicit saveInboundSnapshot/saveLocalMeta block here was
      // removed (double write).
      if (opts.onAgent) await opts.onAgent(enriched, cfg, mail)
    })
  const entryOpts: StartAgentPullEntryOptions = { onEmail: deliver }
  if (opts.env !== undefined) entryOpts.env = opts.env
  if (opts.overrides !== undefined) entryOpts.overrides = opts.overrides
  if (opts.log !== undefined) entryOpts.log = opts.log
  if (opts.clientFor !== undefined) entryOpts.clientFor = opts.clientFor
  if (opts.serviceFor !== undefined) entryOpts.serviceFor = opts.serviceFor

  const handles = await startAgentPullEntries(entryOpts)

  // Hot-add: the normal agent-level order is "host boots (0 bindings) →
  // activation later". Start a loop for the binding the moment it is persisted.
  //
  // V2 (P1-1, plan §6.5): a V2 binding must pull through the (AgentSystemId,
  // Gateway) aggregate, so a V2 hot-add RE-ARMS the pool (stop every handle +
  // startAgentPullEntries re-scans ⇒ the new asid group joins, or the existing
  // group expands) — there is no per-binding entry any more (the per-address pull endpoints were
  // retired on 2026-11-26). Same mechanism the hosts use in their onBindingCreated.
  const off = onBindingCreated(async (cfg: AgentConfig) => {
    if (isV2AgentScopeBinding(cfg)) {
      stopAgentPullEntries(handles)
      handles.length = 0
      for (const h of await startAgentPullEntries(entryOpts as StartAgentPullEntriesOptions)) {
        handles.push(h)
      }
      return
    }
    // V1 has no aggregate scope and the per-address pull endpoints are retired: say so instead of
    // opening a stream that the gateway would refuse anyway.
    opts.log?.(
      `[aimail-pull] ${cfg.email}: V1 binding — per-address pull is retired; re-activate to join ` +
        'the aggregate (contract §5.3)',
    )
  })

  const stop = () => {
    off()
    stopAgentPullEntries(handles)
    handles.length = 0
  }

  return { handles, tools: agentTools(), skill, stop }
}
