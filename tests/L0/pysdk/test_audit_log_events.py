"""Audit-log contract for the Python SDK (docs/qa/LOG-AUDIT-2026-11-29.md).

Mirror of the TS `test/core/audit-log.test.ts`: the ledger is the surface a test or an operator
judges the SDK from, so the events that used to be invisible there — dispatch, ack, stream, anchor —
are pinned here, together with the AIMAIL_LOG_LEVEL switch that gates only the human lines.
"""
from __future__ import annotations

import json
import os
import sys
from pathlib import Path
from types import SimpleNamespace

import pytest

REPO = Path(__file__).resolve().parents[3]
sys.path.insert(0, str(REPO / "python/aimail"))

os.environ.setdefault("AIMAIL_HOME", "")


@pytest.fixture()
def home(tmp_path, monkeypatch):
    monkeypatch.setenv("AIMAIL_HOME", str(tmp_path))
    # The binding module resolves the system dir from the address; keep the layout flat for the test.
    (tmp_path / "systems" / "_unassigned").mkdir(parents=True, exist_ok=True)
    return tmp_path


def _ledger(home: Path, email: str) -> list[dict]:
    import aimail_base as abm

    path = Path(abm.aimail_log_path(email))
    if not path.exists():
        return []
    return [json.loads(line) for line in path.read_text(encoding="utf-8").splitlines() if line.strip()]


def test_log_event_writes_a_timestamped_ledger_line(home):
    from v2 import events

    events.log_event("agent@test.local", "ack", ids=2, acked=2, transport="poll-or-stream")
    events.log_event("agent@test.local", "stream", streams=1, bindings=1, transport="sse")

    lines = _ledger(home, "agent@test.local")
    assert [l["event"] for l in lines] == ["ack", "stream"]
    assert all("ts" in l for l in lines)
    assert lines[0]["ids"] == 2 and lines[0]["acked"] == 2


def test_ledger_is_written_regardless_of_log_level(home, monkeypatch):
    from v2 import events

    monkeypatch.setenv("AIMAIL_LOG_LEVEL", "error")
    events.log_event("a@test.local", "dispatch", status="delivered", id=7)
    assert len(_ledger(home, "a@test.local")) == 1


def test_host_log_is_gated(monkeypatch, capsys):
    from v2 import events

    monkeypatch.setenv("AIMAIL_LOG_LEVEL", "info")
    events.host_log("debug", "per-poll detail")
    events.host_log("info", "stream start")
    monkeypatch.setenv("AIMAIL_LOG_LEVEL", "debug")
    events.host_log("debug", "per-poll detail")

    err = capsys.readouterr().err
    assert err.count("[aimail-pull]") == 2
    assert "stream start" in err
    assert "per-poll detail" in err


def test_level_defaults_and_rejects_unknown(monkeypatch):
    from v2 import events

    monkeypatch.delenv("AIMAIL_LOG_LEVEL", raising=False)
    assert events.log_level() == "info"
    monkeypatch.setenv("AIMAIL_LOG_LEVEL", "chatty")
    assert events.log_level() == "info"


def test_delivery_path_writes_dispatch_and_ack(home):
    """The delivery loop is where 'the mail reached the host' becomes true — both events land here."""
    import aimail_tools as tools

    stub = SimpleNamespace(pull_ack=lambda ids: {"success": True, "acked": len(ids)})
    batches = [{"body": {"subject": "hi"}, "deliveries": [{"id": 11, "email": "agent@test.local"}]}]
    stats = {"pulled": 0, "acked": 0, "errors": 0}

    tools._GatewayClient._deliver_batches(stub, batches, lambda mail: {"status": "accepted"}, set(), stats)

    lines = _ledger(home, "agent@test.local")
    events = [l["event"] for l in lines]
    assert "dispatch" in events and "ack" in events
    ack = next(l for l in lines if l["event"] == "ack")
    assert ack["ids"] == 1 and ack["acked"] == 1
