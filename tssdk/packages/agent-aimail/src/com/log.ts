/**
 * Per-agent agentmail.log helpers — shared by preprocess (inbound/ping) and
 * tools (outbound). Mirrors Python `_log_aimail` / `aimail_log_path`:
 *   {AIMAIL_HOME}/systems/{sid}/{cleanAddr(email)}/agentmail.log (three-layer convergence
 *   2026-09-23, top-level no longer has logs/), one JSON line per
 * entry, keys: ts, dir, from, to, subj, email_id (optional), ping_id (ping).
 *
 * Extracted into its own module so tools.ts can log outbound lines without
 * importing preprocess.ts (which already imports tools.js — a reverse import
 * would create a cycle). Append failures are non-fatal by contract.
 */
import { promises as fsp } from 'node:fs'
import * as path from 'node:path'
import { AIMAIL_HOME, cleanAddr, systemIdForEmail } from './config.js'

// ── level switch ────────────────────────────────────────────────────────────────────────────
// The ledger (agentmail.log) is the AUDIT surface: it is written regardless of level, because a
// test or an operator judges product behaviour from it (see docs/qa/LOG-AUDIT-2026-11-29.md).
// AIMAIL_LOG_LEVEL only governs the human-readable lines this SDK prints to the host stderr:
// `debug` adds per-poll / per-mail detail, `info` (default) keeps events and warnings, `error`
// keeps only failures. Tests set AIMAIL_LOG_LEVEL=debug.
const LEVELS: Record<string, number> = { debug: 10, info: 20, warn: 30, error: 40 }

export function logLevel(): string {
  const raw = String(process.env.AIMAIL_LOG_LEVEL ?? 'info').trim().toLowerCase()
  return raw in LEVELS ? raw : 'info'
}

export function levelAllows(level: 'debug' | 'info' | 'warn' | 'error'): boolean {
  return LEVELS[level] >= (LEVELS[logLevel()] ?? LEVELS.info)
}

/** Structured event line in the per-address ledger (never suppressed by AIMAIL_LOG_LEVEL). */
export async function logAimailEvent(
  email: string,
  event: string,
  fields: Record<string, unknown> = {},
): Promise<void> {
  await appendLog(email, { event, ...fields })
}

/** Host-visible line, gated by AIMAIL_LOG_LEVEL. Prefix stays `[aimail-pull]` for the existing
 *  fixtures that grep it; the ledger line is the authoritative one. */
export function hostLog(level: 'debug' | 'info' | 'warn' | 'error', msg: string): void {
  if (!levelAllows(level)) return
  console.error(`[aimail-pull] ${msg}`)
}

/**
 * The SDK's own record stream, in the same format the kernel writes: one JSON line per event, in
 * `<AIMAIL_HOME>/logs/aimail-<AgentSystemId>.log`. A check reads `event`/`src` fields instead of
 * grepping prose, and both sides land in one file per agent system.
 */
export async function appendSystemLog(entry: Record<string, unknown>): Promise<void> {
  try {
    const asid = String(process.env.AIMAIL_AGENT_SYSTEM_ID ?? '').trim() || 'unknown'
    const p = path.join(AIMAIL_HOME(), 'logs', `aimail-${asid.replace(/[/\\ ]/g, '_')}.log`)
    await fsp.mkdir(path.dirname(p), { recursive: true })
    await fsp.appendFile(p, JSON.stringify({ ts: new Date().toISOString(), src: 'sdk', ...entry }) + '\n', 'utf-8')
  } catch {
    /* non-fatal: bookkeeping must never break delivery */
  }
}

export function aimailLogPath(email: string): string {
  const sid = systemIdForEmail(email) || '_unassigned'
  return path.join(AIMAIL_HOME(), 'systems', sid, cleanAddr(email), 'agentmail.log')
}

async function appendLog(email: string, entry: Record<string, unknown>): Promise<void> {
  try {
    const p = aimailLogPath(email)
    await fsp.mkdir(path.dirname(p), { recursive: true })
    await fsp.appendFile(p, JSON.stringify({ ts: new Date().toISOString(), ...entry }) + '\n', 'utf-8')
  } catch {
    /* non-fatal */
  }
}

/** Outbound log line (mirror Python `_log_aimail("outbound", ...)` — the
 * success branch only; welcome CLI polls this file for reply detection). */
export async function logAimailOutbound(
  email: string,
  from: string,
  to: string,
  subject: string,
  emailId: string,
): Promise<void> {
  await appendLog(email, { dir: 'outbound', from, to, subj: subject, email_id: emailId })
}

/** Inbound/ping log lines (preprocess.ts) share this sink. */
export { appendLog }

/**
 * Append a dispatch outcome to the per-address log. Extra fields are merged
 * verbatim (agentId/sessionKey/recipient are needed to diagnose a dispatch
 * that the host refused — REQ-3).
 */
export async function logAimailDispatch(
  email: string,
  status: string,
  detail: string,
  to: string,
  extra: Record<string, unknown> = {},
): Promise<void> {
  await appendLog(email, { event: 'dispatch', status, detail, to, ...extra })
}
