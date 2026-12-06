/**
 * dsh workspace resolution for the AIMail adapter.
 *
 * A mailbox binds to a workspace (a durable project directory), never to a
 * session id. The session is only used to discover the CURRENT workspace at
 * bind time; system onboarding always uses DSH's default workspace.
 */
import { promises as fs } from 'node:fs'
import * as path from 'node:path'

import type { Context } from '@deepseek-ai/cordis'

export interface WorkspaceRef {
  id: string
  path: string
  title?: string
}

function dshHome(): string {
  return (process.env.DSH_HOME || path.join(process.env.HOME || '', '.dsh')).replace(/\/+$/, '')
}

function profile(): string {
  return process.env.DSH_PROFILE?.trim() || 'web'
}

/** Agent instance home for this DSH process (profile-scoped, CR-1). */
export function agentHome(): string {
  return path.join(dshHome(), 'profiles', profile())
}

// The permanent host identity must not depend on plugin load order. `getAgentSystemId` reads
// AIMAIL_AGENT_HOME before its cached/resolver state, and the tool graph can run the first
// activation before the `apply` hooks install the resolver (measured 2026-12-06: the S1 activation
// derived from the OS home while the later pull used the profile home, giving one host two
// AgentSystemIds). Set the env seam at module load, which every import path and child process sees.
if (!process.env.AIMAIL_AGENT_HOME) process.env.AIMAIL_AGENT_HOME = agentHome()

export async function canonicalPath(p: string): Promise<string> {
  return await fs.realpath(p)
}

/** Current session workspace (session header cwd), canonicalized. */
export async function currentWorkspacePath(ctx: Context, sessionId: string): Promise<string> {
  const sessions = ctx.get('sessions') as
    | { get(id: string): { header?: { cwd?: string } } | undefined }
    | undefined
  const cwd = sessions?.get(sessionId)?.header?.cwd
  if (!cwd) throw new Error('no workspace for this session — open a project workspace first')
  const abs = await canonicalPath(cwd)
  if (!(await fs.stat(abs)).isDirectory()) throw new Error(`workspace is not a directory: ${abs}`)
  return abs
}

/** Ensure a registry entry exists for a path (project selection / default). */
export async function ensureWorkspace(ctx: Context, p: string): Promise<WorkspaceRef> {
  const registry = ctx.get('workspaceRegistry') as
    | {
        list(): Array<{ id: string; path: string; title?: string }>
        create(path: string, title?: string): Promise<{ id: string; path: string; title?: string }>
      }
    | undefined
  const abs = await canonicalPath(p)
  const existing = registry?.list?.().find((w) => w.path.replace(/\/+$/, '') === abs)
  if (existing) return { id: existing.id, path: existing.path, ...(existing.title ? { title: existing.title } : {}) }
  if (registry?.create) {
    const w = await registry.create(abs)
    return { id: w.id, path: w.path, ...(w.title ? { title: w.title } : {}) }
  }
  return { id: '', path: abs }
}

export function statusPath(): string {
  return path.join(dshHome(), 'profiles', profile(), 'aimail', 'status.json')
}
