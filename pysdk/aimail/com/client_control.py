# -*- coding: utf-8 -*-
"""Host-facing client-key lifecycle operations.

Protocol, signing and member updates live in the Rust kernel; this module only resolves the
host selector and invalidates the process cache around the FFI calls.
"""
from __future__ import annotations

import json
import os
from typing import Optional

from aimail.com import _ffi as _ffi
from aimail.com.agent_system_id import current_selector, reset_for_tests
from aimail.com.aimail_base import aimail_home as _aimail_home


def _home() -> str:
    return str(_aimail_home())


def rebind_client(gateway_url: str, agent_home: str = "", timeout_ms: int = 30_000) -> dict:
    """Host-driven single-system Client Rebind. Returns the kernel result object."""
    if str(os.environ.get("AIMAIL_AGENT_SYSTEM_ID") or "").strip():
        return {"success": False, "error": "AIMAIL_AGENT_SYSTEM_ID override has no managed client key"}
    selector = current_selector(agent_home)
    result = json.loads(_ffi.rebind_client(gateway_url, _home(), selector, timeout_ms))
    if result.get("success"):
        reset_for_tests()
    return result


def leave_client_member(gateway_url: str, address: str, system_id: str,
                        agent_home: str = "", timeout_ms: int = 30_000) -> dict:
    """Host-driven client member leave; the local binding retains its DID and mail."""
    selector = current_selector(agent_home)
    return json.loads(_ffi.leave_client_member(
        gateway_url, address, system_id, _home(), selector, timeout_ms))
