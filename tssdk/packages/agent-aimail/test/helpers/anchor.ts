/**
 * Test helper: the activation stamp a real binding carries.
 *
 * `binding_source` + `activated_at` are written by `activateAddressCodePersist` and judged by
 * `core/binding-provenance.ts` at arming (an unstamped V2 binding never arms). The ANCHOR relation
 * is not judged locally any more — the gateway holds the anchor identifier and checks it on every
 * pull (the binding carries workspace_binding), so fixtures do not need to write any anchor file.
 */

/** Stable HostID shared by fixtures that only need a structurally valid binding. */
export const HOST_ID = 'host_0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef'
/** Structurally valid AddressWorkspaceBinding-v1 digest for non-integration fixtures. */
export const WORKSPACE_BINDING =
  '1ca93fb661cba2d5a7e8cccfc261e72411b641880e5b4cd90412966cc5cb3fe4'

/** Fields the activation path stamps into the binding (spread into a fixture's object). */
export const ACTIVATION_STAMP = {
  binding_source: 'activate-address-code',
  activated_at: '2026-11-25T10:00:00.000Z',
  host_id: HOST_ID,
  workspace_binding: WORKSPACE_BINDING,
  mapping_version: 1,
} as const
