"""Test helper constants for bindings.

The activation path writes the provenance stamp (``binding_source`` + ``activated_at``) and the
Host/workspace identity (``host_id``, ``workspace_binding``, ``mapping_version``). The kernel's
provenance/admission check requires all of them; fixtures include them because they model a real
binding.
"""

#: Stable HostID shared by fixtures that only need a structurally valid binding.
HOST_ID = "did:key:z6MkrFPxiAh899gsyv9BrVvTXgnYxWX2sPy1nGG8Bipi6mU9"

#: Structurally valid AddressWorkspaceBinding-v1 digest for non-integration fixtures.
WORKSPACE_BINDING = "1ab7996757517a040ef6abd0680138d771664c709dd13f3d732c2a8f900b2ebc"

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

#: A syntactically valid Ed25519 did:key root for tests that do not verify an AnchorProof.
TRUST_ROOT_DID = "did:key:z6MktULudTtAsAhRegYPiZ6631RV3viv12qd4GQF8z1xB22S"


def write_trust_roots_file(host_home, roots=None) -> str:
    """Write did-sdk's explicit File first-provisioning source for a test Host.

    After initialize_host_identity(host_home, file) the Host state contains its signed
    trust-roots document; later reads only use that store document.
    """
    import json
    from pathlib import Path

    path = Path(host_home) / "trust-roots.json"
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(json.dumps(roots if roots is not None else [TRUST_ROOT_DID]), encoding="utf-8")
    return str(path)
