# -*- coding: utf-8 -*-
"""M2.5: the kernel bind generates a DID, proves it, activates, and adopts the key.

The gateway is a local HTTP stub; the point is that the whole chain now lives in the kernel
(aimail-transport::bind): pending key -> AimailBind-v1 proof -> activation request -> adoption ->
binding file. The adapter only writes the profile pointer afterwards.
"""
from __future__ import annotations

from _anchor import write_trust_roots_file

import json
import threading
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

import pytest

from aimail.com import host_identity as _asid
from aimail.com.aimail_contract import BINDING_FILE
from aimail.tools import aimail_tools as T


@pytest.fixture(autouse=True)
def _reset_host_identity():
    _asid.set_agent_home_resolver(None)
    _asid.reset_for_tests()
    yield
    _asid.set_agent_home_resolver(None)
    _asid.reset_for_tests()


class _Handler(BaseHTTPRequestHandler):
    body: dict = {}

    def do_POST(self):  # noqa: N802 — http.server API
        length = int(self.headers.get("content-length") or 0)
        type(self).body = json.loads(self.rfile.read(length) or b"{}")
        if self.path.endswith("/public/activation-code/preflight"):
            data = json.dumps({"valid": True, "system_id": "sys1"}).encode()
            self.send_response(200)
            self.send_header("content-type", "application/json")
            self.send_header("content-length", str(len(data)))
            self.end_headers()
            self.wfile.write(data)
            return
        payload = {
            "success": True,
            "raw_key": "k" * 64,
            "system_id": "sys1",
            "email_address": self.body["email_address"],
            "host_id": self.body.get("host_id"),
            "workspace_binding": self.body.get("workspace_binding"),
            "mapping_version": 1,
            "binding_state": "active",
            "expires_at": "",
            "manager_address": "",
            "did_anchor_id": "a" * 64,
            "did_state": "bound",
            "issuer_did": "did:web:gw.test",
        }
        data = json.dumps(payload).encode()
        self.send_response(200)
        self.send_header("content-type", "application/json")
        self.send_header("content-length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)

    def log_message(self, *_args):
        pass


def test_bind_carries_did_proof_and_writes_the_address_leaf(monkeypatch, tmp_path):
    home = tmp_path / "home"
    home.mkdir()
    monkeypatch.setenv("AIMAIL_HOME", str(home))
    host_home = tmp_path / "host"
    host_home.mkdir()
    monkeypatch.setenv("AIMAIL_AGENT_HOME", str(host_home))
    _asid.initialize_host_identity(str(host_home), write_trust_roots_file(host_home))

    server = ThreadingHTTPServer(("127.0.0.1", 0), _Handler)
    thread = threading.Thread(target=server.serve_forever, daemon=True)
    thread.start()
    try:
        client = T._GatewayClient(f"http://127.0.0.1:{server.server_address[1]}")
        result = client.activate_address_code_persist(
            "code-1", "alice@test.local", workspace_path=str(home))
    finally:
        server.shutdown()
        thread.join(timeout=5)

    assert result.get("success") is True, result
    body = _Handler.body
    assert str(body["did"]).startswith("did:key:z")
    assert body["proof_signature"]
    assert isinstance(body["proof_ts"], int)
    assert body["code"] == "code-1"

    bindings = list(home.glob(f"systems/sys1/*/{BINDING_FILE}"))
    assert len(bindings) == 1, bindings
    binding = json.loads(bindings[0].read_text(encoding="utf-8"))
    assert binding["did_mail"] == body["did"]
    assert binding["did_anchor_id"] == "a" * 64
    assert binding["key_agreement_public_key"]
    assert (bindings[0].parent / "did" / "keys" / "primary.json").is_file()
    assert not list((home / "pending").glob("*")), "the scratch directory must be removed"


def test_bind_refuses_an_unsafe_system_id_from_the_gateway(monkeypatch, tmp_path):
    """H-05: a gateway-supplied system id is a path component; traversal must not be written."""
    home = tmp_path / "home"
    home.mkdir()
    monkeypatch.setenv("AIMAIL_HOME", str(home))
    host_home = tmp_path / "host"
    host_home.mkdir()
    monkeypatch.setenv("AIMAIL_AGENT_HOME", str(host_home))
    _asid.initialize_host_identity(str(host_home), write_trust_roots_file(host_home))

    class _UnsafeHandler(_Handler):
        def do_POST(self):  # noqa: N802 — http.server API
            length = int(self.headers.get("content-length") or 0)
            type(self).body = json.loads(self.rfile.read(length) or b"{}")
            if self.path.endswith("/public/activation-code/preflight"):
                data = json.dumps({"valid": True, "system_id": "sys1"}).encode()
                self.send_response(200)
                self.send_header("content-type", "application/json")
                self.send_header("content-length", str(len(data)))
                self.end_headers()
                self.wfile.write(data)
                return
            payload = {
                "success": True,
                "system_id": "../../escape",
                "email_address": self.body["email_address"],
                "host_id": self.body.get("host_id"),
                "workspace_binding": self.body.get("workspace_binding"),
                "mapping_version": 1,
                "binding_state": "active",
                "did_anchor_id": "a" * 64,
                "did_state": "bound",
                "issuer_did": "did:web:gw.test",
            }
            data = json.dumps(payload).encode()
            self.send_response(200)
            self.send_header("content-type", "application/json")
            self.send_header("content-length", str(len(data)))
            self.end_headers()
            self.wfile.write(data)

    server = ThreadingHTTPServer(("127.0.0.1", 0), _UnsafeHandler)
    thread = threading.Thread(target=server.serve_forever, daemon=True)
    thread.start()
    try:
        client = T._GatewayClient(f"http://127.0.0.1:{server.server_address[1]}")
        result = client.activate_address_code_persist(
            "code-2", "alice@test.local", workspace_path=str(home))
    finally:
        server.shutdown()
        thread.join(timeout=5)

    assert result.get("success") is False, result
    assert "system_id" in str(result.get("error", "")), result
    assert not (tmp_path / "escape").exists()
    assert not (home / "systems").exists()


def test_bind_does_not_let_the_activation_response_choose_the_attestation_pin(monkeypatch, tmp_path):
    """H-03: the trust anchor must be pre-provisioned by the operator, not chosen by the gateway."""
    home = tmp_path / "home"
    home.mkdir()
    monkeypatch.setenv("AIMAIL_HOME", str(home))
    host_home = tmp_path / "host"
    host_home.mkdir()
    monkeypatch.setenv("AIMAIL_AGENT_HOME", str(host_home))
    _asid.initialize_host_identity(str(host_home), write_trust_roots_file(host_home))

    class _PinInjectingHandler(_Handler):
        def do_POST(self):  # noqa: N802 — http.server API
            length = int(self.headers.get("content-length") or 0)
            type(self).body = json.loads(self.rfile.read(length) or b"{}")
            if self.path.endswith("/public/activation-code/preflight"):
                data = json.dumps({"valid": True, "system_id": "sys1"}).encode()
                self.send_response(200)
                self.send_header("content-type", "application/json")
                self.send_header("content-length", str(len(data)))
                self.end_headers()
                self.wfile.write(data)
                return
            payload = {
                "success": True,
                "system_id": "sys1",
                "email_address": self.body["email_address"],
                "host_id": self.body.get("host_id"),
                "workspace_binding": self.body.get("workspace_binding"),
                "mapping_version": 1,
                "binding_state": "active",
                "did_anchor_id": "a" * 64,
                "did_state": "bound",
                "issuer_did": "did:web:gw.test",
                "attestation_trust_root": "did:key:z6MkGatewayChosenRoot",
            }
            data = json.dumps(payload).encode()
            self.send_response(200)
            self.send_header("content-type", "application/json")
            self.send_header("content-length", str(len(data)))
            self.end_headers()
            self.wfile.write(data)

    server = ThreadingHTTPServer(("127.0.0.1", 0), _PinInjectingHandler)
    thread = threading.Thread(target=server.serve_forever, daemon=True)
    thread.start()
    try:
        client = T._GatewayClient(f"http://127.0.0.1:{server.server_address[1]}")
        result = client.activate_address_code_persist(
            "code-3", "alice@test.local", workspace_path=str(home))
    finally:
        server.shutdown()
        thread.join(timeout=5)

    assert result.get("success") is True, result
    bindings = list(home.glob(f"systems/sys1/*/{BINDING_FILE}"))
    assert len(bindings) == 1, bindings
    binding = json.loads(bindings[0].read_text(encoding="utf-8"))
    assert "attestation_trust_root" not in binding


def test_workspace_binding_conflict_has_its_own_client_error_code(monkeypatch, tmp_path):
    home = tmp_path / "home"
    home.mkdir()
    workspace = tmp_path / "workspace"
    workspace.mkdir()
    monkeypatch.setenv("AIMAIL_HOME", str(home))
    host_home = tmp_path / "host"
    host_home.mkdir()
    monkeypatch.setenv("AIMAIL_AGENT_HOME", str(host_home))
    _asid.initialize_host_identity(str(host_home), write_trust_roots_file(host_home))

    class _ConflictHandler(_Handler):
        def do_POST(self):  # noqa: N802 — http.server API
            length = int(self.headers.get("content-length") or 0)
            type(self).body = json.loads(self.rfile.read(length) or b"{}")
            if self.path.endswith("/public/activation-code/preflight"):
                data = json.dumps({"valid": True, "system_id": "sys1"}).encode()
                status = 200
            else:
                data = json.dumps({"error": "workspace_binding_conflict"}).encode()
                status = 409
            self.send_response(status)
            self.send_header("content-type", "application/json")
            self.send_header("content-length", str(len(data)))
            self.end_headers()
            self.wfile.write(data)

    server = ThreadingHTTPServer(("127.0.0.1", 0), _ConflictHandler)
    thread = threading.Thread(target=server.serve_forever, daemon=True)
    thread.start()
    try:
        client = T._GatewayClient(f"http://127.0.0.1:{server.server_address[1]}")
        result = client.activate_address_code_persist(
            "code-conflict", "alice@test.local", workspace_path=str(workspace))
    finally:
        server.shutdown()
        thread.join(timeout=5)

    assert result.get("success") is False, result
    assert result["error_code"] == "WORKSPACE_BINDING_CONFLICT", result
    assert "NOT consumed" in result["hint"], result
    assert result["retryable"] is False
    assert not list((home / "systems").glob("*/*")), "a conflict must not write a binding"
