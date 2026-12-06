"""The same six vectors as `tssdk/.../test/core/mapping.test.ts`: two SDKs, one decision."""
import pathlib
import sys

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parents[3] / "python"))

from aimail.com.v2.mapping import decide_mapping  # noqa: E402


class Hooks:
    def __init__(self, use_session=None, can_create=False, new=None, last=None):
        self._use = use_session or (lambda _id: {"ok": False, "reason": "session-gone"})
        self._can = can_create
        self._new = new or (lambda: {"ok": False, "reason": "create-unsupported"})
        self._last = last or (lambda: {"ok": False, "reason": "none"})

    def use_session(self, session_id):
        return self._use(session_id)

    def can_create_session(self):
        return self._can

    def use_new_session(self):
        return self._new()

    def use_last_session(self):
        return self._last()


def facts(**over):
    base = {
        "address": "a@test.local",
        "thread_root": "root-1",
        "parent_ids": [],
        "recorded_session_id": "",
        "recorded_anchor": "",
        "current_anchor": "anchor-1",
        "abandoned_edge": "",
    }
    base.update(over)
    return base


def test_a_direct_reply_returns_to_the_session_that_sent_the_parent():
    m = decide_mapping(
        facts(parent_ids=["<m1>", "<m0>"]),
        lambda pid: "s-owner" if pid == "<m1>" else "",
        Hooks(use_session=lambda i: {"ok": i == "s-owner", "session_id": i}),
    )
    assert (m["ok"], m["session_id"], m["reason"]) == (True, "s-owner", "direct")


def test_a_thread_stays_in_its_recorded_session_while_the_anchor_holds():
    m = decide_mapping(
        facts(recorded_session_id="s-1", recorded_anchor="anchor-1"),
        lambda _p: "",
        Hooks(use_session=lambda i: {"ok": True, "session_id": i}),
    )
    assert (m["ok"], m["session_id"], m["reason"]) == (True, "s-1", "followup")


def test_a_session_recorded_under_another_anchor_is_never_reused():
    m = decide_mapping(
        facts(recorded_session_id="s-old", recorded_anchor="anchor-0", abandoned_edge="direct"),
        lambda _p: "",
        Hooks(can_create=True, new=lambda: {"ok": True, "session_id": "s-new"}),
    )
    assert (m["session_id"], m["reason"], m["abandoned_edge"]) == ("s-new", "anchor-moved", "direct")
    assert any(a.startswith("anchor-moved:") for a in m["attempts"])


def test_falls_back_to_the_last_usable_session_when_none_can_be_created():
    m = decide_mapping(
        facts(recorded_session_id="s-gone"),
        lambda _p: "",
        Hooks(can_create=False, last=lambda: {"ok": True, "session_id": "s-last"}),
    )
    assert (m["session_id"], m["reason"]) == ("s-last", "last-fallback")


def test_terminates_with_every_attempt_kept_as_evidence():
    m = decide_mapping(facts(recorded_session_id="s-gone"), lambda _p: "", Hooks())
    assert m["ok"] is False and m["reason"] == "no-session-reachable"
    assert m["attempts"] == ["followup:s-gone:session-gone", "new:unsupported", "last:none"]


def test_a_direct_reply_outranks_an_anchor_change():
    m = decide_mapping(
        facts(parent_ids=["<m1>"], recorded_anchor="anchor-0"),
        lambda _p: "s-owner",
        Hooks(use_session=lambda i: {"ok": True, "session_id": i}),
    )
    assert (m["ok"], m["reason"]) == (True, "direct")
