/**
 * anchor-id — the ANCHOR IDENTIFIER that travels to the gateway.
 *
 * The anchor itself is an agent-side concept (dsh: workspace path, pi: cwd, openclaw: agent
 * workspace), so the gateway never learns it: what travels is `sha256(lower(email) + NUL + anchor)`.
 * The client registers that token at activation (`anchor_id`) and presents it on every pull
 * (`X-Aimail-Anchor`); the gateway compares it with what it stored, so re-pointing a mailbox locally
 * produces a different token and the pull is refused before any mail is handed out.
 *
 * There is deliberately NOTHING local here beyond the hash: an earlier revision also kept an
 * `anchor.json` ledger next to the binding and judged it at arming. That was dropped (2026-11-25) —
 * both files live in the user's home, so a user who edits both consistently defeats it, and the
 * gateway's witness makes it redundant. The gateway is the only party that can say "this address is
 * bound to that anchor".
 *
 * A new host type needs no gateway change: only its own anchor string.
 */
import { kernel } from '../native.js'
import type { AgentConfig } from './types.js'

/** Header carrying the anchor claims on every aggregate pull (SSE / long-poll / ack). */
export const ANCHOR_HEADER = 'X-Aimail-Anchor'

// S7-L1: the identifier and the header value are the kernel's (`aimail-ident`). What is left here is
// the *shape adapter*: TypeScript callers pass `AgentConfig` objects, the kernel takes
// `[email, workspace_path]` pairs. The long rationale that used to live in this file (why the anchor
// never reaches the gateway, why the NUL separator) now belongs to the kernel's own documentation —
// a comment duplicated in two languages is the same drift this milestone removes, one paragraph at a
// time.
export const anchorId = (email: string, anchor: string): string =>
  kernel().anchorId(String(email ?? ''), String(anchor ?? ''))

export const anchorHeader = (
  bindings: readonly Pick<AgentConfig, 'email' | 'workspace_path'>[],
): string =>
  kernel().anchorHeader(
    (bindings ?? []).map((binding) => [String(binding.email ?? ''), String(binding.workspace_path ?? '')]),
  )
