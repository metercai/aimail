# -*- coding: utf-8 -*-
"""Host-instance-scoped Host identity for the DeerFlow extension (contract §5, §11.1).

One DeerFlow gateway instance is one **Host**: it serves many assistants and threads, so the
stable HostID and the current HostDID (``agent_system_id``) belong to the INSTANCE (its gateway
home, an application-level directory — not the OS machine). A second gateway under another home
gets its own HostID. The routing space is per binding (a thread carries its own workspace); the
per-workspace ownership check in the lifecycle keeps threads and profiles isolated in this Host.

Home resolution order: explicit config → ``DEERFLOW_HOME`` → ``/app`` (the image layout) →
the OS home. Never ``os.getcwd()``: the gateway's cwd is not an identity.
"""
from __future__ import annotations

import os
import threading
from typing import Any

from aimail.com import agent_system_id as _asid

#: Where the image keeps the host tree; also the default binding home parent.
DEFAULT_HOME = "/app"


def resolve_home(config: Any = None, explicit: str = "") -> str:
    cfg = dict(config or {})
    for candidate in (explicit, str(cfg.get("home") or ""), str(os.environ.get("DEERFLOW_HOME") or ""),
                      DEFAULT_HOME):
        if candidate and os.path.isdir(candidate):
            return candidate
    return os.path.expanduser("~")


def agent_system_id(config: Any = None, explicit_home: str = "") -> str:
    """AgentSystemId of THIS gateway instance."""
    home = resolve_home(config, explicit_home)
    _asid.set_agent_home_resolver(lambda: home)
    return _asid.get_agent_system_id(home)


def host_id(config: Any = None, explicit_home: str = "") -> str:
    """Stable HostID for this DeerFlow gateway instance's home."""
    return _asid.get_host_id(resolve_home(config, explicit_home))


def address_model() -> str:
    """DeerFlow serves many addresses (contract §11.1) — never refused locally."""
    return "multi"


def workspace_path(config: Any = None, explicit: str = "") -> str:
    """Fallback routing space when a binding carries none: the host tree."""
    return explicit or resolve_home(config)


# ── thread → binding identity ledger ───────────────────────────────────────
# A DeerFlow tool call carries a thread_id (ToolContext) but not an address. The inbound
# runtime knows both when it delivers into that thread; it records the mapping here so the
# tool handler can pin the SAME binding the thread's mail belongs to. Unknown thread ⇒ no
# identity ⇒ fail closed (never "the process's current agent").
_THREAD_CONFIGS: dict = {}
_THREAD_LOCK = threading.Lock()


def remember_thread(thread_id: str, cfg: Any = None, email: str = "") -> None:
    """Record ``thread_id -> cfg/email`` for the life of this process."""
    tid = str(thread_id or "").strip()
    if not tid or not isinstance(cfg, dict) or not cfg:
        return
    stored = dict(cfg)
    if email:
        stored.setdefault("email", str(email))
    with _THREAD_LOCK:
        _THREAD_CONFIGS[tid] = stored


def config_for_thread(thread_id: str) -> "dict | None":
    """The binding a thread's tool call must use; ``None`` when unknown (fail closed)."""
    tid = str(thread_id or "").strip()
    if not tid:
        return None
    with _THREAD_LOCK:
        cfg = _THREAD_CONFIGS.get(tid)
    return dict(cfg) if isinstance(cfg, dict) and cfg else None


def forget_thread(thread_id: str) -> None:
    with _THREAD_LOCK:
        _THREAD_CONFIGS.pop(str(thread_id or "").strip(), None)


def reset_threads_for_tests() -> None:
    with _THREAD_LOCK:
        _THREAD_CONFIGS.clear()
