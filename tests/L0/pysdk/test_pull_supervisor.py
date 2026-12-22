# -*- coding: utf-8 -*-
"""The shared pull lifecycle: registry, supervisor loop, and per-group idempotency.

The kernel tests cover the pull semantics; these pin the Python boundary — one process-wide
registry, "start new / stop removed / keep live", and the host loop's verdict mapping (the
same contract ``start_polling`` had before the lifecycle moved into the supervisor).
"""
from __future__ import annotations

import json
import threading

import pytest

from aimail.com import _ffi
from aimail.com import pull_supervisor as supervisor
from aimail.com import system_pull


@pytest.fixture(autouse=True)
def clean_process_registry():
    supervisor.reset_for_tests()
    system_pull.reset_for_tests()
    yield
    system_pull.reset_for_tests()
    supervisor.reset_for_tests()


def config(base_url="http://127.0.0.1:9", asid="z6MkgQB86vLpropjvzbjDknebJTW76GWSXWqCDLqthYfy1Lf"):
    return json.dumps({
        "base_url": base_url,
        "identity": "a@test.local",
        "agent_system_id": asid,
        "mode": "poll",
        "interval_ms": 50,
        "timeout_ms": 1_000,
    })


# ── the native registry ────────────────────────────────────────────────────────

def test_registry_configure_starts_keeps_and_stops_groups():
    registry = _ffi.PullRegistry()
    two = [
        {"key": "z6MknkEkbprALm5B7pnanmgN2ZTZK3kD3DB6bPFn7X8qXhUJ|http://gw1", "config": config("http://gw1", "z6MknkEkbprALm5B7pnanmgN2ZTZK3kD3DB6bPFn7X8qXhUJ")},
        {"key": "z6MknkEkbprALm5B7pnanmgN2ZTZK3kD3DB6bPFn7X8qXhUJ|http://gw2", "config": config("http://gw2", "z6MknkEkbprALm5B7pnanmgN2ZTZK3kD3DB6bPFn7X8qXhUJ")},
    ]
    first = json.loads(registry.configure(json.dumps(two)))
    assert first["started"] == ["z6MknkEkbprALm5B7pnanmgN2ZTZK3kD3DB6bPFn7X8qXhUJ|http://gw1", "z6MknkEkbprALm5B7pnanmgN2ZTZK3kD3DB6bPFn7X8qXhUJ|http://gw2"]
    assert first["stopped"] == [] and first["kept"] == []

    # Same desired set: nothing is recreated, so the live service (and its stream) survives.
    second = json.loads(registry.configure(json.dumps(two)))
    assert second["started"] == [] and second["stopped"] == []
    assert second["kept"] == ["z6MknkEkbprALm5B7pnanmgN2ZTZK3kD3DB6bPFn7X8qXhUJ|http://gw1", "z6MknkEkbprALm5B7pnanmgN2ZTZK3kD3DB6bPFn7X8qXhUJ|http://gw2"]

    # One key removed: only that one stops; the other is kept.
    third = json.loads(registry.configure(json.dumps(two[:1])))
    assert third["stopped"] == ["z6MknkEkbprALm5B7pnanmgN2ZTZK3kD3DB6bPFn7X8qXhUJ|http://gw2"] and third["kept"] == ["z6MknkEkbprALm5B7pnanmgN2ZTZK3kD3DB6bPFn7X8qXhUJ|http://gw1"]
    assert registry.keys() == ["z6MknkEkbprALm5B7pnanmgN2ZTZK3kD3DB6bPFn7X8qXhUJ|http://gw1"]

    # A removed key that comes back is a fresh service; stop() forgets, so a re-arm works.
    registry.stop("z6MknkEkbprALm5B7pnanmgN2ZTZK3kD3DB6bPFn7X8qXhUJ|http://gw1")
    assert registry.keys() == []
    fourth = json.loads(registry.configure(json.dumps(two[:1])))
    assert fourth["started"] == ["z6MknkEkbprALm5B7pnanmgN2ZTZK3kD3DB6bPFn7X8qXhUJ|http://gw1"]


def test_registry_unknown_key_is_a_nonfatal_stop_step():
    registry = _ffi.PullRegistry()
    step = json.loads(registry.advance("missing|http://gw"))
    assert step == {"step": "stop", "reason": "unknown-group", "fatal": False}
    assert json.loads(registry.stats("missing|http://gw"))["acked"] == 0
    with pytest.raises(Exception):
        registry.feed("missing|http://gw", json.dumps({"status": "accepted"}))
    registry.stop("missing|http://gw")  # no-op, no panic


# ── the supervisor over the registry ───────────────────────────────────────────

def test_configure_groups_reports_the_same_lifecycle():
    key = supervisor.group_key("z6MknkEkbprALm5B7pnanmgN2ZTZK3kD3DB6bPFn7X8qXhUJ", "http://gw1")
    first = supervisor.configure_groups([{"key": key, "config": config("http://gw1", "z6MknkEkbprALm5B7pnanmgN2ZTZK3kD3DB6bPFn7X8qXhUJ")}])
    assert first["started"] == [key] and first["stopped"] == []
    again = supervisor.configure_groups([{"key": key, "config": config("http://gw1", "z6MknkEkbprALm5B7pnanmgN2ZTZK3kD3DB6bPFn7X8qXhUJ")}])
    assert again["kept"] == [key] and again["started"] == []
    removed = supervisor.configure_groups([])
    assert removed["stopped"] == [key]
    assert supervisor.stats_group(key)["acked"] == 0


def test_ensure_group_is_additive_and_never_stops_another_live_group():
    """`configure` is a full-set diff; the incremental arm must send the union.

    Sending only the new key made `PullRegistry` stop every other group — the exact
    "reconcile closed the live stream" defect this lifecycle exists to remove.
    """
    first = supervisor.group_key("z6MknkEkbprALm5B7pnanmgN2ZTZK3kD3DB6bPFn7X8qXhUJ", "http://gw1")
    second = supervisor.group_key("z6MknkEkbprALm5B7pnanmgN2ZTZK3kD3DB6bPFn7X8qXhUJ", "http://gw2")
    assert supervisor.ensure_group(first, config("http://gw1", "z6MknkEkbprALm5B7pnanmgN2ZTZK3kD3DB6bPFn7X8qXhUJ")) is True
    assert supervisor.ensure_group(second, config("http://gw2", "z6MknkEkbprALm5B7pnanmgN2ZTZK3kD3DB6bPFn7X8qXhUJ")) is True
    assert supervisor.ensure_group(first, config("http://gw1", "z6MknkEkbprALm5B7pnanmgN2ZTZK3kD3DB6bPFn7X8qXhUJ")) is False
    assert set(supervisor._registry().keys()) == {first, second}


def test_drive_group_maps_verdicts_like_the_old_loop(monkeypatch):
    """The fallback path exists for old builds; drive it with a scripted service."""
    steps = [
        {"step": "deliver", "delivery_id": 1, "email": "a@t", "session_id": "s1",
         "payload": {"message_id": "m1", "my_aimail_addr": "a@t"}},
        {"step": "deliver", "delivery_id": 2, "email": "a@t", "session_id": "s2",
         "payload": {"message_id": "m2"}},
        {"step": "deliver", "delivery_id": 3, "email": "a@t", "session_id": "s3",
         "payload": {"message_id": "m3"}},
        {"step": "stop", "reason": "auth-fatal", "fatal": True},
    ]

    class FakeService:
        def __init__(self):
            self.fed = []

        def advance(self):
            return json.dumps(steps.pop(0))

        def feed(self, text):
            self.fed.append(json.loads(text))

        def stop(self):
            pass

        def stats(self):
            # The kernel's own counters: `feed` is what moves `skipped`/`acked`.
            return json.dumps({
                "delivered": sum(1 for v in self.fed if v["status"] == "accepted"),
                "acked": sum(1 for v in self.fed if v["status"] == "accepted"),
                "skipped": sum(1 for v in self.fed if v["status"] == "skipped"),
                "failed": 0, "intercepted": 0, "round_errors": 0,
            })

    service = FakeService()
    # `_ffi` exposes PullRegistry as None on a build that predates it; that is the fallback seam.
    monkeypatch.setattr(supervisor._ffi, "PullRegistry", None)
    monkeypatch.setattr(supervisor, "_REGISTRY", None)
    monkeypatch.setattr(supervisor, "_new_service", lambda _config: service)

    key = supervisor.group_key("z6MknkEkbprALm5B7pnanmgN2ZTZK3kD3DB6bPFn7X8qXhUJ", "http://gw1")
    assert supervisor.configure_groups([{"key": key, "config": config()}])["started"] == [key]

    seen = []

    def on_email(mail):
        seen.append(mail["id"])
        if mail["id"] == 2:
            return {"status": "skip", "reason": "paused"}
        if mail["id"] == 3:
            raise RuntimeError("host said no")
        return None

    stats = supervisor.drive_group(key, on_email, max_rounds=8)
    assert seen == [1, 2, 3]
    assert stats["pulled"] == 1
    assert stats["skipped"] == 1
    assert stats["errors"] == 1
    assert stats["fatal"] == "auth-fatal"
    assert [v["status"] for v in service.fed] == ["accepted", "skipped", "failed"]


def test_stop_removed_keeps_an_unchanged_handle():
    class Handle:
        def __init__(self, key):
            self.key = key
            self.stopped = False

        def stop(self):
            self.stopped = True

    kept, gone = Handle("a|g1"), Handle("a|g2")
    system_pull.stop_removed([kept, gone], [kept])
    assert kept.stopped is False
    assert gone.stopped is True


# ── start_system_pull is idempotent per group ─────────────────────────────────

class _BlockingClient:
    def __init__(self):
        self.calls = 0

    def start_polling(self, on_email, interval=30.0, limit=20, stop_event=None, mode=None):
        self.calls += 1
        while stop_event is not None and not stop_event.is_set():
            stop_event.wait(0.01)
        return {"pulled": 0, "acked": 0, "errors": 0}


def test_start_system_pull_returns_the_live_handle_for_the_same_group():
    client = _BlockingClient()
    kwargs = dict(
        agent_system_id="z6Mkw5givhsgoxxqMvp8AJdhKkP2WpdkM5uNWnEaM3qBaVZa", gateway_url="http://gw-live",
        representative_email="a@test.local", members=[],
        on_email=lambda cfg, mail: None, client=client, log=lambda line: None,
    )
    first = system_pull.start_system_pull(**kwargs)
    second = system_pull.start_system_pull(**kwargs)
    try:
        assert first is second
        assert client.calls == 1, "the second arm must not open a second loop"
        assert first.alive() is True
    finally:
        first.stop()
        first.join(2)
    assert not first.alive()


def test_start_system_pull_still_requires_ids():
    with pytest.raises(ValueError):
        system_pull.start_system_pull(
            agent_system_id="", gateway_url="http://gw",
            representative_email="a@test.local", members=[], on_email=lambda c, m: None)
