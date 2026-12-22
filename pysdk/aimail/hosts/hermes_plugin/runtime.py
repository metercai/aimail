# -*- coding: utf-8 -*-
"""Inbound runtime: aggregate SSE → preprocessing → host session, with honest acks.

Flow per delivery (contract §4.4/§9):

    fresh binding lookup (v2.binding, done inside v2.system_pull)
      → thread root (v2.thread) → chat_id
      → preprocessing (pysdk core: identity/persona/enrichment/attachments/ping-pong)
      → bridge.deliver(text, chat_id)   # the host platform adapter
      → accepted?  yes → {"status": "accepted"} (client acks)
                   no  → raise            (client leaves it pending, counts an error)

Preprocessing BEFORE the host call is a hard rule: the enriched payload is what the
agent must see, ping/pong must never create a session, and a preprocessing failure must
not produce a session that then has to be cleaned up (refactor plan §7.1).
"""
from __future__ import annotations

import logging
import threading
from typing import Any, Callable, Dict, List, Optional

from aimail.com import binding as _binding
from aimail.com import outbound as _outbound
from aimail.com import system_pull as _system_pull
from aimail.com import thread as _thread
from aimail.hosts.hermes_plugin import identity as _identity

logger = logging.getLogger(__name__)

#: Tells the model this mail came from outside (parity: the a2a adapter's framing rule).
INBOUND_MARKER = "[AIMail inbound]"


def render_inbound(enriched: Dict[str, Any]) -> str:
    """Turn the enriched payload into the text the agent receives.

    Kept boring on purpose: the shared email pipeline already normalised the content, and
    the reply protocol lives in the mail SKILL, so the adapter only adds provenance.
    """
    enriched = enriched or {}
    subject = str(enriched.get("subject") or "").strip() or "(no subject)"
    sender = str(enriched.get("from") or enriched.get("sender") or "").strip()
    to = str(enriched.get("to") or enriched.get("my_aimail_addr") or "").strip()
    body = enriched.get("body")
    if not isinstance(body, str):
        body = str(enriched.get("text") or body or "")
    head = [INBOUND_MARKER, "subject: %s" % subject]
    if sender:
        head.append("from: %s" % sender)
    if to:
        head.append("to: %s" % to)
    return "\n".join(head) + "\n\n" + body.strip()


class HermesRuntime:
    """Owns the aggregate streams for ONE profile (one AgentSystemId)."""

    def __init__(self, bridge: Any, *, ctx: Any = None, agent_home: str = "",
                 log: Optional[Callable[[str], None]] = None,
                 client_for: Optional[Callable[[dict], Any]] = None,
                 agent_system_id: str = "",
                 reconcile_interval: float = 5.0) -> None:
        self._bridge = bridge
        self._ctx = ctx
        self._log = log or (lambda line: logger.info("%s", line))
        self._client_for = client_for
        self.agent_home = _identity.resolve_agent_home(ctx, agent_home)
        self.agent_system_id = agent_system_id or _identity.agent_system_id(ctx, self.agent_home)
        self.workspace_path = _identity.workspace_path(ctx, self.agent_home)
        self.handles: List[_system_pull.SystemPullHandle] = []
        self._lock = threading.RLock()
        self._reconcile_interval = max(0.0, float(reconcile_interval))
        self._reconcile_timer: Optional[threading.Timer] = None
        self._stopped = False

    # ── streams ──────────────────────────────────────────────────────────
    def start(self) -> List[_system_pull.SystemPullHandle]:
        """Start the resident streams and keep discovering out-of-process bindings.

        Binding-created hooks are per process. The long-lived Hermes gateway may not be
        the process that ran the activation tool (the CLI/agent process writes the local
        binding), and the Gateway's automatic welcome is gated on a successful
        claim-bearing pull. Reconcile periodically, like DSH's mail hub and the DeerFlow
        runtime, so a newly written binding joins the resident pull group without a host
        restart. ``reconcile`` is a diff: unchanged groups keep their live streams.
        """
        self._stopped = False
        handles = self.reconcile()
        self._ensure_reconcile_timer()
        return handles

    def reconcile(self) -> List[_system_pull.SystemPullHandle]:
        """(Re)arm one stream per (AgentSystemId, Gateway) from the bindings on disk.

        Idempotent: an unchanged group keeps its live stream (the registry returns the live
        handle), and only groups whose bindings disappeared are stopped.
        """
        with self._lock:
            if self._stopped:
                return []
            handles = _system_pull.start_reconcile(
                agent_system_id=self.agent_system_id,
                on_email=self.deliver,
                client_for=self._client_for,
                log=self._log,
            )
            _system_pull.stop_removed(self.handles, handles)
            self.handles = handles
            self._log("[aimail-hermes] armed %d stream(s) for agent:%s (profile home %s)"
                      % (len(self.handles), self.agent_system_id, self.agent_home))
            return list(self.handles)

    def _ensure_reconcile_timer(self) -> None:
        with self._lock:
            if self._stopped or self._reconcile_interval <= 0 or self._reconcile_timer is not None:
                return
            timer = threading.Timer(self._reconcile_interval, self._reconcile_tick)
            timer.daemon = True
            self._reconcile_timer = timer
            timer.start()

    def _reconcile_tick(self) -> None:
        with self._lock:
            self._reconcile_timer = None
            if self._stopped:
                return
            try:
                self.reconcile()
            except Exception as e:  # noqa: BLE001 — cadence must survive one failed tick
                self._log("[aimail-hermes] reconcile tick failed: %s" % e)
            finally:
                self._ensure_reconcile_timer()

    def stop(self) -> None:
        with self._lock:
            self._stopped = True
            timer = self._reconcile_timer
            self._reconcile_timer = None
            if timer is not None:
                timer.cancel()
            _system_pull.stop_all(self.handles)
            self.handles = []

    # ── one delivery ─────────────────────────────────────────────────────
    def deliver(self, cfg: Optional[dict], mail: dict) -> dict:
        """Hand one mail to the host session. Returns the typed client result.

        A host refusal RAISES on purpose: the shared client loop acks everything that
        returns normally, so "not accepted" must not be expressed as a return value
        (that is the difference between "mail stays pending" and "mail silently lost").
        """
        from aimail.com import aimail_base as _base

        with _base.config_scope(cfg or {}):
            return self._deliver(cfg, mail)

    def _deliver(self, cfg: Optional[dict], mail: dict) -> dict:
        cfg = cfg or {}
        payload = mail.get("body") if isinstance(mail.get("body"), dict) else {}
        headers = mail.get("headers") if isinstance(mail.get("headers"), dict) else {}
        # A reply to OUR reply carries our outbound Message-ID as references[0]; the
        # binding's alias index turns that back into the conversation it belongs to (§6.6).
        root = _outbound.resolve_root(payload, headers, _outbound.binding_dir(cfg))
        # ── anchor of THIS delivery (contract §9.2 I2 / §16 C16) ────────────────────────────────
        # hermes is one profile = one address = one SSE, but an address can be unbound from profile A
        # and bound to profile B: the thread's session then belongs to A's anchor. The edge must be
        # abandoned, the mail re-ranked inside B, and the abandonment recorded (otherwise a silent
        # re-rank is indistinguishable from "this thread is new").
        address = str(cfg.get("email") or mail.get("email") or "")
        # The workspace is the PROFILE that owns this mailbox *now* (gateway.profile_routes), not the
        # profile this adapter happens to run in: one stream serves the whole gateway, and a route
        # change is how an address moves between workspaces (contract §7.1 / §9.2 I2).
        routed_profile = _identity.route_profile(address, self._ctx)
        routed_workspace = _identity.profile_home(routed_profile, self._ctx)
        cur_anchor = _thread.anchor_of(address, routed_workspace)
        # The kernel decided the session (E1/E2) and, when the thread's edge lived in another anchor,
        # abandoned it and allocated a fresh one. hermes names its sessions after the thread, so that
        # derived id is the fallback when the kernel has no store to decide with.
        chat_id = str(mail.get("session_id") or "") or _thread.chat_id_for(root, cur_anchor)
        if str(mail.get("resolution") or "") == "anchor-moved":
            self._log("[aimail-hermes] anchor-moved: thread %s belongs to another profile — "
                      "re-ranked inside %s (contract §9.2 I2)"
                      % (root or "(none)", (cur_anchor or "")[:12]))
            self._log("[aimail-hermes] %s -> profile %s (workspace %s)"
                      % (address, routed_profile, routed_workspace))
            try:
                from aimail.com import events as _events
                _events.log_event(address, "anchor", edge="thread", moved=True,
                                  moved_from=str(mail.get("moved_from") or "")[:16],
                                  anchor=cur_anchor[:16])
            except Exception:  # noqa: BLE001
                pass

        # The kernel preprocessed the payload and consumed any control frame (ping/pong).
        enriched = payload

        text = render_inbound(enriched)
        accepted = self._bridge.deliver(
            text=text,
            chat_id=chat_id,
            meta={
                "aimail_email": str(cfg.get("email") or mail.get("email") or ""),
                "aimail_thread_root": root,
                "aimail_message_id": _outbound.normalize(payload.get("message_id")
                                                         or headers.get("message-id")),
                "aimail_gateway": str(cfg.get("gateway_url") or ""),
                "aimail_delivery_id": mail.get("id"),
            },
            user_id=address,
        )
        if accepted is not True:
            raise RuntimeError("host did not accept delivery id=%s (chat_id=%s)"
                               % (mail.get("id"), chat_id))
        # ── the record C17/C16 need (2026-12-01) ──────────────────────────────────────────
        # Until now the pysdk wrote nothing per delivery: no dispatch line, no per-mail meta, so
        # "which thread did this land in" was unobservable on this host — not a host limitation but
        # a missing record. Both writes are best-effort: bookkeeping must never fail a delivery.
        mid = _outbound.normalize(payload.get("message_id") or headers.get("message-id"))
        refs = payload.get("references") or headers.get("references") or ""
        try:
            from aimail.com import events as _events
            _events.log_dispatch(
                address,
                status="delivered",
                # hermes derives the session id from the thread root, so nothing is redirected and
                # `thread-session` is the honest reason: nothing here redirects the mail.
                reason="thread-session",
                thread_root=root,
                session_id=str(chat_id),
                to=address,
                detail="delivered",
            )
        except Exception:  # noqa: BLE001 — evidence, not a gate
            pass
        try:
            from aimail.tools.aimail_tools import _save_local_meta  # the one canonical meta writer
            _save_local_meta(mid, refs, address, direction="inbound")
        except Exception:  # noqa: BLE001
            pass
        return _binding.accepted_result(str(chat_id))
