"""anchor — the ANCHOR IDENTIFIER that travels to the gateway.

The anchor itself is an agent-side concept (dsh: workspace path, pi: cwd, openclaw: agent
workspace), so the gateway never learns it: what travels is ``sha256(lower(email) + NUL + anchor)``.
The client registers that token at activation (``anchor_id``) and presents it on every pull
(``X-Aimail-Anchor``); the gateway compares it with what it stored, so re-pointing a mailbox locally
produces a different token and the pull is refused before any mail is handed out.

There is deliberately NOTHING local beyond the hash: an earlier revision also kept an ``anchor.json``
ledger next to the binding and judged it at arming. That was dropped (2026-11-25) — both files live in
the user's home, so a user editing both consistently defeats it, and the gateway's witness makes it
redundant. The gateway is the only party that can say "this address is bound to that anchor".

A new host type needs no gateway change: only its own anchor string.
"""
from __future__ import annotations

# ── the gateway-facing identifier ────────────────────────────────────────────
#
# The anchor is an AGENT-side concept (dsh: workspace path, pi: cwd, openclaw: agent workspace), so
# the gateway never learns it. What travels is an opaque token: sha256(lower(email) + NUL + anchor).
# It is registered at activation and presented on every pull; the gateway compares it with what it
# stored, so re-pointing a mailbox locally produces a different token and the pull is refused before
# any mail is handed out. A new host type needs no gateway change — only its own anchor string.
#
# The NUL separator is deliberate: without it ("ab" + "c") and ("a" + "bc") would collide.

ANCHOR_HEADER = "X-Aimail-Anchor"

try:  # package context
    from aimail.com import _ffi as _ffi
except ImportError:  # checkout context (`python/aimail` on sys.path)
    from aimail.com import _ffi as _ffi


# S7-L1: the anchor identifier is the kernel's (`aimail-ident::anchor_id`). The name stays so the
# adapter call sites do not change; the implementation does not live here any more — `hashlib` is gone
# from this module, which is what the carrier gate's `hmac-sign`/ident rules check.
#
# `anchor_header` stays a one-line adapter because the Python callers pass binding *dicts* while the
# kernel takes `(email, workspace_path)` pairs: that mapping is boundary glue, not contract logic.
def _anchor_pairs(bindings):
    for entry in bindings or []:
        entry = entry or {}
        yield (str(entry.get("email") or ""), str(entry.get("workspace_path") or ""))


anchor_id = _ffi.anchor_id
anchor_header = lambda bindings: _ffi.anchor_header(list(_anchor_pairs(bindings)))  # noqa: E731
