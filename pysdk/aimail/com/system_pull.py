# -*- coding: utf-8 -*-
"""One stream per ``(AgentSystemId, Gateway)`` — the V2 pull entry (contract §6/§8).

Responsibilities kept deliberately small:

  * own the loop's lifecycle (start / stop / join / stats) for exactly ONE group;
  * build its client through ``pull_client.build_agent_system_client`` (never by hand);
  * hand every delivery to the caller's ``on_email`` and let the SHARED client loop do
    the ack bookkeeping (``accepted`` ⇒ ack, ``skip`` ⇒ leave pending, raise ⇒ error);
  * stop loudly on an auth-fatal streak instead of retrying a dead key forever.

Not responsibilities (they live with the host adapters): preprocessing, session
creation, thread routing, and deciding whether a delivery was accepted.

The service behind the loop is the process-wide ``pull_supervisor`` registry: a second
``start_system_pull`` for the same ``(AgentSystemId, Gateway)`` key returns the live handle
instead of closing and reopening the stream. Older builds without the native registry fall
back to one ``PullService`` per group inside the supervisor, so the public behaviour — and
the tests — are unchanged.
"""
from __future__ import annotations

import json
import os
import threading
from typing import Any, Callable, Dict, List, Optional

from aimail.com import aimail_base as _base
try:  # the kernel entry points (F5: one module imports the extension)
    from aimail.com import _ffi
except ImportError:  # checkout context: pysdk/aimail is on sys.path
    from aimail.com import _ffi

from aimail.com import binding as _binding
from aimail.com import pull_client as _pull_client
from aimail.com import pull_supervisor as _supervisor

#: Consecutive 401/403 before the loop stops (parity: tssdk ``AUTH_FATAL_STREAK``).
AUTH_FATAL_STREAK = 3

#: Live handles, one per group key. A second arm must reuse the live stream: closing an unchanged
#: group is an abrupt close on the gateway (zero grace, handoff §12.7) and lets another client take
#: the slot.
_HANDLES: Dict[str, "SystemPullHandle"] = {}
_HANDLES_LOCK = threading.RLock()


#: Audit lines are the kernel's templates (`aimail-contract::ledger`), rendered here — a host
#: chooses where a line goes, never what it says.
def _ledger(name: str, **fields) -> str:
    """One audit line, rendered from the contract's template."""
    return _ffi.ledger_line(name, json.dumps({k: str(v) for k, v in fields.items()}))


class SystemPullHandle:
    """Handle for one aggregate stream (shape mirrors the legacy per-address
    handle, tssdk ``AgentPullHandle``)."""

    def __init__(self, agent_system_id: str, gateway_url: str, settings: dict,
                 key: str = "") -> None:
        self.agent_system_id = agent_system_id
        self.gateway_url = gateway_url
        self.key = key or _supervisor.group_key(agent_system_id, gateway_url)
        self.email = "agent:%s" % agent_system_id  # audit label (the rep address is not the key)
        self.started = True
        self.reason = str(settings.get("reason", "enabled"))
        self.interval_ms = int(settings.get("interval_ms", _base.DEFAULT_PULL_INTERVAL_MS))
        self.limit = int(settings.get("limit", _base.DEFAULT_PULL_LIMIT))
        self._stats: Dict[str, int] = {"pulled": 0, "acked": 0, "errors": 0, "skipped": 0}
        self._thread: Optional[threading.Thread] = None
        self._stop: Optional[threading.Event] = None
        self._fatal = ""
        self._members: List[dict] = []
        # True when this handle drives a process-wide supervisor group (not the explicit-client
        # compatibility path). Only such a handle owns the registry service behind its key.
        self._supervised = False

    # ── lifecycle ────────────────────────────────────────────────────────
    def stop(self) -> None:
        if self._stop is not None:
            self._stop.set()
        # Forget the kernel service as well: a later arm of the same key starts a fresh one.
        if self.key and self._supervised:
            _supervisor.stop_group(self.key)
        _drop_handle(self)

    def alive(self) -> bool:
        return bool(self._thread is not None and self._thread.is_alive())

    def join(self, timeout: Optional[float] = None) -> bool:
        if self._thread is None:
            return True
        self._thread.join(timeout)
        return not self._thread.is_alive()

    def stats(self) -> Dict[str, int]:
        return dict(self._stats)

    def fatal(self) -> str:
        """Non-empty when the loop stopped because the gateway rejected the key."""
        return self._fatal

    def __repr__(self) -> str:  # pragma: no cover - diagnostics only
        return "<SystemPullHandle %s gw=%s %s>" % (
            self.agent_system_id, self.gateway_url, self.reason)


def _drop_handle(handle: "SystemPullHandle") -> None:
    """Forget a handle, but only while it is still the one registered for its key."""
    with _HANDLES_LOCK:
        if handle.key and _HANDLES.get(handle.key) is handle:
            _HANDLES.pop(handle.key, None)


def stop_removed(previous, current) -> List["SystemPullHandle"]:
    """Stop handles whose group is no longer covered by ``current``.

    Reconcile must not close the groups that did not change (that is the whole point of the
    shared registry); it only stops the ones whose bindings disappeared. A handle without a
    ``key`` (a test double) is compared by identity so two different doubles are not conflated.
    """
    def identity(handle) -> Any:
        key = str(getattr(handle, "key", ""))
        return key or id(handle)

    keep = {identity(handle) for handle in (current or [])}
    for handle in previous or []:
        if identity(handle) not in keep:
            try:
                handle.stop()
            except Exception:  # noqa: BLE001 — reconcile must not raise
                pass
    return list(current or [])


def _service_config_json(client, resolved: dict) -> str:
    """The one ``ServiceConfig`` document for this group's loop.

    The aggregate client already knows the signing identity and the anchor header, so its own
    constructor is the single source of those fields; only the pull settings are overlaid here.
    """
    interval_s = resolved.get("interval")
    if interval_s is None:
        interval_s = int(resolved.get("interval_ms", _base.DEFAULT_PULL_INTERVAL_MS)) / 1000.0
    limit = int(resolved.get("limit", _base.DEFAULT_PULL_LIMIT))
    mode = resolved.get("mode")
    render = getattr(client, "_service_config", None)
    if callable(render):
        return render(float(interval_s), limit, mode)
    # A host-supplied client that does not expose the config: build the same document from the
    # values this module already has. (The aggregate client always exposes it; this is a seam.)
    headers = getattr(client, "extra_headers", None) or {}
    anchor = ""
    agent_system_id = ""
    for name, value in headers.items():
        lowered = str(name).lower()
        if lowered == "x-aimail-anchor":
            anchor = str(value)
        elif lowered == "x-agent-system-id":
            agent_system_id = str(value)
    try:
        home = str(_base.aimail_home())
    except Exception:  # noqa: BLE001 — an env failure degrades to no routing, as before
        home = ""
    return json.dumps({
        "base_url": getattr(client, "gateway_url", "") or "",
        "api_key": getattr(client, "api_key", "") or "",
        "identity": getattr(client, "identity", "") or "",
        "anchor": anchor,
        "agent_system_id": agent_system_id,
        "home": home,
        "system_id": "",
        "system_name": "",
        "limit": max(1, min(limit, 200)),
        "interval_ms": int(max(0.0, float(interval_s)) * 1000),
        "mode": mode or "auto",
        "timeout_ms": int(float(getattr(client, "timeout", 30) or 30) * 1000),
    })


def _handle_failure(handle: "SystemPullHandle", error: str, members, gateway_url: str,
                    log: Callable[[str], None]) -> None:
    """The one place a dead key is reported and the group's members are refused."""
    handle._fatal = error
    if "auth" in error.lower():
        log(_ledger("pull.auth_fatal", gateway=gateway_url,
                    status="n/a", streak=AUTH_FATAL_STREAK))
        # The gateway is the authority on a binding's claims: it rejected this key, so the
        # members stop being armable in this process (parity: tssdk poll-entry).
        try:
            import aimail.com.binding as _binding_mod
            for member in members or []:
                _binding_mod.refuse_after_gateway_rejection(str(member.get("email") or ""))
            log("[aimail-v2] gw=%s: gateway rejected the key — members=%s are no longer "
                "armed; re-bind with an activation code"
                % (gateway_url, ",".join(str(m.get("email") or "") for m in (members or []))))
        except Exception:  # noqa: BLE001 — bookkeeping must not mask the fatal
            pass
    else:
        log("[aimail-v2] stream failed on gw=%s: %s" % (gateway_url, error))


def _as_int(value: Any, default: Any) -> int:
    """Settings come from JSON/env: a None or numeric string must not kill the loop thread."""
    try:
        return int(value)
    except (TypeError, ValueError):
        return int(default)


def start_system_pull(*, agent_system_id: str, gateway_url: str, api_key: str,
                      representative_email: str, members: list,
                      on_email: Callable[[dict, dict], Any],
                      settings: Optional[dict] = None,
                      client=None,
                      env: Optional[dict] = None,
                      log: Optional[Callable[[str], None]] = None,
                      stop_event: Optional[threading.Event] = None,
                      thread_name: str = "") -> SystemPullHandle:
    """Start the aggregate stream for one ``(AgentSystemId, Gateway)`` group.

    ``on_email(cfg, mail)`` receives the CURRENT binding (re-read per delivery) and the
    mail envelope; returning ``{"status": "skip", ...}`` leaves the mail pending.

    Idempotent per group: when a live handle already exists for the same key it is returned
    unchanged (same service, same stream). ``client`` is the host/test override; when given, the
    legacy per-client loop runs (the explicit seam tests use), otherwise the shared supervisor
    registry does.
    """
    log = log or (lambda line: None)
    env = dict(os.environ if env is None else env)
    asid = str(agent_system_id or "").strip()
    gw = str(gateway_url or "").rstrip("/")
    if not asid:
        raise ValueError("start_system_pull requires agent_system_id")
    if not gw:
        raise ValueError("start_system_pull requires gateway_url")

    rep = str(representative_email or "").strip()
    resolved = settings or _base.resolve_agent_pull_settings(
        {"system_id": "agent:" + asid, "api_key": api_key,
         "gateway_url": gw, "agent_system_id": asid, "email": rep}, env=env)
    key = _supervisor.group_key(asid, gw)
    if not resolved.get("enabled"):
        handle = SystemPullHandle(asid, gw, resolved, key=key)
        handle.started = False
        log(_ledger("pull.disabled", asid=asid, gateway=gw,
                    reason=resolved.get("reason", "")))
        return handle

    if members is None:
        # Parity with tssdk `startSystemPull`: the group's bindings ARE the anchor claims, so a
        # caller that forgets them would send an anchor-less aggregate pull — refused by the gateway
        # with 403 `anchor_required` and indistinguishable from a dead key. Resolve them here.
        try:
            members = _binding.iter_active(asid)
        except Exception:  # noqa: BLE001 — a broken systems dir must not stop arming
            members = []
    members = list(members or [])
    stop_event = stop_event if stop_event is not None else threading.Event()

    with _HANDLES_LOCK:
        live = _HANDLES.get(key)
        if live is not None and live.alive() and live._stop is not None and not live._stop.is_set():
            log("[aimail-pull] group agent:%s gw=%s already live — reusing the stream"
                % (asid, gw))
            return live
        if live is not None:
            _HANDLES.pop(key, None)
            # A dead driver must not leave a stopped service under the same key: forget it so the
            # registry starts a fresh one (ensure_group keeps an existing key untouched).
            _supervisor.stop_group(key)

        handle = SystemPullHandle(asid, gw, resolved, key=key)
        handle._members = members
        handle._stop = stop_event

        if client is not None:
            aggregate = client
            supervisor_driven = False
        else:
            aggregate = _pull_client.build_agent_system_client(
                gw, api_key, asid, identity=rep, members=members)
            # Register (or keep) the group in the process-wide registry. An existing key is left
            # untouched by the registry: its live service keeps the stream it already holds.
            _supervisor.ensure_group(key, _service_config_json(aggregate, resolved))
            supervisor_driven = True
        handle._supervised = supervisor_driven
        handle._stats = {"pulled": 0, "acked": 0, "errors": 0, "skipped": 0}

        # Audit: one ledger line per address this process arms (the L2 arming stage used to grep the
        # host's stderr for this, which a host may swallow).
        try:
            from aimail.com import events as _events
            for _m in members:
                _events.log_event(str(_m.get("email") or ""), "stream",
                                  streams=len(members), transport="sse", gateway=gw,
                                  agent_system_id=asid)
        except Exception:  # noqa: BLE001 - the ledger never gates arming
            pass

        try:
            from aimail.com import events as _events
            from aimail.com import anchor as _anchor_mod
            for _m in members:
                _addr = str(_m.get("email") or "").lower()
                _id = _anchor_mod.anchor_id(_addr, str(_m.get("workspace_path") or ""))
                if _addr and _id:
                    _events.log_event(_addr, "anchor", sent=_id[:12],
                                      workspace=str(_m.get("workspace_path") or ""))
        except Exception:  # noqa: BLE001 - evidence only
            pass

        def _deliver(mail: dict):
            """Fresh binding lookup → on_email → typed result (the client acks on it)."""
            log("[aimail-pull] delivery id=%s to=%s gw=%s" % (mail.get("id"),
                                                              mail.get("email", ""), gw))
            cfg, skip = _binding.fresh_target(mail.get("email", ""), gw)
            if skip:
                log(_ledger("pull.skip", email=mail.get("email", ""), reason=skip))
                return _binding.skip_result(skip)
            return on_email(cfg, mail)

        def _run_supervisor() -> None:
            stats = handle._stats
            log("[aimail-pull] stream start agent:%s gw=%s mode=%s interval=%ss"
                % (asid, gw, resolved.get("mode"), resolved.get("interval_ms", "") and
                   int(resolved.get("interval_ms")) / 1000.0))
            try:
                got = _supervisor.drive_group(
                    key, _deliver, stop_event=handle._stop, log=log)
                fatal = str(got.pop("fatal", "") or "")
                got.pop("reason", None)
                for name, value in got.items():
                    if isinstance(value, int):
                        stats[name] = value
                log("[aimail-pull] stream ended agent:%s gw=%s pulled=%s acked=%s errors=%s "
                    "skipped=%s" % (asid, gw, stats.get("pulled"), stats.get("acked"),
                                    stats.get("errors"), stats.get("skipped")))
                if stats.get("acked"):
                    log(_ledger("pull.ack", count=stats["acked"], gateway=gw))
                if fatal:
                    _handle_failure(handle, fatal, members, gw, log)
            except Exception as e:  # noqa: BLE001 — one group never takes the host down
                _handle_failure(handle, str(e), members, gw, log)
            finally:
                _drop_handle(handle)
                _supervisor.stop_group(key)

        def _run_legacy() -> None:
            stats = handle._stats
            # Everything is inside the try: a settings parse that raises here used to kill the
            # thread before `start_polling` and leave a live-looking handle with no loop (the
            # hot-add test's "the loop never started", silent because hosts pass a no-op log).
            try:
                interval_ms = _as_int(resolved.get("interval_ms"),
                                      _base.DEFAULT_PULL_INTERVAL_MS)
                log("[aimail-pull] stream start agent:%s gw=%s mode=%s interval=%ss"
                    % (asid, gw, resolved.get("mode"), interval_ms / 1000.0))
                interval_s = resolved.get("interval")
                if interval_s is None:
                    interval_s = interval_ms / 1000.0
                got = aggregate.start_polling(
                    _deliver,
                    interval=float(interval_s),
                    limit=_as_int(resolved.get("limit"), _base.DEFAULT_PULL_LIMIT),
                    stop_event=handle._stop,
                    mode=resolved.get("mode"),
                )
                if isinstance(got, dict):
                    for name, value in got.items():
                        if isinstance(value, int):
                            stats[name] = value
                log("[aimail-pull] stream ended agent:%s gw=%s pulled=%s acked=%s errors=%s "
                    "skipped=%s" % (asid, gw, stats.get("pulled"), stats.get("acked"),
                                    stats.get("errors"), stats.get("skipped")))
                if stats.get("acked"):
                    log(_ledger("pull.ack", count=stats["acked"], gateway=gw))
            except Exception as e:  # noqa: BLE001 — one group never takes the host down
                _handle_failure(handle, str(e), members, gw, log)
            finally:
                _drop_handle(handle)

        handle._thread = threading.Thread(
            target=_run_supervisor if supervisor_driven else _run_legacy,
            name=thread_name or ("aimail-pull:agent:%s:%s" % (asid, gw)), daemon=True)
        _HANDLES[key] = handle
        handle._thread.start()
        log(_ledger("pull.group",
                    asid=asid, gateway=gw,
                    members=",".join(str(m.get("email", "")) for m in members),
                    rep=rep,
                    active=sum(1 for m in members if m.get("paused") is not True),
                    total=len(members)))
        return handle


def start_agent_pull(*args: Any, **kwargs: Any) -> SystemPullHandle:
    """Alias of :func:`start_system_pull` (the name the TS entry uses)."""
    return start_system_pull(*args, **kwargs)


def start_reconcile(*, agent_system_id: str, on_email: Callable[[dict, dict], Any],
                    api_key_for: Optional[Callable[[dict], str]] = None,
                    settings_for: Optional[Callable[[dict], dict]] = None,
                    client_for: Optional[Callable[[dict], Any]] = None,
                    env: Optional[dict] = None,
                    log: Optional[Callable[[str], None]] = None,
                    system_id: str = "") -> list:
    """Arm ONE stream per ``(AgentSystemId, Gateway)`` from the bindings on disk.

    The single production entry a host adapter calls on load, on binding-created, and
    after pause/resume/unbind. It prints the standardized reconcile line the L2 gate
    asserts (S2/S4).

    Repeated calls are idempotent: a group whose key did not change returns its live handle,
    so the stream is not closed and reopened. A caller that wants groups that disappeared
    stopped passes its previous handles to :func:`stop_removed`.
    """
    log = log or (lambda line: None)
    asid = str(agent_system_id or "").strip()
    active = _binding.iter_active(asid, system_id=system_id) if asid else []
    # Group over WITH-paused rows so an all-paused group is reported as such (contract
    # §13.1 removes a paused address from the aggregate set; it does not hide the group).
    groupable = (_binding.iter_active(asid, system_id=system_id, include_paused=True)
                 if asid else [])
    groups = _binding.group_by_gateway(groupable)
    armed = [g for g in groups.values() if _binding.representative(g)]
    log(_ledger("pull.reconcile", streams=len(armed), bindings=len(active)))
    if not groups:
        log(_ledger("pull.no_binding"))
        return []
    handles = []
    for (group_asid, gw), members in groups.items():
        rep = _binding.representative(members)
        if rep is None:
            log(_ledger("pull.all_paused", asid=group_asid, gateway=gw,
                        members=", ".join(str(m.get("email", "")) for m in members)))
            continue
        key = str((api_key_for(rep) if api_key_for else rep.get("api_key")) or "")
        if not key:
            log(_ledger("pull.no_key", asid=group_asid, gateway=gw))
            continue
        handle = start_system_pull(
            agent_system_id=group_asid,
            gateway_url=gw,
            api_key=key,
            representative_email=str(rep.get("email") or ""),
            members=members,
            on_email=on_email,
            settings=(settings_for(rep) if settings_for else None),
            client=(client_for(rep) if client_for else None),
            env=env,
            log=log,
        )
        if handle.started:
            handles.append(handle)
    return handles


def stop_all(handles) -> None:
    """Idempotent shutdown (process exit / plugin unload)."""
    for h in handles or []:
        try:
            h.stop()
        except Exception:  # noqa: BLE001 — shutdown must not raise
            pass


def reset_for_tests() -> None:
    """Drop every live handle and the process-wide registry (tests only)."""
    with _HANDLES_LOCK:
        for handle in list(_HANDLES.values()):
            if handle._stop is not None:
                handle._stop.set()
        _HANDLES.clear()
    _supervisor.reset_for_tests()
