# -*- coding: utf-8 -*-
"""Email-thread identity and host-session mapping (contract §9.4-§9.7).

Why a module: the ONE rule every host adapter must apply is "same email thread ⇒ same
session, new email thread ⇒ new session". Hermes expresses a session by a platform
``chat_id``; DeerFlow expresses it by a ``thread_id``. Both derive from the same
``thread_root``, so the rule lives here, not in each adapter.

Thread root (parity: tssdk ``runtime/session-router.ts``):
    references[0] → in_reply_to → message_id

A reply carries ``References`` whose first entry is the thread's original Message-ID, so
"reply to the same thread" resolves to the same root even after many hops; a fresh mail
has neither and falls back to its own Message-ID.
"""
from __future__ import annotations

import hashlib
from typing import Any, Dict, Mapping, Optional

#: Prefix of the synthetic chat id Hermes sessions are keyed by ("aimail:<hash>").
CHAT_ID_PREFIX = "aimail:"


def _first_ref(value: Any) -> str:
    if isinstance(value, (list, tuple)):
        return str(value[0]).strip() if value else ""
    text = str(value or "").strip()
    if not text:
        return ""
    return text.split()[0].strip("<>").strip()


def _header(headers: Mapping[str, Any], *names: str) -> str:
    """Case-insensitive header read (hosts hand over lower-cased or original names)."""
    lowered = {str(k).lower(): v for k, v in (headers or {}).items()}
    for name in names:
        if name.lower() in lowered:
            value = lowered[name.lower()]
            if isinstance(value, (list, tuple)):
                value = value[0] if value else ""
            return str(value or "").strip()
    return ""


def thread_root(payload: Optional[Mapping[str, Any]] = None,
                headers: Optional[Mapping[str, Any]] = None) -> str:
    """Resolve the stable thread identity for one delivery.

    Both arguments are optional and equivalent in intent: the gateway's pull payload
    carries ``references``/``in_reply_to``/``message_id`` at the top level, while other
    hosts expose only raw ``headers``. Whichever is present wins, in the documented
    order, and an empty result means "no thread information" (⇒ a new thread).
    """
    payload = payload or {}
    headers = headers or {}
    refs = payload.get("references")
    first = _first_ref(refs)
    if not first:
        first = _first_ref(headers.get("references") or _header(headers, "references"))
    in_reply_to = str(payload.get("in_reply_to") or "").strip()
    if not in_reply_to:
        in_reply_to = _header(headers, "in-reply-to", "in_reply_to")
    message_id = str(payload.get("message_id") or "").strip()
    if not message_id:
        message_id = _header(headers, "message-id", "message_id")
    root = (first or in_reply_to or message_id).strip().strip("<>").strip()
    return root


def chat_id_for(root: str, anchor: str = "") -> str:
    """Deterministic Hermes ``chat_id`` for a thread root.

    The host keys sessions by ``chat_id``, so this value IS the session identity: the
    same thread root must always produce the same string across restarts and processes
    (no counter, no random suffix), must be short, and must contain nothing a host's
    session key cannot carry. A 12-hex digest of the root gives all three.
    """
    value = str(root or "").strip()
    # The anchor is part of the identity (contract §9.2: the edge key carries it). Empty anchor ⇒
    # the legacy id, so a thread created before anchors existed keeps its session after an upgrade.
    a = str(anchor or "").strip()
    seed = value + ("|" + a if a else "")
    digest = hashlib.sha256(seed.encode("utf-8")).hexdigest()[:12] if seed else "0" * 12
    return CHAT_ID_PREFIX + digest


def thread_id_for(gateway_system_id: str, address: str, root: str, anchor: str = "") -> str:
    """Deterministic DeerFlow ``thread_id`` (uuid5-shaped, contract §9.7).

    Scoped by GatewaySystemId + address so two mailboxes never collide, and by the thread
    root so replies land in the same thread.
    """
    import uuid

    seed = "%s|%s|%s" % (str(gateway_system_id or ""), str(address or "").lower(),
                         str(root or ""))
    # Anchor in the key (contract §9.2 I2): two anchors can never address the same host thread.
    # Empty anchor keeps the legacy id (upgrade continuity, see chat_id_for).
    a = str(anchor or "").strip()
    if a:
        seed += "|" + a
    return str(uuid.uuid5(uuid.NAMESPACE_URL, "aimail-thread:" + seed))


def route(meta: Optional[Mapping[str, Any]], workspace_path: str = "") -> Dict[str, Any]:
    """Follow-up vs new session decision (parity: tssdk ``routeThread``).

    Follow up only when a session is recorded for this thread AND it belongs to the same
    workspace; otherwise the delivery starts a new session in the binding's workspace
    (contract §9.6/§9.7).
    """
    meta = meta or {}
    session_id = str(meta.get("session_id") or "").strip()
    meta_ws = str(meta.get("workspace_path") or "").strip()
    want_ws = str(workspace_path or "").strip()
    if session_id and (not meta_ws or not want_ws or meta_ws == want_ws):
        return {"kind": "followup", "session_id": session_id}
    return {"kind": "new", "session_id": ""}


# ── per-thread anchor (contract §9.2 I2 / §16 C16) ──────────────────────────────────────────────
# tssdk records the anchor of every thread in the host meta (`workspace_path`) and abandons the edge
# (`anchor-moved`) when the binding's anchor changed. pysdk had no such record: the thread identity is
# a deterministic hash of (system, address, root) and the anchor lived only on the binding, so after a
# `move` — or, on hermes, an unbind from profile A followed by a bind to profile B — the SDK could
# neither refuse the old session nor say that it had. This is the same mechanism, one implementation.
#
# The record lives next to the thread store: {aimail_dir}/anchor/<xx>/<hash(root)>.json
#   { "root": ..., "anchor": ..., "workspace_path": ..., "session_id": ..., "updated_at": ... }

def anchor_of(email: str, workspace_path: str) -> str:
    """Contract §7.1 anchor identifier — ONE algorithm, shared with the gateway claim.

    ``sha256(lower(email) + "\\0" + anchor)``; empty when the host has no workspace (a host that
    cannot express an anchor has no second anchor to cross, so the caller keeps its legacy id).
    """
    import hashlib

    addr = str(email or "").strip().lower()
    ws = str(workspace_path or "").strip()
    if not addr or not ws:
        return ""
    return hashlib.sha256((addr + "\0" + ws).encode("utf-8")).hexdigest()


def _anchor_path(aimail_dir: Any, root: str) -> Any:
    import hashlib
    import os

    key = hashlib.sha256(str(root or "").encode("utf-8")).hexdigest()
    base = str(aimail_dir)
    return os.path.join(base, "anchor", key[:2], key + ".json")


def read_anchor(aimail_dir: Any, root: str) -> Dict[str, Any]:
    """The recorded edge for this thread root, or ``{}`` when nothing was recorded yet."""
    import json

    path = _anchor_path(aimail_dir, root)
    try:
        with open(path, encoding="utf-8") as fh:
            doc = json.load(fh)
        return doc if isinstance(doc, dict) else {}
    except Exception:  # noqa: BLE001 — a missing/corrupt record means "no edge", never a crash
        return {}


def write_anchor(aimail_dir: Any, root: str, session_id: str, anchor: str,
                 workspace_path: str = "") -> None:
    """Record (or refresh) which anchor this thread's session was created under."""
    import json
    import os
    from datetime import datetime

    path = _anchor_path(aimail_dir, root)
    try:
        os.makedirs(os.path.dirname(path), exist_ok=True)
        with open(path, "w", encoding="utf-8") as fh:
            json.dump({"root": str(root or ""), "anchor": str(anchor or ""),
                       "workspace_path": str(workspace_path or ""),
                       "session_id": str(session_id or ""),
                       "updated_at": datetime.now().isoformat()}, fh, ensure_ascii=False, indent=2)
    except Exception:  # noqa: BLE001 — bookkeeping must not break delivery
        pass


def resolve_session(*, aimail_dir: Any, root: str, current_anchor: str,
                    session_id_fn) -> Dict[str, Any]:
    """Which session may this delivery use, and was an edge abandoned?

    Returns ``{kind: new|followup|anchor-moved, session_id, moved_from, anchor}``:

    * no record              → ``new``; the caller's id is recorded under the current anchor.
    * record, same anchor    → ``followup`` with the RECORDED id (upgrade-safe: an id created before
                                anchors existed keeps working).
    * record, other anchor   → ``anchor-moved``: the edge is abandoned, a fresh id for the CURRENT
                                anchor is returned, and the old session is never touched again.
    * host without workspace → empty anchor: no second anchor exists, so the recorded id is reused
                                and nothing is ever reported as moved.
    """
    session_id_fn = session_id_fn or (lambda: "")
    rec = read_anchor(aimail_dir, root)
    prev = str(rec.get("anchor") or "").strip()
    prev_sid = str(rec.get("session_id") or "").strip()
    if not current_anchor:
        sid = prev_sid or session_id_fn()
        write_anchor(aimail_dir, root, sid, prev)
        return {"kind": "followup" if prev_sid else "new", "session_id": sid,
                "moved_from": "", "anchor": prev}
    if not prev or prev == current_anchor:
        sid = prev_sid if (prev == current_anchor and prev_sid) else session_id_fn()
        write_anchor(aimail_dir, root, sid, current_anchor)
        return {"kind": "followup" if (prev == current_anchor and prev_sid) else "new",
                "session_id": sid, "moved_from": "", "anchor": current_anchor}
    sid = session_id_fn()
    write_anchor(aimail_dir, root, sid, current_anchor)
    return {"kind": "anchor-moved", "session_id": sid, "moved_from": prev,
            "anchor": current_anchor}
