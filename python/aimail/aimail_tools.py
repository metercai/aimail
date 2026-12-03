"""aimail_tools — Mail toolset: send_mail, contacts, email_summary."""
from __future__ import annotations
import json
import logging
import os
import re
import subprocess
import threading
import time
from pathlib import Path
from typing import Optional, Dict, List, Any, Union, Callable
from datetime import datetime, timezone

from aimail_base import _load_profile_config, list_personas
import aimail_contract as _contract   # agent-side contract constants (pointer file name, etc., single source of truth)
import urllib.parse

try:  # the kernel entry points (F5: one module imports the extension)
    from . import _ffi as _ffi
except ImportError:  # checkout context: python/aimail is on sys.path
    import _ffi as _ffi


logger = logging.getLogger(__name__)

# Audit surface (v2/events.py). Imported defensively so the module stays usable when the SDK is
# vendored as flat files; _audit() is then a no-op instead of an AttributeError mid-delivery.
try:
    from v2 import events as _events
except Exception:  # pragma: no cover - flat-module layout
    _events = None


def _audit(email: str, event: str, **fields) -> None:
    if _events is None:
        return
    try:
        _events.log_event(email, event, **fields)
    except Exception:  # noqa: BLE001 - never break delivery for a log line
        pass
_TOOLSET = "agentmail"



def _poll_sleep(seconds: float, stop_event: Optional[threading.Event] = None) -> None:
    """Polling interval sleep — use stop_event to interrupt the sleep when present (graceful shutdown = stop immediately, do not wait for a full interval).

    Synonymous with TS `pollSleep(ms, signal)` (poll-entry.ts): that uses AbortSignal to interrupt
    setTimeout, here uses threading.Event.wait.
    """
    if seconds <= 0:
        return
    if stop_event is None:
        time.sleep(seconds)
    else:
        stop_event.wait(seconds)


def _await_if_needed(fn: Callable, arg: Any) -> Any:
    """Call ``fn(arg)``; if return value is awaitable, await until completion (otherwise async callback failures will be swallowed).

    Polling loop runs in its own thread, no event loop ⇒ start a **thread-private** loop here to run it to completion.
    Failures are still raised (counted as failure by start_polling ⇒ no ack ⇒ re-fetch next round), synonymous with TS
    `await onEmail(...)` (address-code.ts:305).
    """
    import asyncio
    import inspect

    res = fn(arg)
    if not inspect.isawaitable(res):
        return res
    # Get loop available for this thread: already running / already closed / cannot get ⇒ start one ourselves (close after use).
    own_loop = False
    try:
        loop = asyncio.get_event_loop_policy().get_event_loop()
        if loop.is_running() or loop.is_closed():
            loop = None
    except Exception:
        loop = None
    if loop is None:
        loop = asyncio.new_event_loop()
        asyncio.set_event_loop(loop)
        own_loop = True
    try:
        return loop.run_until_complete(res)
    finally:
        if own_loop:
            asyncio.set_event_loop(None)
            loop.close()


#: `GET` path of the SSE endpoint (also the signature path component).
PULL_STREAM_PATH = "/api/v1/admin/pending/stream"


# ── Address-code failure feedback (design 2026-11-03 §1) ────────────────────
# The gateway's raw HTTP status → a stable error_code + a behaviour hint, so
# the agent stops instead of guessing (换参数/换路径). Only the
# network-unreachable class (status 0) is retryable. Codes + hints are
# scenario-neutral — no base/advanced wording.
_ACTIVATE_ERROR_MAP = {
    0: ("NETWORK", "gateway unreachable; retry later"),
    400: ("CODE_INVALID",
          "the code was rejected (invalid or expired); request a new one "
          "from your administrator"),
    403: ("CODE_ADDRESS_MISMATCH",
          "this code was issued for a different address — check the "
          "address/code pairing; do not retry other paths"),
    404: ("ADDRESS_CODE_UNAVAILABLE",
          "this gateway has no address-code service — do not retry other paths"),
    409: ("ADDRESS_ACTIVE",
          "this address is already active — the code cannot redeem it. Do "
          "not retry or try other paths; surface this to the user and stop"),
}
# Any other non-2xx (5xx, or an unexpected status) ⇒ surface and stop, never
# retry. This is the catch-all that keeps the emitted code set exactly the
# seven design classes.
_ACTIVATE_FALLBACK = ("GATEWAY_ERROR",
                      "internal gateway failure — surface and stop; "
                      "do not retry from here")


def _activate_failure_envelope(result: dict) -> dict:
    """Map a failed activate-address-code response onto the typed envelope.

    ``result`` is the transport layer's parsed failure dict (``status`` +
    ``error``); ``status`` 0 = network unreachable. Returns
    ``{success, error_code, error, hint, retryable, status}`` — the stable
    code, the gateway's own wording (``error``), a behaviour ``hint``, and
    ``retryable`` (true only for the network class).
    """
    status = int(result.get("status") or 0)
    code, hint = _ACTIVATE_ERROR_MAP.get(status, _ACTIVATE_FALLBACK)
    return {
        "success": False,
        "error_code": code,
        "error": result.get("error") or "activation failed (status %d)" % status,
        "hint": hint,
        "retryable": status == 0,
        "status": status,
    }


class _GatewayClient:
    def __init__(self, gateway_url: str, api_key: str, timeout: int = 30,
                 identity: str = "", *, stream_path: str = "",
                 pending_path: str = "", ack_path: str = "",
                 extra_headers: Optional[Dict[str, str]] = None):
        self.gateway_url = gateway_url.rstrip("/")
        self.api_key = api_key
        self.timeout = timeout
        # v1 signature identity: the key's email (address-scoped) or its
        # system_id (system-level). Sent as X-Api-Identity; the raw key stays
        # offline and only the derived signature crosses the wire.
        self.identity = identity
        # V2 aggregation (parity: TS GatewayClient opts): the aggregate pull lives under
        # different paths and needs an extra header. Overriding them here — and ONLY
        # here — is what keeps a second hand-built client from silently hitting the
        # per-address endpoint (that was QA defect B2 on the TS side).
        self.stream_path = stream_path or PULL_STREAM_PATH
        self.pending_path = pending_path or "/api/v1/admin/pending"
        self.ack_path = ack_path or "/api/v1/admin/pending/ack"
        self.extra_headers: Dict[str, str] = dict(extra_headers or {})

    def _signed_headers(self, method: str, path: str,
                        data: Optional[bytes]) -> Dict[str, str]:
        """Return the v1 signature headers for a request (empty if no key)."""
        from aimail_base import compute_api_signature
        h: Dict[str, str] = {}
        if not self.api_key:
            return h
        if self.identity:
            h["X-Api-Identity"] = self.identity
        sig = compute_api_signature(self.api_key, method, path,
                                    data or b"")
        if sig:
            h.update(sig)
        # Aggregation header rides on every leg (stream/pending/ack): the gateway
        # authorizes the AgentSystemId per request, so a client that sets it on only
        # one endpoint is broken by construction.
        h.update(self.extra_headers)
        return h

    def _request(
        self,
        method: str,
        path: str,
        body: Optional[dict] = None,
        raw_body: Optional[bytes] = None,
        headers: Optional[dict] = None,
    ) -> dict:
        """One gateway call, through the kernel's client.

        Everything the old ``urlopen`` block did by hand — the JSON envelope, the array wrap, the
        "status is authoritative" rule, the 30 s budget, the process client id — is
        ``aimail-transport::http``'s now, so the answer here is the reply the kernel normalised.
        """
        data = None
        if raw_body is not None:
            data = raw_body
        elif body is not None:
            data = json.dumps(body).encode("utf-8")

        # v1 API signature (raw key stays offline).
        req_headers = self._signed_headers(method, path, data)
        if headers:
            req_headers.update(headers)
        return json.loads(
            _ffi.http_request(
                self.gateway_url,
                method,
                path,
                data,
                json.dumps(req_headers),
                int(float(self.timeout or 30) * 1000),
            )
        )

    # ── Attachment API ──────────────────────────────────────────

    def upload_attachment(self, file_path: str) -> dict:
        """POST /api/v1/upload -- upload a file as an attachment."""
        path = Path(file_path)
        if not path.is_file():
            return {"status": 400, "error": f"File not found: {file_path}"}
        content = path.read_bytes()
        # Use multipart-like approach via raw bytes with content-type header
        boundary = "----HermesBoundary"
        body = (
            f"--{boundary}\r\n"
            f"Content-Disposition: form-data; name=\"file\"; filename=\"{path.name}\"\r\n"
            f"Content-Type: application/octet-stream\r\n\r\n"
        ).encode("utf-8") + content + f"\r\n--{boundary}--\r\n".encode("utf-8")
        return self._request(
            "POST",
            "/api/v1/upload",
            raw_body=body,
            headers={"Content-Type": f"multipart/form-data; boundary={boundary}"},
        )

    def download_attachment(self, attachment_id: str) -> Optional[bytes]:
        """GET /api/v1/attachments/{id} -- download attachment bytes."""
        path = f"/api/v1/attachments/{attachment_id}"
        try:
            status, payload = _ffi.http_request_bytes(
                self.gateway_url,
                "GET",
                path,
                None,
                json.dumps(dict(self._signed_headers("GET", path, None))),
                int(float(self.timeout or 30) * 1000),
            )
        except Exception as e:
            logger.error("download_attachment(%s) failed: %s", attachment_id, e)
            return None
        if not 200 <= status < 300:
            logger.error("download_attachment(%s) failed: HTTP %d", attachment_id, status)
            return None
        return payload


    def list_whitelists_by_domain(self, domain: str) -> list:
        """GET /api/v1/whitelists?domain= — List all whitelist rows for the system this domain belongs to.

        Parameter name is `domain` (ListWhitelistsQuery{domain}), not domain_addr.
        """
        r = self._request("GET", f"/api/v1/whitelists?domain={domain}")
        data = r.get("data", r) if isinstance(r, dict) else r
        return data if isinstance(data, list) else []

    def delete_whitelist_entry_by_id(self, entry_id: int) -> dict:
        """DELETE /api/v1/whitelists/:id — Delete by primary key (precise, will not accidentally affect rows with same value)."""
        return self._request("DELETE", f"/api/v1/whitelists/{int(entry_id)}")

    # ── Agent State API (per-agent KV store) ─────────────────────

    def put_contact(self, address: str, profile: str) -> dict:
        """PUT /api/v1/contacts/:address — atomic write + name index + merge."""
        return self._request("PUT", f"/api/v1/contacts/{address}",
                             body={"profile": profile})

    def get_contact(self, address: str) -> Optional[dict]:
        """GET /api/v1/contacts/:address — returns {address, profile} or None."""
        result = self._request("GET", f"/api/v1/contacts/{address}")
        if result.get("status") == 200:
            return {"address": result.get("address"), "profile": result.get("profile")}
        return None

    def get_contacts_by_name(self, name: str) -> list:
        """GET /api/v1/contacts?name=... — returns [{"address":...,"profile":...}]."""
        result = self._request("GET", f"/api/v1/contacts?name={name}")
        if result.get("status") == 200:
            return result.get("results", [])
        return []

    def get_contact_profiles(self, addresses: List[str]) -> dict:
        """GET /api/v1/contacts?addresses=a,b,c — batch profile lookup.

        Returns {"my_profile": {...}|None, "sender_profile": {addr: profile},
        "recipients_profile": {addr: profile}, "results": [...]}.
        Empty dict on failure (caller treats as no profiles available).
        """
        addrs = [a.strip() for a in addresses if a and a.strip()]
        if not addrs:
            return {}
        q = urllib.parse.quote(",".join(addrs), safe="@")
        result = self._request("GET", f"/api/v1/contacts?addresses={q}")
        if result.get("status") == 200:
            return {
                "my_profile": result.get("my_profile"),
                "sender_profile": result.get("sender_profile", {}),
                "recipients_profile": result.get("recipients_profile", {}),
            }
        logger.warning("[aimail_gateway] batch contacts lookup failed: HTTP %s", result.get("status"))
        return {}

    # ── Domain / API Key management ─────────────────────────────

    def activate_address(self, code: str, email_address: str = "", scopes: Optional[list] = None) -> dict:
        """POST /api/v1/activate-address -- Agent activates an address code to get raw_key.

        No authentication required -- the address activation code IS the credential.

        Args:
            code: The address activation code (e.g. "addr-xxxx-xxxx-...")
            email_address: The email address to bind to the API key (required)
            scopes: Optional scope list (defaults to ["agent"])

        Returns ``{"status": 200, "raw_key": "sk-...", "api_key_id": N, ...}``
        """
        body = {"code": code, "email_address": email_address, "scopes": scopes or ["agent"]}
        result = self._request("POST", "/api/v1/activate-address", body=body)
        raw_key = result.get("raw_key", "")
        if not raw_key:
            return {"success": False, "error": f"activation failed: {result}"}
        return {
            "success": True,
            "raw_key": raw_key,
            "api_key_id": result.get("api_key_id", ""),
        }

    def activate_address_code(self, code: str, email_address: str,
                              agent_system_id: str = "", anchor_id: str = "") -> dict:
        """POST /api/v1/activate-address-code -- activate a shared_addr address
        code (open-application plan §2.4).

        The email is lowercased before sending: the gateway stores the key's
        address lowercased and pull matches on exact email SQL — a case
        mismatch would silently orphan the agent's mail.

        Returns ``{"success": True, "raw_key", "system_id", "email_address",
        "expires_at", "manager_address"}`` on success. On failure returns the
        typed envelope ``{"success": False, "error_code", "error", "hint",
        "retryable", "status"}`` — the stable code + a behaviour hint so the
        agent stops instead of guessing (design 2026-11-03 §1). Only the
        network-unreachable class (status 0) is retryable.

        The AgentSystemId header (contract §5.2) must ride on the activation call: the
        gateway records the address's AgentSystemId ownership at redemption time, and the
        aggregate SSE authorizes only addresses carrying that row. Activating without it
        produces a binding whose aggregate stream is refused (403) — the V2 counterpart of
        the TS client's missing-header defect.
        """
        body = {"code": code, "email_address": (email_address or "").strip().lower()}
        if str(anchor_id or "").strip():
            # Registered with the gateway so every later pull can be checked against it (contract
            # §7.1): sha256(email + anchor). The gateway never sees the anchor itself.
            body["anchor_id"] = str(anchor_id).strip().lower()
        result = self._request(
            "POST",
            "/api/v1/activate-address-code",
            body=body,
            headers=({"X-Agent-System-Id": agent_system_id}
                     if str(agent_system_id or "").strip() else None),
        )
        raw_key = result.get("raw_key", "")
        if not raw_key:
            return _activate_failure_envelope(result)
        return {
            "success": True,
            "raw_key": raw_key,
            "system_id": result.get("system_id", ""),
            "email_address": result.get("email_address", ""),
            "expires_at": result.get("expires_at", ""),
            # Manager the gateway stored in the activation transaction. Lets the
            # binding carry the same value the gateway wrote instead of
            # inferring it later (whoami needs the key this call just issued).
            "manager_address": result.get("manager_address", ""),
        }

    def activate_address_code_persist(
        self, code: str, email_address: str, agent_id: str = "",
        profile_dir: str = "", *, agent_system_id: str = "",
        workspace_path: str = "",
    ) -> dict:
        """Activate AND persist — the agent self-service consumption chain
        (open-application plan §2.4/§C.1 item 7: persisted structure is
        isomorphic to the register path).

        After a successful activate-address-code, writes:

        1. ``~/.aimail/systems/{system_id}/{cleaned_addr}/agentmail.json``
           — fields isomorphic to the register chain (agent_id, email,
           gateway_url, domain, system_id, api_key, expires_at). No
           ``webhook_url``/``webhook_secret``: the binding carries no local
           inbound endpoint any more (the gateway does not push, and the
           kernel's pull service hands mail to the host's own callback).
           Landing goes through the shared atomic writer
           ``aimail_base.save_agent_config`` (tmp+rename+0600, parity with
           TS mail-core saveBinding). ``domain`` is derived from the
           address's @-part.
        2. ``~/.aimail/systems/{system_id}/aimail_gateway.json`` — the
           gateway connection file (gateway_url + system_id), only if
           absent (never overwrites an existing system's admin_key).
        3. Pointer ``{profile_dir}/{POINTER_FILE}`` (system_id + email) when
           ``profile_dir`` is given (the agent's platform home; discovery
           + log naming read it). The filename is taken from
           ``aimail_contract.POINTER_FILE`` — never spelled out here.

        After this returns success, the 6 tools / preprocess / pull all
        read the key from the same files the register path produces —
        no CLI involvement.

        ``agent_id`` defaults to the address local-part (the
        activateAddressCode flow has no separate agent concept — the
        mailbox IS the agent).
        """
        asid = str(agent_system_id or "").strip()
        # V1 callers keep the exact 2-arg seam (monkeypatched fakes in older host code);
        # only a V2 activation passes the AgentSystemId through.
        anchor = ""
        try:
            import v2.anchor as _anchor_mod
            anchor = _anchor_mod.anchor_id(email_address, str(workspace_path or ""))
        except Exception:  # noqa: BLE001 — no anchor claimed is always allowed
            anchor = ""
        # Hosts (and their older test fakes) may override the 2-arg seam; fall back to it rather
        # than break activation. The anchor claim is then absent — the gateway simply has nothing to
        # compare for this address (documented behaviour, not a silent downgrade of an active check).
        _kw = {}
        if asid:
            _kw["agent_system_id"] = asid
        if anchor:
            _kw["anchor_id"] = anchor
        try:
            act = self.activate_address_code(code, email_address, **_kw)
        except TypeError:
            act = self.activate_address_code(code, email_address)
        if not act.get("success"):
            return act

        import aimail_base as _abm

        sid = act["system_id"]
        email = act["email_address"]
        domain = email.rsplit("@", 1)[-1] if "@" in email else ""
        aid = agent_id or email.split("@")[0]

        # 1. Address-keyed agentmail.json — register-isomorphic fields.
        cfg = {
            "agent_id": aid,
            "email": email,
            "gateway_url": self.gateway_url,
            "domain": domain,
            "system_id": sid,
            "api_key": act["raw_key"],
        }
        if asid:
            # V2 binding (contract §7.1): the AgentSystemId is what the aggregate SSE
            # authorizes, and workspace_path is the routing space. Both are written here,
            # by the activation path, so no second process has to guess them.
            cfg["agent_system_id"] = asid
        ws = str(workspace_path or "").strip()
        if ws:
            cfg["workspace_path"] = ws
        # Provenance (2026-11-25): this is the ONLY place a binding is minted. A hand-written
        # agentmail.json cannot produce a key the gateway accepts, and python/aimail/v2/binding.py reports
        # any file that lacks this stamp (strict mode refuses it outright).
        cfg["binding_source"] = "activate-address-code"
        cfg["activated_at"] = datetime.now(tz=timezone.utc).isoformat().replace("+00:00", "Z")
        if act.get("expires_at"):
            cfg["expires_at"] = act["expires_at"]
        # 1c. Security officer (manager) = the value **actually written** by the gateway in the activation transaction (returned as-is in the activation response).
        #     This is the first source on the agent side: whoami can only be queried after the key is readable, and it reads
        #     the same domain_addr_meta table ⇒ no more secondary inference/self-parsing of prompt text.
        #     With this, manage_contacts(add) no longer needs to say "no manager available".
        if str(act.get("manager_address") or "").strip():
            cfg["manager_address"] = str(act["manager_address"]).strip()
        p = _abm.save_agent_config(aid, cfg, sid)

        # 2. Gateway connection file — create-if-absent only, **agent scope**.
        #    Audit D3: here we once wrote the agent-level raw_key into a field named admin_key —— semantic mismatch
        #    (it is not a management key) and duplicates holding a key with agentmail.json. Now only write connection info
        #    + scope marker; the agent's own key is only in one copy in agentmail.json
        #    (aimail_base._load_gateway_config already accepts files with scope=agent).
        # M1.6: this path helper moves into aimail-store; until then it lives with its only caller.
        gp = _abm._gateway_config_path(sid)
        if not gp.is_file():
            import aimail_base as _abm
            _abm.atomic_write_private(gp, json.dumps({
                "gateway_url": self.gateway_url,
                "system_id": sid,
                "domain": domain,
                "scope": "agent",
            }, indent=2, ensure_ascii=False) + "\n")

        # 3. Discovery pointer (best-effort — log naming degrades without it).
        #    ``profile_dir`` = the agent's platform home (contains `~`/relative paths, expand before writing to disk +
        #    absolutized before writing to disk); contract file name references ``aimail_contract.POINTER_FILE`` (no literals).
        pointer_written = False
        pointer_path = ""
        if profile_dir:
            try:
                d = Path(os.path.expanduser(str(profile_dir)))
                if not d.is_absolute():
                    d = Path(os.path.abspath(str(d)))
                ptr = d / _contract.POINTER_FILE
                _abm._write_pointer(ptr, sid, email)
                pointer_written = True
                pointer_path = str(ptr)
            except Exception:
                pass

        # hot-add: binding just written to disk ⇒ notify the pull runtime already running in the same process to start a handle for it.
        # Without this line, address code activation (which happens after host startup) would have to wait for the next restart to receive mail.
        _abm._fire_binding_created(dict(cfg))

        return {
            "success": True,
            "raw_key": act["raw_key"],
            "system_id": sid,
            "email_address": email,
            "expires_at": act.get("expires_at", ""),
            "manager_address": str(cfg.get("manager_address") or ""),
            "config_path": str(p),
            "pointer_written": pointer_written,
            "pointer_path": pointer_path,
        }

    # ── Pull (agent scope) ──────────────────────────────────────


    # ── Pull (agent scope) ──────────────────────────────────────
    #
    # The loop, its transport and its decisions are the kernel's
    # (`aimail-transport::service`). This method is the host side of that boundary: it starts the
    # service, hands each delivery to `on_email`, and reports the verdict back. Everything else —
    # signing, SSE, long-poll, the 409 slot, demotion, back-off, ack, ledger — happens inside.

    def _service_config(self, interval: float, limit: int, mode: Optional[str]) -> str:
        """The one document the kernel needs, from what this client already holds."""
        headers = getattr(self, "extra_headers", None) or {}
        anchor = ""
        for name, value in headers.items():
            if str(name).lower() == "x-aimail-anchor":
                anchor = str(value)
        chosen = mode
        if chosen is None:
            try:
                from aimail_base import PULL_MODE_ENV, parse_pull_mode
                chosen = parse_pull_mode(os.environ.get(PULL_MODE_ENV))
            except Exception:
                chosen = "auto"
        return json.dumps({
            "base_url": self.gateway_url,
            "api_key": self.api_key,
            "identity": self.identity or "",
            "anchor": anchor,
            "system_id": "",
            "system_name": "",
            "limit": max(1, min(int(limit or 20), 200)),
            "interval_ms": int(max(0.0, float(interval or 30.0)) * 1000),
            "mode": chosen,
            "timeout_ms": int(float(self.timeout or 30) * 1000),
        })

    def start_polling(self, on_email: Callable[[dict], Any], interval: float = 30.0,
                      limit: int = 20, max_rounds: Optional[int] = None,
                      stop_event: Optional[Any] = None,
                      mode: Optional[str] = None,
                      _service: Optional[Any] = None) -> dict:
        """Run the inbound loop: the kernel decides and transports, this hands mail to `on_email`.

        The contract per delivery is unchanged (`{"id", "email", "headers", "body"}`), except that
        `body` is now the **preprocessed** payload: preprocessing, attachments and routing all ran
        inside the kernel before this call. `on_email`'s verdict goes back through `feed`:
        `None`/void or `{"status": "accepted"}` acks; `{"status": "skip"}` leaves the mail pending;
        a raise counts as a failure and the mail is offered again.

        `stop_event` stops within one in-flight request (checked before every kernel call), and
        `max_rounds` bounds the number of `advance` calls — a *step* bound, not a gateway-round bound:
        one round of N deliveries costs N+1 steps. It exists for tests.
        """
        # `_service` is the test seam: the same loop, over a scripted kernel service. Production
        # callers never pass it.
        service = _service or _ffi.PullService(self._service_config(interval, limit, mode))
        stats = {"pulled": 0, "acked": 0, "errors": 0, "skipped": 0, "intercepted": 0}
        rounds = 0
        while True:
            if stop_event is not None and stop_event.is_set():
                service.stop()
                break
            if max_rounds is not None and rounds >= max_rounds:
                service.stop()
                break
            rounds += 1
            step = json.loads(service.advance())
            kind = step.get("step")
            if kind == "stop":
                break
            if kind == "idle":
                _poll_sleep(step.get("ms", 0) / 1000.0, stop_event)
                continue
            if kind != "deliver":
                break
            payload = step.get("payload") or {}
            delivery = {
                "id": step.get("delivery_id"),
                "email": step.get("email") or payload.get("my_aimail_addr", ""),
                "headers": {},
                "body": payload,
                "session_id": step.get("session_id", ""),
                "moved_from": step.get("moved_from") or "",
                "resolution": step.get("resolution", ""),
                "attachments": step.get("attachments") or [],
                "attachments_md": step.get("attachments_md") or [],
            }
            verdict: dict
            try:
                result = _await_if_needed(on_email, delivery)
            except Exception as exc:  # noqa: BLE001 — one bad mail never stops the loop
                stats["errors"] += 1
                logger.warning("[aimail-pull] delivery id=%s not accepted: %s: %s",
                               delivery["id"], type(exc).__name__, exc)
                verdict = {"status": "failed", "detail": str(exc)}
            else:
                if isinstance(result, dict) and str(result.get("status", "")) == "skip":
                    stats["skipped"] += 1
                    verdict = {"status": "skipped", "reason": str(result.get("reason", ""))}
                else:
                    stats["pulled"] += 1
                    verdict = {"status": "accepted"}
                    if delivery["session_id"]:
                        verdict["session_id"] = delivery["session_id"]
            service.feed(json.dumps(verdict))
        final = json.loads(service.stats())
        stats["acked"] = final.get("acked", 0)
        stats["errors"] += final.get("round_errors", 0)
        stats["skipped"] = final.get("skipped", 0)
        stats["intercepted"] = final.get("intercepted", 0)
        return stats

# ═══════════════════════════════════════════════════════════════
# Agent Tools
# ═══════════════════════════════════════════════════════════════

# ── Agent-system detection registry ──────────────────────────────
# Different agent systems are detected (and versioned) differently.
# Add a new entry to extend support; explicit config/env always wins
# over automatic detection (see _agent_identity).
# Explicit identity override: on multi-agent coexistence machines, "directory exists" detection misjudges (Hermes directory exists on
# OpenClaw machines too, registry order causes OpenClaw process to be detected as hermes).
# Platform adaptation layer (aimail_deerflow / aimail_hermes adapter) injects its own identity at import time.
_AGENT_IDENTITY_OVERRIDE = None    # Set by adaptation layer, e.g. "openclaw/2026.7.1"
_AGENT_MODEL_OVERRIDE = None       # Set by adaptation layer, main/default model name (e.g. "glm-5.3-flash")


def set_agent_model(model: str) -> None:
    """Set the model segment of X-AIMail-Agent (main/default model), header becomes {platform}/{ver}+{model}."""
    global _AGENT_MODEL_OVERRIDE
    if isinstance(model, str) and model.strip():
        _AGENT_MODEL_OVERRIDE = model.strip()

_AGENT_DETECTORS = [
    {
        "name": "hermes",
        "detect": lambda home: bool(os.environ.get("HERMES_PROFILE_DIR"))
        or os.path.isdir(os.path.join(home, ".hermes")),
        "version_args": ["hermes", "--version"],
        "version_re": r"v([0-9][0-9.]*)",
    },
    {
        "name": "openclaw",
        "detect": lambda home: os.path.isdir(os.path.join(home, ".openclaw")),
        "version_args": ["openclaw", "--version"],
        "version_re": r"([0-9][0-9.]*-?[0-9]*)",
    },
]


def _detect_agent_identity() -> str:
    """Auto-detect {platform}/{version} by walking the detector registry."""
    if _AGENT_IDENTITY_OVERRIDE:
        return _AGENT_IDENTITY_OVERRIDE
    home = os.path.expanduser("~")
    for det in _AGENT_DETECTORS:
        try:
            if det["detect"](home):
                version = "unknown"
                try:
                    r = subprocess.run(
                        det["version_args"], capture_output=True, text=True, timeout=5
                    )
                    out = (r.stdout or r.stderr).strip()
                    m = re.search(det["version_re"], out)
                    if m:
                        version = m.group(1)
                except Exception:
                    pass
                return f"{det['name']}/{version}"
        except Exception:
            continue
    return "unknown/unknown"


def _agent_identity() -> str:
    """X-AIMail-Agent header value: {platform}/{version}.

    Only real detection results are reported: the host agent system is
    identified by walking the _AGENT_DETECTORS registry (different
    systems are detected differently). If nothing is detected the value
    is unknown/unknown — we never guess.
    """
    ident = _detect_agent_identity()
    if _AGENT_MODEL_OVERRIDE and '+' not in ident:
        ident = f"{ident}+{_AGENT_MODEL_OVERRIDE}"
    return ident


def _lifecycle_profile_dir(profile_home: Optional[str]) -> str:
    """The profile dir that owns the discovery pointer for THIS call.

    Owner ruling (2026-10-27): the pointer belongs to the agent that
    executes the lifecycle action — "in whose dialog it runs is whose
    pointer". Resolution is automatic, the agent never passes it: the
    adapter layer (hermes / deer-flow) injects ``_PROFILE_DIR_RESOLVER``
    at import time; the explicit ``profile_home`` argument (legacy
    callers) still wins when given. Empty string = no pointer side
    effect (generic host, degradation is the pre-existing semantic).
    """
    if profile_home is not None:
        return str(profile_home or "")
    import aimail_base as _abm
    resolver = _abm._PROFILE_DIR_RESOLVER
    if resolver is None:
        return ""
    try:
        d = resolver()
    except Exception:  # noqa: BLE001 — pointer is best-effort, never fail the action
        return ""
    return str(d or "")


def _lifecycle_pointer_write(profile_dir: str, system_id: str, email: str) -> dict:
    """Write ``{profile}/{POINTER_FILE}`` (bind's pointer half, best-effort)."""
    import aimail_base as _abm
    d = str(profile_dir or "").strip()
    if not d:
        return {"pointer_written": False, "pointer_path": ""}
    try:
        p = Path(os.path.expanduser(d))
        if not p.is_absolute():
            p = Path(os.path.abspath(d))
        ptr = p / _contract.POINTER_FILE
        _abm._write_pointer(ptr, system_id, email)
        return {"pointer_written": True, "pointer_path": str(ptr)}
    except Exception:  # noqa: BLE001 — same best-effort class as the persist chain
        return {"pointer_written": False, "pointer_path": ""}


def aimail_address(
    action: str,
    code: str = "",
    email: str = "",
    gateway_url: Optional[str] = None,
    profile_home: Optional[str] = None,
) -> dict:
    """Address-level mailbox lifecycle — the single agent-facing entry.

    ``action`` ∈ ``bind`` | ``pause`` | ``resume`` | ``unbind``:

    - ``bind`` (D3 three modes, idempotent):
      ① an active local binding already carries an api_key ⇒ ``already_bound`` —
      no gateway call, a supplied code is NOT consumed, the key is never
      rotated, the binding file is untouched;
      ② no active binding but an archived one exists (the archived binding
      copy, see ``BINDING_ARCHIVED_SUFFIX``) ⇒ restore by rename (0
      gateway calls, cloud key untouched) + pointer;
      ③ nothing local ⇒ cloud activation with the one-time code
      (``POST /api/v1/activate-address-code`` + register-isomorphic persist).
      A code together with an existing local binding is refused as
      ``already_bound`` (the code stays unconsumed).
    - ``pause`` / ``resume``: flip the local ``paused`` flag on the binding —
      purely local, no gateway request, no cloud state change. resume also
      re-fires the in-process hot-add so a running host starts the loop
      without a restart. No local binding ⇒ ``not_bound`` (never guessed).
    - ``unbind``: archive the binding (same-directory rename to the
      archived copy, ``BINDING_ARCHIVED_SUFFIX`` — the key bytes survive,
      that is what makes the code-less re-bind possible) + clear THIS
      profile's pointer (only when the pointer's own email matches). No
      gateway request.

    The agent-visible schema carries NO profile parameter: the pointer is
    owned by the executing agent's profile (auto-resolved via the adapter's
    ``_PROFILE_DIR_RESOLVER``). ``profile_home`` is an internal compatibility
    parameter (legacy callers), not part of the tool schema.

    Returns ``{"success", "action", "reason", ...}``; ``success=False`` with
    ``reason`` ∈ {bad-action, missing-email, not-bound, not-archived,
    email-mismatch, already-bound, gateway-url-required, ...} — every
    failure is explicit, nothing is silently skipped.
    """
    import aimail_base as _abm

    act = str(action or "").strip().lower()
    addr = str(email or "").strip()
    if act not in ("bind", "pause", "resume", "unbind"):
        return {"success": False, "action": act, "reason": "bad-action",
                "error": "action must be one of bind|pause|resume|unbind"}
    if not addr:
        return {"success": False, "action": act, "reason": "missing-email",
                "error": "email is required — the mailbox this acts on"}
    addr = addr.lower()

    found = _abm.find_binding_by_email(addr)
    active = found.get("active")

    if act == "bind":
        # ── Mode ①: idempotent — a local key already exists ───────────
        if active is not None and str(active.get("api_key") or "").strip():
            # The pointer is still written: a bind guarantees the
            # executing profile's pointer (self-heals a deleted pointer;
            # same value, idempotent). No gateway call, code unconsumed,
            # key untouched.
            sid = str(active.get("system_id") or "")
            ptr = _lifecycle_pointer_write(
                _lifecycle_profile_dir(profile_home), sid, addr)
            return {"success": True, "action": "bind",
                    "reason": "already_bound", "email": addr,
                    "system_id": sid,
                    "path": found.get("active_path", ""),
                    "gateway_calls": 0, **ptr,
                    "note": "binding already carries a key — nothing was "
                            "called, no code was consumed, the key is "
                            "untouched"}
        # ── Mode ②: local restore from the archive (code optional,
        # unused) — 0 gateway calls ──────────────────────────────────────
        if found.get("archived_path"):
            # restore_binding resolves via ``_config_path`` (the ACTIVE
            # filename); the archive is that name + suffix, so derive it.
            _a = Path(found["archived_path"])
            _active_path = _a.with_name(
                _a.name[: -len(_abm.BINDING_ARCHIVED_SUFFIX)])
            r = _abm.restore_binding({"_config_path": str(_active_path)}, addr)
            if not r.get("success"):
                return {"success": False, "action": "bind",
                        "reason": r.get("reason", "restore-failed"),
                        "email": addr, "path": r.get("path", "")}
            # Re-read the restored file so the return shape carries the
            # real system_id for the pointer.
            try:
                cfg = json.loads(Path(r["path"]).read_text(encoding="utf-8"))
            except Exception:  # noqa: BLE001
                cfg = {}
            if str(cfg.get("email") or "").lower() != addr:
                return {"success": False, "action": "bind",
                        "reason": "email-mismatch", "email": addr,
                        "path": r.get("path", "")}
            sid = str(cfg.get("system_id") or "")
            ptr = _lifecycle_pointer_write(
                _lifecycle_profile_dir(profile_home), sid, addr)
            try:
                _abm.set_agent_context(addr.split("@")[0], sid)
            except Exception:  # noqa: BLE001 — context injection is a convenience path
                pass
            return {"success": True, "action": "bind",
                    "reason": "restored", "email": addr,
                    "system_id": sid, "path": r.get("path", ""),
                    "gateway_calls": 0, **ptr}
        # ── Mode ③: cloud activation with the one-time code ───────────
        # ── Contract C1: a single-address host must refuse the SECOND address ───────
        # The host capability comes from the bound provider (host plugin); when it says
        # "single", an active binding for a DIFFERENT address means this bind would
        # violate §11.2. Refuse locally with a stable reason BEFORE spending the code —
        # a consumed code cannot be re-issued, so refusing early is the only safe order.
        _ctx_caps = _abm.get_binding_context()
        if str(_ctx_caps.get("address_model") or "") == "single":
            try:
                _others = [c for c in _abm.iter_agentmail_configs("")
                           if _abm.is_agent_scope_binding(c)
                           and str(c.get("email") or "").lower() != addr
                           and c.get("paused") is not True]
            except Exception:  # noqa: BLE001 — enumeration failure must not block a bind
                _others = []
            if _others:
                return {"success": False, "action": "bind",
                        "reason": "second-address",
                        "error_code": "SINGLE_ADDRESS_HOST",
                        # Contract C18: name the first unmet layer of §11.2.
                        "failed": "wake",
                        "error": "this is a single-address host and it already carries "
                                 "another mailbox (%s)" % str(_others[0].get("email") or ""),
                        "hint": "unbind the current mailbox first, or run on a multi-address "
                                "host; the activation code was NOT consumed",
                        "retryable": False, "email": addr,
                        "existing_emails": [str(c.get("email") or "") for c in _others]}
        if not str(code or "").strip():
            return {"success": False, "action": "bind",
                    "reason": "not-bound",
                    "error_code": "NO_ACTIVATION_CONTEXT",
                    "error": "no local binding (active or archived) for this "
                             "address and no activation code given",
                    "hint": "binding happens during install; nothing to do "
                            "in this conversation",
                    "retryable": False,
                    "email": addr}
        gw = str(gateway_url or os.environ.get("AIMAIL_GW_URL", "")).strip()
        if not gw:
            return {"success": False, "action": "bind",
                    "reason": "gateway-url-required",
                    "error": "gateway_url is required for cloud activation "
                             "(or set AIMAIL_GW_URL)", "email": addr}
        client = _GatewayClient(gw, "")
        # Contract §7.1: a V2 binding carries the local AgentSystemId (what the aggregate
        # stream authorizes) and the routing space. The host plugin supplies them; core
        # never imports the host layer (provider injection, see aimail_base).
        _ctx_vals = _abm.get_binding_context()
        res = client.activate_address_code_persist(
            str(code).strip(), addr,
            profile_dir=_lifecycle_profile_dir(profile_home),
            agent_system_id=str(_ctx_vals.get("agent_system_id") or ""),
            workspace_path=str(_ctx_vals.get("workspace_path") or ""))
        if res.get("success"):
            try:
                _abm.set_agent_context(addr.split("@")[0],
                                       str(res.get("system_id") or ""))
            except Exception:  # noqa: BLE001 — context injection is a convenience path
                pass
        return res

    # pause / resume / unbind all need an ACTIVE local binding.
    if active is None:
        extra = (" (an archived binding exists — use bind to restore it)"
                 if found.get("archived_path") else "")
        return {"success": False, "action": act, "reason": "not-bound",
                "error": "no active local binding for %s%s" % (addr, extra),
                "email": addr}

    if act == "pause":
        r = _abm.set_binding_paused(active, True, addr)
        r["action"] = "pause"
        r["email"] = addr
        if r.get("success") and r.get("reason") == "paused":
            r["note"] = "receiving stopped locally; the cloud key is " \
                        "untouched — resume to continue"
        return r

    if act == "resume":
        r = _abm.set_binding_paused(active, False, addr)
        r["action"] = "resume"
        r["email"] = addr
        if r.get("success") and r.get("reason") == "resumed":
            # Hot-add: a host running in THIS process starts the loop for
            # the restored flag without a restart (same hook the bind
            # persist chain fires). A host that has no runtime registered
            # simply picks the binding up at its next start.
            try:
                _abm._fire_binding_created(dict(active))
            except Exception:  # noqa: BLE001 — the file state is already correct
                pass
            r["note"] = "receiving resumed locally (0 gateway calls)"
        return r

    # unbind — D2 archive + this profile's pointer
    r = _abm.archive_binding(active, addr)
    r["action"] = "unbind"
    r["email"] = addr
    if r.get("success") and r.get("reason") == "archived":
        pd = _lifecycle_profile_dir(profile_home)
        pc = _abm.clear_pointer_if_email_match(pd, addr) if pd else {
            "cleared": False, "reason": "no-profile"}
        r["pointer_cleared"] = bool(pc.get("cleared"))
        r["pointer_path"] = pc.get("path", "")
        r["note"] = "binding archived locally (key bytes kept for a code-less " \
                    "re-bind); the cloud key is untouched — bind restores " \
                    "receiving"
    return r


def activate_address_code(
    code: str,
    address: str,
    gateway_url: Optional[str] = None,
    profile_home: Optional[str] = None,
) -> dict:
    """Legacy alias of ``aimail_address(action="bind")`` — kept for the
    existing call surface; the agent-visible tool is now ``aimail_address``.

    See ``aimail_address`` for the full contract (three bind modes,
    idempotency, pointer ownership). Behavior is unchanged for the
    activation path; a code supplied while a local binding already exists
    is refused (``already_bound``) instead of hitting the gateway.
    """
    res = aimail_address("bind", code=code, email=address,
                         gateway_url=gateway_url, profile_home=profile_home)
    if res.get("reason") == "gateway-url-required":
        # Old contract: a missing gateway raised ValueError (tests +
        # adapters rely on the exception, not a result dict).
        raise ValueError("gateway_url is required (or set AIMAIL_GW_URL)")
    return res


def role_calibrator() -> dict:
    """Trigger the identity-calibration welcome mail for your own address.

    One gateway call, no local state: the unified ``POST /api/v1/system/welcome`` endpoint runs its
    agent branch — the recipient is this key's own bound address (the body ``to`` is ignored), the
    mail carries the persona/signature/current_time reply instructions, and your manager is cc'd for
    approval. Reply to the welcome mail when it arrives; the ``[AIMail] Persona applied``
    notification closes the loop.

    Requires activation first: without an agent-scope binding there is no address of your own to
    welcome. The refusal-before-calling order and the envelope are the kernel's
    (`aimail-tools::calibrator`); this only reads the profile.
    """
    config = _load_profile_config()
    if not config:
        return {"success": False, "error": "not activated"}
    return json.loads(_ffi.tool_role_calibrator(
        str(config.get("gateway_url") or ""),
        str(config.get("api_key") or ""),
        str(config.get("email") or ""),
        str(config.get("workspace_path") or ""),
        int(float(getattr(config, "timeout", 30) or 30) * 1000),
    ))


def send_mail(
    to: Union[str, List[str]],
    subject: str,
    body: str,
    cc: Optional[Union[str, List[str]]] = None,
    attachments: Optional[List[str]] = None,
    message_id: Optional[str] = None,
) -> dict:
    """Send an email via your aimail address.

    Attachments (file paths) are automatically uploaded before sending.
    For replies, pass the original email's message_id -- the tool will
    automatically resolve In-Reply-To, References headers, and the
    sender persona (from the stored inbound message metadata).

    Everything after the upload is the kernel's (`aimail-tools::send::send`): the sender persona,
    the threading headers, the minted Message-ID, the local meta written before the request, the
    retry ladder and the terminal wording. What stays here is host business — which file an
    attachment path points at, and the outbound log line.
    """
    config = _load_profile_config()
    if not config:
        return {"success": False, "error": "aimail not configured for this profile"}
    if not config.get("api_key"):
        return {"success": False, "error": "aimail api_key not available (activation may have failed)"}
    base_email = config.get("email", "")
    if not base_email:
        return {"success": False, "error": "aimail email not configured for this profile — cannot send"}

    resolved_paths, resolve_errors = _resolve_attachments(attachments) if attachments else ([], [])
    if resolve_errors:
        return {"success": False, "error": "Attachment resolution failed", "details": resolve_errors}

    upload_errors: List[str] = []
    attachment_ids: List[str] = []
    if resolved_paths:
        client = _GatewayClient(config["gateway_url"], config["api_key"], identity=base_email)
        for path in resolved_paths:
            size_err = _check_attachment_size(path)
            if size_err:
                upload_errors.append(size_err)
                continue
            resp = client.upload_attachment(path)
            if resp.get("status") == 201:
                attachment_ids.append(str(resp.get("attachment_id", resp.get("id", ""))))
            else:
                upload_errors.append(
                    f"Upload failed for {Path(path).name}: "
                    f"{resp.get('error', 'HTTP ' + str(resp.get('status', '?')))}")
        if upload_errors and not attachment_ids:
            return {"success": False, "error": "All attachments failed", "details": upload_errors}

    persona = _current_persona_name()
    approved = list_personas() if persona else []
    out = json.loads(_ffi.tool_send_mail(
        str(config.get("gateway_url") or ""),
        str(config.get("api_key") or ""),
        base_email,
        str(_aimail_dir()),
        base_email,
        str(config.get("domain") or ""),
        persona or "",
        bool(persona and persona in approved),
        _agent_identity(),
        message_id or "",
        json.dumps(to),
        json.dumps(cc),
        subject or "",
        body or "",
        json.dumps(attachment_ids),
        datetime.now().isoformat(),
        int(float(getattr(config, "timeout", 30) or 30) * 1000),
    ))
    if out.get("success") and not out.get("duplicate") and config.get("save_raw_snapshots", True):
        _save_outbound_snapshot(
            out.get("message_id", ""), out.get("sender", base_email), out.get("sender", base_email),
            ", ".join(to) if isinstance(to, (list, tuple)) else str(to), subject, body,
            out.get("cc") or [], resolved_paths, [{"id": i} for i in attachment_ids],
            out.get("in_reply_to", ""), out.get("references", ""))
    if out.get("success") and not message_id:
        out["thread_bootstrapped"] = True
    if out.get("success") and upload_errors:
        out["note"] = (f"Sent, but {len(upload_errors)} attachment(s) had issues: "
                       f"{'; '.join(upload_errors[:3])}")
    if out.get("success"):
        try:
            _log_aimail("outbound", out.get("sender", base_email), to, subject,
                        email_id=out.get("message_id", ""))
        except Exception:
            pass
    return out


def manage_contacts(
    action: str,
    address: Optional[str] = None,
    direction: str = "all",
    **kwargs,
) -> dict:
    """Manage your address book (whitelist).

    Args:
        action: "check", "add", or "remove"
        address: email address to add/remove (required for add/remove)
        direction: "from" (default, inbound receive) or "to" (outbound send) or "all"
    """
    config = _load_profile_config() or {}
    return json.loads(_ffi.tool_manage_contacts(
        str(config.get("gateway_url") or ""),
        str(config.get("api_key") or ""),
        str(config.get("email") or ""),
        str(config.get("manager_address") or ""),
        action,
        address or "",
        direction or "all",
        str((kwargs or {}).get("description") or ""),
        bool(config),
        int(float(getattr(config, "timeout", 30) or 30) * 1000),
    ))



# ── Contact profile (for context awareness) ──────────────────────

def contact_profile(address: str = "", name: str = "") -> dict:
    """Look up a contact profile by address or name.

    At least one of address or name must be provided.
    - address: exact lookup via GET /api/v1/contacts/:address
    - name: server-side search via GET /api/v1/contacts?name=
    """
    if not address and not name:
        return {"address": "", "profile": None, "error": "address or name required"}

    config = _load_profile_config()
    if not config:
        return {"address": address, "profile": None}
    client = _GatewayClient(config["gateway_url"], config["api_key"],
                            identity=config.get("email", ""))

    # Search by address (exact match) — semantic endpoint
    if address:
        contact = client.get_contact(address)
        if contact:
            return {"address": address, "profile": contact.get("profile")}
        return {"address": address, "profile": None}

    # Search by name (server-side)
    results = client.get_contacts_by_name(name.strip())
    if not results:
        return {"address": "", "profile": None, "searched_name": name}
    if len(results) == 1:
        return {"address": results[0]["address"], "profile": results[0]["profile"]}
    return {"ambiguous": True, "candidates": [r["address"] for r in results]}



def set_contact_profile(address: str, profile: str) -> dict:
    """Store or update a contact profile. The gateway handles JSON merge,
    name extraction, and name index maintenance atomically.
    """
    config = _load_profile_config()
    if not config:
        return {"success": False, "error": "no profile config"}
    client = _GatewayClient(config["gateway_url"], config["api_key"],
                            identity=config.get("email", ""))
    return client.put_contact(address, profile)

# ═══════════════════════════════════════════════════════════════
# Message Metadata — LOCAL meta/{xx}/{safe_mid}.json (always written)
#    value: {"references": [...], "thread_id": ..., "my_aimail_addr": ...,
#            "direction": "inbound|outbound"}
#    Sharded by first 2 chars of the sanitized mid (256 buckets).
# ═══════════════════════════════════════════════════════════════

# Local-only helpers for raw email snapshots (not gateway data)




def _sanitize_message_id(message_id: str) -> str:
    mid = message_id.strip().lstrip("<").rstrip(">")
    for ch in "/\\:*?\"<>|@ ":
        mid = mid.replace(ch, "_")
    return mid


# ── Local meta / thread summary (meta/{xx}/, threads/{xx}/) ─────────

def _local_meta_path(message_id: str) -> Path:
    """meta/{first_two}/{safe_mid}.json — first two digits sharding (256 buckets) prevents flat directory bloat."""
    k = _sanitize_message_id(message_id)
    return _aimail_dir() / "meta" / k[:2] / f"{k}.json"


def _thread_path(thread_id: str) -> Path:
    """threads/{first_two}/{safe_tid}.json — conversation summary, same sharding strategy as meta."""
    k = _sanitize_message_id(thread_id)
    return _aimail_dir() / "threads" / k[:2] / f"{k}.json"


def _save_local_meta(message_id, references, my_aimail_addr, direction) -> None:
    """Per-message lightweight metadata (always written, not controlled by save_raw_snapshots).

    Reply chain dependency: references/thread_id/my_aimail_addr replaces gateway agent_state
    msg:{mid} key (already removed on gateway side)."""
    mid = (message_id or "").strip()
    if not mid:
        return
    if isinstance(references, str):
        refs = [r.strip() for r in references.split() if r.strip()]
    else:
        refs = [str(r).strip() for r in (references or []) if str(r).strip()]
    payload = {
        "message_id": mid,
        "references": refs,
        "thread_id": refs[0] if refs else mid,
        "my_aimail_addr": my_aimail_addr or "",
        "direction": direction,
        "at": datetime.now().isoformat(),
    }
    try:
        import aimail_base as _abm
        p = _local_meta_path(mid)
        _abm.atomic_write_private(p, json.dumps(payload, ensure_ascii=False, indent=2))
    except Exception as e:
        logger.warning("Failed to save local meta for %s: %s", mid, e)


def _read_local_meta(message_id: str) -> Optional[dict]:
    try:
        return json.loads(_local_meta_path(message_id).read_text(encoding="utf-8"))
    except Exception:
        return None




# ── Attachment path resolution ─────────────────────────────────────

ATTACH_MAX_SIZE_MB = 10
ATTACH_MAX_SEARCH_DEPTH = 5    # max directory depth from workspace root
ATTACH_MAX_SEARCH_MATCHES = 50  # stop early if too many candidates
ATTACH_SKIP_DIRS = {
    ".git", "__pycache__", "node_modules", "venv", ".venv",
    ".hermes", "target", ".pytest_cache", ".mypy_cache",
    ".tox", ".eggs", "dist", "build", "__pypackages__",
}


def _resolve_attachments(raw_paths: list) -> tuple:
    """Resolve a list of attachment references to verified absolute paths.

    Resolution order for each item:
      1. Absolute path — verify it exists.
      2. CWD-relative — resolve, verify it exists.
      3. Bare filename — walk workspace looking for a unique match.
      4. No match / ambiguous → returned as error for the caller to surface.

    Returns (resolved: list[str], errors: list[str]).
    """
    resolved: list[str] = []
    errors: list[str] = []

    cwd = Path.cwd()
    workspace_roots = _workspace_roots()

    for raw in raw_paths:
        raw = raw.strip()
        if not raw:
            continue

        p = Path(raw)

        # 1. Absolute path
        if p.is_absolute():
            if p.is_file():
                resolved.append(str(p))
            else:
                errors.append(f"Attachment not found: {raw}")
            continue

        # 2. CWD-relative
        cwd_candidate = (cwd / p).resolve()
        if cwd_candidate.is_file():
            resolved.append(str(cwd_candidate))
            continue

        # 3. Bare filename — search workspace trees
        name = p.name
        if not name:
            errors.append(f"Invalid attachment path: {raw}")
            continue

        matches: list[Path] = []
        for root in workspace_roots:
            if not root.is_dir():
                continue
            for candidate in root.rglob(name):
                # Depth guard — skip files nested too deep
                depth = len(candidate.relative_to(root).parts)
                if depth > ATTACH_MAX_SEARCH_DEPTH:
                    continue
                if _is_skipped_dir(candidate):
                    continue
                if candidate.name != name:
                    continue
                matches.append(candidate)
                # Early exit — avoid scanning the entire filesystem
                if len(matches) >= ATTACH_MAX_SEARCH_MATCHES:
                    break
            if len(matches) >= ATTACH_MAX_SEARCH_MATCHES:
                break

        # Deduplicate by resolved path
        unique = list(dict.fromkeys(str(m.resolve()) for m in matches))

        if len(unique) == 0:
            errors.append(
                f"Attachment '{name}' not found in workspace. "
                f"Provide an absolute or CWD-relative path."
            )
        elif len(unique) == 1:
            resolved.append(unique[0])
        else:
            # Multiple matches — need disambiguation
            candidates = "\n    ".join(unique[:5])
            errors.append(
                f"Ambiguous attachment '{name}' — found {len(unique)} files:\n"
                f"    {candidates}\n"
                f"  Use a more specific path."
            )

    return resolved, errors


def _workspace_roots() -> list[Path]:
    """Return the directories to search for bare-filename attachments."""
    roots: list[Path] = [Path.cwd()]

    # Profile directory (agent's working sandbox)
    import aimail_base as _abm
    _resolver = _abm._PROFILE_DIR_RESOLVER
    profile_dir = _resolver() if _resolver else ""
    if profile_dir:
        roots.append(Path(profile_dir))

    # Home — broad but last-resort; walk depth limited in practice
    home = Path.home()
    if home.is_dir():
        roots.append(home)

    return roots


def _is_skipped_dir(path: Path) -> bool:
    """True if any ancestor of *path* is a directory that should be skipped."""
    for parent in path.parents:
        if parent.name in ATTACH_SKIP_DIRS:
            return True
    return False


def _check_attachment_size(path: str) -> Optional[str]:
    """Return an error message if the file exceeds the size limit, else None."""
    try:
        size_mb = Path(path).stat().st_size / (1024 * 1024)
        if size_mb > ATTACH_MAX_SIZE_MB:
            return (
                f"Attachment '{Path(path).name}' is {size_mb:.1f} MB — "
                f"max allowed is {ATTACH_MAX_SIZE_MB} MB"
            )
    except OSError:
        pass
    return None


# ── Raw email snapshots ────────────────────────────────────────────

def _save_outbound_snapshot(out_msg_id: str, my_addr: str, sender: str,
                             to: str, subject: str, body: str,
                             cc_list: list, resolved_paths: list, attachment_ids: list,
                             in_reply_to: str, references: str) -> None:
    """Save a JSON snapshot of an outbound email to raw_email/.

    my_addr determines the snapshot subdirectory (persona or base address).
    Attachments are copied to {yyyymm}/attch/{safe_mid}/ (same layout as
    inbound); the snapshot records local paths + gateway attachment_ids.
    """
    safe_mid = _sanitize_message_id(out_msg_id)
    now = datetime.now()
    yyyymm = now.strftime("%Y%m")
    snapshot_dir = _raw_email_dir() / yyyymm
    snapshot_path = snapshot_dir / f"out-{safe_mid}.json"
    local_atts: list = []
    for src in resolved_paths or []:
        s = Path(src)
        if not s.is_file():
            continue
        try:
            local_atts.append(_ffi.attachment_copy_from(
                str(_raw_email_dir()), yyyymm, out_msg_id, s.name, str(s)))
        except Exception:
            logger.warning("Failed to copy outbound attachment %s for %s", s.name, safe_mid)
    att_md = _collect_attachments_md(local_atts)
    payload = {
        "message_id": out_msg_id,
        "direction": "outbound",
        "sender": sender,
        "to": to,
        "cc": ", ".join(cc_list) if cc_list else "",
        "subject": subject,
        "body": body,
        "attachments": local_atts,
        "attachment_ids": attachment_ids,
        "in_reply_to": in_reply_to,
        "references": references,
        "sent_at": now.isoformat(),
    }
    if att_md:
        payload["attachments_md"] = att_md
    try:
        import aimail_base as _abm
        snapshot_dir.mkdir(parents=True, exist_ok=True)
        _abm.atomic_write_private(
            snapshot_path, json.dumps(payload, ensure_ascii=False, indent=2, default=str))
        # Incremental index AFTER the snapshot file is on disk.
        to_list = [t.strip() for t in (to or "").split(",") if t.strip()] + list(cc_list or [])
        _index_snapshot_record(
            mid=out_msg_id,
            direction="outbound",
            ts=now.isoformat(),
            subject=subject or "",
            from_addr=sender or "",
            to_json=json.dumps(to_list, ensure_ascii=False),
            body=body or "",
            att_text=_join_att_md(att_md),
            thread_id="",
        )
    except Exception:
        logger.warning("Failed to save outbound email snapshot for %s", safe_mid)


# ── persona context injection point (Hermes adaptation layer injects; OpenClaw no persona → None) ──
_PERSONA_NAME_PROVIDER = None  # () -> Optional[str]


def _current_persona_name() -> Optional[str]:
    """Current persona name (injection point). Hermes adaptation layer injects (derived from profile directory);
    OpenClaw has no persona concept → None (use base address for sending)."""
    return _PERSONA_NAME_PROVIDER() if _PERSONA_NAME_PROVIDER is not None else None




def _resolve_agent_email() -> str:
    """Resolve the agent's base email via the pointer file (for log naming)."""
    # First priority: explicit injection (set by OpenClaw set_agent_context; Hermes
    # does not modify this environment variable, uses pointer logic). Avoids logs falling into aimail.default.log.
    env_email = os.environ.get("AIMAIL_AGENT_EMAIL", "")
    if env_email:
        return env_email
    import aimail_base as _abm
    _resolver = _abm._PROFILE_DIR_RESOLVER
    pdir = _resolver() if _resolver else ""
    if pdir:
        pointer = Path(pdir) / _contract.POINTER_FILE
        return str((_abm._ffi.pointer_read(str(pointer)) or {}).get("email", ""))


def _aimail_dir() -> Path:
    """Per-agent mail data leaf: {aimail_home}/systems/{sid}/{cleaned_addr}/mail/.

    Three-layer closure (2026-09-23): email content snapshots (in/out), attch, meta, threads,
    .search entire leaf belongs to agent layer; top level no longer has mail/ (original {aimail_home}/mail/
    {cleaned_addr}/ is deprecated). sid parsing failure closes to systems/_unassigned/.
    aimail_home() is env AIMAIL_HOME or ~/.aimail —— env variable overall migration
    (mirrors TS agentMailDir())。
    """
    import aimail_base as _abm
    base = _abm.aimail_home()
    email = _resolve_agent_email()
    cleaned = _abm._clean_agent_dir_name(email) if email else "default"
    sid = _abm.resolve_system_id_for_email(email) or "_unassigned"
    return base / "systems" / sid / cleaned / "mail"


def _raw_email_dir() -> Path:
    """Return the directory for raw email snapshots (yyyymm subdir appended by caller)."""
    return _aimail_dir()



def _log_aimail(direction: str, from_addr: str, to_addr: str, subject: str,
               email_id: str = "") -> None:
    """Append a lightweight email processing log entry (not dependent on save_raw_snapshots).

    Three-layer closure (2026-09-23): lands in {home}/systems/{sid}/{addr}/agentmail.log
    (true source = aimail_base.aimail_log_path).
    """
    import json as _json
    import aimail_base as _abm
    log_path = _abm.aimail_log_path(_resolve_agent_email())
    entry = _json.dumps({
        "ts": datetime.now().isoformat(),
        "dir": direction,
        "from": from_addr,
        "to": to_addr,
        "subj": subject,
        **({"email_id": email_id} if email_id else {}),
    }, ensure_ascii=False)
    try:
        _abm.append_private(log_path, entry + "\n")
    except Exception:
        logger.debug("Failed to write aimail log: %s", log_path)

def store_inbound_message(
    message_id: str,
    references: list,
    my_aimail_addr: str,
    preprocessed_payload: Optional[dict] = None,
    attachment_sources: Optional[dict] = None,
) -> Optional[str]:
    """Called by the gateway preprocessor when an inbound email arrives.

    Optionally (save_raw_snapshots=true): saves the AGENT-VISIBLE JSON snapshot
    (AFTER preprocessing) to raw_email/{agent_addr}/{yyyymm}/.

    IMPORTANT: preprocessed_payload must be the output of preprocess_mail_payload()
    — the agent-visible format with sender/recipients/my_aimail_addr/direct_message fields.
    Do NOT pass the gateway RAW webhook payload.
    """
    if not message_id or not message_id.strip():
        return None
    mid = message_id.strip()

    # ── Always-write local meta (reply chain dependency, not controlled by snapshot switch) ──
    _save_local_meta(mid, references, my_aimail_addr, direction="inbound")

    # Agent-visible snapshot: default ON (2026-10-02 D1) — same rule as the outbound
    # side and the same three references (TS / hermes adapter / cli README "default
    # true"); only an explicit false disables it. `config` absent still returns early
    # (no address context to resolve the snapshot dir with).
    config = _load_profile_config()

    # ── Optionally save agent-visible snapshot ──────────────────
    if not config or not config.get("save_raw_snapshots", True):
        return None

    safe_mid = _sanitize_message_id(mid)
    now = datetime.now()
    yyyymm = now.strftime("%Y%m")
    snapshot_dir = _raw_email_dir() / yyyymm
    snapshot_path = snapshot_dir / f"in-{safe_mid}.json"

    snapshot_saved = False
    att_md: list = []
    if preprocessed_payload:
        # Guard: detect gateway RAW format (has 'mail_id' field — gateway-internal UUID)
        if "mail_id" in preprocessed_payload and "recipients" not in preprocessed_payload:
            logger.warning(
                "store_inbound_message received gateway RAW payload instead of preprocessed agent-visible JSON. "
                "Call preprocess_mail_payload() first. Snapshot may contain wrong format."
            )
        try:
            snapshot_dir.mkdir(parents=True, exist_ok=True)
            # Snapshot payload = agent-visible JSON + md-escaped attachment text
            # (textual attachments only, so full-text search covers attachments).
            snapshot_payload = dict(preprocessed_payload)
            if attachment_sources:
                att_md = _collect_attachments_md(list(attachment_sources.values()))
                if att_md:
                    snapshot_payload["attachments_md"] = att_md
            import aimail_base as _abm
            _abm.atomic_write_private(
                snapshot_path, json.dumps(snapshot_payload, ensure_ascii=False, indent=2, default=str))
            snapshot_saved = True
            # Incremental index AFTER the snapshot file is on disk.
            _index_snapshot_record(
                mid=mid,
                direction="inbound",
                ts=snapshot_payload.get("ts") or snapshot_payload.get("date") or now.isoformat(),
                subject=snapshot_payload.get("subject") or "",
                from_addr=snapshot_payload.get("sender") or snapshot_payload.get("from") or "",
                to_json=_norm_to_json(snapshot_payload.get("to")),
                body=snapshot_payload.get("body") or "",
                att_text=_join_att_md(att_md),
                thread_id="",
            )
        except Exception:
            logger.warning("Failed to save inbound email snapshot for %s", safe_mid)

    for filename, src_path in (attachment_sources or {}).items():
        src = Path(src_path)
        if not src.is_file():
            continue
        try:
            _ffi.attachment_copy_from(
                str(_raw_email_dir()), yyyymm, mid, Path(filename).name, str(src))
        except Exception:
            logger.warning("Failed to copy attachment %s for %s", src.name, safe_mid)

    return str(snapshot_path) if snapshot_saved else None








# ═══════════════════════════════════════════════════════════════
# email_summary / set_email_summary — LOCAL threads/{xx}/{thread_id}.json
#    value: {"thread_id": ..., "summary": ..., "updated_at": ...}
#    Empty summary = delete thread file (consistent with original gateway semantics)
# ═══════════════════════════════════════════════════════════════

def email_summary(message_id: str) -> dict:
    """Look up the stored summary for the email thread containing this message.

    Resolving the message to its thread (local meta) and reading the thread document are the
    kernel's `aimail-tools::summary::read`, so both SDKs cannot disagree about which file a summary
    lives in. ``found`` follows the shipped rule: `false` only when no thread id resolved.
    """
    return json.loads(_ffi.tool_email_summary(
        str(_aimail_dir()), (message_id or "").strip()))


def set_email_summary(message_id: str, summary: str) -> dict:
    """Store (or clear, with an empty summary) the summary for a message's thread.

    Validation, the thread resolution and the write are the kernel's
    (`aimail-tools::summary::write`); the clock is passed in because a document's timestamp is the
    host's value, not the kernel's.
    """
    return json.loads(_ffi.tool_set_email_summary(
        str(_aimail_dir()), (message_id or "").strip(), json.dumps(summary),
        datetime.now().isoformat()))

# ═══════════════════════════════════════════════════════════════
# Local full-text search: the kernel's index + search_mail (2026-09-05)
#   Order contract: snapshot file lands on disk first, then incremental index (idempotent for same mid).
#   Attachments: text-type attachments (within guardrails) are saved with snapshot as md-escaped text and indexed.
#   Engine: the kernel's index (aimail-store::search, so Chinese substrings match too);
#   The kernel degrades to an ordered snapshot scan when the index cannot be opened, same semantics.
# ═══════════════════════════════════════════════════════════════
_TEXT_ATTACH_EXTS = {
    ".txt", ".md", ".markdown", ".json", ".csv", ".eml", ".log",
    ".yaml", ".yml", ".toml", ".xml", ".html", ".py", ".js", ".ts",
    ".rs", ".sh", ".ini", ".conf", ".rst",
}
_ATTACH_TEXT_MAX = 512 * 1024


def _index_snapshot_record(mid: str, direction: str, ts: str, subject: str,
                           from_addr: str, to_json: str, body: str,
                           att_text: str, thread_id: str) -> None:
    """Index one mail for local search, through the kernel (idempotent on mid). Silent on failure."""
    try:
        _ffi.search_index_row(str(_aimail_dir()), json.dumps({
            "mid": mid, "direction": direction, "ts": ts, "subject": subject,
            "from_addr": from_addr, "to_json": to_json, "body": body,
            "att_text": att_text, "thread_id": thread_id,
        }))
    except Exception:
        logger.debug("search index upsert failed for %s", mid, exc_info=True)


def _norm_to_json(v) -> str:
    """Normalise payload 'to' (list | str | dict) to a JSON array."""
    import json as _json
    if isinstance(v, list):
        return _json.dumps([str(x) for x in v], ensure_ascii=False)
    if isinstance(v, dict):
        vals = v.get("to") or v.get("cc") or []
        if isinstance(vals, list):
            return _json.dumps([str(x) for x in vals], ensure_ascii=False)
    if isinstance(v, str):
        return _json.dumps([x.strip() for x in v.split(",") if x.strip()], ensure_ascii=False)
    return _json.dumps([], ensure_ascii=False)


def _is_text_attachment(path: Path) -> bool:
    return path.suffix.lower() in _TEXT_ATTACH_EXTS and path.stat().st_size <= _ATTACH_TEXT_MAX


def _md_escape_attachment(path: Path) -> Optional[dict]:
    """Read a textual attachment and return {'name','text'} md-escaped, or None."""
    try:
        raw = path.read_bytes()[: _ATTACH_TEXT_MAX + 1]
        if len(raw) > _ATTACH_TEXT_MAX:
            return None
        text = raw.decode("utf-8", errors="replace")
        ext = path.suffix.lstrip(".").lower()
        fence = "```"
        while fence in text:
            fence += "`"
        return {"name": path.name, "text": f"{fence}{ext}\n{text.rstrip()}\n{fence}"}
    except Exception:
        return None


def _collect_attachments_md(paths: list) -> list:
    """Collect md-escaped text for textual attachments (silent on errors)."""
    out = []
    for p in paths or []:
        try:
            pp = Path(p)
            if pp.is_file() and _is_text_attachment(pp):
                item = _md_escape_attachment(pp)
                if item:
                    out.append(item)
        except Exception:
            continue
    return out


def _join_att_md(att_md: list) -> str:
    return "\n\n".join((a.get("text") or "") for a in att_md or [])




def search_mail(query: str = "", scope: str = "all", since: str = "",
                until: str = "", from_: str = "", limit: int = 20) -> dict:
    """Search YOUR OWN locally stored mail (offline). Matches keywords in
    subject/body/attachment text; filters: mailbox scope (inbound/outbound),
    time window (since/until, YYYY-MM-DD) and sender (from_, substring,
    case-insensitive). Results newest first with a hit snippet.

    query: space-separated keywords (AND). Empty = filter-only browse.

    The query, the validation and the fallback scan are the kernel's
    (`aimail-store::search`): three implementations of "find my own mail" could
    disagree about which column matched, and one of them would be the one users hit.
    """
    options = {
        "query": query or "", "scope": scope or "all", "since": since or "",
        "until": until or "", "from": from_ or "", "limit": limit,
    }
    return json.loads(_ffi.search_mail_json(str(_aimail_dir()), json.dumps(options)))
