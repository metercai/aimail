"""aimail_tools — Mail toolset: send_mail, contacts, email_summary."""
from __future__ import annotations
import json
import sqlite3
import logging
import os
import re
import socket
import subprocess
import threading
import time
import uuid
from pathlib import Path
from typing import Optional, Dict, List, Any, Union, Callable
from datetime import datetime, timezone
import urllib.request
import urllib.error

from aimail_base import (
    _load_profile_config, list_personas,
    PULL_HOLD_MAX_MS, PULL_STREAM_PING_TIMEOUT_S, PULL_REPROBE_INTERVAL_S,
    pull_decide_next_mode, pull_poll_backoff_secs, pull_stream_backoff_secs,
)
import aimail_contract as _contract   # agent-side contract constants (pointer file name, etc., single source of truth)
import urllib.parse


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

# Stable-per-process client identity for the gateway single-slot mailbox
# lock (RFC 4122 v4). Generated ONCE per process; the gateway treats it as
# an opaque, equality-compared string — first connection wins, the same id
# re-acquires (rotation / reconnect), a different id gets 409 occupied.
# Three-client parity: bridge `client_id()` (sha2-derived), TS
# `_clientId` (crypto.randomUUID).
_CLIENT_ID = uuid.uuid4().hex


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


class _SseParser:
    """Incremental SSE frame parser (byte-parity with the bridge `SseParser`).

    Feed arbitrary byte chunks (TCP framing does not respect SSE frames);
    complete frames are returned as they cross a ``\\n\\n`` boundary,
    partial frames stay buffered. Frames with unparseable ``data`` are
    skipped (a bad frame must not kill the stream — the next mail frame
    must still arrive).
    """

    def __init__(self) -> None:
        self._buf = b""

    def feed(self, chunk: bytes) -> list:
        """Consume a chunk; return all complete events it completed.

        Each event is ``("mail", batches)`` or ``("ping", None)``.
        """
        self._buf += chunk
        out = []
        while True:
            end = self._buf.find(b"\n\n")
            if end < 0:
                return out
            frame = self._buf[:end].decode("utf-8", "replace")
            self._buf = self._buf[end + 2:]
            ev = self._parse_frame(frame)
            if ev is not None:
                out.append(ev)

    @staticmethod
    def _parse_frame(frame: str):
        event_name = None
        data_lines = []
        is_comment = False
        for line in frame.split("\n"):
            line = line.rstrip("\r")
            if line.startswith(":"):
                is_comment = True
                continue
            if line.startswith("event:"):
                event_name = line[len("event:"):].strip()
            elif line.startswith("data:"):
                # SSE spec: multiple data lines join with '\n'.
                data_lines.append(line[len("data:"):].lstrip())
            # id:/retry: and unknown fields are ignored.
        if not data_lines:
            return ("ping", None) if is_comment else None
        data = "\n".join(data_lines)
        if event_name != "mail":
            return None  # unknown event name — ignore defensively
        try:
            env = json.loads(data)
        except Exception:
            return None  # bad data — skip, keep the stream alive
        if not isinstance(env, dict) or not isinstance(env.get("batches"), list):
            return None
        return ("mail", env["batches"])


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
        """Make an HTTP request to the gateway API. Returns parsed JSON or error dict."""
        url = f"{self.gateway_url}{path}"
        req_headers = {"Accept": "application/json"}

        data = None
        if raw_body is not None:
            data = raw_body
        elif body is not None:
            data = json.dumps(body).encode("utf-8")
            req_headers.setdefault("Content-Type", "application/json")

        # v1 API signature (raw key stays offline).
        req_headers.update(self._signed_headers(method, path, data))
        # Single-slot client identity (stable per process — parity bridge/TS).
        req_headers["X-Aimail-Client"] = _CLIENT_ID
        if headers:
            req_headers.update(headers)

        try:
            req = urllib.request.Request(url, data=data, headers=req_headers, method=method)
            with urllib.request.urlopen(req, timeout=self.timeout) as resp:
                resp_body = resp.read().decode("utf-8")
                status = resp.status
                try:
                    parsed = json.loads(resp_body)
                    # Handle JSON arrays -- wrap into {"data": [...]}
                    if isinstance(parsed, list):
                        return {"status": status, "data": parsed}
                    # Don't let response body overwrite HTTP status
                    parsed.pop("status", None)
                    return {"status": status, **parsed}
                except json.JSONDecodeError:
                    return {"status": status, "body": resp_body}
        except urllib.error.HTTPError as e:
            try:
                err_body = json.loads(e.read().decode("utf-8"))
                err_body.pop("status", None)
            except Exception:
                err_body = {"error": str(e)}
            return {"status": e.code, "error": str(e), **err_body}
        except Exception as e:
            return {"status": 0, "error": str(e)}

    # ── Send API ────────────────────────────────────────────────

    def send_mail(
        self,
        to: str,
        subject: str,
        body: str,
        cc: Optional[List[str]] = None,
        attachments: Optional[List[dict]] = None,
        in_reply_to: Optional[str] = None,
        references: Optional[str] = None,
        sender: Optional[str] = None,
        message_id: Optional[str] = None,
        headers: Optional[dict] = None,
    ) -> dict:
        """POST /api/v1/send"""
        payload: Dict[str, Any] = {
            "to": to,
            "markdown": body,
        }
        if sender:
            payload["sender"] = sender
        if subject:
            payload["subject"] = subject
        if cc:
            payload["cc"] = cc  # list[str] — gateway SendEmailRequest.cc: Option<Vec<String>>
        if attachments:
            payload["attachments"] = attachments

        hdrs: Dict[str, str] = {}
        if message_id:
            hdrs["Message-ID"] = message_id
        if in_reply_to:
            hdrs["In-Reply-To"] = in_reply_to
        if references:
            hdrs["References"] = references
        if headers:
            # Caller-supplied headers (e.g. X-AIMail-Agent) merged in.
            hdrs.update(headers)
        if hdrs:
            payload["headers"] = hdrs
        return self._request("POST", "/api/v1/send", body=payload)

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
        url = f"{self.gateway_url}{path}"
        req_headers = dict(self._signed_headers("GET", path, None))
        req = urllib.request.Request(
            url,
            headers=req_headers,
        )
        try:
            with urllib.request.urlopen(req, timeout=self.timeout) as resp:
                return resp.read()
        except Exception as e:
            logger.error("download_attachment(%s) failed: %s", attachment_id, e)
            return None




    def check_whitelist_value(self, domain_addr: str, value: str, direction: str = "to") -> dict:
        """GET /api/v1/whitelists/check — check if a value is whitelisted.

        Returns {"in_contacts": True/False, "direction": "..."} — no info leakage
        beyond the single queried address.
        """
        result = self._request(
            "GET",
            f"/api/v1/whitelists/check?domain_addr={domain_addr}&value={value}&direction={direction}",
        )
        whitelisted = result.get("status") == 200 and result.get("whitelisted", False)
        entry_direction = result.get("direction", direction) if whitelisted else direction
        return {"in_contacts": whitelisted, "direction": entry_direction}

    def update_whitelist_by_value(self, domain_addr: str, value: str, direction: str) -> dict:
        """PUT /api/v1/whitelists?domain_addr=&value= — update direction by composite key.

        Unlike update_whitelist_entry which requires a DB entry_id, this uses
        the same composite-key lookup as delete_whitelist_by_value — no
        information leakage from listing all entries.
        """
        return self._request("PUT",
            f"/api/v1/whitelists?domain_addr={domain_addr}&value={value}",
            body={"direction": direction})

    def delete_whitelist_by_value(self, domain_addr: str, value: str) -> dict:
        """DELETE /api/v1/whitelists?domain_addr=&value= — delete by composite key.

        Note (Audit 2026-09-21): Gateway's admin branch treats this query parameter as **domain**
        (`factory.list_whitelist_entries(domain)` → resolve system by domain then list all rows for that system,
        then take first match by value). Therefore passing full address will result in empty list → 404 "not found";
        passing domain may hit rows for **other addresses with same manager** (accidental deletion). Please use
        `list_whitelists_by_domain` + exact match + `delete_whitelist_entry_by_id` instead.
        """
        return self._request("DELETE",
            f"/api/v1/whitelists?domain_addr={domain_addr}&value={value}")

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

    def agent_state_put(self, key: str, value: str) -> dict:
        """PUT /api/v1/agent-state/:key - upsert a value."""
        return self._request("PUT", f"/api/v1/agent-state/{key}", body={"value": value})

    # ── Semantic endpoints ──────────────────────────────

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

    def list_system_domains(self, system_id: str) -> list:
        """GET /api/v1/admin/systems/:sid/domains — list domains for a system."""
        result = self._request("GET", f"/api/v1/admin/systems/{system_id}/domains")
        data = result.get("data", result) if isinstance(result, dict) else result
        return data if isinstance(data, list) else []

    def update_system_domain(self, domain_id: str, webhook_url: str = "",
                             webhook_secret: str = "") -> dict:
        """PUT /api/v1/admin/system-domains/:id — update webhook config."""
        body = {}
        if webhook_url:
            body["webhook_url"] = webhook_url
        if webhook_secret:
            body["webhook_secret"] = webhook_secret
        return self._request("PUT", f"/api/v1/admin/system-domains/{domain_id}", body=body)

    def get_api_key_by_email(self, email: str) -> dict:
        """GET /api/v1/admin/api-keys?email= — lookup API key by email."""
        result = self._request("GET", f"/api/v1/admin/api-keys?email={email}")
        entries = result.get("entries", result.get("data", []))
        if isinstance(entries, list) and entries:
            return entries[0]
        return {}

    def delete_api_key(self, key_id: int) -> dict:
        """DELETE /api/v1/admin/api-keys/:id — delete an API key."""
        return self._request("DELETE", f"/api/v1/admin/api-keys/{key_id}")

    def register_email(
        self,
        system_id: str,
        email: str,
        webhook_url: str,
        webhook_secret: str,
        manager_address: str = "",
        generate_code: bool = False,
    ) -> dict:
        """POST /api/v1/admin/systems/:sid/addresses — register an agent address.
        When generate_code=True, also creates an activation code in one call.
        Note: domain is derived by the gateway from the email address itself —
        no domain/mx_domain parameter (mx_domain removed 2026-08-18, was never sent)."""
        params = "?generate_code=true" if generate_code else ""
        result = self._request(
            "POST",
            f"/api/v1/admin/systems/{system_id}/addresses{params}",
            body={
                "id": f"addr-{email.replace('@', '-at-')}-{uuid.uuid4().hex[:12]}",
                "email": email,
                "webhook_url": webhook_url,
                "webhook_secret": webhook_secret,
                "manager_address": manager_address,
            },
        )
        return result

    # ── Address Activation (Agent side) ─────────────────────────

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
           gateway_url, domain, system_id, api_key, expires_at) **plus
           ``webhook_secret``**: the local inbound signature secret this
           address needs in order to replay pulled mail into its own host
           endpoint. Address-level activation has no system-level install,
           so nothing else would ever land it — and without it the pull
           loop cannot start at all (a replay needs url+secret as a pair).
           It is generated HERE, locally (``aimail_base.new_webhook_secret``
           — the same ``secrets.token_hex(32)`` mechanism/format the
           install chain uses), and never requested from the gateway: it
           only signs the loopback hop, so the cloud neither issues nor
           needs it. A secret already on disk for the same address is
           reused, never overwritten. Landing goes through the shared
           atomic writer ``aimail_base.save_agent_config``
           (tmp+rename+0600, parity with TS mail-core saveBinding).
           ``domain`` is derived from the address's @-part.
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
        from gateway_api import gateway_config_path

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
        if not asid:
            # Local inbound signing secret — V1 (push/replay) only. A V2 binding has no
            # local inbound endpoint at all (SSE + host plugin), so generating a secret
            # here would be a dead field that invites the old replay path back. Legacy
            # bindings keep their existing secret (reused, never churned).
            cfg["webhook_secret"] = (
                _abm.existing_binding_webhook_secret(sid, email)
                or _abm.new_webhook_secret())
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

        # 2026-10-01 owner Plan A (activation site): the locally generated secret during activation must align with the gateway ——
        # `activate-address-code` body only has {code,email_address}(:429), gateway holds another;
        # the local one is not sent back ⇒ D2B summaries on both sides are never equal (Defect 10, measured 31ad2cfe5140 vs e6b42e73e32b).
        # Narrow sync = same three-piece set as the register update path (no manager needed ⇒ does not trigger P1 non-empty hard gate);
        # when webhook_url is empty, do not include that key (gateway_api:105-108 conditional key) ⇒ will not wipe out the cloud URL.
        # 2026-10-02 F1 (Card A wrap-up): **grade by observable facts**, no longer treating "invisible row" as "two keys".
        # Measured (j4e7 E2-pull, after Card A 42c0714, 7 consecutive reds): pure address-level activation gateway **does not have** that address's
        # system_domains row for that address (gw logs only show domain_created + address_code_activated) ⇒ not finding the row is
        # the norm for this form; even if there is a row, the old implementation used the **agent-scope key** just issued by activation
        # (activation.rs:97 actual_scopes=["agent"]), while GET /admin/systems/:sid/domains requires
        # system/platform admin (http.rs:744-747) ⇒ 403 ⇒ list silently returns [] ⇒ old implementation raises ⇒
        # **address-level activation fails entirely**, pull loop never starts. Grading:
        #   · Row visible and PUT succeeds ⇒ alignment complete (Card A's target state);
        #   · Row visible but PUT fails ⇒ raise as before (Card A's original intent: never leave two keys);
        #   · Row invisible (no row / 401/403 insufficient scope) ⇒ **loud warning then continue** —— this process does not have
        #     a higher-privilege key, no solution from here; and in pull form the gateway does not deliver, cloud secret does not participate in signing.
        # key prefers self.api_key (caller may hold system/platform key, if it can align then it truly aligns), falls back to agent key only if empty.
        try:
            _sync_key = str(getattr(self, "api_key", "") or "") or str(cfg.get("api_key") or "")
            # identity = sid resolves both a system-level key (system_id=sid)
            # and the just-activated agent key (also carries system_id=sid) —
            # the gateway matches `domain_addr=? OR system_id=?`. Without it
            # D1 refuses the signed request with 401 identity_required.
            _sync_cli = _GatewayClient(self.gateway_url, _sync_key, identity=sid)
            _rows = _sync_cli.list_system_domains(sid) or []
            _synced = False
            for _d in _rows:
                if isinstance(_d, dict) and _d.get("domain") == email:
                    # Never push empty values back: a V2 binding has no webhook fields at
                    # all (SSE + host plugin), and blanking the cloud row would destroy a
                    # legacy/replay configuration that another consumer may still use.
                    _push_url = str(cfg.get("webhook_url") or "").strip()
                    _push_secret = str(cfg.get("webhook_secret") or "").strip()
                    if _push_url or _push_secret:
                        _sync_cli.update_system_domain(
                            str(_d.get("id", "")), _push_url, _push_secret)
                    _synced = True
                    break
            if not _synced:
                _why = ""
                _probe = getattr(_sync_cli, "_request", None)
                if callable(_probe):
                    try:
                        _r = _probe("GET", "/api/v1/admin/systems/%s/domains" % sid)
                        _st = int(_r.get("status", 0) or 0) if isinstance(_r, dict) else 0
                        if _st in (401, 403):
                            _why = ("insufficient scope (HTTP %d): the key in hand cannot list "
                                    "system domains, which require system/platform admin "
                                    "(http.rs:744-747)" % _st)
                        elif _st >= 400:
                            _why = "lookup failed with HTTP %d" % _st
                    except Exception:  # noqa: BLE001 — diagnostic probe, if it fails describe as "no row"
                        _why = ""
                if not _why:
                    _why = ("gateway has no visible row for this address — address-level "
                            "(pull/self-service) activation issues a key + domain anchor only, "
                            "and the cloud secret never signs the pull path")
                logger.warning(
                    "[aimail] %s: activation secret NOT synced to the gateway: %s "
                    "(binding kept locally at %s, %s…); continuing — this address has no "
                    "gateway-side secret to diverge from", email, _why, p,
                    str(cfg.get("webhook_secret") or "")[:12])
        except Exception as _se:
            raise RuntimeError(
                "activation secret sync to gateway failed for %s: %s "
                "(binding was persisted at %s; refusing to leave two different secrets)"
                % (email, _se, p)) from _se

        # 2. Gateway connection file — create-if-absent only, **agent scope**.
        #    Audit D3: here we once wrote the agent-level raw_key into a field named admin_key —— semantic mismatch
        #    (it is not a management key) and duplicates holding a key with agentmail.json. Now only write connection info
        #    + scope marker; the agent's own key is only in one copy in agentmail.json
        #    (aimail_base._load_gateway_config already accepts files with scope=agent).
        gp = gateway_config_path(sid)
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


    def pull_list(self, limit: int = 20) -> dict:
        """POST /api/v1/admin/pending with an agent-scope key — the gateway's
        agent-scope interception serves ONLY this key's own address
        (scope IS the range, open-application plan §2.5). The ``emails``
        request field is accepted for shape compatibility but ignored by
        the server for agent keys.

        Returns ``{"success": True, "batches": [{body, deliveries:
        [{id, email, headers}]}]}`` (payload-grouped, same shape as the
        bridge contract).
        """
        # timeout_ms long-pull hold: an empty queue is held server-side up to
        # PULL_HOLD_MAX_MS (old servers ignore the field ⇒ immediate answer).
        result = self._request("POST", self.pending_path,
                               body={"limit": max(1, min(limit, 200)),
                                     "timeout_ms": PULL_HOLD_MAX_MS})
        if result.get("status") != 200:
            return {"success": False, "error": f"pull list failed: {result.get('error', result)}",
                    "status": result.get("status", 0)}
        return {"success": True, "batches": result.get("batches", [])}

    def pull_ack(self, ids: List[int]) -> dict:
        """POST /api/v1/admin/pending/ack with an agent-scope key — deletes
        only rows whose email matches this key's address; cross-address ids
        affect 0 rows (ownership enforced server-side, §2.5)."""
        result = self._request("POST", self.ack_path, body={"ids": [int(i) for i in ids]})
        if result.get("status") != 200:
            return {"success": False, "error": f"ack failed: {result.get('error', result)}",
                    "status": result.get("status", 0)}
        return {"success": True, "acked": result.get("acked", 0)}

    # ── Stream (SSE) path — primary transport ──────────────────────────

    def _probe_stream(self) -> bool:
        """Signed ``GET /stream`` probe: True = 200 + text/event-stream.

        Only the CONNECT/header phase is bounded (30s) — urlopen returns
        once the response headers arrive; the body is never consumed here.
        A streamless/old server (404/405/transport failure) ⇒ False ⇒ the
        state machine falls to long-pull.
        """
        url = f"{self.gateway_url}{self.stream_path}"
        req = urllib.request.Request(url, headers={
            "Accept": "text/event-stream",
            **self._signed_headers("GET", self.stream_path, b"")})
        try:
            with urllib.request.urlopen(req, timeout=30) as resp:
                ctype = (resp.headers.get("Content-Type") or "").lower()
                return ctype.startswith("text/event-stream")
        except Exception:
            return False

    def _stream_round(self, on_email, seen, stats, stop_event,
                      ping_timeout: float) -> str:
        """One stream round: open the SSE connection, read until it ends.

        Per-read timeout = ``ping_timeout`` (30s default; the server
        heartbeats every 15s, so a healthy stream always yields a frame in
        the window) — the dead-link / buffered-proxy detector.

        Returns ``"stop"`` (stop_event set), ``"stay"`` (server closed at
        its max life — reconnect), ``"occupied"`` (409 — another client
        holds this key's single-slot mailbox; the caller stays in the
        current mode and backoffs against the SAME endpoint, bridge
        parity), ``"drop"`` (connect failed / stalled — no alternative
        transport, the caller drops straight to Poll), or ``"error"``
        (mid-stream transport error — the caller applies the decision
        function with the fail streak, bridge parity).
        """
        url = f"{self.gateway_url}{self.stream_path}"
        req = urllib.request.Request(url, headers={
            "Accept": "text/event-stream",
            "X-Aimail-Client": _CLIENT_ID,
            **self._signed_headers("GET", self.stream_path, b"")})
        try:
            resp = urllib.request.urlopen(req, timeout=ping_timeout)
        except urllib.error.HTTPError as e:
            if e.code == 409:
                return "occupied"  # single-slot lock held by another client
            return "drop"
        except Exception:
            return "drop"
        ctype = (resp.headers.get("Content-Type") or "").lower()
        if not ctype.startswith("text/event-stream"):
            resp.close()
            return "drop"
        parser = _SseParser()
        try:
            while True:
                if stop_event is not None and stop_event.is_set():
                    return "stop"
                try:
                    # read1 (NOT read): on a chunked response read(amt) keeps
                    # consuming across chunk boundaries until amt bytes are
                    # collected, so a frame smaller than amt (every real SSE
                    # frame) would be held back while the stream stays open —
                    # and each arriving heartbeat resets the socket timeout,
                    # so it never fires either. read1 returns as soon as one
                    # underlying read yields data, keeping the per-read
                    # timeout meaningful (A1 L2-10 py hang, 2026-10-28).
                    chunk = resp.read1(4096)
                except socket.timeout:
                    return "drop"  # no data (heartbeat or mail) ⇒ stalled
                except Exception:
                    return "error"  # mid-stream transport error (reset etc.)
                if not chunk:
                    return "stay"  # server closed (max-life rotation)
                for kind, batches in parser.feed(chunk):
                    if kind == "mail" and batches:
                        self._deliver_batches(batches, on_email, seen, stats)
        except Exception:
            return "error"
        finally:
            resp.close()

    # ── Shared forward+ack path (used by BOTH Stream and Poll) ─────────

    def _deliver_batches(self, batches, on_email, seen, stats) -> None:
        """Deliver every delivery in ``batches`` to ``on_email``, then ack the accepted ids.

        Three outcomes, mirroring the TS ``deliverBatches`` contract (three-client
        parity; ``PullDeliveryResult``):

        * ``None``/void or ``{"status": "accepted"}`` ⇒ ack (the host took the mail);
        * ``{"status": "skip", "reason": "paused"|"unknown"}`` ⇒ **not** acked, **not**
          an error, and dropped from the dedup set so the next round re-evaluates it
          (a paused address that gets resumed must be able to take the mail later);
        * a raise (sync or rejected awaitable) ⇒ not acked, counted as an error,
          re-pulled next round (the mail stays pending server-side; nothing is lost).

        Without the skip outcome a paused/unknown target would look like a delivery
        failure and be retried as an error forever — the Python side's version of the
        defect the TS client fixed when ``skip`` was introduced.
        """
        deliveries = []
        by_addr = {}  # address -> ids it contributed (the ledger is per address)
        for batch in batches:
            body_obj = batch.get("body")
            if isinstance(body_obj, str):
                try:
                    body_obj = json.loads(body_obj)
                except Exception:
                    pass  # keep the raw string — on_email sees the wire shape
            for d in batch.get("deliveries", []):
                did = d.get("id")
                if did in seen:
                    continue
                seen.add(did)
                try:
                    res = _await_if_needed(on_email, {
                        "id": did, "email": d.get("email", ""),
                        "headers": d.get("headers", {}), "body": body_obj})
                except Exception as exc:  # noqa: BLE001 — one bad mail never stops the loop
                    seen.discard(did)
                    stats["errors"] += 1
                    # Loud, not silent: an unaccepted delivery is retried next round, so a
                    # hidden error here looks exactly like "the host never saw the mail"
                    # (L2 S3: delivery fetched, no run, no ack, nothing in the log).
                    logger.warning("[aimail-pull] delivery id=%s to=%s not accepted: %s: %s",
                                   did, d.get("email", ""), type(exc).__name__, exc)
                    continue
                if isinstance(res, dict) and str(res.get("status", "")) == "skip":
                    # Deliberate decline (paused / unknown target): leave the mail
                    # pending and let the next round decide again.
                    seen.discard(did)
                    stats.setdefault("skipped", 0)
                    stats["skipped"] += 1
                    _audit(str(d.get("email", "")), "dispatch",
                           status="skip", reason=str(res.get("reason", "")), id=did)
                    continue
                deliveries.append(did)
                stats["pulled"] += 1
                addr = str(d.get("email", "")).lower()
                if addr:
                    by_addr.setdefault(addr, []).append(did)
                # The host callback took the mail: this is the pysdk analogue of the TS
                # `event=dispatch, status=delivered` line (the host does the session mapping).
                _audit(addr, "dispatch", status="delivered", id=did)
        if deliveries:
            ack = self.pull_ack([i for i in deliveries if i is not None])
            if ack.get("success"):
                stats["acked"] += ack.get("acked", 0)
                for addr, ids in by_addr.items():
                    _audit(addr, "ack", ids=len(ids),
                           acked=ack.get("acked", 0), transport="poll-or-stream")

    def start_polling(self, on_email: Callable[[dict], Any], interval: float = 30.0,
                      limit: int = 20, max_rounds: Optional[int] = None,
                      stop_event: Optional[Any] = None,
                      mode: Optional[str] = None) -> dict:
        """Stream (SSE) primary / long-pull fallback — state machine
        (three-client parity with the bridge ``start_pull_loop`` and TS
        ``startPolling``).

        Transport selection:
        * ``mode`` = "auto" (default, or absent ``AIMAIL_PULL_MODE``): probe
          ``GET /stream`` once at start — available ⇒ Stream state; not
          available (404/405/old server/transport failure) ⇒ Poll state.
          While in Poll the stream is re-probed every
          ``PULL_REPROBE_INTERVAL_S`` (server-upgrade recovery) — NOT on
          every round.
        * ``mode`` = "stream": always Stream; transport drops never
          downgrade (reconnect with exponential backoff).
        * ``mode`` = "poll": kill switch — long-pull only, no probing.
        ``AIMAIL_PULL`` (master switch) still wins: a disabled binding
        never reaches this loop at all.

        Stream state: a ``mail`` event reuses the exact batch delivery +
        ack path of the Poll state (one shared ``_deliver_batches``).
        Server closed at its max life ⇒ immediate reconnect (rotation,
        and it RESETS the drop streak — only a healthy round breaks it);
        no data for ``PULL_STREAM_PING_TIMEOUT_S`` (dead/buffered link)
        ⇒ Poll; mid-stream transport drops ⇒ exponential backoff 1→30s
        (the streak persists across reconnects), 3 consecutive ⇒ Poll;
        re-probe recovery also resets the streak.

        Poll state: one long-pull round per iteration
        (``pull_list`` carries the ``timeout_ms`` hold). An EMPTY round
        already waited server-side for the hold ⇒ a plain
        ``interval`` sleep paces the next round; a NON-EMPTY round does
        NOT sleep (continuous mail flow is not throttled by the poll
        interval); a FAILED round backs off exponentially
        (``interval*2^failures``, cap 300s — bridge parity).

        Delivery semantics (unchanged from the legacy loop, item-by-item
        with TS ``startPolling``):
        * dedup key = delivery id (stable, unique);
        * ``on_email`` failure ⇒ that delivery is **not acked** and is
          removed from the dedup set ⇒ re-delivered next round (neither
          duplicate delivery of successful items, nor lost items);
        * ``on_email`` may be async: an awaitable is run to completion in
          a thread-private event loop (``_await_if_needed``) — a reject
          counts as failure (no ack);
        * ``stop_event`` aborts any sleep at once and stops the loop
          before the next round;
        * ``max_rounds`` bounds Poll rounds only (test convergence;
          probes are not counted) — Stream state has no round concept.
        """
        if mode is None:
            from aimail_base import parse_pull_mode, PULL_MODE_ENV
            mode = parse_pull_mode(os.environ.get(PULL_MODE_ENV))
        delay = max(0.0, float(interval))
        seen: set = set()
        stats = {"pulled": 0, "acked": 0, "errors": 0}
        rounds = 0
        # Explicit transport state: true while in the long-poll fallback.
        # Auto starts optimistic (Stream); Poll is forced.
        in_poll = (mode == "poll")
        stream_streak = 0
        occupied_streak = 0
        poll_failures = 0
        # "Due immediately" so the first Poll round re-probes right away.
        last_reprobe = time.monotonic() - PULL_REPROBE_INTERVAL_S
        while True:
            if stop_event is not None and stop_event.is_set():
                break
            # ── Poll state: due re-probe of the stream endpoint ───────
            # Contract cadence (10 min), NOT every round — a streamless
            # server costs one 404 per reprobe, not per poll. A failed
            # probe sleeps the round out; a ready probe hands over to the
            # stream branch below for one round.
            if in_poll and mode != "poll" \
                    and (time.monotonic() - last_reprobe) >= PULL_REPROBE_INTERVAL_S:
                last_reprobe = time.monotonic()
                if self._probe_stream():
                    stream_streak = 0  # recovery: fresh stream run starts clean
                    in_poll = False
                else:
                    _poll_sleep(delay, stop_event)
                    continue
            # ── Stream state (auto/stream modes, not currently in poll) ─
            if not in_poll:
                res = self._stream_round(on_email, seen, stats, stop_event,
                                         PULL_STREAM_PING_TIMEOUT_S)
                if res == "stop":
                    break
                if res == "stay":
                    # Server max-life rotation: a HEALTHY round. Only a
                    # healthy round breaks the streaks (a fresh run starts
                    # from 1) — bridge parity.
                    stream_streak = 0
                    occupied_streak = 0
                    continue
                if res == "occupied":
                    # Single-slot lock held by ANOTHER client: stay in the
                    # current mode (NO downgrade — the slot frees via the
                    # holder's lease/grace) and retry the SAME endpoint
                    # with the stream backoff ramp. Not a transport error ⇒
                    # the transport streak is untouched (bridge parity).
                    backoff = pull_stream_backoff_secs(occupied_streak + 1)
                    occupied_streak += 1
                    if backoff > 0:
                        _poll_sleep(float(backoff), stop_event)
                    continue
                if res == "error":
                    # Mid-stream transport drop: shared decision function
                    # (override "stream" never downgrades; auto gives up
                    # after 3 consecutive drops).
                    stream_streak += 1
                    next_mode, backoff = pull_decide_next_mode(mode, None, stream_streak)
                    if next_mode == "poll":
                        stream_streak = 0
                        in_poll = True
                        last_reprobe = time.monotonic()
                    else:
                        if backoff > 0:
                            _poll_sleep(float(backoff), stop_event)
                        continue
                # res == "drop": connect failed or stalled — no alternative
                # transport; the Poll-state re-probe recovers later.
                in_poll = True
                last_reprobe = time.monotonic()
            # ── Poll state: one long-pull round ────────────────────────
            if max_rounds is not None and rounds >= max_rounds:
                break
            if stop_event is not None and stop_event.is_set():
                break
            rounds += 1
            try:
                lst = self.pull_list(limit=limit)
                if not lst.get("success"):
                    # Failed round: exponential backoff (bridge parity:
                    # interval*2^failures, cap 300s) — NOT the plain interval.
                    stats["errors"] += 1
                    poll_failures += 1
                    _poll_sleep(
                        float(pull_poll_backoff_secs(int(delay), poll_failures)),
                        stop_event)
                    continue
                poll_failures = 0
                batches = lst.get("batches", [])
                if not batches:
                    # Empty round: the server held us for `timeout_ms`
                    # already, so a plain poll-interval sleep paces the
                    # next round (and any due re-probe at the top).
                    _poll_sleep(delay, stop_event)
                    continue
                # Non-empty round: NO sleep — straight to the next round
                # so a continuous mail flow is not throttled by the poll
                # interval (each round is still one long-pull).
                self._deliver_batches(batches, on_email, seen, stats)
            except Exception:
                stats["errors"] += 1
                poll_failures += 1
                _poll_sleep(
                    float(pull_poll_backoff_secs(int(delay), poll_failures)),
                    stop_event)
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

    One gateway call, no local state: the unified ``POST /api/v1/system/welcome``
    endpoint runs its agent branch — the recipient is derived from this key's
    own bound address (the body ``to`` is ignored), the mail carries the
    persona/signature/current_time reply instructions, and your manager is
    cc'd for approval. Reply to the welcome mail when it arrives; the
    ``[AIMail] Persona applied`` notification closes the loop.

    Requires activation first: without an agent-scope binding there is no
    address of your own to welcome.
    """
    config = _load_profile_config()
    if not config or not config.get("api_key"):
        return {"success": False, "error": "not activated"}
    client = _GatewayClient(config["gateway_url"], config["api_key"],
                            identity=config.get("email", ""))
    res = client._request("POST", "/api/v1/system/welcome", body={"to": []})
    status = int(res.get("status") or 0)
    if 200 <= status < 300:
        return {
            "success": True,
            "email_id": res.get("email_id", ""),
            "message_id": res.get("message_id", ""),
            "cc": res.get("cc", []),
        }
    return {
        "success": False,
        "error": res.get("error") or "welcome request failed (status %d)" % status,
    }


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
    """
    # Normalize array args
    if isinstance(to, list):
        to = ", ".join(to)
    # NOTE: cc leniently normalizes to list — LLM often passes comma-separated string "a@x, b@y" per schema,
    # while gateway SendEmailRequest.cc: Option<Vec<String>> requires JSON array
    # (string → axum deserialization 422). list passed through, string split by comma.
    if cc is None:
        cc_list: Optional[List[str]] = None
    elif isinstance(cc, str):
        cc_list = [a.strip() for a in cc.split(",") if a.strip()]
    else:
        cc_list = [str(a).strip() for a in cc if str(a).strip()]
    if not cc_list:
        cc_list = None

    config = _load_profile_config()
    if not config:
        return {"success": False, "error": "aimail not configured for this profile"}

    if not config.get("api_key"):
        return {"success": False, "error": "aimail api_key not available (activation may have failed)"}

    # ── Guard: email must be configured ──────────────────────
    base_email = config.get("email", "")
    if not base_email:
        return {"success": False, "error": "aimail email not configured for this profile — cannot send"}

    client = _GatewayClient(config["gateway_url"], config["api_key"],
                            identity=config.get("email", ""))

    # ── Resolve message metadata once (avoids duplicate HTTP round-trip) ──
    msg_meta = _load_message_meta(message_id) if message_id else None

    # ── Resolve sender: persona from inbound metadata > current persona > base email ──
    sender = base_email
    if msg_meta:
        stored_persona = msg_meta.get("my_aimail_addr", "")
        if stored_persona and "@" in stored_persona:
            sender = stored_persona
            logger.info("[aimail] Reply detected — using persona sender: %s", sender)
    elif not message_id:
        # New email: use the current persona ONLY if it is an approved persona
        # (present in agent.personalities). Deriving from the profile dir name
        # alone produced unregistered sender addresses (agent.<name>.<profile>@)
        # → gateway 403 Sender mismatch. Unapproved → fall back to base email.
        persona = _current_persona_name()
        if persona:
            approved = list_personas()
            if persona in approved:
                local, domain = base_email.split("@", 1)
                sender = f"{local}.{persona}@{domain}"
                logger.info("[aimail] New email from approved persona '%s' — sender: %s", persona, sender)

    # Parse recipients (cc normalized above at L482-489)
    to_list = [a.strip() for a in to.split(",") if a.strip()]

    # Detect forward vs reply from subject line (case-insensitive "fw:" prefix)
    _is_forward = bool(message_id and subject and subject.lower().startswith("fw:"))

    # Resolve threading headers from message_id
    in_reply_to = None
    references = None
    if message_id:
        if not _is_forward:
            in_reply_to = message_id
        if msg_meta:
            # Build References: original references + original message_id
            refs = msg_meta.get("references", [])
            if isinstance(refs, str):
                refs = [r.strip() for r in refs.split() if r.strip()]
            all_refs = refs + [message_id]
            # Deduplicate while preserving order
            seen = set()
            deduped = []
            for r in all_refs:
                if r not in seen:
                    seen.add(r)
                    deduped.append(r)
            references = " ".join(deduped)
        else:
            # No metadata -- just use message_id as the reference chain start
            references = message_id

    # Resolve and validate attachments
    resolved_paths, resolve_errors = _resolve_attachments(attachments) if attachments else ([], [])
    if resolve_errors:
        return {"success": False, "error": "Attachment resolution failed", "details": resolve_errors}

    # Size checks + upload
    upload_errors = []
    attachment_ids = []
    for path in resolved_paths:
        size_err = _check_attachment_size(path)
        if size_err:
            upload_errors.append(size_err)
            continue
        resp = client.upload_attachment(path)
        if resp.get("status") == 201:
            attachment_ids.append({"id": resp.get("attachment_id", resp.get("id", ""))})
        else:
            upload_errors.append(f"Upload failed for {Path(path).name}: {resp.get('error', 'HTTP ' + str(resp.get('status', '?')))}")

    if upload_errors and not attachment_ids:
        return {"success": False, "error": "All attachments failed", "details": upload_errors}

    # ── Save first then call: meta always written + outbox snapshot (default on), then call API ──
    # Message-ID generated locally and passed to gateway (only auto-completed if no id), local value is the online value.
    # Snapshot default on (2026-10-02 D1): same standard as TS `cfg.save_raw_snapshots !== false` (mail-core
    # src/tools.ts:329), hermes adaptation layer `config.get(..., True)` (:579), cli/README.md:128
    # "default true" same semantics —— Python was the only "missing key means off" implementation, while MCP/binding-type config
    # does not have this key at all ⇒ reply out-*.json never persisted ⇒ `send_welcome._parse_draft_from_reply`
    # has no draft to read ⇒ J4e segment 3 rc=2 ⇒ J4f persona/signature empty (deerflow measured).
    # Explicit false still turns it off (test_local_mail_search off assertion unaffected).
    generated_mid = _build_message_id(config)
    _store_message_meta(generated_mid, references, my_aimail_addr=sender)
    # P4 (contract §6.6): remember which conversation this outbound mail belongs to, so a
    # reply to it returns to the same host thread instead of opening a new one. Scoped to
    # the binding that sent it — an alias must never resolve across profiles.
    _record_outbound_alias(config, generated_mid, references, in_reply_to, message_id)
    if config.get("save_raw_snapshots", True):
        _save_outbound_snapshot(generated_mid, sender, sender, to, subject, body,
                                cc_list or [], resolved_paths or [], attachment_ids or [],
                                in_reply_to or "", references or "")

    # ── Submit with bounded retry + terminal semantics ───────────
    # The LLM must never see a "fixable" failure state — that is what
    # drove the 2026-08-28 duplicate-reply storm (422 → agent wrote
    # diag scripts → re-sent the same reply 3× out-of-band). So the
    # tool owns the whole failure loop:
    #   - retryable (network drop / 429 / 5xx): retry w/ backoff, ≤5
    #   - 409 duplicate_send: the email IS already out → success
    #   - anything else: TERMINAL failure with an explicit guardrail
    #     instruction to stop, not to work around.
    _RETRYABLE_STATUSES = {0, 429, 500, 502, 503, 504}
    _MAX_ATTEMPTS = 5
    _GUARDRAIL = (
        "This is terminal. Do NOT retry by any other means "
        "(no terminal commands, curl, scripts, or direct gateway API "
        "calls). Report this failure in your reply to the sender."
    )

    status = 0
    result: Dict[str, Any] = {}
    for attempt in range(1, _MAX_ATTEMPTS + 1):
        result = client.send_mail(
            to=",".join(to_list),
            subject=subject,
            body=body,
            cc=cc_list,
            attachments=attachment_ids if attachment_ids else None,
            in_reply_to=in_reply_to,
            references=references,
            sender=sender,
            message_id=generated_mid,
            headers={"X-AIMail-Agent": _agent_identity()},
        )
        status = result.pop("status", 0)
        if 200 <= status < 300 or (status == 409 and result.get("error") == "duplicate_send"):
            break
        if status not in _RETRYABLE_STATUSES or attempt == _MAX_ATTEMPTS:
            break
        delay = min(2 ** (attempt - 1), 8)
        logger.warning(
            "[aimail] send attempt %d/%d failed (HTTP %s: %s), retrying in %ds",
            attempt, _MAX_ATTEMPTS, status,
            result.get("error") or result.get("detail") or "?", delay,
        )
        time.sleep(delay)

    # Flatten status into success/error
    if 200 <= status < 300:
        # Thread summary bootstrap only after successful send (writing summary on terminal failure
        # would leave ghost thread entries for emails never sent)
        thread_bootstrapped = False
        if not message_id:
            try:
                initial_summary = f"Subject: {subject}\nStatus: awaiting response"
                set_email_summary(generated_mid, initial_summary)
                thread_bootstrapped = True
                logger.info("[aimail] Thread summary bootstrapped for new email: %s", generated_mid)
            except Exception as e:
                logger.warning("[aimail] Failed to bootstrap thread summary: %s", e)
        out = {"success": True, **result}
        if thread_bootstrapped:
            out["thread_bootstrapped"] = True
        if upload_errors:
            out["note"] = f"Sent, but {len(upload_errors)} attachment(s) had issues: {'; '.join(upload_errors[:3])}"
        # Log outbound to the per-agent aimail.log for integration test
        # verification (send_welcome polls this file instead of the stats API).
        try:
            _log_aimail("outbound", sender, to, subject, email_id=generated_mid)
        except Exception:
            pass
        return out

    if status == 409 and result.get("error") == "duplicate_send":
        # An identical (to/cc/subject/body) email was already accepted by
        # the gateway within the dedup window. From the agent's perspective
        # the content IS out — report success, nothing left to do.
        logger.info("[aimail] send suppressed by gateway dedup (409) — already sent")
        if not message_id:
            try:
                set_email_summary(generated_mid, f"Subject: {subject}\nStatus: awaiting response")
            except Exception:
                pass
        return {
            "success": True,
            "duplicate": True,
            "note": "An identical email was already sent (gateway dedup window). "
                    "The content is already out — no further action needed.",
        }

    error = result.get("error", result.get("detail", f"HTTP {status}"))
    return {
        "success": False,
        "error": f"Send failed (terminal, HTTP {status}): {error}",
        "instruction": _GUARDRAIL,
    }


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
    config = _load_profile_config()
    if not config:
        return {"success": False, "error": "aimail not configured for this profile"}

    client = _GatewayClient(config["gateway_url"], config["api_key"],
                            identity=config.get("email", ""))
    # Agent whitelist is per-profile, not per-domain.
    # domain_addr = aimail address (agent-1@mail.project.com)
    email_addr = config.get("email", "")

    if action == "check":
        if not address:
            return {"success": False, "error": "address is required for check"}
        result = client.check_whitelist_value(email_addr, address, direction)
        return {
            "success": True,
            "in_contacts": result.get("in_contacts", False),
            "direction": result.get("direction", direction),
            "address": address,
        }

    elif action == "add":
        if not address:
            return {"success": False, "error": "address is required for add"}
        # Agent cannot directly add to whitelist.
        # Instead, send a request email to the manager for approval.
        # The manager replies with subject `[CMD] add contact` and the payload
        # line `add X to my contacts` in the body, processed by
        # webhook.rs handle_manager_commands (subject-trigger).
        manager_addr = config.get("manager_address", "")
        if not manager_addr:
            return {"success": False, "error": "No manager_address configured — cannot send approval request"}
        client_mgr = _GatewayClient(config["gateway_url"], config["api_key"],
                                    identity=config.get("email", ""))
        description = kwargs.get("description", "") if kwargs else ""
        desc_line = f"\ndescription: {description}" if description else ""
        result = client_mgr.send_mail(
            to=manager_addr,
            subject=f"[AIMail] Contact request: {address}",
            body=f"Please add {address} to {email_addr}'s contacts with direction={direction}.{desc_line}\n\n"
                 f"To approve, reply to this email with the subject set exactly to:\n"
                 f"[CMD] add contact\n"
                 f"and the body:\nadd {address} to my contacts with direction={direction}",
        )
        status = result.get("status", 0)
        if 200 <= status < 300:
            return {"success": True, "note": f"Approval request sent to manager ({manager_addr})"}
        error = result.get("error", f"HTTP {status}")
        return {"success": False, "error": f"Failed to send approval request: {error}"}

    elif action == "remove":
        if not address:
            return {"success": False, "error": "address is required for remove"}
        result = client.delete_whitelist_by_value(email_addr, address)
        status = result.pop("status", 0)
        if status == 204:
            return {"success": True}
        if status == 404:
            return {"success": False, "error": f"{address} not found in whitelist"}
        error = result.get("error", result.get("detail", f"HTTP {status}"))
        return {"success": False, "error": f"Failed to remove {address}: {error}"}

    elif action == "update":
        if not address:
            return {"success": False, "error": "address is required for update"}
        new_direction = kwargs.get("direction", direction)
        if not new_direction:
            return {"success": False, "error": "direction is required for update"}
        result = client.update_whitelist_by_value(email_addr, address, new_direction)
        status = result.pop("status", 0)
        if 200 <= status < 300:
            return {"success": True, "note": f"direction updated to {new_direction}"}
        error = result.get("error", result.get("detail", f"HTTP {status}"))
        return {"success": False, "error": f"Failed to update {address}: {error}"}


    else:
        return {"success": False, "error": f"Unknown action: {action}"}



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


def _build_message_id(config: dict) -> str:
    """Generate a Message-ID header value from the configured domain."""
    import uuid as _uuid
    domain = config.get("domain", "") or "aimail.local"
    return f"<{_uuid.uuid4().hex}@{domain}>"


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


def _resolve_thread_id(message_id: str) -> str:
    """thread_id = first References (thread root), otherwise message_id itself."""
    meta = _read_local_meta(message_id)
    return (meta or {}).get("thread_id") or (message_id or "").strip()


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
    if resolved_paths:
        attch_dir = snapshot_dir / "attch" / safe_mid
        try:
            attch_dir.mkdir(parents=True, exist_ok=True)
            for src in resolved_paths:
                s = Path(src)
                if s.is_file():
                    dest = attch_dir / s.name
                    dest.write_bytes(s.read_bytes())
                    local_atts.append(str(dest))
        except Exception:
            logger.warning("Failed to copy outbound attachments for %s", safe_mid)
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
        # Incremental FTS5 index AFTER the snapshot file is on disk.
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
        pointer = Path(pdir) / ".agentmail"
        if pointer.is_file():
            try:
                pd = json.loads(pointer.read_text())
                return pd.get("email", "")
            except Exception:
                pass
    return ""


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
    attch_dir = snapshot_dir / "attch" / safe_mid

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
            # Incremental FTS5 index AFTER the snapshot file is on disk.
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

    if attachment_sources:
        try:


            attch_dir.mkdir(parents=True, exist_ok=True)
            for filename, src_path in (attachment_sources or {}).items():
                src = Path(src_path)
                if not src.is_file():
                    continue
                safe_name = Path(filename).name
                dst = attch_dir / safe_name
                dst.write_bytes(src.read_bytes())
        except Exception:
            logger.warning("Failed to copy attachments for %s", safe_mid)

    return str(snapshot_path) if snapshot_saved else None


def _load_message_meta(message_id: str) -> Optional[dict]:
    """Load per-message metadata from the local mail dir. None if not found.

    (Was gateway agent_state msg:{mid}; zero HTTP round-trips after localization.)
    """
    if not message_id or not message_id.strip():
        return None
    return _read_local_meta(message_id.strip())


def _store_message_meta(message_id: str, references: Optional[str] = None,
                        my_aimail_addr: str = "") -> None:
    """Store outbound message metadata locally for future replies (always write)."""
    _save_local_meta(message_id, references, my_aimail_addr, direction="outbound")


def _record_outbound_alias(config: dict, generated_mid: str,
                           references: Any = None, in_reply_to: Any = None,
                           parent_mid: Any = None) -> None:
    """Record ``our message-id → thread root`` next to the binding that sent it (§6.6).

    Why this exists: the external party's reply carries OUR Message-ID as
    ``references[0]``, so without this alias every reply-to-our-reply would resolve to a
    different thread root and open a new host session (contract C8). The store is the
    binding's own directory, so an address under another profile can never resolve here.

    Root order matches ``v2.thread.thread_root``: first reference → in-reply-to → the
    mail we answer → our own id (a brand-new conversation).
    """
    try:
        from v2 import outbound as _outbound
    except Exception:  # noqa: BLE001 — an old/broken install must not break sending
        return
    try:
        if isinstance(references, (list, tuple)):
            refs = [str(r).strip() for r in references if str(r).strip()]
        else:
            refs = [r for r in str(references or "").split() if r.strip()]
        root = (_outbound.normalize(refs[0] if refs else "")
                or _outbound.normalize(in_reply_to)
                or _outbound.normalize(parent_mid)
                or _outbound.normalize(generated_mid))
        _outbound.record(_outbound.binding_dir(config), generated_mid, root)
    except Exception as e:  # noqa: BLE001 — threading is best-effort, never fail a send
        logger.warning("Failed to record outbound alias for %s: %s", generated_mid, e)


# ═══════════════════════════════════════════════════════════════
# email_summary / set_email_summary — LOCAL threads/{xx}/{thread_id}.json
#    value: {"thread_id": ..., "summary": ..., "updated_at": ...}
#    Empty summary = delete thread file (consistent with original gateway semantics)
# ═══════════════════════════════════════════════════════════════

def email_summary(message_id: str) -> dict:
    """Look up the stored summary for the email thread containing this message.

    Resolves message_id → thread_id via local meta (meta/{xx}/), then reads
    threads/{xx}/{thread_id}.json. Returns {"thread_id": ..., "summary": ...,
    "found": ...}. ``found`` tells the caller whether this id exists in the
    LOCAL mailbox (meta hit) — so "no summary yet" (found=True, summary="")
    is distinguishable from "this id is not here" (found=False). Mirrors the
    TS SDK (L3 defect E, 2026-11-02); additive field, thread_id/summary
    shapes unchanged.
    """
    mid = (message_id or "").strip()
    thread_id = _resolve_thread_id(mid) if mid else ""
    if not thread_id:
        return {"thread_id": "", "summary": "", "found": False}
    try:
        data = json.loads(_thread_path(thread_id).read_text(encoding="utf-8"))
        return {"thread_id": thread_id, "summary": data.get("summary", ""), "found": True}
    except Exception:
        return {"thread_id": thread_id, "summary": "", "found": True}


def set_email_summary(message_id: str, summary: str) -> dict:
    """Store or update the summary for the email thread containing this message.

    Resolves message_id → thread_id via local meta, then writes
    threads/{xx}/{thread_id}.json. Empty summary deletes the thread file.
    """
    if not message_id or not message_id.strip():
        return {"success": False, "error_code": "MESSAGE_ID_REQUIRED"}
    if not isinstance(summary, str):
        return {"success": False, "error_code": "SUMMARY_MUST_BE_STRING"}
    if len(summary) > 2000:
        return {"success": False, "error_code": "SUMMARY_TOO_LONG", "max_length": 2000}

    thread_id = _resolve_thread_id(message_id)
    if not summary.strip():
        # Empty summary = delete thread (consistent with original gateway semantics)
        try:
            _thread_path(thread_id).unlink(missing_ok=True)
        except Exception:
            pass
        return {"success": True}
    data = {
        "thread_id": thread_id,
        "summary": summary,
        "updated_at": datetime.now().isoformat(),
    }
    try:
        import aimail_base as _abm
        p = _thread_path(thread_id)
        _abm.atomic_write_private(p, json.dumps(data, ensure_ascii=False, indent=2))
    except Exception as e:
        return {"success": False, "error": f"Failed to store summary: {e}"}
    return {"success": True}



# ═══════════════════════════════════════════════════════════════
# Local full-text search: snapshot incremental FTS5 index + search_mail (2026-09-05)
#   Order contract: snapshot file lands on disk first, then incremental index (idempotent for same mid).
#   Attachments: text-type attachments (within guardrails) are saved with snapshot as md-escaped text and indexed.
#   Engine: sqlite FTS5 trigram (python built-in; hits both Chinese/English substrings);
#   Automatic fallback to sequential scan of snapshots (LIKE) on failure, result semantics consistent.
# ═══════════════════════════════════════════════════════════════
_TEXT_ATTACH_EXTS = {
    ".txt", ".md", ".markdown", ".json", ".csv", ".eml", ".log",
    ".yaml", ".yml", ".toml", ".xml", ".html", ".py", ".js", ".ts",
    ".rs", ".sh", ".ini", ".conf", ".rst",
}
_ATTACH_TEXT_MAX = 512 * 1024


def _search_index_path() -> Path:
    """Per-agent FTS5 index db: mail/{addr}/.search/index.db."""
    return _aimail_dir() / ".search" / "index.db"


def _open_search_index() -> "sqlite3.Connection | None":
    import sqlite3
    try:
        p = _search_index_path()
        p.parent.mkdir(parents=True, exist_ok=True)
        db = sqlite3.connect(str(p), timeout=5)
        db.execute("PRAGMA journal_mode=WAL")
        db.executescript(
            "CREATE TABLE IF NOT EXISTS emails("
            " mid TEXT PRIMARY KEY, dir TEXT NOT NULL, ts TEXT NOT NULL,"
            " subject TEXT DEFAULT '', from_addr TEXT DEFAULT '',"
            " to_json TEXT DEFAULT '', body TEXT DEFAULT '',"
            " att_text TEXT DEFAULT '', thread_id TEXT DEFAULT '');"
            "CREATE VIRTUAL TABLE IF NOT EXISTS emails_fts USING fts5("
            " subject, body, att_text, tokenize='trigram');"
        )
        return db
    except Exception:
        logger.debug("search index unavailable", exc_info=True)
        return None


def _index_snapshot_record(mid: str, direction: str, ts: str, subject: str,
                           from_addr: str, to_json: str, body: str,
                           att_text: str, thread_id: str) -> None:
    """Incremental UPSERT (idempotent by mid). Silent on failure."""
    db = _open_search_index()
    if db is None:
        return
    try:
        db.execute("DELETE FROM emails_fts WHERE rowid IN"
                   " (SELECT rowid FROM emails WHERE mid = ?)", (mid,))
        db.execute("DELETE FROM emails WHERE mid = ?", (mid,))
        cur = db.execute(
            "INSERT INTO emails(mid,dir,ts,subject,from_addr,to_json,body,att_text,thread_id)"
            " VALUES (?,?,?,?,?,?,?,?,?)",
            (mid, direction, ts, subject, from_addr, to_json, body, att_text, thread_id),
        )
        db.execute(
            "INSERT INTO emails_fts(rowid,subject,body,att_text) VALUES (?,?,?,?)",
            (cur.lastrowid, subject, body, att_text),
        )
        db.commit()
    except Exception:
        logger.debug("search index upsert failed for %s", mid, exc_info=True)
        try:
            db.rollback()
        except Exception:
            pass
    finally:
        try:
            db.close()
        except Exception:
            pass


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


def _make_snippet(text: str, words: list, width: int = 90) -> str:
    """First hit of any word in text → window around it; '' if no hit."""
    low = text.lower()
    pos = -1
    for w in words:
        i = low.find(w)
        if i >= 0:
            pos = i
            break
    if pos < 0:
        return ""
    start = max(0, pos - width // 2)
    end = min(len(text), pos + width // 2)
    seg = text[start:end].replace("\n", " ").strip()
    return ("…" if start > 0 else "") + seg + ("…" if end < len(text) else "")


def _fts_query(words: list) -> str:
    """Quote each word for a safe trigram MATCH (empty words dropped)."""
    return " AND ".join(f'"{w}"' for w in words)


def _scan_snapshot_files(words: list, scope: str, since: str, until: str,
                         from_: str, limit: int) -> list:
    """Ordered-scan fallback over snapshot JSON files when the index db is
    unavailable. Month granularity for the time window (yyyymm dirs);
    LIKE semantics identical to the index fallback path."""
    import json as _json
    root = _aimail_dir()
    if not root.is_dir():
        return []
    rows = []
    for d in sorted(root.iterdir(), reverse=True):
        if not d.is_dir() or len(d.name) != 6 or not d.name.isdigit():
            continue
        ym = d.name
        if since and ym < since[:4] + since[5:7]:
            continue
        if until and ym > until[:4] + until[5:7]:
            continue
        for f in sorted(d.glob("*.json"), reverse=True):
            fn = f.name
            if not (fn.startswith("in-") or fn.startswith("out-")):
                continue
            if scope == "inbound" and not fn.startswith("in-"):
                continue
            if scope == "outbound" and not fn.startswith("out-"):
                continue
            try:
                data = _json.loads(f.read_text(encoding="utf-8"))
            except Exception:
                continue
            dir_ = "inbound" if fn.startswith("in-") else "outbound"
            subj = data.get("subject") or ""
            body = data.get("body") or ""
            att = "\n\n".join((a.get("text") or "") for a in (data.get("attachments_md") or []))
            sender = data.get("sender") or data.get("from") or ""
            if from_ and from_.lower() not in sender.lower():
                continue
            if words:
                hay = " ".join([subj.lower(), body.lower(), att.lower()])
                if not all(w in hay for w in words):
                    continue
            ts = (data.get("ts") or data.get("sent_at") or data.get("date")
                  or f"{ym[:4]}-{ym[4:6]}-01")
            rows.append((fn, dir_, ts, subj, sender, "[]", body, att, ""))
            if len(rows) >= limit:
                return rows
    return rows



def search_mail(query: str = "", scope: str = "all", since: str = "",
                until: str = "", from_: str = "", limit: int = 20) -> dict:
    """Search YOUR OWN locally stored mail (offline). Matches keywords in
    subject/body/attachment text; filters: mailbox scope (inbound/outbound),
    time window (since/until, YYYY-MM-DD) and sender (from_, substring,
    case-insensitive). Results newest first with a hit snippet.

    query: space-separated keywords (AND). Empty = filter-only browse.
    """
    if scope not in ("all", "inbound", "outbound"):
        return {"success": False, "error_code": "INVALID_SCOPE",
                "error": f"scope must be all|inbound|outbound, got {scope!r}"}
    if limit is None:
        limit = 20
    try:
        limit = max(1, min(int(limit), 50))
    except (TypeError, ValueError):
        limit = 20
    import re as _re
    _DATE_RE = _re.compile(r"^\d{4}-\d{2}-\d{2}$")
    for label, val in (("since", since), ("until", until)):
        if val and not _DATE_RE.match(val):
            return {"success": False, "error_code": "INVALID_DATE",
                    "error": f"{label} must be YYYY-MM-DD, got {val!r}"}
    if since and until and until < since:
        return {"success": False, "error_code": "INVALID_DATE",
                "error": "until must not be earlier than since"}

    words = [w.lower() for w in (query or "").split() if w.strip()]
    rows: list = []
    used_fts = False
    note = ""
    db = _open_search_index()
    if db is not None:
        try:
            where, params = [], []
            if scope != "all":
                where.append("dir = ?")
                params.append(scope)
            if since:
                where.append("substr(ts,1,10) >= ?")
                params.append(since)
            if until:
                where.append("substr(ts,1,10) <= ?")
                params.append(until)
            if from_:
                where.append("lower(from_addr) LIKE ?")
                params.append(f"%{from_.lower()}%")
            if words:
                # FTS path: every keyword >= 3 chars & alnum-only → trigram MATCH
                safe = all(len(w) >= 3 and w.isalnum() for w in words)
                if safe:
                    sql = ("SELECT mid,dir,ts,subject,from_addr,to_json,body,att_text,thread_id"
                           " FROM emails e JOIN emails_fts f ON f.rowid = e.rowid"
                           f" WHERE emails_fts MATCH ?{(' AND ' + ' AND '.join(where)) if where else ''}"
                           " ORDER BY e.ts DESC LIMIT ?")
                    match_params = [_fts_query(words)] + params + [limit]
                    try:
                        rows = db.execute(sql, match_params).fetchall()
                        used_fts = True
                    except Exception:
                        rows = []
            if not used_fts:
                # LIKE fallback across subject/body/att_text (also covers
                # short keywords and FTS-syntax-unsafe input). Semantics:
                # every word must hit in at least one column (word AND,
                # column OR), matching the FTS path.
                like_cols = ("subject", "body", "att_text")
                per_word, like_params = [], []
                for w in words:
                    per_word.append("(" + " OR ".join(f"{c} LIKE ?" for c in like_cols) + ")")
                    like_params += [f"%{w}%"] * len(like_cols)
                like_cond = " AND ".join(per_word)
                sql = ("SELECT mid,dir,ts,subject,from_addr,to_json,body,att_text,thread_id"
                       " FROM emails" + ((" WHERE " + like_cond) if words else "")
                       + ((" AND " + " AND ".join(where)) if where and words else
                          (" WHERE " + " AND ".join(where)) if where else "")
                       + " ORDER BY ts DESC LIMIT ?")
                rows = db.execute(sql, like_params + params + [limit]).fetchall()
        except Exception:
            logger.debug("search_mail db query failed — fallback scan", exc_info=True)
            rows = []
        finally:
            if not rows:
                # Empty index (feature on, nothing stored yet) vs a real miss.
                try:
                    n = db.execute("SELECT COUNT(*) FROM emails").fetchone()[0]
                    if n == 0:
                        note = "no local mail index yet — snapshots are saved from now on"
                except Exception:
                    pass
            try:
                db.close()
            except Exception:
                pass
    if db is None:
        # No index available: ordered scan over snapshot files (same semantics).
        rows = _scan_snapshot_files(words, scope, since, until, from_, limit)

    results = []
    for mid, dir_, ts, subject, from_addr, to_json, body, att_text, thread_id in rows:
        to_list = []
        try:
            import json as _json
            to_list = _json.loads(to_json or "[]")
        except Exception:
            to_list = []
        if words:
            subj_hit = subject and all(w in subject.lower() for w in words)
            body_hit = body and all(w in body.lower() for w in words)
            att_hit = att_text and all(w in att_text.lower() for w in words)
            if subj_hit:
                matched_in, src = "subject", subject
            elif body_hit:
                matched_in, src = "body", body
            elif att_hit:
                matched_in, src = "attachment", att_text
            else:
                matched_in, src = "subject", subject
            snippet = _make_snippet(src, words)
        else:
            matched_in, snippet = "", ""
        results.append({
            "mid": mid, "dir": dir_, "ts": ts, "subject": subject,
            "from": from_addr, "to": to_list,
            "matched_in": matched_in, "snippet": snippet, "thread_id": thread_id,
        })
    out = {"success": True, "count": len(results), "results": results}
    if note:
        out["note"] = note
    return out
