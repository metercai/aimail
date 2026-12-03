/**
 * Local mail search — the kernel's index, called from here.
 *
 * Contract: the snapshot file lands on disk FIRST, then an incremental FTS row is upserted
 * (idempotent by message id). The schema, the tokenizer, the query and the fallback scan are
 * `aimail-store::search` now: three implementations of "find my own mail" existed (Python, this file,
 * Rust), and the one a user hit was whichever host they happened to run. What stays here is the part
 * that is genuinely the SDK's: collecting attachment text to index, and knowing where a mailbox lives.
 *
 * The kernel owns the degrade path too: an index it cannot open is searched by ordered snapshot scan,
 * with the same filtering, so "sqlite is unavailable" never changes what a search means.
 */
import { promises as fsp } from 'node:fs'
import * as path from 'node:path'
import { agentMailDir } from './meta.js'
import { kernel } from '../native.js'

const TEXT_ATTACH_EXTS = new Set([
  '.txt', '.md', '.markdown', '.json', '.csv', '.eml', '.log',
  '.yaml', '.yml', '.toml', '.xml', '.html', '.py', '.js', '.ts',
  '.rs', '.sh', '.ini', '.conf', '.rst',
])
const ATTACH_MAX = 512 * 1024

/** One mail's searchable fields. camelCase is accepted by the kernel's row parser. */
export interface IndexRecord {
  mid: string
  dir: string
  ts: string
  subject: string
  fromAddr: string
  toJson: string
  body: string
  attText: string
  threadId: string
}

/** One hit, as the kernel returns it. */
export interface SearchHit {
  mid: string
  dir: string
  ts: string
  subject: string
  from: string
  to: string[]
  matched_in: string
  snippet: string
  thread_id: string
}

export interface SearchOptions {
  query?: string
  scope?: 'all' | 'inbound' | 'outbound'
  since?: string
  until?: string
  from?: string
  limit?: number
}

export interface SearchResult {
  success: boolean
  count?: number
  results?: SearchHit[]
  note?: string
  error_code?: string
  error?: string
}

/** Where the kernel keeps this mailbox's index (a cache: losing it costs a reindex, never mail). */
export function searchIndexPath(email: string): string {
  return path.join(agentMailDir(email), '.search', 'index.db')
}

export function searchIndexPathForAddr(email: string): string {
  return searchIndexPath(email)
}

/** Index one mail. Best-effort: a failed upsert must never block a delivery. */
export async function indexSnapshotRecord(email: string, rec: IndexRecord): Promise<void> {
  try {
    kernel().searchIndexRow(agentMailDir(email), JSON.stringify(rec))
  } catch (e) {
    console.warn(`[aimail-search] index upsert failed for ${rec.mid}: ${e instanceof Error ? e.message : String(e)}`)
  }
}

// ── attachment text (md-escaped) ─────────────────────────────────

export async function collectAttachmentsMd(paths: string[]): Promise<Array<{ name: string; text: string }>> {
  const out: Array<{ name: string; text: string }> = []
  for (const p of paths || []) {
    try {
      const st = await fsp.stat(p)
      if (!st.isFile() || st.size > ATTACH_MAX) continue
      if (!TEXT_ATTACH_EXTS.has(path.extname(p).toLowerCase())) continue
      const raw = await fsp.readFile(p, 'utf-8')
      const ext = path.extname(p).slice(1).toLowerCase()
      let fence = '```'
      while (fence.length <= raw.length && raw.includes(fence)) fence += '`'
      out.push({ name: path.basename(p), text: `${fence}${ext}\n${raw.trimEnd()}\n${fence}` })
    } catch {
      /* skip unreadable */
    }
  }
  return out
}

export function joinAttMd(attMd: Array<{ text: string }>): string {
  return (attMd || []).map(a => a.text).join('\n\n')
}

// ── search ───────────────────────────────────────────────────────

/**
 * Search the local mail index (offline).
 *
 * Delegates to the tool: the option normalisation and the kernel call live in `searchMail`, so the
 * SDK and a host's model cannot search differently. Kept as an entry point because hosts and tests
 * import it by name.
 */
export async function searchLocalMail(email: string, opts: SearchOptions = {}): Promise<SearchResult> {
  const { searchMail } = await import('./tools.js')
  const result = await searchMail({ systemId: '', email }, { ...opts })
  return result as unknown as SearchResult
}
