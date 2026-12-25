#!/usr/bin/env python3
"""Unit tests for the L3 DID binding completeness helper."""
from __future__ import annotations

import json
import sqlite3
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

HELPER = Path(__file__).with_name("check_binding.py")
GOOD = {
    "email": "a@test.local",
    "gateway_url": "http://gw.test",
    "domain": "test.local",
    "system_id": "system-1",
    "host_did": "z6MkqEkf7VHWGE82KaE8HHnktgK2skKE48zpZthLF6K2ry4U",
    "host_id": "did:key:z6MkrFPxiAh899gsyv9BrVvTXgnYxWX2sPy1nGG8Bipi6mU9",
    "workspace_binding": "b" * 64,
    "mapping_version": 1,
    "did_mail": "did:key:z6MkMail",
    "key_agreement_public_key": "BwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwc",
    "agent_id": "agent",
    "did_anchor_id": "anchor-mail",
}


def run(binding, *, gateway_db=None, aimail_home=None):
    with tempfile.TemporaryDirectory() as d:
        path = Path(d) / "binding.json"
        path.write_text(json.dumps(binding), encoding="utf-8")
        cmd = [sys.executable, str(HELPER), str(path), "--quiet"]
        if gateway_db is not None:
            cmd += ["--gateway-db", str(gateway_db)]
        if aimail_home is not None:
            cmd += ["--aimail-home", str(aimail_home)]
        return subprocess.run(
            cmd,
            capture_output=True,
            text=True,
            check=False,
        )


def outcome(binding, dir_path, **row_overrides):
    """Write the authoritative row + active Host state, returning (db, aimail_home)."""
    row = {
        "email_address": binding["email"],
        "holder_host_id": binding["host_id"],
        "workspace_binding": binding["workspace_binding"],
        "mapping_version": binding["mapping_version"],
        "state": "active",
        "welcome_state": "pending",
        "welcome_ready": 0,
    }
    row.update(row_overrides)
    db = dir_path / "gateway.db"
    con = sqlite3.connect(db)
    con.execute(
        "CREATE TABLE address_workspace_binding ("
        "email_address TEXT PRIMARY KEY, holder_host_id TEXT, workspace_binding TEXT, "
        "mapping_version INTEGER, state TEXT, welcome_state TEXT, welcome_ready INTEGER)"
    )
    con.execute(
        "INSERT INTO address_workspace_binding VALUES (?,?,?,?,?,?,?)",
        tuple(row[k] for k in (
            "email_address", "holder_host_id", "workspace_binding", "mapping_version",
            "state", "welcome_state", "welcome_ready",
        )),
    )
    con.commit()
    con.close()
    aimail_home = dir_path / ".aimail"
    host_dir = aimail_home / "hosts" / binding["host_id"]
    host_dir.mkdir(parents=True)
    (host_dir / "self-identity.json").write_text(
        json.dumps({
            "schema_version": 2,
            "revision": 1,
            "identities": {
                binding["host_id"]: {
                    "self_id": binding["host_id"],
                    "active_did": "did:key:" + binding["host_did"],
                    "key_id": "clientdid:test",
                    "label": "test",
                    "state": "active",
                    "created_at": 1,
                    "updated_at": 1,
                }
            },
            "history": {},
        }),
        encoding="utf-8",
    )
    return db, aimail_home


class CheckBindingTest(unittest.TestCase):
    def test_complete_did_binding_passes(self):
        self.assertEqual(run(GOOD).returncode, 0)

    def test_missing_anchor_is_refused(self):
        value = dict(GOOD)
        del value["did_anchor_id"]
        r = run(value)
        self.assertEqual(r.returncode, 1)
        self.assertIn("did_anchor_id", r.stderr)

    def test_missing_host_id_is_refused(self):
        value = dict(GOOD)
        del value["host_id"]
        r = run(value)
        self.assertEqual(r.returncode, 1)
        self.assertIn("host_id", r.stderr)

    def test_missing_workspace_binding_is_refused(self):
        value = dict(GOOD)
        del value["workspace_binding"]
        r = run(value)
        self.assertEqual(r.returncode, 1)
        self.assertIn("workspace_binding", r.stderr)

    def test_non_integer_mapping_version_is_refused(self):
        value = dict(GOOD, mapping_version="1")
        r = run(value)
        self.assertEqual(r.returncode, 1)
        self.assertIn("mapping_version", r.stderr)

    def test_legacy_api_key_is_refused(self):
        value = dict(GOOD, api_key="legacy-secret")
        r = run(value)
        self.assertEqual(r.returncode, 1)
        self.assertIn("legacy agent api_key", r.stderr)

    def test_malformed_key_agreement_public_key_is_refused(self):
        value = dict(GOOD, key_agreement_public_key="not-a-32-byte-x25519-key")
        r = run(value)
        self.assertEqual(r.returncode, 1)
        self.assertIn("key_agreement_public_key", r.stderr)

    def test_non_did_key_is_refused(self):
        value = dict(GOOD, did_mail="not-a-did")
        r = run(value)
        self.assertEqual(r.returncode, 1)
        self.assertIn("did:key", r.stderr)

    def test_gateway_row_and_active_host_identity_match(self):
        with tempfile.TemporaryDirectory() as d:
            db, aimail_home = outcome(GOOD, Path(d))
            r = run(GOOD, gateway_db=db, aimail_home=aimail_home)
            self.assertEqual(r.returncode, 0, r.stderr)

    def test_gateway_host_id_mismatch_is_refused(self):
        with tempfile.TemporaryDirectory() as d:
            db, aimail_home = outcome(GOOD, Path(d), holder_host_id="did:key:z6MkrFPxiAh899gsyv9BrVvTXgnYxWX2sPy1nGG8Bipi6mU9")
            r = run(GOOD, gateway_db=db, aimail_home=aimail_home)
            self.assertEqual(r.returncode, 1)
            self.assertIn("holder_host_id", r.stderr)

    def test_gateway_welcome_state_none_is_refused(self):
        with tempfile.TemporaryDirectory() as d:
            db, aimail_home = outcome(GOOD, Path(d), welcome_state="none")
            r = run(GOOD, gateway_db=db, aimail_home=aimail_home)
            self.assertEqual(r.returncode, 1)
            self.assertIn("welcome_state", r.stderr)

    def test_host_identity_active_did_mismatch_is_refused(self):
        with tempfile.TemporaryDirectory() as d:
            db, aimail_home = outcome(GOOD, Path(d))
            identity_path = aimail_home / "hosts" / GOOD["host_id"] / "self-identity.json"
            doc = json.loads(identity_path.read_text(encoding="utf-8"))
            doc["identities"][GOOD["host_id"]]["active_did"] = "did:key:z6MkOther"
            identity_path.write_text(json.dumps(doc), encoding="utf-8")
            r = run(GOOD, gateway_db=db, aimail_home=aimail_home)
            self.assertEqual(r.returncode, 1)
            self.assertIn("host_did", r.stderr)


if __name__ == "__main__":
    unittest.main()
