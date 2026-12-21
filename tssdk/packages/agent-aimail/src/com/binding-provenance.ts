/**
 * binding-provenance — can this binding file be trusted to arm a mailbox?
 *
 * The binding file is a CACHE, not the authority: the authority is the agent-scope key the
 * gateway issued when an activation code was consumed (`POST /api/v1/activate-address-code`),
 * and every pull is authenticated with its DID-signature headers. A hand-written file therefore buys nothing by itself:
 *
 *   - without a real key the gateway answers 401 and no mail is ever delivered;
 *   - with a real key for THAT address it is the same capability an activation would have granted;
 *   - writing someone else's address does not fetch their mail — the gateway resolves the address
 *     from the key, so `email` here is only a local label.
 *
 * What a hand-written file CAN do, and what this module closes, is make the SDK *believe* a
 * half-invented binding: missing the AgentSystemId, missing `expires_at`, or pretending to belong
 * to an anchor it never got from activation. That is a diagnostic and integrity problem, not a
 * privilege escalation — but a silent one, which is exactly what we do not want.
 *
 * So the activation path stamps `binding_source` + `activated_at` and the Host/workspace identity
 * (`host_id`, `workspace_binding`, `mapping_version`), and this module judges them through the
 * kernel. There is no switch and no compatibility mode: a binding without those fields cannot arm,
 * and the refusal must say why.
 */

import { kernel } from './native.js'

/** The only value a real activation writes into `binding_source`. */
export const BINDING_SOURCE_ACTIVATION = 'activate-address-code'

/** The fields a V2 DID binding must carry (contract §7.1, M3). */
export const REQUIRED_BINDING_FIELDS = (
  [
    'email',
    'gateway_url',
    'domain',
    'system_id',
    'agent_system_id',
    'host_id',
    'workspace_binding',
    'did_mail',
    'did_api',
    'agent_id',
    'mapping_version',
  ] as const
)

export interface ProvenanceVerdict {
  ok: boolean
  /** Human-readable reason; empty when ok. */
  reason: string
}

/** One admission answer: the kernel's refusal token and detail (empty when admitted). */
export interface BindingRefusalVerdict {
  ok: boolean
  code: string
  detail: string
}

/**
 * The kernel's admission verdict for one binding. `groupable` ignores the pause bit (an all-paused
 * group still exists and must be reported); `armable` adds it. The rules live in
 * `aimail-store::binding`, so the TS and Python adapters ask the same question.
 */
export interface BindingVerdict {
  v1: boolean
  v2: boolean
  agent_scope: boolean
  provenance: ProvenanceVerdict
  groupable: BindingRefusalVerdict
  armable: BindingRefusalVerdict
}

/**
 * Ask the kernel for the verdict on one binding document.
 *
 * Returns `null` for "there is no binding" (absent, null, or not a JSON object) rather than
 * throwing: callers distinguish that from a binding the kernel refused. The refused-by-gateway bit
 * is the adapter's in-process fact and is passed in — the kernel never remembers per-process state.
 */
export function bindingVerdict(
  cfg: unknown,
  agentSystemId = '',
  refusedByGateway = false,
): BindingVerdict | null {
  if (!cfg || typeof cfg !== 'object' || Array.isArray(cfg)) return null
  let text: string
  try {
    text = JSON.stringify(cfg)
  } catch {
    return null
  }
  const verdict = JSON.parse(
    kernel().bindingVerdictJson(text, String(agentSystemId ?? ''), Boolean(refusedByGateway)),
  ) as BindingVerdict
  return verdict
}

/** Judge one binding. Never throws; an absent/partial file is simply "not proven". */
export function bindingProvenance(cfg: Record<string, unknown> | undefined | null): ProvenanceVerdict {
  const verdict = bindingVerdict(cfg)
  if (!verdict) return { ok: false, reason: 'no binding' }
  return { ok: verdict.provenance.ok, reason: verdict.provenance.reason }
}

// ── gateway verdict ───────────────────────────────────────────────────────────
//
// The local stamp is a self-consistency check; the AUTHORITY is the gateway, which authenticates
// every pull with the binding's key. When it answers 401/403 for long enough to be fatal
// (PullAuthError), the binding's claims have been rejected by the only party that can judge them —
// so it must not be re-armed in this process, or the runtime would keep retrying a binding the
// gateway already refused (and keep it looking "configured").

const _refusedByGateway = new Set<string>()

/** Remember that the gateway rejected this address's key (call on an auth-fatal pull error). */
export function refuseBindingAfterGatewayRejection(email: string): void {
  const e = String(email ?? '').trim().toLowerCase()
  if (e) _refusedByGateway.add(e)
}

/** Did the gateway already reject this address in this process? */
export function isRefusedByGateway(email: string): boolean {
  return _refusedByGateway.has(String(email ?? '').trim().toLowerCase())
}

/** Test hook: forget gateway verdicts. */
export function resetGatewayRejections(): void {
  _refusedByGateway.clear()
}
