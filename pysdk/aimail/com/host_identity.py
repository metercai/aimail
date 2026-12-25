# -*- coding: utf-8 -*-
"""AIMail's Host identity view backed by the process did-sdk HostRuntime.

The host profile home selects the Host; its state lives in did-sdk's Host-scope store.
The v8 HostID is the Host Ed25519 did:key; ``host_did`` is its AIMail protocol alias (bare
multibase) for the current HostDID. Normal startup only opens; ``initialize_host_identity``
is the explicit provisioning call.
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

_agent_home_resolver: Optional[Callable[[], Optional[str]]] = None


def set_agent_home_resolver(fn: Optional[Callable[[], Optional[str]]]) -> None:
    """Host seam: which agent-profile home owns this Host identity."""
    global _agent_home_resolver
    _agent_home_resolver = fn


def reset_for_tests() -> None:
    """Kept for callers that used to drop a wrapper cache; the kernel owns the runtime now."""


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
    return os.path.abspath(os.path.expanduser(home))


def _identity_at(host_home: str, initialize: bool,
                 trust_roots_file: Optional[str] = None) -> dict:
    if initialize:
        if trust_roots_file is None:
            raw = _ffi.initialize_host_identity(host_home)
        else:
            raw = _ffi.initialize_host_identity(host_home, trust_roots_file)
    else:
        raw = _ffi.open_host_identity(host_home)
    identity = json.loads(raw)
    if (not isinstance(identity, dict)
            or not str(identity.get("host_id") or "").startswith("did:key:")
            or not str(identity.get("host_did") or "").startswith("z6Mk")):
        raise RuntimeError("kernel returned an invalid Host identity")
    return identity


def initialize_host_identity(agent_home: str = "",
                             trust_roots_file: Optional[str] = None) -> dict:
    """Explicit provisioning: initialize a new Host for this host profile home.

    ``trust_roots_file`` is did-sdk's explicit File first-provisioning source (a JSON array of
    did:key AnchorProof roots). When omitted did-sdk's compiled trust bundle applies; after this
    call only the Host's signed trust-roots document is read.
    """
    return _identity_at(current_host_home(agent_home), True, trust_roots_file)


def open_host_identity(agent_home: str = "") -> dict:
    """Open an existing Host; missing state is never created automatically."""
    return _identity_at(current_host_home(agent_home), False)


def host_initialized(agent_home: str = "") -> bool:
    """Whether this host profile has a HostState document; never creates or repairs a Host."""
    return bool(_ffi.host_initialized(current_host_home(agent_home)))


def get_host_identity(agent_home: str = "") -> dict:
    """Open this host profile's Host and return its identity."""
    return open_host_identity(agent_home)


def get_host_id(agent_home: str = "") -> str:
    """Stable HostID for this host profile."""
    return str(get_host_identity(agent_home)["host_id"])


def get_host_did(agent_home: str = "") -> str:
    """Current HostDID alias (the client id used by bindings and aggregate pull)."""
    return str(get_host_identity(agent_home)["host_did"])
