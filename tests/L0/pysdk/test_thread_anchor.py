"""Per-thread anchor (contract §9.2 I2 / §16 C16) — one mechanism for both py hosts.

tssdk records the anchor of every thread and abandons the edge (`anchor-moved`) when the binding's
anchor changed. pysdk had none of that: the thread id was a hash of (system, address, root) and the
anchor lived only on the binding, so after a `move` — or on hermes, an unbind from profile A followed
by a bind to profile B — the SDK could neither refuse the old session nor say that it had.

These tests pin the four decisions the runtimes depend on:
  * no record           → new session, recorded under the current anchor (upgrade-safe);
  * same anchor         → reuse the RECORDED id (a pre-anchor id keeps working after an upgrade);
  * another anchor      → abandon the edge, brand-new id, `moved_from` reported;
  * no workspace        → empty anchor, legacy id (a host that cannot express an anchor cannot cross).
"""
from __future__ import annotations

import sys
from pathlib import Path

REPO = Path(__file__).resolve().parents[3]
sys.path.insert(0, str(REPO / "python/aimail"))

from v2 import thread  # noqa: E402


def test_anchor_of_is_sha256_of_email_nul_workspace():
    import hashlib

    want = hashlib.sha256(b"a@b.test\x00/work/ws").hexdigest()
    assert thread.anchor_of("A@B.test", "/work/ws") == want
    # No workspace (or no address) ⇒ no anchor: the host cannot express one.
    assert thread.anchor_of("a@b.test", "") == ""
    assert thread.anchor_of("", "/work/ws") == ""


def test_first_delivery_records_the_edge(tmp_path):
    res = thread.resolve_session(aimail_dir=tmp_path, root="r1", current_anchor="A",
                                 session_id_fn=lambda: "sid-A")
    assert res["kind"] == "new" and res["session_id"] == "sid-A" and res["moved_from"] == ""
    assert thread.read_anchor(tmp_path, "r1")["anchor"] == "A"


def test_same_anchor_reuses_the_recorded_session(tmp_path):
    thread.resolve_session(aimail_dir=tmp_path, root="r1", current_anchor="A",
                           session_id_fn=lambda: "sid-A")
    res = thread.resolve_session(aimail_dir=tmp_path, root="r1", current_anchor="A",
                                 session_id_fn=lambda: "sid-NEW")
    assert res["kind"] == "followup" and res["session_id"] == "sid-A"


def test_other_anchor_abandons_the_edge_and_reports_it(tmp_path):
    thread.resolve_session(aimail_dir=tmp_path, root="r1", current_anchor="A",
                           session_id_fn=lambda: "sid-A")
    res = thread.resolve_session(aimail_dir=tmp_path, root="r1", current_anchor="B",
                                 session_id_fn=lambda: "sid-B")
    assert res["kind"] == "anchor-moved"
    assert res["session_id"] == "sid-B" and res["moved_from"] == "A"
    # The record now names B: the abandoned edge must never be used again.
    assert thread.read_anchor(tmp_path, "r1")["anchor"] == "B"


def test_host_without_workspace_keeps_the_legacy_id(tmp_path):
    res = thread.resolve_session(aimail_dir=tmp_path, root="r1", current_anchor="",
                                 session_id_fn=lambda: thread.chat_id_for("r1"))
    assert res["kind"] == "new" and res["session_id"] == thread.chat_id_for("r1")
    res2 = thread.resolve_session(aimail_dir=tmp_path, root="r1", current_anchor="",
                                  session_id_fn=lambda: "other")
    assert res2["session_id"] == res["session_id"]


def test_anchor_changes_the_identity_both_hosts_use():
    # DeerFlow: thread_id; hermes: chat_id. Same rule for both (contract §9.2 "the key carries it").
    assert thread.thread_id_for("s", "a@b", "root") != thread.thread_id_for("s", "a@b", "root", "A")
    assert thread.chat_id_for("root") != thread.chat_id_for("root", "A")
    # Empty anchor ⇒ the legacy value, so an upgrade does not rename every existing session.
    assert thread.thread_id_for("s", "a@b", "root", "") == thread.thread_id_for("s", "a@b", "root")
    assert thread.chat_id_for("root", "") == thread.chat_id_for("root")


def test_corrupt_record_is_treated_as_no_edge(tmp_path):
    path = thread._anchor_path(tmp_path, "r1")  # noqa: SLF001 - the layout is part of the contract
    Path(path).parent.mkdir(parents=True, exist_ok=True)
    Path(path).write_text("{not json", encoding="utf-8")
    res = thread.resolve_session(aimail_dir=tmp_path, root="r1", current_anchor="A",
                                 session_id_fn=lambda: "sid-A")
    assert res["kind"] == "new" and res["session_id"] == "sid-A"
