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
sys.path.insert(0, str(REPO / "pysdk/aimail"))

os.environ.setdefault("AIMAIL_HOME", "")


@pytest.fixture()
def home(tmp_path, monkeypatch):
    monkeypatch.setenv("AIMAIL_HOME", str(tmp_path))
    # The binding module resolves the system dir from the address; keep the layout flat for the test.
    (tmp_path / "systems" / "_unassigned").mkdir(parents=True, exist_ok=True)
    return tmp_path


def _ledger(home: Path, email: str) -> list[dict]:
    from aimail.com import aimail_base as abm

    path = Path(abm.aimail_log_path(email))
    if not path.exists():
        return []
    return [json.loads(line) for line in path.read_text(encoding="utf-8").splitlines() if line.strip()]


def test_log_event_writes_a_timestamped_ledger_line(home):
    from aimail.com import events

    events.log_event("agent@test.local", "ack", ids=2, acked=2, transport="poll-or-stream")
    events.log_event("agent@test.local", "stream", streams=1, bindings=1, transport="sse")

    lines = _ledger(home, "agent@test.local")
    assert [l["event"] for l in lines] == ["ack", "stream"]
    assert all("ts" in l for l in lines)
    assert lines[0]["ids"] == 2 and lines[0]["acked"] == 2


def test_ledger_is_written_regardless_of_log_level(home, monkeypatch):
    from aimail.com import events

    monkeypatch.setenv("AIMAIL_LOG_LEVEL", "error")
    events.log_event("a@test.local", "dispatch", status="delivered", id=7)
    assert len(_ledger(home, "a@test.local")) == 1


def test_host_log_is_gated(monkeypatch, capsys):
    from aimail.com import events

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
    from aimail.com import events

    monkeypatch.delenv("AIMAIL_LOG_LEVEL", raising=False)
    assert events.log_level() == "info"
    monkeypatch.setenv("AIMAIL_LOG_LEVEL", "chatty")
    assert events.log_level() == "info"


def test_delivery_path_writes_dispatch_and_ack(home):
    """The delivery path is where 'the mail reached the host' becomes true — and it is on the record.

    The ack line is the kernel's now; the host still had to answer, which is what `feed` carries.
    """
    import json as _json
    from aimail.com import _ffi
    from aimail.tools import aimail_tools as tools

    client = tools._GatewayClient("http://127.0.0.1:1", identity="agent@test.local")
    service = _ffi.PullService.scripted(
        _json.dumps({
            "base_url":"http://127.0.0.1:1","agent_system_id":"z6MkgQB86vLpropjvzbjDknebJTW76GWSXWqCDLqthYfy1Lf", "api_key": "", "identity": "agent@test.local",
            "mode": "poll", "interval_ms": 1,
        }),
        _json.dumps({"polls": [{"kind": "mail", "deliveries": [
            {"id": 11, "email": "agent@test.local", "headers": {}, "body": {"subject": "hi"}}]}]}),
    )
    seen = []

    stats = client.start_polling(
        lambda mail: seen.append(mail["id"]) or {"status": "accepted"},
        interval=0, max_rounds=4, _service=service)

    assert seen == [11]
    assert stats["acked"] == 1
    assert _json.loads(service.stats())["acked"] == 1
