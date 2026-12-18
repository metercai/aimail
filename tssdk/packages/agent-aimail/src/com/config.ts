/**
 * agentmail.json read/write — single source of truth, atomic writes.
 * Layout: ~/.aimail/systems/{system_id}/{cleaned_addr}/agentmail.json
 * Contract: AGENTMAIL-JSON-REFERENCE.md; clean rule mirrors Python
 * `_clean_agent_dir_name` (non [\w.-] → '_').
 */
import { promises as fs } from 'node:fs'
import { existsSync, readdirSync } from 'node:fs'
import * as path from 'node:path'
import * as os from 'node:os'
import { kernel } from '../com/native.js'
import type { AgentConfig } from './types.js'
import {
  assertPathWithin,
  assertValidClientId,
  assertValidEmail,
  assertValidSystemId,
  isValidClientId,
  isValidEmail,
  isValidSystemId,
} from './identifiers.js'

export const AIMAIL_HOME = (): string =>
  process.env.AIMAIL_HOME || path.join(os.homedir(), '.aimail')

/** The systems root (`AIMAIL_HOME/systems`) — never a system id itself. */
export function systemsRoot(): string {
  return path.join(AIMAIL_HOME(), 'systems')
}

/** Three-layer closure (2026-09-23): email → system_id — scan systems/<sid>/[cleanAddr]/
 * agentmail.json landing point (authoritative ownership mapping, overrides any address); returns '' on failure —— caller
 * converges to `_unassigned`, never falls back to old top-level logs/ or mail/.
 * Synchronous implementation: path constructor functions are all synchronous APIs, directory scanning at email-level frequency is acceptable. */
export function systemIdForEmail(email: string): string {
  if (!isValidEmail(email)) return ''
  const cleaned = cleanAddr(email)
  const root = systemsRoot()
  try {
    for (const name of readdirSync(root)) {
      if (existsSync(path.join(root, name, cleaned, 'agentmail.json'))) return name
    }
  } catch {
    /* non-fatal → '' */
  }
  return ''
}

export function systemDir(systemId: string): string {
  assertValidSystemId(systemId)
  const root = systemsRoot()
  return assertPathWithin(root, path.join(root, systemId), `system ${JSON.stringify(systemId)}`)
}

/** System gateway-config file name (canonical, since 2026-09-04 rename). */
export const GATEWAY_CONFIG_NAME = 'aimail_gateway.json'

/**
 * Resolve the system gateway-config path (canonical name only; no legacy
 * fallback — pre-rename names never shipped). A missing file surfaces on
 * the caller's read (error text names the canonical file).
 */
export function gatewayConfigPath(
  systemId: string,
): string {
  const dir = systemDir(systemId)
  return assertPathWithin(dir, path.join(dir, GATEWAY_CONFIG_NAME), 'gateway config path')
}

/**
 * Clean an address into a directory key.
 *
 * H-05: the rule is the kernel's `address_dir_name` (every char outside `[A-Za-z0-9_.-]` becomes
 * `_`, and empty/`.`/`..` fall back to `unnamed`). Python calls the same FFI export, so there is
 * no adapter copy left to drift.
 */
export function cleanAddr(email: string): string {
  return kernel().addressDirName(email)
}

// S7-L2: the layout decides this path (cleaned name + file name), so it comes from the kernel. A caller
// that joins the path itself is a second definition of where a user's credentials live.
export function agentConfigPath(systemId: string, email: string): string {
  assertValidSystemId(systemId)
  assertValidEmail(email)
  const system = systemDir(systemId)
  const candidate = kernel().bindingPath(AIMAIL_HOME(), systemId, email)
  return assertPathWithin(system, candidate, `binding path for ${email}`)
}

/** Load one agent config by address (missing → undefined). */
export const loadAgentConfig = async (
  systemId: string,
  email: string,
): Promise<AgentConfig | undefined> => {
  assertValidSystemId(systemId)
  assertValidEmail(email)
  // S7-L2: the read is the kernel's. "Absent" stays `undefined` and "corrupt" throws — the distinction
  // the store makes and a caller needs, because minting a key over a broken file loses the old one.
  let text: string | null
  try {
    text = kernel().readBindingJson(AIMAIL_HOME(), systemId, email)
  } catch {
    throw new Error(`binding for ${email} exists but is not readable`)
  }
  if (text === null) return undefined
  const cfg = JSON.parse(text) as AgentConfig
  if (cfg.agent_system_id !== undefined && cfg.agent_system_id !== '') {
    if (!isValidClientId(cfg.agent_system_id)) {
      throw new Error(`binding for ${email} has an invalid agent_system_id: ${JSON.stringify(cfg.agent_system_id)}`)
    }
  }
  cfg._config_path = agentConfigPath(systemId, email)
  return cfg
}

/**
 * Resolve config by dsh session id (uuid instance identity).
 * systemId empty → scan all systems/{sid} address dirs.
 */
export async function loadConfigBySessionId(
  systemId: string,
  sessionId: string,
): Promise<AgentConfig | undefined> {
  if (systemId) assertValidSystemId(systemId)
  const dirs = systemId ? [systemDir(systemId)] : await listSystemDirs()
  for (const dir of dirs) {
    let entries
    try {
      entries = await fs.readdir(dir, { withFileTypes: true })
    } catch {
      continue
    }
    for (const ent of entries) {
      if (!ent.isDirectory()) continue
      const p = path.join(dir, ent.name, 'agentmail.json')
      try {
        const cfg = JSON.parse(await fs.readFile(p, 'utf-8')) as AgentConfig
        if (cfg.session_id === sessionId) {
          cfg._config_path = p
          return cfg
        }
      } catch {
        /* skip unreadable */
      }
    }
  }
  return undefined
}

/** Resolve config by email address (systemId empty → scan all systems). */
export async function loadConfigByEmail(
  email: string,
  systemId = '',
): Promise<AgentConfig | undefined> {
  assertValidEmail(email)
  if (systemId) assertValidSystemId(systemId)
  const dirs = systemId ? [systemDir(systemId)] : await listSystemDirs()
  for (const dir of dirs) {
    const p = path.join(dir, cleanAddr(email), 'agentmail.json')
    try {
      const cfg = JSON.parse(await fs.readFile(p, 'utf-8')) as AgentConfig
      if (cfg.email === email) {
        cfg._config_path = p
        return cfg
      }
    } catch {
      /* skip */
    }
  }
  return undefined
}

/**
 * Every agent binding of a system (systems/<sid>/<addr>/agentmail.json).
 *
 * The route side needs all of them: with a bridge present every registered
 * address must have a route (owner iron rule 2026-08-18). Unreadable/broken
 * files are skipped, never fatal.
 */
export const listAgentConfigs = async (systemId: string): Promise<AgentConfig[]> => {
  assertValidSystemId(systemId)
  // S7-L2: the scan (which directories are bindings, what to skip) is the kernel's; the sort by address is
  // this caller's, because it is a presentation choice about the list it returns.
  const home = AIMAIL_HOME()
  const docs = JSON.parse(kernel().scanBindingsJson(home, systemId)) as AgentConfig[]
  const out = docs
    .filter((cfg) => Boolean(cfg?.email))
    .map((cfg) => ({ ...cfg, _config_path: agentConfigPath(systemId, cfg.email) }))
  return out.sort((a, b) => a.email.localeCompare(b.email))
}

async function listSystemDirs(): Promise<string[]> {
  try {
    const root = systemsRoot()
    const entries = await fs.readdir(root, { withFileTypes: true })
    return entries
      .filter(e => e.isDirectory() && isValidSystemId(e.name))
      .map(e => path.join(root, e.name))
  } catch {
    return []
  }
}

/** Resolve config by platform agent id (main/default/...) — scans all systems. */
export async function loadConfigByAgentId(
  systemId: string,
  agentId: string,
): Promise<AgentConfig | undefined> {
  const dir = systemDir(systemId)
  let entries
  try {
    entries = await fs.readdir(dir, { withFileTypes: true })
  } catch {
    return undefined
  }
  for (const ent of entries) {
    if (!ent.isDirectory()) continue
    const p = path.join(dir, ent.name, 'agentmail.json')
    try {
      const cfg = JSON.parse(await fs.readFile(p, 'utf-8')) as AgentConfig
      if (cfg.agent_id === agentId || (agentId === 'main' && !cfg.agent_id)) {
        cfg._config_path = p
        return cfg
      }
    } catch {
      /* skip */
    }
  }
  return undefined
}

/** Atomic write (tmp + rename), mode 0600 — preserves existing fields by merge. */
export async function saveAgentConfig(cfg: AgentConfig, systemId: string): Promise<string> {
  assertValidSystemId(systemId)
  assertValidEmail(cfg.email)
  if (cfg.agent_system_id !== undefined && cfg.agent_system_id !== '') {
    assertValidClientId(cfg.agent_system_id, 'agent_system_id')
  }
  if (cfg.system_id !== undefined && cfg.system_id !== '') assertValidSystemId(cfg.system_id)
  // S7-L2: `0700` parent, `0600` at creation and the atomic rename are the kernel's — the same rules the
  // Python side now calls, and the ones the byte-equality script pins against the Python writer.
  const { _config_path, ...rest } = cfg
  return kernel().writeBindingJson(AIMAIL_HOME(), systemId, cfg.email, JSON.stringify(rest, null, 2))
}

/** Update a single field atomically. */
export async function updateAgentConfig(
  systemId: string,
  email: string,
  patch: Partial<AgentConfig>,
): Promise<AgentConfig | undefined> {
  assertValidSystemId(systemId)
  assertValidEmail(email)
  const cfg = (await loadAgentConfig(systemId, email)) ?? ({} as AgentConfig)
  Object.assign(cfg, patch)
  cfg.email = cfg.email || email
  await saveAgentConfig(cfg, systemId)
  return cfg
}
