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

from ..com.aimail_base import _load_profile_config, list_personas
from ..com import aimail_contract as _contract   # agent-side contract constants (pointer file name, etc., single source of truth)
import urllib.parse

try:  # the kernel entry points (F5: one module imports the extension)
    from . import _ffi as _ffi
except ImportError:  # checkout context: pysdk/aimail is on sys.path
    from ..com import _ffi as _ffi


logger = logging.getLogger(__name__)

# Audit surface (com/events.py). Imported defensively so the module stays usable when the SDK is
# vendored as flat files; _audit() is then a no-op instead of an AttributeError mid-delivery.
try:
    from ..com import events as _events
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



# ── Address-code failure feedback (design 2026-11-03 §1) ────────────────────
# The gateway's raw HTTP status → a stable error_code + a behaviour hint, so
# the agent stops instead of guessing (change the arguments or the path). Only the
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
                 identity: str = "", *, extra_headers: Optional[Dict[str, str]] = None):
        self.gateway_url = gateway_url.rstrip("/")
        self.api_key = api_key
        self.timeout = timeout
        # v1 signature identity: the key's email (address-scoped) or its system_id (system-level).
        # Sent as X-Api-Identity; the raw key stays offline and only the derived signature crosses
        # the wire. The retired per-address pull paths are gone: the kernel owns the only pull
        # surface, and `X-Agent-System-Id` in `extra_headers` is what selects it.
        self.identity = identity
        self.extra_headers: Dict[str, str] = dict(extra_headers or {})
        self.extra_headers: Dict[str, str] = dict(extra_headers or {})


    def signed_headers(self, method: str, path: str, data: Optional[bytes] = None) -> Dict[str, str]:
        """The v1 signature headers for one request — the transport's rule, not this class's.

        `extra_headers` rides on every leg (the gateway authorizes the AgentSystemId per request).
        """
        return json.loads(_ffi.signed_headers_json(
            self.api_key, self.identity, "", method, path, data,
            json.dumps(self.extra_headers)))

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

        # The v1 signature headers are the transport's one rule; `headers` are the caller's own
        # additions (an aggregation header), merged by the same function that renders the rest.
        req_headers = self.signed_headers(method, path, data)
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

    def download_attachment(self, attachment_id: str) -> Optional[bytes]:
        """GET /api/v1/attachments/{id} -- download attachment bytes."""
        path = f"/api/v1/attachments/{attachment_id}"
        try:
            status, payload = _ffi.http_request_bytes(
                self.gateway_url,
                "GET",
                path,
                None,
                json.dumps(self.signed_headers("GET", path)),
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
                              agent_system_id: str = "", anchor_id: str = "",
                              did: str = "", proof_signature: str = "",
                              proof_ts: int = 0) -> dict:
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
        if str(did or "").strip():
            # M2.5: the DID and its bind proof ride the same request. The gateway verifies the
            # proof before redeeming the code; a failure is fail-closed (the bind fails).
            body["did"] = str(did).strip()
            body["proof_signature"] = str(proof_signature or "").strip()
            body["proof_ts"] = int(proof_ts or 0)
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
            # M2.5: the DID anchor is issued here; nothing else can mint it later.
            "did_anchor_id": result.get("did_anchor_id", "") or "",
            "did_state": result.get("did_state", "") or "",
            "issuer_did": result.get("issuer_did", "") or "",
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
           ``aimail_base.save_agent_config`` (the kernel's atomic 0600/0700
           write, parity with TS mail-core saveBinding). ``domain`` is derived
           from the address's @-part.
        2. ``~/.aimail/systems/{system_id}/aimail_gateway.json`` — the
           gateway connection file (gateway_url + system_id), only if
           absent (never overwrites an existing system's admin_key).
        3. Pointer ``{profile_dir}/{POINTER_FILE}`` (system_id + email) when
           ``profile_dir`` is given (the agent's platform home; discovery
           + log naming read it). The filename is taken from
           ``aimail_contract.POINTER_FILE`` — never spelled out here.

        After this returns success, the tools / pull chain all read the key
        from the same files the register path produces — no CLI involvement.

        ``agent_id`` defaults to the address local-part (the
        activateAddressCode flow has no separate agent concept — the
        mailbox IS the agent).
        """
        asid = str(agent_system_id or "").strip()
        # V1 callers keep the exact 2-arg seam (monkeypatched fakes in older host code);
        # only a V2 activation passes the AgentSystemId through.
        anchor = ""
        try:
            import aimail.com.anchor as _anchor_mod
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
        # M2.5: the address leaf is only known after activation (the system_id comes back in the
        # response), so the key is born in ~/.aimail/pending/<email>/ and adopted afterwards.
        from ..com import aimail_base as _abm_home_mod
        home = _abm_home_mod.aimail_home()
        pending_did = ""
        try:
            prepared = json.loads(
                _ffi.did_pending_prepare(str(home), email_address, int(time.time()))
            )
            pending_did = str(prepared.get("did") or "")
            if pending_did:
                _kw["did"] = pending_did
                _kw["proof_ts"] = int(time.time())
                _kw["proof_signature"] = _ffi.did_pending_sign(
                    str(home), email_address, code, _kw["proof_ts"]
                )
        except Exception:  # noqa: BLE001 — an unavailable kernel is a bind failure, not a fallback
            _ffi.did_pending_cleanup(str(home), email_address)
            return {
                "success": False,
                "error": "DID key generation failed; the bind was not attempted",
                "code": "did_unavailable",
            }
        try:
            act = self.activate_address_code(code, email_address, **_kw)
        except TypeError:
            # A client that cannot carry the DID/proof must not fall back to an unsigned bind:
            # the address would be claimed without an anchor and every send would fail later.
            _ffi.did_pending_cleanup(str(home), email_address)
            return {
                "success": False,
                "error": "the activation client does not accept DID fields",
                "code": "did_unavailable",
            }
        if not act.get("success"):
            _ffi.did_pending_cleanup(str(home), email_address)
            return act

        from ..com import aimail_base as _abm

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
        # agentmail.json cannot produce a key the gateway accepts, and pysdk/aimail/com/binding.py reports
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

        # M2.5: move the pending key into the frozen address leaf and record the DID facts. The
        # anchor id is the gateway's issuance; `did_binding_id` stays for a future gateway record.
        if pending_did:
            binding_dir = _abm.aimail_home() / "systems" / sid / _abm._clean_agent_dir_name(email)
            try:
                adopted = _ffi.did_pending_adopt(
                    str(home), email, str(binding_dir)
                )
            except Exception as error:  # noqa: BLE001 — a key we cannot place is a failed bind
                _ffi.did_pending_cleanup(str(home), email)
                return {
                    "success": False,
                    "error": "DID key could not be stored in the address leaf",
                    "code": "did_unavailable",
                    "detail": str(error),
                }
            cfg["did_mail"] = adopted or pending_did
            cfg["did_mail_primary"] = True
            if str(act.get("did_anchor_id") or "").strip():
                cfg["did_anchor_id"] = str(act["did_anchor_id"]).strip()
            if str(act.get("issuer_did") or "").strip():
                cfg["did_issuer"] = str(act["issuer_did"]).strip()

        p = _abm.save_agent_config(aid, cfg, sid)

        # 2. Gateway connection file — create-if-absent only, **agent scope**.
        #    Audit D3: here we once wrote the agent-level raw_key into a field named admin_key —— semantic mismatch
        #    (it is not a management key) and duplicates holding a key with agentmail.json. Now only write connection info
        #    + scope marker; the agent's own key is only in one copy in agentmail.json
        #    (aimail_base._load_gateway_config already accepts files with scope=agent).
        # M1.6: this path helper moves into aimail-store; until then it lives with its only caller.
        gp = _abm._gateway_config_path(sid)
        if not gp.is_file():
            from ..com import aimail_base as _abm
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
        agent_system_id = ""
        for name, value in headers.items():
            lowered = str(name).lower()
            if lowered == "x-aimail-anchor":
                anchor = str(value)
            elif lowered == "x-agent-system-id":
                agent_system_id = str(value)
        chosen = mode
        if chosen is None:
            try:
                from ..com.aimail_base import PULL_MODE_ENV, parse_pull_mode
                chosen = parse_pull_mode(os.environ.get(PULL_MODE_ENV))
            except Exception:
                chosen = "auto"
        return json.dumps({
            "base_url": self.gateway_url,
            "api_key": self.api_key,
            "identity": self.identity or "",
            "anchor": anchor,
            "agent_system_id": agent_system_id,
            "home": str(__import__("aimail.com.aimail_base", fromlist=["aimail_base"]).aimail_home()),
            "system_id": "",
            "system_name": "",
            "limit": max(1, min(int(limit or 20), 200)),
            "interval_ms": int(max(0.0, float(interval or 30.0)) * 1000),
            "mode": chosen,
            "timeout_ms": int(float(self.timeout or 30) * 1000),
        })

    def start_polling(self, on_email: Callable[[dict], Any], interval: float = 30.0,  # carrier-allowed: host loop entry over PullService (deliveries and acks are the kernel's)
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
                "moved_from_edge": step.get("moved_from_edge") or "",
                "resolution": step.get("resolution", ""),"attachments": step.get("attachments") or [],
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
                elif isinstance(result, dict) and str(result.get("status", "")) in (
                    "rejected", "deferred", "intercepted",
                ):
                    # Only `accepted` — or silence — may ack; a host that could not deliver leaves the
                    # mail pending (§7.2), otherwise "not delivered" becomes mail loss.
                    stats["errors"] += 1
                    verdict = {"status": "failed",
                               "detail": str(result.get("detail") or result.get("status") or "")}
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
# The MCP fallback (env identity) and a host plugin may set it before the tools are imported,
# so an explicit identity always wins over automatic detection (see _agent_identity).
_AGENT_IDENTITY_OVERRIDE = None    # Set by adaptation layer, e.g. "openclaw/2026.7.1"
_AGENT_MODEL_OVERRIDE = None       # Set by adaptation layer, main/default model name (e.g. "glm-5.3-flash")


def set_agent_model(model: str) -> None:
    """Set the model segment of X-AIMail-Agent (main/default model), header becomes {platform}/{ver}+{model}."""
    global _AGENT_MODEL_OVERRIDE
    if isinstance(model, str) and model.strip():
        _AGENT_MODEL_OVERRIDE = model.strip()

#: The host declares the LLM model it runs (same convention as AIMAIL_AGENT_IDENTITY).
#: Absent = the header stays ``platform/version``: the SDK never guesses a model name.
AGENT_MODEL_ENV = "AIMAIL_AGENT_MODEL"


def set_agent_model_from_env() -> str:
    """Apply the host-declared model, if any, and return it (empty when undeclared)."""
    model = os.environ.get(AGENT_MODEL_ENV, "").strip()
    if model:
        set_agent_model(model)
    return model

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
    from ..com import aimail_base as _abm
    resolver = _abm._PROFILE_DIR_RESOLVER
    if resolver is None:
        return ""
    try:
        d = resolver()
    except Exception:  # noqa: BLE001 — pointer is best-effort, never fail the action
        return ""
    return str(d or "")




def aimail_address(
    action: str,
    code: str = "",
    email: str = "",
    gateway_url: Optional[str] = None,
    profile_home: Optional[str] = None,
) -> dict:
    """Address-level mailbox lifecycle — the single agent-facing entry.

    ``action`` ∈ ``bind`` | ``pause`` | ``resume`` | ``unbind`` | ``move``:

    - ``bind`` (three modes, idempotent): ① an active local binding already carries a key ⇒
      ``already_bound`` (no call, the code is not consumed, the key is never rotated); ② an archived
      binding exists and no code was given ⇒ restore by rename (0 gateway calls); ③ nothing local ⇒
      cloud activation with the one-time code. **A supplied code always wins** (contract §13.4): a
      re-activation must redeem it rather than silently reuse the archived key.
    - ``pause`` / ``resume``: flip the local ``paused`` flag — purely local, no gateway request.
    - ``unbind``: archive the binding (the key bytes survive, which is what makes a code-less
      re-bind possible) + clear THIS profile's pointer (only when the pointer's own email matches).
    - ``move``: refused — re-anchoring is a gateway-side fact, so it needs a new activation code.

    Everything that decides or touches the files is `aimail-tools::lifecycle`'s now; the two SDKs
    had grown this twice and had already disagreed about the code-vs-archive rule and the refusal
    fields. What stays here is what only this host knows: which profile directory owns the discovery
    pointer, the address model and binding context the host plugin declares, and the hot-add hook a
    running runtime needs.
    """
    from ..com import aimail_base as _abm

    # The two argument refusals (`bad-action`, `missing-email`) are the kernel's too: the tool's
    # wording is not a host decision. What is left here is parameter normalisation, the profile and
    # the host context.
    ctx = _abm.get_binding_context() or {}
    out = json.loads(_ffi.tool_aimail_address(
        str(action or "").strip().lower(),
        str(email or "").strip().lower(),
        str(code or "").strip(),
        str(gateway_url or ""),
        str(_abm.aimail_home()),
        _lifecycle_profile_dir(profile_home),
        str(ctx.get("address_model") or ""),
        str(ctx.get("agent_system_id") or ""),
        str(ctx.get("workspace_path") or ""),
        os.environ.get("AIMAIL_GW_URL", ""),
        datetime.now(tz=timezone.utc).isoformat().replace("+00:00", "Z"),
    ))
    # The kernel says *when* a binding appeared; what the host does about it is one callback.
    if out.get("added"):
        _abm.on_binding_added(out["added"])
    return out.get("value") or {}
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
    config = _load_profile_config() or {}
    return json.loads(_ffi.tool_role_calibrator(
        str(config.get("gateway_url") or ""),
        str(config.get("api_key") or ""),
        str(config.get("email") or ""),
        str(config.get("workspace_path") or ""),
        bool(config),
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

    Attachments are references — an absolute path, a path relative to the working directory, or a
    bare filename the workspace is searched for. For a reply, pass the original email's message_id:
    the kernel resolves In-Reply-To, References and the sender persona from the stored metadata.

    The whole tool is the kernel's (`aimail-tools::send`): the profile refusals, resolving and
    uploading the attachments, minting the Message-ID, writing the local meta before the request, the
    retry ladder, the outbound alias, the thread summary and the snapshot. This reads the profile,
    hands over its workspace roots and clock, and appends the log line the kernel renders.
    """
    config = _load_profile_config() or {}
    persona = _current_persona_name()
    out = json.loads(_ffi.tool_send_mail(
        str(config.get("gateway_url") or ""),
        str(config.get("api_key") or ""),
        str(config.get("email") or ""),
        str(_aimail_dir()),
        _outbound_binding_dir(config),
        bool(config),
        bool(config.get("api_key")),
        str(config.get("email") or ""),
        str(config.get("domain") or ""),
        persona or "",
        bool(persona and persona in list_personas()),
        _agent_identity(),
        message_id or "",
        json.dumps(to),
        json.dumps(cc),
        subject or "",
        body or "",
        json.dumps([str(a) for a in (attachments or [])]),
        json.dumps([str(root) for root in _workspace_roots()]),
        str(Path.cwd()),
        bool(config.get("save_raw_snapshots", True)),
        datetime.now().isoformat(),
        int(float(getattr(config, "timeout", 30) or 30) * 1000),
        int(datetime.now(tz=timezone.utc).timestamp()),
    ))
    line = out.pop("log_line", "")
    if line:
        _append_aimail_line(line)
    errors = out.pop("attachment_errors", []) or []
    if out.get("success") and errors:
        out["note"] = (f"Sent, but {len(errors)} attachment(s) had issues: "
                       f"{'; '.join(str(e) for e in errors[:3])}")
    return out


def _outbound_binding_dir(config: dict) -> str:
    """The directory that owns this binding (`…/systems/<sid>/<addr>`).

    The outbound alias lives next to the binding, not under `mail/`: an inbound reply resolves it
    there, so this is the one place the two sides must agree on.
    """
    from ..com import outbound as _outbound
    return _outbound.binding_dir(config) or str(_aimail_dir().parent)


def _append_aimail_line(line: str) -> None:
    """Append one rendered `agentmail.log` entry (the kernel decides what it says)."""
    from ..com import aimail_base as _abm
    try:
        _abm.append_private(_abm.aimail_log_path(_resolve_agent_email()), line + "\n")
    except Exception:
        logger.debug("Failed to write aimail log")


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
        from ..com import aimail_base as _abm
        p = _local_meta_path(mid)
        _abm.atomic_write_private(p, json.dumps(payload, ensure_ascii=False, indent=2))
    except Exception as e:
        logger.warning("Failed to save local meta for %s: %s", mid, e)


def _read_local_meta(message_id: str) -> Optional[dict]:
    try:
        return json.loads(_local_meta_path(message_id).read_text(encoding="utf-8"))
    except Exception:
        return None






def _workspace_roots() -> list[Path]:
    """Return the directories to search for bare-filename attachments."""
    roots: list[Path] = [Path.cwd()]

    # Profile directory (agent's working sandbox)
    from ..com import aimail_base as _abm
    _resolver = _abm._PROFILE_DIR_RESOLVER
    profile_dir = _resolver() if _resolver else ""
    if profile_dir:
        roots.append(Path(profile_dir))

    # Home — broad but last-resort; walk depth limited in practice
    home = Path.home()
    if home.is_dir():
        roots.append(home)

    return roots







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
    from ..com import aimail_base as _abm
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
    aimail_home() is env AIMAIL_HOME or ~/.aimail — the env variable moves the whole tree
    (mirrors TS agentMailDir()).
    """
    from ..com import aimail_base as _abm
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
    from ..com import aimail_base as _abm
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
    """Called by the host's inbound chain when an inbound email arrives (the kernel
    has already preprocessed it).

    Optionally (save_raw_snapshots=true): saves the AGENT-VISIBLE JSON snapshot
    (AFTER preprocessing) to raw_email/{agent_addr}/{yyyymm}/.

    IMPORTANT: preprocessed_payload must be the kernel's agent-visible JSON
    (sender/recipients/my_aimail_addr/direct_message fields), not the gateway RAW payload.
    """
    if not message_id or not message_id.strip():
        return None
    mid = message_id.strip()

    # ── Always-write local meta (reply chain dependency, not controlled by snapshot switch) ──
    _save_local_meta(mid, references, my_aimail_addr, direction="inbound")

    # Agent-visible snapshot: default ON (2026-10-02 D1) — same rule as the outbound
    # side and the same default in the TS SDK and the host adapters ("default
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
                "store_inbound_message received the gateway RAW payload instead of the kernel's agent-visible JSON. "
                "Preprocess it in the kernel first. Snapshot may contain wrong format."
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
            from ..com import aimail_base as _abm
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
