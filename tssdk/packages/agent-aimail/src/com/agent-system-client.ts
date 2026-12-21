/**
 * agent-system-client.ts — the ONE constructor for the AgentSystemId aggregate client.
 *
 * Every leg (SSE stream, long-poll, ack) carries BOTH headers: `X-Aimail-Client-Id` (which group) and
 * `X-Aimail-Anchor` (`email;<workspace_binding>` for every address of it). Hand-built
 * second clients are how dsh reached zero delivery while its anchor was recorded (403 mismatch,
 * silent backoff), so this constructor also resolves the group's members itself.
 *
 * The anchor is not a secret (the agent's own stable directory) and the gateway never interprets it.
 */
import type { AgentConfig } from './types.js'
import { GatewayClient, type GatewayFetchImpl } from './gateway.js'
import { listAgentConfigs } from './config.js'
import { listSystemDirs } from './system-config.js'
import { workspaceBindingHeader } from './workspace-binding.js'
import { logAimailEvent } from './log.js'
import { PULL_HTTP_TIMEOUT_MS } from './pull-contract.js'
import { isValidClientId } from './identifiers.js'
import { bindingVerdict } from './binding-provenance.js'

/** V2 predicate: the binding is activated under an AgentSystemId. */
export function isV2AgentScopeBinding(cfg: AgentConfig | undefined | null): boolean {
  return bindingVerdict(cfg)?.v2 === true
}

/**
 * ONE constructor for the AgentSystemId aggregate client (V2 fix, B2): the aggregate
 * SSE/pending/ack paths, the `X-Aimail-Client-Id` header and the `X-Aimail-Anchor` claims.
 * Every aggregate pull entry (tier-2, no-pointer grouping, host pull entries) must build its
 * client through here — B2 was "a second entry built a plain client and hit the per-address
 * endpoint without the header"; defect 1 was the same mistake one layer down (the header existed
 * here, but hosts built their own client and dropped it).
 */
export function buildAgentSystemClient(
  gatewayUrl: string,
  agentSystemId: string,
  identity: string,
  /** Bindings of this group — their workspace witnesses ride along for the gateway gate. */
  members: readonly Pick<AgentConfig, 'email' | 'workspace_binding'>[] = [],
  /** Transport seam: a plugin host whose egress is a broker passes its own fetch here. */
  opts: { fetchImpl?: GatewayFetchImpl } = {},
): GatewayClient {
  if (!isValidClientId(agentSystemId)) {
    throw new Error(`invalid agentSystemId: ${JSON.stringify(agentSystemId)}`)
  }
  const anchors = workspaceBindingHeader(members)
  // Audit the claim we ACTUALLY send, parsed back out of the header. Recomputing the id per member
  // instead hid a real divergence: the ledger said `sent=01f31e08dc91` while the gateway answered
  // `mismatched=l2dsh@test.local<-<none>`, i.e. the address was not in the header at all.
  const claimed = new Map<string, string>()
  for (const pair of anchors.split(',')) {
    const cut = pair.lastIndexOf(';')
    if (cut > 0) claimed.set(pair.slice(0, cut).trim().toLowerCase(), pair.slice(cut + 1).trim())
  }
  for (const m of members) {
    const addr = String(m.email ?? '').toLowerCase()
    if (!addr) continue
    const token = claimed.get(addr)
    void logAimailEvent(addr, 'anchor', token
      ? { sent: token.slice(0, 12), workspace: String(m.workspace_binding ?? '') }
      : { sent: '<none>', missing: true, workspace: String(m.workspace_binding ?? '') })
  }
  return new GatewayClient(gatewayUrl, PULL_HTTP_TIMEOUT_MS, identity, {
    ...(opts.fetchImpl ? { fetchImpl: opts.fetchImpl } : {}),
    streamPath: '/api/v1/aimail-client/pending/stream',
    pendingPath: '/api/v1/aimail-client/pending',
    ackPath: '/api/v1/aimail-client/pending/ack',
    extraHeaders: {
      'X-Aimail-Client-Id': agentSystemId,
      // The anchor identifier the gateway recorded at activation: `email;sha256`, comma separated.
      // It is not a secret (the anchor is the agent's own workspace) — it is the claim the gateway
      // checks, which is what stops a locally edited binding from moving a mailbox.
      ...(anchors ? { 'X-Aimail-Anchor': anchors } : {}),
    },
  })
}

/**
 * The active members of one `(AgentSystemId, Gateway)` group — what the anchor claims are built
 * from. Paused addresses, keyless bindings and copies of the same address are excluded; the
 * gateway only enforces addresses it has a record for, so an empty result is not an error.
 */
export async function resolveAgentSystemMembers(
  agentSystemId: string,
  gatewayUrl: string,
): Promise<AgentConfig[]> {
  const asid = String(agentSystemId ?? '').trim()
  if (!asid || !isValidClientId(asid)) return []
  const wantGateway = String(gatewayUrl ?? '').replace(/\/+$/, '')
  const seen = new Set<string>()
  const out: AgentConfig[] = []
  try {
    for (const sid of await listSystemDirs()) {
      for (const c of await listAgentConfigs(sid)) {
        if (!isV2AgentScopeBinding(c) || c.agent_system_id !== asid) continue
        if (c.paused === true || !c.did_mail || !c.did_api) continue
        if (wantGateway && String(c.gateway_url ?? '').replace(/\/+$/, '') !== wantGateway) continue
        const email = String(c.email ?? '').trim().toLowerCase()
        if (!email || seen.has(email)) continue
        seen.add(email)
        out.push(c)
      }
    }
  } catch {
    // A missing/corrupt systems dir must not stop arming: the stream still runs, it just carries
    // fewer claims (the gateway then refuses only the addresses it cannot match).
    return out
  }
  return out
}
