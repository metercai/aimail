# -*- coding: utf-8 -*-
"""M2.5: the bind path generates a DID, proves it, and adopts the pending key.

The gateway's issuance endpoint is faked; the point of this test is the SDK side: the key is born
under ``~/.aimail/pending/<email>/``, the proof covers the code/email/ts/did, the DID and anchor
land in the binding, and the scratch directory is gone.
"""
from __future__ import annotations

import json
from pathlib import Path

from aimail.com.aimail_contract import BINDING_FILE
from aimail.tools import aimail_tools as T


def test_bind_carries_did_proof_and_adopts_the_pending_key(monkeypatch, tmp_path):
    home = tmp_path / "home"
    home.mkdir()
    monkeypatch.setenv("AIMAIL_HOME", str(home))

    client = T._GatewayClient("http://gw.test", "")
    seen: dict = {}

    def fake_activate(code, email, **kwargs):
        seen.update(kwargs)
        assert email == "alice@test.local"
        return {
            "success": True,
            "raw_key": "k" * 64,
            "system_id": "sys1",
            "email_address": email,
            "expires_at": "",
            "manager_address": "",
            "did_anchor_id": "a" * 64,
            "did_state": "bound",
            "issuer_did": "did:web:gw.test",
        }

    monkeypatch.setattr(client, "activate_address_code", fake_activate)
    result = client.activate_address_code_persist("code-1", "alice@test.local")
    assert result.get("success") is True, result

    assert seen["did"].startswith("did:key:z")
    assert seen["proof_signature"]
    assert isinstance(seen["proof_ts"], int)

    bindings = list(home.glob(f"systems/sys1/*/{BINDING_FILE}"))
    assert len(bindings) == 1, bindings
    binding = json.loads(bindings[0].read_text(encoding="utf-8"))
    assert binding["did_mail"].startswith("did:key:z")
    assert binding["did_mail"] == seen["did"]
    assert binding["did_anchor_id"] == "a" * 64
    assert binding["did_mail_primary"] is True
    assert (bindings[0].parent / "did" / "keys" / "primary.json").is_file()
    assert not list((home / "pending").glob("*")), "the scratch directory must be removed"
