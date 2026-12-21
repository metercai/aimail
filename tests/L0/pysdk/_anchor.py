"""Test helper constants for bindings.

The activation path writes the provenance stamp (``binding_source`` + ``activated_at``) and the
Host/workspace identity (``host_id``, ``workspace_binding``, ``mapping_version``). The kernel's
provenance/admission check requires all of them; fixtures include them because they model a real
binding.
"""

#: Stable HostID shared by fixtures that only need a structurally valid binding.
HOST_ID = "host_0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"

#: Structurally valid AddressWorkspaceBinding-v1 digest for non-integration fixtures.
WORKSPACE_BINDING = "1ca93fb661cba2d5a7e8cccfc261e72411b641880e5b4cd90412966cc5cb3fe4"

#: Fields a real activation writes into the binding.
ACTIVATION_STAMP = {
    "binding_source": "activate-address-code",
    "activated_at": "2026-11-25T10:00:00Z",
    "host_id": HOST_ID,
    "workspace_binding": WORKSPACE_BINDING,
    "mapping_version": 1,
}

#: Default anchor used by fixtures (the path itself never has to exist for the checks).
ANCHOR_PATH = "/tmp/aimail-anchor-ws"
