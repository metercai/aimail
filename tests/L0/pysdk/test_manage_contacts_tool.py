"""manage_contacts tool — the whitelist, after the semantics moved to `aimail-tools::contacts`.

The tool is the one place a user sees "the agent cannot edit a whitelist itself": `add` is a mail to
the manager carrying the exact command the gateway's handler parses. Both halves — the refusal
wording and the approval body — are the kernel's now, so these tests split the same way as the
`role_calibrator` ones: the kernel's own tests pin the bodies and the envelopes, and here we check
the order (refuse before calling) plus what the adapter hands over.
"""
from aimail.com import aimail_base as ab
from aimail.tools import aimail_tools as T


def test_an_unconfigured_profile_is_refused_by_the_kernel_without_a_request():
    """`configured=false` short-circuits inside the crate: no socket, shipped wording."""
    import json
    res = json.loads(T._ffi.tool_manage_contacts(
        "", "", "", "check", "a@b.c", "all", "", False, 5000))
    assert res == {"success": False, "error": "aimail not configured for this profile"}


def test_the_argument_each_action_needs_is_named(monkeypatch, tmp_path):
    import json
    monkeypatch.setenv("AIMAIL_HOME", str(tmp_path))
    cfg = {"email": "me@token.tm", "gateway_url": "http://127.0.0.1:9", "did_mail": "did:key:test"}
    monkeypatch.setattr(ab, "_CONFIG_LOADER", lambda: cfg)
    for action in ("check", "add", "remove", "update"):
        res = T.manage_contacts(action=action)
        assert res == {"success": False, "error": f"address is required for {action}"}


def test_adding_without_a_manager_is_refused_not_guessed(monkeypatch, tmp_path):
    monkeypatch.setenv("AIMAIL_HOME", str(tmp_path))
    cfg = {"email": "me@token.tm", "gateway_url": "http://127.0.0.1:9", "did_mail": "did:key:test"}
    monkeypatch.setattr(ab, "_CONFIG_LOADER", lambda: cfg)
    res = T.manage_contacts(action="add", address="bob@example.com")
    assert res["success"] is False
    assert res["error"] == "No manager_address configured — cannot send approval request"


def test_the_adapter_hands_the_profile_and_the_arguments_over(monkeypatch, tmp_path):
    """The adapter's half: config → kernel arguments, kernel JSON → dict."""
    monkeypatch.setenv("AIMAIL_HOME", str(tmp_path))
    cfg = {
        "email": "me@token.tm",
        "gateway_url": "http://127.0.0.1:9",
        "did_mail": "did:key:test",
        "manager_address": "mgr@corp.com",
    }
    monkeypatch.setattr(ab, "_CONFIG_LOADER", lambda: cfg)
    seen = []

    def fake(*args):
        seen.append(args)
        return '{"success": true, "in_contacts": false, "direction": "to", "address": "a@b.c"}'

    monkeypatch.setattr(T._ffi, "tool_manage_contacts", fake)
    res = T.manage_contacts(action="check", address="a@b.c", direction="to")
    assert res["success"] is True and res["in_contacts"] is False
    assert seen[0] == (
        "http://127.0.0.1:9", "me@token.tm", "mgr@corp.com",
        "check", "a@b.c", "to", "", True, 30000,
    )


def test_the_description_rides_into_the_approval_request(monkeypatch, tmp_path):
    monkeypatch.setenv("AIMAIL_HOME", str(tmp_path))
    cfg = {"email": "me@token.tm", "gateway_url": "http://127.0.0.1:9", "did_mail": "did:key:test",
           "manager_address": "mgr@corp.com"}
    monkeypatch.setattr(ab, "_CONFIG_LOADER", lambda: cfg)
    seen = []
    monkeypatch.setattr(T._ffi, "tool_manage_contacts",
                        lambda *args: seen.append(args) or '{"success": true}')
    T.manage_contacts(action="add", address="bob@example.com", description="works with us")
    assert seen[0][6] == "works with us"


def test_the_whitelist_client_methods_are_gone():
    """The three `_GatewayClient` methods the tool used are the kernel's query strings now."""
    client = T._GatewayClient("http://127.0.0.1:9", identity="me@token.tm")
    for name in ("check_whitelist_value", "update_whitelist_by_value", "delete_whitelist_by_value"):
        assert not hasattr(client, name), f"{name} came back — the plan is in aimail-tools::contacts"
