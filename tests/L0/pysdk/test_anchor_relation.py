"""AddressWorkspaceBinding-v1 — the workspace witness that travels to the gateway.

The raw workspace path never leaves the Host. What travels is the digest over lower(email), the
stable HostID and the canonical workspace path, stored in the binding at activation and presented
on every pull as ``X-Aimail-Anchor: email;<digest>``. The header name is retained as an opaque
carrier; the old address+workspace hash is gone.
"""
import hashlib
import os
import sys

sys.path.insert(0, os.path.join(os.path.dirname(__file__), "..", "..", "pysdk/aimail"))

import aimail.com.workspace_binding as A  # noqa: E402
import aimail.com.pull_client as pc  # noqa: E402

WS_A = "/work/project-a"
WS_B = "/work/project-b"
HOST_ID = "host_0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"


def binding(email, host_id, path):
    return hashlib.sha256(
        b"AddressWorkspaceBinding-v1\0"
        + email.lower().encode()
        + b"\0"
        + host_id.encode()
        + b"\0"
        + path.encode()
    ).hexdigest()


def test_workspace_binding_is_the_documented_digest():
    want = binding("agent@example.com", HOST_ID, WS_A)
    assert len(want) == 64
    # The FFI/kernel-owned header helper only carries already-computed digests; the pure formula is
    # executed in the Rust conformance vectors. Here we pin the header shape.
    header = A.workspace_binding_header([{"email": "Agent@Example.com", "workspace_binding": want}])
    assert header == f"agent@example.com;{want}"


def test_header_lists_each_address_once():
    b1 = binding("a@x.com", HOST_ID, WS_A)
    b2 = binding("b@x.com", HOST_ID, WS_B)
    value = A.workspace_binding_header([
        {"email": "A@x.com", "workspace_binding": b1},
        {"email": "a@x.com", "workspace_binding": b1},   # duplicate address
        {"email": "b@x.com", "workspace_binding": b2},
        {"email": "c@x.com"},                            # no binding ⇒ nothing to claim
    ])
    parts = value.split(",")
    assert len(parts) == 2
    assert parts[0] == f"a@x.com;{b1}"
    assert parts[1] == f"b@x.com;{b2}"


def test_header_is_empty_when_nothing_to_claim():
    assert A.workspace_binding_header([{"email": "c@x.com"}]) == ""
    assert A.workspace_binding_header([]) == ""


def test_aggregate_client_sends_the_workspace_binding_header():
    digest = binding("a@x.com", HOST_ID, WS_A)
    client = pc.build_agent_system_client(
        "https://gw.test", "z6MkwWcnuhjTqA6CFy2erM144qhfjKitdmQ3cz5xHB9Anzx1", identity="a@x.com",
        members=[{"email": "a@x.com", "workspace_binding": digest}])
    assert client.extra_headers[A.WORKSPACE_BINDING_HEADER] == f"a@x.com;{digest}"


def test_aggregate_client_omits_the_header_when_nothing_to_claim():
    client = pc.build_agent_system_client("https://gw.test", "z6MkwWcnuhjTqA6CFy2erM144qhfjKitdmQ3cz5xHB9Anzx1", identity="a@x.com")
    assert A.WORKSPACE_BINDING_HEADER not in client.extra_headers


def test_old_anchor_module_and_field_are_gone():
    here = os.path.dirname(os.path.abspath(__file__))
    root = os.path.join(here, "..", "..", "..", "pysdk/aimail")
    tools = open(os.path.join(root, "tools", "aimail_tools.py"), encoding="utf-8").read()
    assert 'anchor_id' not in tools
    assert not os.path.exists(os.path.join(root, "com", "anchor.py"))
    src = open(os.path.join(root, "com", "workspace_binding.py"), encoding="utf-8").read()
    for gone in ("write_anchor_record", "judge_anchor", "ANCHOR_RECORD_NAME"):
        assert gone not in src, f"the local anchor ledger is back: {gone}"
