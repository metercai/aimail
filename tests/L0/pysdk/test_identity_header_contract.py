"""X-Api-Identity header contract — every signed (non-empty-key) gateway client
must name its identity (D1, gateway >= 1.0.1 strict mode returns
401 identity_required on empty identity).

Two invariants are pinned here:

1. Client-level: a signed key WITH identity puts X-Api-Identity on the
   request; a signed key without identity is NOT refused client-side —
   the request still goes out (header omitted) and the gateway decides.
   Since the empty-identity full-table-scan fallback was removed for
   security, the gateway now ALWAYS answers empty identity with
   401 identity_required (there is no degraded mode).
2. Construction-level: every agent-scope call site passes identity=email,
   every system-scope (admin_key) call site passes identity=system_id —
   the L3 hermes S1-11/12/13/14/19 failure class (agent replies went out
   unsigned-identity and were 401'd by the gateway).

Public-endpoint call sites (activate-address / activate-address-code) carry
an EMPTY key and are intentionally excluded: no key => no signature => D1
does not apply.
"""
import re
import sys
import json
from pathlib import Path

# ── Self-contained environment isolation (owner rule: never depend on a
# preinstalled environment). An earlier test file in the same pytest run may
# have loaded the INSTALLED `agent-aimail` wheel, whose __init__ inserts
# site-packages/aimail at sys.path[0] and caches its flat modules in
# sys.modules — silently shadowing this repo's pysdk/aimail/. That is exactly the
# "depend on a preinstalled environment" trap the D1 bug came from. So before
# importing any core module: drop cached site-packages copies and force the
# repo dirs ahead of the installed package. (Repo dirs at index 0 is also what
# tests/L0/pysdk/aimail/conftest.py does for a fresh run.)
_REPO = Path(__file__).resolve().parents[3]
_REPO_DIRS = [
    str(_REPO / "pysdk/aimail"),
    str(_REPO / "pysdk/aimail" / "hermes"),
    str(_REPO / "pysdk/aimail" / "deer-flow"),
]
_SP_MARK = "/site-packages/aimail"
for _name in ("aimail_base", "aimail_tools", "aimail_board", "sdk_ops",
              "aimail_agent", "aimail_contract", "gateway_api",
              "aimail_deerflow", "install", "_resources_release"):
    _mod = sys.modules.get(_name)
    if _mod is not None and _SP_MARK in str(getattr(_mod, "__file__", "")):
        del sys.modules[_name]
for _p in [p for p in sys.path if _SP_MARK in p]:
    sys.path.remove(_p)
    sys.path.append(_p)
for _p in reversed(_REPO_DIRS):
    if _p in sys.path:
        sys.path.remove(_p)
    sys.path.insert(0, _p)

from aimail.com import aimail_base as ab
from aimail.tools import aimail_board as B
from aimail.tools import aimail_tools as T


REPO = _REPO
HERMES_PLUGIN = REPO / "pysdk/aimail" / "hermes_plugin"  # v1 adapter (pysdk/aimail/hermes/) retired 2026-11-25

# Guard: this test must exercise the REPO sources, not a pip-installed
# agent-aimail wheel. Fail loudly instead of silently testing old code.
for _m in (ab, B, T):
    assert str(_m.__file__).startswith(str(REPO)), (
        f"{_m.__name__} resolved to {_m.__file__} — the installed agent-aimail "
        f"package is shadowing the repo sources; this test must run against "
        f"{REPO}/pysdk"
    )
# NOTE: we intentionally do NOT `import hermes.aimail_hermes` here. That module
# does `from aimail import hosts` at import time, which loads the installed
# `agent-aimail` package; its __init__ re-inserts site-packages/aimail ahead
# of the repo dirs (see bootstrap above). The two hermes invariants below are
# therefore pinned by reading the source text instead of importing the module,
# so this test is deterministic whether or not a wheel is installed.


def _agent_cfg(tmp_path, email="hermess1@a1.local", sid=""):
    """Shape of the L3 hermes probe config: DID-bound, no API key."""
    return {
        "email": email,
        "system_id": sid,
        "gateway_url": "http://127.0.0.1:9",
        "did_mail": "did:key:test",
        "domain": "a1.local",
    }


# ── 1. Client-level: header emission + no client-side gate ──────────────────


def test_signed_key_without_identity_is_not_gated_client_side(monkeypatch):
    """A signed key with empty identity is NOT refused client-side.

    The request must proceed to urlopen (transport failure on a dead port =>
    status 0 error dict), never a client-side identity_required refusal —
    the gateway decides (empty identity is always 401 identity_required
    server-side since the full-table-scan fallback was removed).
    """
    c = T._GatewayClient("http://127.0.0.1:9", identity="")
    res = c._request("POST", "/api/v1/send", body={"to": []})
    assert res["status"] == 0
    assert "identity_required" not in str(res.get("error", ""))


def test_unsigned_empty_key_is_not_gated_client_side():
    """Empty key (public activation endpoints) must NOT be refused client-side."""
    c = T._GatewayClient("http://127.0.0.1:9", identity="")
    # Nothing may refuse it client-side: _request proceeds to urlopen (which
    # fails with connection refused -> status 0 error dict, NOT a refusal).
    res = c._request("GET", "/api/v1/activate-address")
    assert "identity_required" not in str(res.get("error", ""))


def test_did_headers_are_put_on_the_wire_when_set(monkeypatch):
    """The adapter hands the kernel's DID headers to the transport; no identity => no headers."""
    captured = {}

    def _fake_request(base_url, method, path, body=None, headers_json="{}", timeout_ms=0):
        captured["headers"] = json.loads(headers_json)
        captured["path"] = path
        return '{"status": 200, "ok": true}'

    monkeypatch.setattr(T._ffi, "http_request", _fake_request)
    monkeypatch.setattr(
        T._ffi,
        "signed_headers_json",
        lambda identity, anchor, method, path, data, extra: json.dumps({
            "X-Aimail-Did": identity,
            "X-Aimail-Signature": "sig",
        }),
    )
    c = T._GatewayClient("http://127.0.0.1:9", identity="agent@x.com")
    res = c._request("POST", "/api/v1/send", body={"to": []})
    low = {k.lower(): v for k, v in captured["headers"].items()}
    assert low.get("x-aimail-did") == "agent@x.com"
    assert low.get("x-aimail-signature") == "sig"
    assert captured["path"] == "/api/v1/send"
    assert res == {"status": 200, "ok": True}


def test_no_identity_emits_no_signature_headers():
    c = T._GatewayClient("http://127.0.0.1:9", identity="")
    assert c.identity == ""
    assert c.extra_headers == {}


# ── 2. Agent-scope call sites must pass identity=email ───────────────────────


def test_role_calibrator_passes_identity_email(monkeypatch, tmp_path):
    """The identity rides on the welcome request (the L3 S1-11 fix)."""
    cfg = _agent_cfg(tmp_path)
    monkeypatch.setenv("AIMAIL_HOME", str(tmp_path))
    monkeypatch.setattr(T, "_load_profile_config", lambda: cfg)
    seen = {}
    monkeypatch.setattr(
        T._ffi, "tool_role_calibrator",
        lambda base_url, identity, anchor, configured, timeout_ms: (
            seen.update(identity=identity)
            or '{"success": true, "email_id": "e-1", "message_id": "<m1@a1.local>", "cc": []}'))
    res = T.role_calibrator()
    assert res["success"] is True
    assert seen["identity"] == cfg["email"]


def test_mcp_send_mail_forwards_security_level(monkeypatch):
    """The MCP surface is a second entry to the same tool; it must not drop security_level."""
    from aimail.tools import aimail_mcp_server as mcp

    seen = {}

    def fake(**kwargs):
        seen.update(kwargs)
        return {"success": True, "message_id": "<m-mcp@a1.local>"}

    monkeypatch.setattr(mcp._tools, "send_mail", fake)
    out = mcp.tool_send_mail({"to": "bob@a1.local", "subject": "hi", "body": "there",
                              "security_level": "secret"})
    assert out.get("ok") is True, out
    assert seen["security_level"] == "secret"


def test_send_mail_passes_identity_email(monkeypatch, tmp_path):
    """The address-scoped identity still rides on the send — now as an FFI argument.

    The tool itself is `aimail_tools::send`'s; what is left to check here is that the adapter hands
    the profile's address over as the identity (the L3 S1-12/13/14/19 fix) and that the kernel's
    answer is the tool result.
    """
    cfg = _agent_cfg(tmp_path)
    monkeypatch.setenv("AIMAIL_HOME", str(tmp_path))
    monkeypatch.setattr(T, "_load_profile_config", lambda: cfg)
    seen = []

    def fake(*args):
        seen.append(args)
        return json.dumps({
            "success": True, "email_id": "e-2", "message_id": "<m2@a1.local>",
            "sender": cfg["email"], "thread_bootstrapped": True, "log_line": "",
        })

    monkeypatch.setattr(T._ffi, "tool_send_mail", fake)
    res = T.send_mail(to="bob@a1.local", subject="hi", body="there", security_level="restricted")
    assert res["success"] is True
    assert res["thread_bootstrapped"] is True
    args = seen[0]
    assert args[0] == cfg["gateway_url"]
    assert args[1] == cfg["email"], "the address-scoped identity"
    assert args[4] is True, "configured is the kernel's to judge"
    assert args[5] == cfg["email"]
    assert args[13] == "hi" and args[14] == "there"
    assert args[-1] == "restricted", "the per-message security level reaches the kernel"


# ── 3. System-scope call sites must pass identity=system_id ──────────────────


def test_board_client_agent_key_passes_identity_email(monkeypatch, tmp_path):
    calls = []

    class _FakeClient:
        def __init__(self, url, *a, **kw):
            calls.append((url, kw))

    monkeypatch.setattr(B, "_GatewayClient", _FakeClient)
    board_id = "a" * 20
    cfg = {"email": "agent1@a1.local", "did_mail": "did:key:test"}
    B._board_client(board_id, cfg)
    url, kw = calls[0]
    assert kw.get("identity") == cfg["email"]
    # token channel has no API key fallback
    monkeypatch.setattr(B, "_get_board_token", lambda bid: "tok")
    calls.clear()
    B._board_client(board_id, cfg)
    assert calls[0][1] == {}


# ── 4. Hermes v2 plugin: identity invariants ─────────────────────────────────
#
# The v1 adapter (`pysdk/aimail/hermes/aimail_hermes.py`) was retired 2026-11-25, so its source-level pins
# are gone with it. What must still hold: the v2 plugin never re-implements the gateway client and
# never registers a webhook endpoint of its own (endpoint scope is gated by
# tests/L0/contract/check-legacy-push-scope.py; delivery behaviour by tests/L0/pysdk/aimail/test_hermes_plugin.py).


def test_hermes_v2_plugin_reuses_the_shared_gateway_client():
    plugin = HERMES_PLUGIN
    offenders = []
    for path in sorted(plugin.rglob("*.py")):
        text = path.read_text(encoding="utf-8")
        if "class _GatewayClient" in text or "class GatewayClient" in text:
            offenders.append(path.name)
        if "register_webhook" in text or "webhook_url =" in text:
            offenders.append(f"{path.name} (webhook endpoint)")
    assert not offenders, f"v2 hermes plugin re-implements transport/webhook: {offenders}"
