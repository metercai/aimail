/**
 * Host-owned workspace/owner injection for `aimail_address` calls (audit H-09).
 *
 * pi and openclaw know the anchor the gateway records at activation (pi:
 * `~/.pi/agent`, openclaw: the agent workspace). The model sees the snake_case
 * `workspace_path` parameter, so a prompt-injected bind could otherwise supply
 * its own anchor and make the gateway register a value the host will never
 * reproduce on pull. The kernel's lifecycle ownership check also needs the CALLING workspace, not
 * only bind's anchor. The adapters therefore normalize `action` first (the kernel lowercases it too;
 * a case mismatch here used to skip the injection), discard every model-supplied workspace spelling
 * for lifecycle calls, and write the host-computed workspace.
 */
export function normalizeAction(raw: unknown): string {
  return String(raw ?? '').trim().toLowerCase()
}

export function hostAnchorArgs(
  toolName: string,
  rawArgs: Record<string, unknown>,
  anchor: string,
): { args: Record<string, unknown>; action: string } {
  if (toolName !== 'aimail_address') return { args: rawArgs, action: '' }
  const action = normalizeAction(rawArgs.action)
  const args: Record<string, unknown> = { ...rawArgs }
  if (action) args.action = action
  delete args['workspace_path']
  delete args['workspacePath']
  args['workspacePath'] = anchor
  return { args, action }
}
