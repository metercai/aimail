/**
 * workspace-binding — the workspace witness that travels to the gateway.
 *
 * The raw workspace path never leaves the Host: activation computes the
 * `AddressWorkspaceBinding-v1` digest over lower(email), the stable HostID and the canonical
 * workspace path, and stores it in the local binding. Every pull presents that digest in
 * `X-Aimail-Anchor` as `email;<workspace_binding>` pairs. The header name is retained as an
 * opaque digest carrier; it no longer carries the old address+workspace hash.
 */
import { kernel } from '../com/native.js'
import type { AgentConfig } from './types.js'

export const workspaceBindingHeader = (
  bindings: readonly Pick<AgentConfig, 'email' | 'workspace_binding'>[],
): string =>
  kernel().workspaceBindingHeader(
    (bindings ?? []).map((binding) => [
      String(binding.email ?? ''),
      String(binding.workspace_binding ?? ''),
    ]),
  )
