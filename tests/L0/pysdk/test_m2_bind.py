# -*- coding: utf-8 -*-
"""M2.5: the kernel bind generates a DID, proves it, activates, and adopts the key.

The gateway is a local HTTP stub; the point is that the whole chain now lives in the kernel
(aimail-transport::bind): pending key -> AimailBind-v1 proof -> activation request -> adoption ->
binding file. The adapter only writes the profile pointer afterwards.
"""
from __future__ import annotations

import json
import threading
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

from aimail.com.aimail_contract import BINDING_FILE
from aimail.tools import aimail_tools as T


class _Handler(BaseHTTPRequestHandler):
    body: dict = {}

    def do_POST(self):  # noqa: N802 — http.server API
        length = int(self.headers.get("content-length") or 0)
        type(self).body = json.loads(self.rfile.read(length) or b"{}")
        payload = {
            "success": True,
            "raw_key": "k" * 64,
            "system_id": "sys1",
            "email_address": self.body["email_address"],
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

    server = ThreadingHTTPServer(("127.0.0.1", 0), _Handler)
    thread = threading.Thread(target=server.serve_forever, daemon=True)
    thread.start()
    try:
        client = T._GatewayClient(f"http://127.0.0.1:{server.server_address[1]}")
        result = client.activate_address_code_persist("code-1", "alice@test.local")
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
    assert binding["did_mail_primary"] is True
    assert (bindings[0].parent / "did" / "keys" / "primary.json").is_file()
    assert not list((home / "pending").glob("*")), "the scratch directory must be removed"


def test_bind_refuses_an_unsafe_system_id_from_the_gateway(monkeypatch, tmp_path):
    """H-05: a gateway-supplied system id is a path component; traversal must not be written."""
    home = tmp_path / "home"
    home.mkdir()
    monkeypatch.setenv("AIMAIL_HOME", str(home))

    class _UnsafeHandler(_Handler):
        def do_POST(self):  # noqa: N802 — http.server API
            length = int(self.headers.get("content-length") or 0)
            type(self).body = json.loads(self.rfile.read(length) or b"{}")
            payload = {
                "success": True,
                "system_id": "../../escape",
                "email_address": self.body["email_address"],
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
        result = client.activate_address_code_persist("code-2", "alice@test.local")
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

    class _PinInjectingHandler(_Handler):
        def do_POST(self):  # noqa: N802 — http.server API
            length = int(self.headers.get("content-length") or 0)
            type(self).body = json.loads(self.rfile.read(length) or b"{}")
            payload = {
                "success": True,
                "system_id": "sys1",
                "email_address": self.body["email_address"],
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
        result = client.activate_address_code_persist("code-3", "alice@test.local")
    finally:
        server.shutdown()
        thread.join(timeout=5)

    assert result.get("success") is True, result
    bindings = list(home.glob(f"systems/sys1/*/{BINDING_FILE}"))
    assert len(bindings) == 1, bindings
    binding = json.loads(bindings[0].read_text(encoding="utf-8"))
    assert "attestation_trust_root" not in binding
