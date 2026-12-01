"""Audit events for the Python SDK (mirror of the TS ``core/log.ts`` surface).

Why this module exists
----------------------
The ledger ``{AIMAIL_HOME}/systems/<sid>/<addr>/agentmail.log`` is the surface a test or an operator
judges the SDK from: the L2/L3 fixtures used to poll the gateway database or grep the host's stderr
to answer "was the stream armed", "was the mail acked", "which anchor was claimed", and both of
those miss the window when the event is fast (see docs/qa/LOG-AUDIT-2026-11-29.md).

Two surfaces, one rule:

* :func:`log_event` always writes the ledger — it is the audit trail, never gated by level;
* :func:`host_log` writes the human line to stderr and *is* gated by ``AIMAIL_LOG_LEVEL``
  (``debug`` / ``info`` (default) / ``warn`` / ``error``). Tests set ``debug``.
"""

from __future__ import annotations

import json
import os
import sys
from datetime import datetime
from typing import Any

_LEVELS = {"debug": 10, "info": 20, "warn": 30, "error": 40}


def log_level() -> str:
    """``AIMAIL_LOG_LEVEL`` (default ``info``); unknown values fall back to ``info``."""
    raw = str(os.environ.get("AIMAIL_LOG_LEVEL", "info")).strip().lower()
    return raw if raw in _LEVELS else "info"


def level_allows(level: str) -> bool:
    return _LEVELS.get(level, _LEVELS["info"]) >= _LEVELS[log_level()]


def host_log(level: str, msg: str) -> None:
    """Human line on stderr, gated by ``AIMAIL_LOG_LEVEL``. Prefix stays ``[aimail-pull]``."""
    if not level_allows(level):
        return
    print(f"[aimail-pull] {msg}", file=sys.stderr)


def log_dispatch(
    email: str,
    *,
    status: str,
    reason: str,
    thread_root: str,
    session_id: str,
    to: str,
    detail: str = "",
) -> None:
    """Record one dispatch outcome — the pysdk twin of the TS ``logAimailDispatch``.

    Why this exists: C17 says a downgrade must be *recorded* (``session-gone``) and C16 says an
    abandoned anchor must be *recorded* (``anchor-moved``). The TS SDK writes those on its dispatch
    line; the Python SDK wrote nothing, so on hermes/deerflow the two obligations were unobservable
    — not because the hosts lacked the capability, but because the SDK never wrote the record
    (measured 2026-12-01: `meta/` absent, no `event: dispatch` line anywhere).

    ``thread_root`` rides along because a lineage claim ("the reply stayed in its thread") can only
    be judged against the root the product itself recorded.
    """
    log_event(
        email,
        "dispatch",
        status=status,
        reason=reason,
        threadRoot=thread_root,
        sessionId=session_id,
        to=to,
        detail=detail,
    )


def log_event(email: str, event: str, **fields: Any) -> None:
    """Append one structured event to the per-address ledger (never gated).

    Best-effort by contract: a ledger write failure must never break delivery, exactly like the
    TS ``appendLog``.
    """
    addr = str(email or "").strip()
    if not addr:
        return
    try:
        import aimail_base as _abm  # local import: aimail_tools imports this module

        entry = json.dumps(
            {"ts": datetime.now().isoformat(), "event": event, **fields},
            ensure_ascii=False,
        )
        _abm.append_private(_abm.aimail_log_path(addr), entry + "\n")
    except Exception:  # noqa: BLE001 — the ledger is evidence, not a delivery gate
        pass
