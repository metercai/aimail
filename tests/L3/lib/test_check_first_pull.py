#!/usr/bin/env python3
"""Unit tests for the L3 first-pull welcome-gate helper."""
from __future__ import annotations

import sqlite3
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

HELPER = Path(__file__).with_name("check_first_pull.py")
ADDR = "l3@test.local"


def make_db(path: Path, *, state="active", welcome_state="pending", welcome_ready=0) -> None:
    con = sqlite3.connect(path)
    con.execute(
        "CREATE TABLE address_workspace_binding ("
        "email_address TEXT PRIMARY KEY, holder_host_id TEXT, workspace_binding TEXT, "
        "mapping_version INTEGER, state TEXT, welcome_state TEXT, welcome_ready INTEGER)"
    )
    con.execute(
        "INSERT INTO address_workspace_binding VALUES (?,?,?,?,?,?,?)",
        (ADDR, "did:key:z6MkrFPxiAh899gsyv9BrVvTXgnYxWX2sPy1nGG8Bipi6mU9", "b" * 64, 1, state, welcome_state, welcome_ready),
    )
    con.commit()
    con.close()


def run(db: Path, timeout: float = 0.2):
    return subprocess.run(
        [sys.executable, str(HELPER), "--db", str(db), "--address", ADDR, "--timeout", str(timeout)],
        capture_output=True,
        text=True,
        check=False,
    )


class CheckFirstPullTest(unittest.TestCase):
    def test_ready_pending_passes(self):
        with tempfile.TemporaryDirectory() as d:
            db = Path(d) / "gateway.db"
            make_db(db, welcome_ready=1)
            r = run(db)
            self.assertEqual(r.returncode, 0, r.stderr)
            self.assertIn("welcome_ready=1", r.stdout)

    def test_not_ready_times_out_with_first_pull_diagnosis(self):
        with tempfile.TemporaryDirectory() as d:
            db = Path(d) / "gateway.db"
            make_db(db)
            r = run(db)
            self.assertEqual(r.returncode, 1)
            self.assertIn("claim-bearing pull", r.stderr)

    def test_unbound_is_refused(self):
        with tempfile.TemporaryDirectory() as d:
            db = Path(d) / "gateway.db"
            make_db(db, state="unbound", welcome_ready=1)
            r = run(db)
            self.assertEqual(r.returncode, 1)
            self.assertIn("binding is 'unbound'", r.stderr)

    def test_ready_but_welcome_none_is_refused(self):
        with tempfile.TemporaryDirectory() as d:
            db = Path(d) / "gateway.db"
            make_db(db, welcome_state="none", welcome_ready=1)
            r = run(db)
            self.assertEqual(r.returncode, 1)
            self.assertIn("welcome_state", r.stderr)

    def test_missing_row_is_refused(self):
        with tempfile.TemporaryDirectory() as d:
            db = Path(d) / "gateway.db"
            con = sqlite3.connect(db)
            con.execute(
                "CREATE TABLE address_workspace_binding ("
                "email_address TEXT PRIMARY KEY, holder_host_id TEXT, workspace_binding TEXT, "
                "mapping_version INTEGER, state TEXT, welcome_state TEXT, welcome_ready INTEGER)"
            )
            con.commit()
            con.close()
            r = run(db)
            self.assertEqual(r.returncode, 1)
            self.assertIn("no successful claim-bearing pull", r.stderr)


if __name__ == "__main__":
    unittest.main()
