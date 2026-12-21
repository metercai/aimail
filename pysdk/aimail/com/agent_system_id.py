# -*- coding: utf-8 -*-
"""Stable Client Host identity for one Agent instance.

The Host home is the host adapter's profile home (for example Hermes' profile home or
DeerFlow's instance home). The kernel derives the stable HostID (``host_`` + 64 hex) from the
canonical Host home and the did-sdk machine fingerprint and stores the did-sdk SelfIdentity
under ``AIMAIL_HOME/hosts/<HostID>/``. The current HostDID is the client key carried in
protocol fields such as ``agent_system_id`` and ``X-Aimail-Client-Id``.
"""
from __future__ import annotations

import json
import os
from typing import Callable, Optional

ENV_AGENT_HOME = "AIMAIL_AGENT_HOME"

try:  # package context
    from aimail.com import _ffi as _ffi
except ImportError:  # checkout context (`pysdk/aimail` on sys.path)
    from aimail.com import _ffi as _ffi

_cached: Optional[dict] = None
_cached_key: Optional[str] = None
_agent_home_resolver: Optional[Callable[[], Optional[str]]] = None


def derive_host_id(host_home: str) -> str:
    """Derive the stable HostID for one host profile home."""
    return _ffi.derive_host_id(host_home)


def set_agent_home_resolver(fn: Optional[Callable[[], Optional[str]]]) -> None:
    """Host seam: which agent-profile home owns this Host identity.

    Without it, several agents of the same OS user would share one Host identity and the
    Gateway would aggregate their mailboxes together.
    """
    global _agent_home_resolver, _cached, _cached_key
    _agent_home_resolver = fn
    _cached = None
    _cached_key = None


def reset_for_tests() -> None:
    """Drop the process cache after changing env/resolver."""
    global _cached, _cached_key
    _cached = None
    _cached_key = None


def current_host_home(agent_home: str = "") -> str:
    """Resolve the host profile home (explicit → resolver → env → OS home)."""
    home = str(agent_home or "").strip()
    if not home:
        try:
            home = str((_agent_home_resolver() if _agent_home_resolver else "") or "").strip()
        except Exception:  # noqa: BLE001 — a broken resolver must not break the host
            home = ""
    if not home:
        home = str(os.environ.get(ENV_AGENT_HOME) or "").strip()
    if not home:
        home = os.path.expanduser("~")
    home = os.path.expanduser(home)
    return os.path.abspath(home)


def _ensure_host_identity(agent_home: str = "") -> dict:
    global _cached, _cached_key
    host_home = current_host_home(agent_home)
    aimail_home = os.environ.get("AIMAIL_HOME", "") or os.path.expanduser("~/.aimail")
    cache_key = f"{aimail_home}\u0000{host_home}"
    if _cached is not None and _cached_key == cache_key:
        return _cached
    raw = _ffi.ensure_host_identity(aimail_home, host_home)
    identity = json.loads(raw)
    if not isinstance(identity, dict):
        raise RuntimeError("kernel returned no Host identity")
    host_id = str(identity.get("host_id") or "")
    host_did = str(identity.get("host_did") or "")
    if not host_id.startswith("host_") or not host_did.startswith("z6Mk"):
        raise RuntimeError("kernel returned an invalid Host identity")
    _cached = {"host_id": host_id, "host_did": host_did}
    _cached_key = cache_key
    return _cached


def get_host_identity(agent_home: str = "") -> dict:
    """Process-cached ``{host_id, host_did}`` for this host profile."""
    return dict(_ensure_host_identity(agent_home))


def get_host_id(agent_home: str = "") -> str:
    """Stable HostID for this host profile."""
    return str(_ensure_host_identity(agent_home)["host_id"])


def get_agent_system_id(agent_home: str = "") -> str:
    """Current HostDID (the client id used by bindings and aggregate pull)."""
    return str(_ensure_host_identity(agent_home)["host_did"])
