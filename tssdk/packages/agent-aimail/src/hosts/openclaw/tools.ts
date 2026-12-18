/**
 * openclaw-aimail tools — registers the 15 AIMail tools by iterating the
 * SINGLE AGENT_TOOL_DEFS source from @aimail/mail-core (D7: semantic text defined
 * once; each adapter only binds the platform execute/identity context).
 *
 * Tool parameters are translated from the platform-neutral MailToolParam
 * shape to TypeBox schemas at registration time (mirrors dsh's toDshParam).
 */
import { AGENT_TOOL_DEFS, setToolsetProvider, toTypeBoxParams } from '../../com/index.js'
import { pinWorkspaceToBinding } from '../../com/runtime/index.js'
import type {
  AnyAgentTool,
  OpenClawPluginToolContext,
} from 'openclaw/plugin-sdk/plugin-entry'
import { resolveConfigForAgent } from './identity.js'
import { setAgentModel } from '../../com/index.js'
import { hostAnchorArgs } from '../host-anchor.js'
import { denyForeignLifecycle } from '../host-ownership.js'

function jsonResult(payload: unknown) {
  return {
    content: [{ type: 'text' as const, text: JSON.stringify(payload, null, 2) }],
    details: payload,
  }
}


/**
 * Tool factory: identity available at assembly time (ctx.agentId), bound to
 * the same mail-core handlers as dsh. Bare names — no prefix (SKILL.md bare
 * names resolve exactly on both platforms).
 */
export function createMailTools(
  ctx: OpenClawPluginToolContext,
  workspaceFor?: (agentId: string) => string,
): AnyAgentTool[] {
  const agentId = ctx.agentId ?? 'main'
  const workspace = workspaceFor ? workspaceFor(agentId) : process.cwd()
  // OpenClaw's agentId is the isolated workspace/container; the address
  // binding points at that workspace, while the path is the agent workspace.
  const workspaceRef = { id: agentId, path: workspace, title: agentId }
  const tools: AnyAgentTool[] = AGENT_TOOL_DEFS.map(tool => ({
    name: tool.name,
    label: tool.name,
    description: tool.description,
    parameters: toTypeBoxParams(tool.parameters),
    async execute(_toolCallId, params) {
      // Primary model at call time (runtime-supplied metadata, informational)
      const am = (ctx as { activeModel?: { modelId?: string; modelRef?: string } }).activeModel
      setAgentModel(am?.modelId ?? am?.modelRef)
      const rawArgs = (params ?? {}) as Record<string, unknown>
      // The anchor (openclaw: the agent workspace dir) must be known AT activation — it is hashed
      // with the address and registered with the gateway, which re-checks it on every pull (§7.1).
      // Normalize `action` first and drop any model-supplied workspace_path/workspacePath on bind:
      // the host anchor is the only anchor this adapter can reproduce on a pull (H-09).
      const { args, action } = hostAnchorArgs(tool.name, rawArgs, workspaceRef.path)
      if (tool.name === 'aimail_address') {
        // Ownership is checked against the HOST-computed workspace, never a model-supplied path (H-09).
        const denied = await denyForeignLifecycle(action, String(args.email ?? ''), { workspace: workspaceRef.path })
        if (denied) return jsonResult(denied)
      }
      const needsConfig = tool.name !== 'aimail_address'
      const cfg = needsConfig ? await resolveConfigForAgent(ctx.agentId) : undefined
      const result = await tool.handler(
        cfg
          ? {
              systemId: cfg.system_id,
              email: cfg.email,
              // The host hands the plugin its session handle at assembly time; carrying it into
              // the handler is what lets `send_mail` record "this message was sent from that
              // session", so an owner's reply can come back to it (contract §9.2 I1).
              ...(ctx.sessionId ? { sessionId: ctx.sessionId } : {}),
              ...(ctx.sessionKey ? { sessionKey: ctx.sessionKey } : {}),
              ...(ctx.workspaceDir ? { workspacePath: ctx.workspaceDir } : {}),
            }
          : { systemId: '' },
        args,
      )
      if (tool.name === 'aimail_address' && result.success && action === 'bind' && args.email) {
        await pinWorkspaceToBinding(String(args.email), workspaceRef)
      }
      return jsonResult(result)
    },
  }))


  // TOOLSET_LIST: host actual state (same semantics as SOUL/SKILLS). The
  // openclaw plugin SDK exposes no tool-introspection API on the plugin
  // entry, so the adapter reports the tools IT actually produced when the
  // host invoked this registration factory — the real registration fact,
  // not a core constant fallback. Host never invoking the factory (tools not
  // registered) ⇒ provider never set ⇒ empty.
  setToolsetProvider(() => tools.map(t => t.name))
  console.error(`[agent-aimail] mail tools: ${tools.length}`)
  return tools
}
