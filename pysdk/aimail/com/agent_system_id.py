# -*- coding: utf-8 -*-
"""Stable local client identity for one Agent instance (contract §5).

The kernel generates an Ed25519 client key. Its public identity is a did:key whose canonical
wire/storage value is the bare multibase payload (``z6Mk...``); ``did:key:`` is the implicit
default method prefix. The selector is derived from the agent home and a hardware fingerprint and
is only used locally to choose which client key belongs to this host.

Not a secret (contract §5.1): the client ID is public and is carried by
``binding.agent_system_id``.
"""
from __future__ import annotations

import os
import platform
import socket
from typing import Callable, Optional

#: Env seams (same names as tssdk, so both SDKs can be driven by one fixture).
ENV_AGENT_SYSTEM_ID = "AIMAIL_AGENT_SYSTEM_ID"
ENV_HARDWARE_FINGERPRINT = "AIMAIL_HARDWARE_FINGERPRINT"
ENV_AGENT_HOME = "AIMAIL_AGENT_HOME"

_MACHINE_ID_PATHS = ("/etc/machine-id", "/var/lib/dbus/machine-id")

_cached: Optional[str] = None
_cached_key: Optional[str] = None
_agent_home_resolver: Optional[Callable[[], Optional[str]]] = None

try:  # package context
    from aimail.com import _ffi as _ffi
except ImportError:  # checkout context (`pysdk/aimail` on sys.path)
    from aimail.com import _ffi as _ffi


# S7-L1: the derivation is the kernel's (`aimail-ident::derive_agent_system_id`), including the
# refusal on an empty home or fingerprint — two hosts that derived the same id would aggregate each
# other's mail, which is what this identity exists to prevent. `hashlib` left this module with it.
derive_agent_system_id = _ffi.derive_agent_system_id
ensure_client_identity = _ffi.ensure_client_identity


def _read_machine_id() -> str:
    for path in _MACHINE_ID_PATHS:
        try:
            with open(path, "r", encoding="utf-8") as fh:
                value = fh.read().strip()
            if value:
                return value
        except OSError:
            continue
    return ""


def hardware_fingerprint() -> str:
    """Best-effort machine fingerprint: hostname+platform+arch+machine-id.

    Stable across restarts, distinguishes machines, contains no secrets.
    ``AIMAIL_HARDWARE_FINGERPRINT`` overrides it (test / fleet-imaging seam).
    """
    override = str(os.environ.get(ENV_HARDWARE_FINGERPRINT) or "").strip()
    if override:
        return override
    machine = _read_machine_id()
    return "|".join([
        socket.gethostname(),
        platform.system().lower() or platform.platform(),
        platform.machine(),
        machine or "no-machine-id",
    ])


def set_agent_home_resolver(fn: Optional[Callable[[], Optional[str]]]) -> None:
    """Host seam: derive from the AGENT home (profile/instance), not the OS user's home.

    Without it, several agents of the same OS user share one identity and the Gateway
    aggregates their mailboxes together (tssdk hit this with DSH/Pi/OpenClaw on one
    machine; Hermes hits it per profile).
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


def current_selector(agent_home: str = "") -> str:
    """Resolve the host selector from the agent home and hardware fingerprint."""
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
    return derive_agent_system_id(home, hardware_fingerprint())


def get_agent_system_id(agent_home: str = "") -> str:
    """Process-cached AgentSystemId.

    Resolution order for the home: explicit argument → ``set_agent_home_resolver`` →
    ``AIMAIL_AGENT_HOME`` → the OS home. ``AIMAIL_AGENT_SYSTEM_ID`` overrides the whole
    derivation (fixture seam, same as tssdk).
    """
    override = str(os.environ.get(ENV_AGENT_SYSTEM_ID) or "").strip()
    if override:
        return override
    global _cached, _cached_key
    selector = current_selector(agent_home)
    aimail_home = os.environ.get("AIMAIL_HOME", "") or os.path.expanduser("~/.aimail")
    cache_key = f"{aimail_home}\u0000{selector}"
    if _cached and _cached_key == cache_key:
        return _cached
    _cached = ensure_client_identity(aimail_home, selector)
    _cached_key = cache_key
    return _cached
