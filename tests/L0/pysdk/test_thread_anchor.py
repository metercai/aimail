"""The per-thread anchor (contract §9.2 I2 / §16 C16).

What is left on this side is the *anchor hash* — the identity both py hosts compare against. The
decision that used it (`resolve_session`: new / follow-up / abandoned) moved into the kernel
(`aimail-route` + `aimail-store::thread_ledger`), so its four cases are pinned there, not here.
"""
from __future__ import annotations

import sys
from pathlib import Path

REPO = Path(__file__).resolve().parents[3]
sys.path.insert(0, str(REPO / "python/aimail"))

from aimail.com.v2 import thread  # noqa: E402


def test_anchor_of_is_sha256_of_email_nul_workspace():
    import hashlib

    want = hashlib.sha256(b"a@b.test\x00/work/ws").hexdigest()
    assert thread.anchor_of("A@B.test", "/work/ws") == want
    # No workspace (or no address) ⇒ no anchor: the host cannot express one.
    assert thread.anchor_of("a@b.test", "") == ""
    assert thread.anchor_of("", "/work/ws") == ""
