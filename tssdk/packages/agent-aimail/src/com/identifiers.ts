/**
 * External identifier validation and path containment (audit H-05).
 *
 * `system_id` is a local label; `agent_system_id`/client id is the current HostDID
 * (an Ed25519 `did:key`); and the address `email` arrives in a gateway activation
 * response. They are joined into filesystem paths under `AIMAIL_HOME`, so every
 * one is validated and every join is contained under the directory that owns it.
 * Legacy AgentSystemId selectors and values like `..`, `.`, `/abs/path` or `a/b`
 * are refused, never used as path components.
 */
import * as fs from 'node:fs'
import * as path from 'node:path'
import { kernel } from './native.js'

export function isValidSystemId(value: unknown): value is string {
  // The predicate is the kernel's (H-05): one definition, reached from Python and TypeScript alike.
  return typeof value === 'string' && kernel().isValidSystemId(value)
}

export function isValidClientId(value: unknown): value is string {
  return typeof value === 'string' && kernel().isValidClientRef(value)
}

export function isValidEmail(value: unknown): value is string {
  return typeof value === 'string' && kernel().isValidEmail(value)
}

export function assertValidSystemId(value: unknown, what = 'system_id'): asserts value is string {
  if (!isValidSystemId(value)) {
    throw new Error(`invalid ${what}: ${JSON.stringify(value)} (allowed: [A-Za-z0-9][A-Za-z0-9._-]*, no path traversal)`)
  }
}

export function assertValidClientId(value: unknown, what = 'client id'): asserts value is string {
  if (!isValidClientId(value)) {
    throw new Error(`invalid ${what}: ${JSON.stringify(value)} (expected current HostDID / Ed25519 did:key)`)
  }
}

export function assertValidEmail(value: unknown, what = 'email'): asserts value is string {
  if (!isValidEmail(value)) {
    throw new Error(`invalid ${what}: ${JSON.stringify(value)}`)
  }
}

/**
 * Resolve `candidate` and require it to sit under `root`.
 *
 * The lexical check runs on every call. When the root already exists the
 * nearest existing ancestor of the candidate is realpath'd as well, so a
 * symlinked system/address directory cannot point the write outside the root.
 */
export function assertPathWithin(root: string, candidate: string, what = 'path'): string {
  const resolvedRoot = path.resolve(root)
  const resolved = path.resolve(candidate)
  if (resolved !== resolvedRoot && !resolved.startsWith(resolvedRoot + path.sep)) {
    throw new Error(`${what} escapes ${resolvedRoot}: ${resolved}`)
  }
  if (!fs.existsSync(resolvedRoot)) return resolved
  let realRoot: string
  try {
    realRoot = fs.realpathSync(resolvedRoot)
  } catch {
    return resolved
  }
  let probe = resolved
  while (!fs.existsSync(probe)) {
    const parent = path.dirname(probe)
    if (parent === probe) break
    probe = parent
  }
  if (!fs.existsSync(probe)) return resolved
  let realProbe: string
  try {
    realProbe = fs.realpathSync(probe)
  } catch {
    return resolved
  }
  if (realProbe !== realRoot && !realProbe.startsWith(realRoot + path.sep)) {
    throw new Error(`${what} resolves outside ${realRoot}: ${resolved} -> ${realProbe}`)
  }
  return resolved
}
