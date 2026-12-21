#!/usr/bin/env python3
"""Unit tests for the L3 DID binding completeness helper."""
from __future__ import annotations

import json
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
    "agent_system_id": "z6MkClient",
    "host_id": "host_" + "a" * 64,
    "workspace_binding": "b" * 64,
    "mapping_version": 1,
    "did_mail": "did:key:z6MkMail",
    "did_api": "did:key:z6MkApi",
    "agent_id": "agent",
    "did_anchor_id": "anchor-mail",
    "did_api_anchor_id": "anchor-api",
}


def run(binding):
    with tempfile.TemporaryDirectory() as d:
        path = Path(d) / "binding.json"
        path.write_text(json.dumps(binding), encoding="utf-8")
        return subprocess.run(
            [sys.executable, str(HELPER), str(path), "--quiet"],
            capture_output=True,
            text=True,
            check=False,
        )


class CheckBindingTest(unittest.TestCase):
    def test_complete_did_binding_passes(self):
        self.assertEqual(run(GOOD).returncode, 0)

    def test_missing_anchor_is_refused(self):
        value = dict(GOOD)
        del value["did_api_anchor_id"]
        r = run(value)
        self.assertEqual(r.returncode, 1)
        self.assertIn("did_api_anchor_id", r.stderr)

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

    def test_same_mail_and_api_did_is_refused(self):
        value = dict(GOOD, did_api=GOOD["did_mail"])
        r = run(value)
        self.assertEqual(r.returncode, 1)
        self.assertIn("must be distinct", r.stderr)

    def test_non_did_key_is_refused(self):
        value = dict(GOOD, did_mail="not-a-did")
        r = run(value)
        self.assertEqual(r.returncode, 1)
        self.assertIn("did:key", r.stderr)


if __name__ == "__main__":
    unittest.main()
