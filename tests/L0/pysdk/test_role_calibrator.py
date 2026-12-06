"""role_calibrator tool — identity-calibration welcome trigger (agent scope).

Contract (C2): the tool triggers the system welcome mail for the caller's OWN
address via the unified POST /api/v1/system/welcome endpoint (agent branch —
`to` derived from the key, body `to` ignored). One gateway call, no local
state. Requires activation first (agent-scope binding present).
"""
from aimail.tools import aimail_agent as A
from aimail.com import aimail_base as ab
from aimail.tools import aimail_mcp_server as m
from aimail.tools import aimail_tools as T


def test_role_calibrator_registered_in_agent_toolset():
    names = [t["name"] for t in A.agent_toolset()]
    assert "role_calibrator" in names


def test_role_calibrator_in_mcp_tool_surface():
    names = {str(t.get("name") or "") for t in m.TOOLS}
    assert "role_calibrator" in names


def test_role_calibrator_requires_activation(monkeypatch, tmp_path):
    """No profile ⇒ the kernel's refusal, before any request (real addon, no network)."""
    monkeypatch.setenv("AIMAIL_HOME", str(tmp_path))
    monkeypatch.setattr(ab, "_CONFIG_LOADER", lambda: None)
    res = T.role_calibrator()
    assert res == {"success": False, "error": "not activated"}


def test_role_calibrator_hands_the_profile_to_the_kernel(monkeypatch, tmp_path):
    """The adapter's half: which config fields reach the kernel, and the envelope it returns.

    The welcome request itself (path, body, signing) is the kernel's now — `aimail-tools::calibrator`
    pins the path and body, `aimail-transport::signed_headers_for` pins the signature. Patching the
    FFI here keeps this test on the one thing the adapter still decides.
    """
    cfg = {
        "email": "agent1@token.tm",
        "system_id": "sys1",
        "gateway_url": "http://127.0.0.1:9",
        "api_key": "deadbeef",
        "workspace_path": "/work/ws",
    }
    monkeypatch.setenv("AIMAIL_HOME", str(tmp_path))
    monkeypatch.setattr(ab, "_CONFIG_LOADER", lambda: cfg)
    seen = []

    def fake(base_url, api_key, identity, anchor, configured, timeout_ms):
        seen.append((base_url, api_key, identity, anchor, configured, timeout_ms))
        return '{"success": true, "email_id": "e-1", "message_id": "<m1@token.tm>", "cc": ["mgr@corp.com"]}'

    monkeypatch.setattr(T._ffi, "tool_role_calibrator", fake)
    res = T.role_calibrator()
    assert res["success"] is True and res["email_id"] == "e-1"
    assert res["cc"] == ["mgr@corp.com"]
    base_url, api_key, identity, anchor, configured, timeout_ms = seen[0]
    assert (base_url, api_key, identity) == ("http://127.0.0.1:9", "deadbeef", "agent1@token.tm")
    assert anchor == "/work/ws", "the anchor rides on the request that signs it"
    assert configured is True, "the kernel decides whether a profile may call at all"
    assert timeout_ms == 30_000


def test_role_calibrator_gateway_error_is_reported(monkeypatch, tmp_path):
    """A 4xx from the gateway reaches the caller as the tool's failure envelope."""
    cfg = {
        "email": "agent1@token.tm",
        "system_id": "sys1",
        "gateway_url": "http://127.0.0.1:9",
        "api_key": "deadbeef",
    }
    monkeypatch.setenv("AIMAIL_HOME", str(tmp_path))
    monkeypatch.setattr(ab, "_CONFIG_LOADER", lambda: cfg)
    monkeypatch.setattr(
        T._ffi, "tool_role_calibrator",
        lambda *a, **k: '{"success": false, "error": "Agent key has no bound address"}')
    res = T.role_calibrator()
    assert res["success"] is False
    assert "Agent key has no bound address" in res["error"]
