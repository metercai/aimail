# -*- coding: utf-8 -*-
"""One process-wide pull registry, and the host loop that drives one group of it.

The pull service itself (transport, SSE/poll state machine, routing, ack bookkeeping) lives in
``aimail-transport::service``. What this module owns is the *lifecycle above one service*:

  * **one registry per process** keyed by ``<AgentSystemId>|<Gateway>``, so two hosts that arm the
    same group share one stream instead of opening a second one (the gateway has one slot per
    client id; a client-side stop/reopen is an abrupt close with zero grace, §12.7 of the L2
    handoff);
  * **ensure/configure/stop** with the "start new, stop removed, leave existing untouched" rule;
  * **drive_group**: the same loop the old ``_GatewayClient.start_polling`` ran, one kernel step at
    a time (advance → on_email → feed), with the same verdict mapping and stats.

The native half is ``aimail._core.PullRegistry`` (thin wrapper over
``aimail_transport::pull_registry::PullRegistry``). A checkout whose ``_core`` predates it still
runs: :func:`configure_groups` falls back to one ``PullService`` per key, which is exactly the
per-service loop the SDK shipped before. That fallback is a compatibility path for tests and old
builds, not a second implementation of the pull semantics.
"""
from __future__ import annotations

import json
import threading
import time
from typing import Any, Callable, Dict, List, Mapping, Optional

try:  # the kernel entry points (F5: one module imports the extension)
    from aimail.com import _ffi
except ImportError:  # checkout context: python/aimail is on sys.path
    try:
        from aimail.com import _ffi  # type: ignore[no-redef]
    except Exception:  # noqa: BLE001 — the fallback path reports this at call time
        _ffi = None  # type: ignore[assignment]

#: Separator between the two halves of a group key. The key is the gateway's identity for a
#: stream, so it must be built in exactly one place.
GROUP_SEPARATOR = "|"

#: Stats a group exposes. `acked`/`skipped`/`intercepted`/`round_errors` come from the kernel;
#: `pulled`/`errors` are the host's own accounting (same names the loop always returned).
_EMPTY_STATS = {"pulled": 0, "acked": 0, "errors": 0, "skipped": 0, "intercepted": 0}


def group_key(agent_system_id: str, gateway_url: str) -> str:
    """The registry key for one ``(AgentSystemId, Gateway)`` group."""
    asid = str(agent_system_id or "").strip()
    gw = str(gateway_url or "").strip().rstrip("/")
    return "%s%s%s" % (asid, GROUP_SEPARATOR, gw)


def split_key(key: str) -> tuple:
    """``(agent_system_id, gateway_url)`` for a group key (``("", "")`` when malformed)."""
    text = str(key or "")
    if GROUP_SEPARATOR not in text:
        return ("", "")
    asid, _, gw = text.partition(GROUP_SEPARATOR)
    return (asid, gw)


class _Group:
    """One registered group: its stop switch and the last known counters."""

    __slots__ = ("key", "config", "stop_event", "stats", "fatal", "reason", "service")

    def __init__(self, key: str, config: str) -> None:
        self.key = key
        self.config = config
        self.stop_event = threading.Event()
        self.stats = dict(_EMPTY_STATS)
        self.fatal = ""
        self.reason = ""
        # Only the PullService fallback sets this; the registry owns its own services.
        self.service = None


_LOCK = threading.RLock()
_REGISTRY: Any = None
_REGISTRY_CLASS: Any = None
_GROUPS: Dict[str, _Group] = {}


def _registry_class() -> Any:
    """The ``PullRegistry`` pyclass, or ``None`` when this build predates it.

    Resolved on every call (it is one attribute read): a test can set ``_ffi.PullRegistry = None``
    to exercise the fallback, or swap in a double, without also resetting this module. ``_ffi``
    exposes the attribute as ``None`` on an old extension; only a *missing* attribute falls back to
    reading ``core_module()`` (the shape an older ``_ffi.py`` had).
    """
    global _REGISTRY_CLASS
    if _ffi is None:
        _REGISTRY_CLASS = None
        return None
    missing = object()
    cls = getattr(_ffi, "PullRegistry", missing)
    if cls is missing:
        try:
            cls = getattr(_ffi.core_module(), "PullRegistry", None)
        except Exception:  # noqa: BLE001 — an old build has no core_module shape either
            cls = None
    _REGISTRY_CLASS = cls
    return cls


def registry_available() -> bool:
    """True when this build exposes the shared registry (the preferred path)."""
    return _registry_class() is not None


def _registry() -> Any:
    global _REGISTRY
    with _LOCK:
        if _REGISTRY is not None:
            return _REGISTRY
        cls = _registry_class()
        if cls is None:
            raise RuntimeError(
                "aimail._core has no PullRegistry; use the PullService fallback")
        _REGISTRY = cls()
        return _REGISTRY


def _new_service(config: str) -> Any:
    """The fallback: one per-service handle over the same ``ServiceConfig`` JSON."""
    if _ffi is None:
        raise RuntimeError(
            "aimail._core is not available; cannot start a pull service")
    return _ffi.PullService(config)


def _as_config_json(config: Any) -> str:
    """Normalise a group config: a ServiceConfig dict is rendered, a string is kept verbatim."""
    if isinstance(config, str):
        return config
    if config is None:
        return "{}"
    return json.dumps(config, ensure_ascii=False, sort_keys=True)


def _normalise_groups(groups: Any) -> List[Dict[str, str]]:
    """``[{"key": ..., "config": "..."}]`` from the accepted shapes (list or mapping)."""
    if groups is None:
        return []
    if isinstance(groups, Mapping):
        items = [{"key": key, "config": value} for key, value in groups.items()]
    elif isinstance(groups, (list, tuple)):
        items = list(groups)
    else:
        raise TypeError("groups must be a list of {key, config} or a mapping")
    out: List[Dict[str, str]] = []
    seen = set()
    for item in items:
        if not isinstance(item, Mapping):
            raise TypeError("each group must be a {key, config} mapping")
        key = str(item.get("key") or "").strip()
        if not key:
            raise ValueError("each group requires a key")
        if key in seen:
            continue
        seen.add(key)
        out.append({"key": key, "config": _as_config_json(item.get("config"))})
    return out


def configure_groups(groups: Any) -> Dict[str, List[str]]:
    """Make the registry hold exactly ``groups``.

    New keys start, keys absent from ``groups`` stop, and an existing key is left untouched (its
    live service and stream are kept, even when the config text changed). Returns the kernel's
    report: ``{"started": [...], "stopped": [...], "kept": [...]}``.
    """
    wanted = _normalise_groups(groups)
    keys = [item["key"] for item in wanted]
    with _LOCK:
        if registry_available():
            report = _registry().configure(json.dumps(wanted, ensure_ascii=False))
            try:
                parsed = json.loads(report)
            except (TypeError, ValueError):
                parsed = {}
            if not isinstance(parsed, dict):
                parsed = {}
            if parsed.get("error"):
                return {"started": [], "stopped": [], "kept": [], "error": parsed["error"]}
            started = [str(k) for k in parsed.get("started") or []]
            stopped = [str(k) for k in parsed.get("stopped") or []]
            kept = [str(k) for k in parsed.get("kept") or []]
            by_key = {item["key"]: item for item in wanted}
            for key in stopped:
                _GROUPS.pop(key, None)
            for key in started:
                item = by_key.get(key)
                if item is not None:
                    _GROUPS[key] = _Group(key, item["config"])
            for key in kept:
                if key not in _GROUPS:
                    item = by_key.get(key)
                    if item is not None:
                        _GROUPS[key] = _Group(key, item["config"])
                # An existing key is never recreated: keep the group (and its stop switch) as-is.
            return {"started": started, "stopped": stopped, "kept": kept}

        # Fallback: the same rule over one PullService per key.
        started, stopped, kept = [], [], []
        for key in list(_GROUPS):
            if key not in keys:
                group = _GROUPS.pop(key)
                _stop_service(group)
                stopped.append(key)
        for item in wanted:
            key = item["key"]
            if key in _GROUPS:
                kept.append(key)
                continue
            group = _Group(key, item["config"])
            group.service = _new_service(item["config"])
            _GROUPS[key] = group
            started.append(key)
        return {"started": started, "stopped": stopped, "kept": kept}


def ensure_group(key: str, config: Any) -> bool:
    """Register one group if it is not live; return ``True`` when it was created.

    Unlike :func:`configure_groups`, this never stops another group: it is the incremental entry
    ``start_system_pull`` uses when one host arms one group at a time.
    """
    key = str(key or "").strip()
    if not key:
        raise ValueError("ensure_group requires a key")
    config_json = _as_config_json(config)
    with _LOCK:
        if key in _GROUPS:
            return False
        if registry_available():
            # `configure` is a FULL-SET diff: sending only the new key would stop every other live
            # group. `_GROUPS` is the process-wide desired set, so the incremental call sends its
            # union with the newcomer and adopts only the newcomer from the report.
            wanted = [{"key": k, "config": group.config} for k, group in _GROUPS.items()]
            wanted.append({"key": key, "config": config_json})
            by_key = {item["key"]: item["config"] for item in wanted}
            report = _registry().configure(json.dumps(wanted, ensure_ascii=False))
            try:
                parsed = json.loads(report)
            except (TypeError, ValueError):
                parsed = {}
            if not isinstance(parsed, dict) or parsed.get("error"):
                error = (parsed or {}).get("error") if isinstance(parsed, dict) else None
                raise ValueError("pull registry refused %s: %s" % (key, error or report))
            started = [str(k) for k in parsed.get("started") or []]
            stopped = [str(k) for k in parsed.get("stopped") or []]
            kept = [str(k) for k in parsed.get("kept") or []]
            for gone in stopped:
                _GROUPS.pop(gone, None)
            for present in started + kept:
                if present not in _GROUPS:
                    _GROUPS[present] = _Group(present, by_key.get(present, config_json))
            if key not in _GROUPS:
                raise ValueError("pull registry did not start or keep %s" % key)
            return key in started
        group = _Group(key, config_json)
        group.service = _new_service(config_json)
        _GROUPS[key] = group
        return True


def _stop_service(group: _Group) -> None:
    """Ask one group's service to stop (idempotent; never raises at shutdown)."""
    try:
        if registry_available():
            _registry().stop(group.key)
        else:
            service = getattr(group, "service", None)
            if service is not None:
                service.stop()
    except Exception:  # noqa: BLE001 — shutdown must not raise
        pass


def stop_group(key: str) -> None:
    """Stop and forget one group; a later ``ensure_group`` starts a fresh service."""
    key = str(key or "").strip()
    if not key:
        return
    with _LOCK:
        group = _GROUPS.pop(key, None)
        if group is None:
            # The registry may still hold it (e.g. configured before this module was imported).
            if registry_available():
                try:
                    _registry().stop(key)
                except Exception:  # noqa: BLE001
                    pass
            return
        group.stop_event.set()
        _stop_service(group)


def stop_all_groups() -> None:
    """Stop every group this process registered (process exit / plugin unload)."""
    with _LOCK:
        keys = list(_GROUPS)
    for key in keys:
        stop_group(key)


def stats_group(key: str) -> Dict[str, int]:
    """The kernel counters for one group (zeros when it is not registered)."""
    key = str(key or "").strip()
    with _LOCK:
        if registry_available():
            try:
                parsed = json.loads(_registry().stats(key))
            except Exception:  # noqa: BLE001 — reporting must never raise
                parsed = {}
            if isinstance(parsed, dict):
                return {name: int(parsed.get(name) or 0) for name in
                        ("delivered", "acked", "skipped", "failed", "intercepted", "round_errors")}
            return {}
        group = _GROUPS.get(key)
        service = getattr(group, "service", None) if group is not None else None
        if service is None:
            return {name: 0 for name in
                    ("delivered", "acked", "skipped", "failed", "intercepted", "round_errors")}
        try:
            parsed = json.loads(service.stats())
        except Exception:  # noqa: BLE001
            parsed = {}
        return {name: int(parsed.get(name) or 0) for name in
                ("delivered", "acked", "skipped", "failed", "intercepted", "round_errors")}


def _advance(key: str) -> str:
    if registry_available():
        return _registry().advance(key)
    group = _GROUPS.get(key)
    service = getattr(group, "service", None) if group is not None else None
    if service is None:
        return json.dumps({"step": "stop", "reason": "unknown-group", "fatal": False})
    return service.advance()


def _feed(key: str, verdict: dict) -> None:
    text = json.dumps(verdict, ensure_ascii=False)
    if registry_available():
        _registry().feed(key, text)
        return
    group = _GROUPS.get(key)
    service = getattr(group, "service", None) if group is not None else None
    if service is None:
        raise KeyError("unknown pull group %s" % key)
    service.feed(text)


def _sleep(seconds: float, stop_event: Optional[threading.Event]) -> None:
    if seconds <= 0:
        return
    try:
        from aimail.tools.aimail_tools import _poll_sleep  # the shipped host-loop sleep
    except Exception:  # noqa: BLE001 — flat/vendored layout
        if stop_event is None:
            time.sleep(seconds)
        else:
            stop_event.wait(seconds)
        return
    _poll_sleep(seconds, stop_event)


def _await_if_needed(fn: Callable, arg: Any) -> Any:
    """Call ``fn(arg)``, awaiting an awaitable result (the shipped host-callback rule)."""
    try:
        from aimail.tools.aimail_tools import _await_if_needed as _shipped
    except Exception:  # noqa: BLE001 — flat/vendored layout
        _shipped = None
    if _shipped is not None:
        return _shipped(fn, arg)
    import asyncio
    import inspect

    result = fn(arg)
    if not inspect.isawaitable(result):
        return result
    loop = asyncio.new_event_loop()
    try:
        return loop.run_until_complete(result)
    finally:
        loop.close()


def _delivery(step: dict) -> Dict[str, Any]:
    """The dict shape every host callback has always received from the pull loop."""
    payload = step.get("payload") or {}
    return {
        "id": step.get("delivery_id"),
        "email": step.get("email") or payload.get("my_aimail_addr", ""),
        "headers": {},
        "body": payload,
        "session_id": step.get("session_id", ""),
        "moved_from": step.get("moved_from") or "",
        "moved_from_edge": step.get("moved_from_edge") or "",
        "resolution": step.get("resolution", ""),
        "attachments": step.get("attachments") or [],
        "attachments_md": step.get("attachments_md") or [],
    }


def drive_group(key: str, on_email: Callable[[dict], Any], *,
                stop_event: Optional[threading.Event] = None,
                max_rounds: Optional[int] = None,
                log: Optional[Callable[[str], None]] = None) -> Dict[str, Any]:
    """Drive one registered group until it stops (or the step bound is reached).

    Same semantics as the loop this replaced (``_GatewayClient.start_polling``):

    * ``idle`` → sleep the kernel's interval (interruptible by ``stop_event``);
    * ``deliver`` → call ``on_email(delivery)``; ``None``/accepted acks, ``skip`` leaves the mail
      pending, ``rejected``/``deferred``/``intercepted`` and any raise are failures (not acked);
    * ``stop`` → end the loop; a fatal stop (the key was rejected) is returned as ``fatal`` so the
      caller can log ``pull.auth_fatal`` and refuse the group's members.

    Returns the counters the host reports (``pulled``/``acked``/``errors``/``skipped``/
    ``intercepted``) plus ``fatal`` and ``reason`` when the kernel ended the loop.
    """
    log = log or (lambda line: None)
    key = str(key or "").strip()
    group = _GROUPS.get(key)
    if group is None:
        raise KeyError("unknown pull group %s" % key)
    event = stop_event if stop_event is not None else group.stop_event
    stats = dict(_EMPTY_STATS)
    rounds = 0
    fatal = ""
    reason = ""
    while True:
        if event is not None and event.is_set():
            reason = reason or "stopped"
            break
        if max_rounds is not None and rounds >= max_rounds:
            break
        rounds += 1
        try:
            step = json.loads(_advance(key))
        except Exception as exc:  # noqa: BLE001 — one group never takes the host down
            fatal = str(exc)
            break
        kind = step.get("step")
        if kind == "stop":
            reason = str(step.get("reason") or "stopped")
            if step.get("fatal"):
                fatal = reason or "auth-fatal"
            break
        if kind == "idle":
            _sleep(float(step.get("ms") or 0) / 1000.0, event)
            continue
        if kind != "deliver":
            reason = "unknown-step"
            break
        delivery = _delivery(step)
        try:
            result = _await_if_needed(on_email, delivery)
        except Exception as exc:  # noqa: BLE001 — one bad mail never stops the loop
            stats["errors"] += 1
            log("[aimail-pull] delivery id=%s not accepted: %s: %s"
                % (delivery["id"], type(exc).__name__, exc))
            verdict = {"status": "failed", "detail": str(exc)}
        else:
            status = str(result.get("status", "")) if isinstance(result, dict) else ""
            if status == "skip":
                stats["skipped"] += 1
                verdict = {"status": "skipped", "reason": str(result.get("reason", ""))}
            elif status in ("rejected", "deferred", "intercepted"):
                # Only `accepted` — or silence — may ack; a host that could not deliver leaves the
                # mail pending (§7.2), otherwise "not delivered" becomes mail loss.
                stats["errors"] += 1
                verdict = {"status": "failed",
                           "detail": str(result.get("detail") or status)}
            else:
                stats["pulled"] += 1
                verdict = {"status": "accepted"}
                if delivery["session_id"]:
                    verdict["session_id"] = delivery["session_id"]
        try:
            _feed(key, verdict)
        except Exception as exc:  # noqa: BLE001 — a dead group ends this driver, not the process
            fatal = fatal or str(exc)
            break
    final = stats_group(key)
    stats["acked"] = final.get("acked", 0)
    stats["errors"] += final.get("round_errors", 0)
    stats["skipped"] = final.get("skipped", 0)
    stats["intercepted"] = final.get("intercepted", 0)
    if fatal:
        stats["fatal"] = fatal
    if reason:
        stats["reason"] = reason
    group.stats = dict(stats)
    group.fatal = fatal
    group.reason = reason
    if event is not None and event.is_set():
        # `stop_event` means the host is shutting this driver down: drop the kernel service too.
        stop_group(key)
    return stats


def reset_for_tests() -> None:
    """Drop the process-wide registry and every group (tests that need a clean process)."""
    global _REGISTRY, _REGISTRY_CLASS
    with _LOCK:
        for group in list(_GROUPS.values()):
            group.stop_event.set()
            _stop_service(group)
        _GROUPS.clear()
        _REGISTRY = None
        _REGISTRY_CLASS = None
