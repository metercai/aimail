# -*- coding: utf-8 -*-
"""H-08 / H-05 Python regressions: per-call identity, path containment, workspace roots.

These pin the Python side of the audit:

* every host adapter resolves the binding per call (Hermes per-turn resolver, DeerFlow
  ToolContext.thread_id, MCP connection env) and pins it with ``config_scope``; no mapping
  fails closed;
* activation no longer rewrites the process-wide loader/env, and never replaces the
  per-turn resolver;
* system_id/email/host_did are validated before they become path components;
* attachment workspace roots never include ``$HOME`` or ``AIMAIL_HOME``.
"""
from __future__ import annotations

import asyncio
import json
import os
from pathlib import Path
from types import SimpleNamespace

import pytest

from aimail.com import aimail_base as base
from aimail.com.aimail_contract import BINDING_FILE, POINTER_FILE
from aimail.tools import aimail_tools as tools
from aimail.tools import aimail_mcp_server as mcp


@pytest.fixture(autouse=True)
def _isolate_process_identity(monkeypatch):
    """Snapshot every process-global identity seam these tests touch."""
    saved = (base._ACTIVE_AGENT_CONFIG, base._CONFIG_LOADER, base._CONFIG_RESOLVER,
             base._BINDING_CONTEXT_PROVIDER, list(base._BINDING_HOOKS))
    saved_env = {k: v for k, v in os.environ.items() if k.startswith("AIMAIL_")}
    base._ACTIVE_AGENT_CONFIG = None
    base._CONFIG_LOADER = None
    base._CONFIG_RESOLVER = None
    base._BINDING_CONTEXT_PROVIDER = None
    base._BINDING_HOOKS[:] = []
    for key in ("AIMAIL_AGENT_EMAIL", "AIMAIL_AGENT_ID", "AIMAIL_SYSTEM_ID"):
        monkeypatch.delenv(key, raising=False)
    yield
    (base._ACTIVE_AGENT_CONFIG, base._CONFIG_LOADER, base._CONFIG_RESOLVER,
     base._BINDING_CONTEXT_PROVIDER, hooks) = saved
    base._BINDING_HOOKS[:] = hooks
    for k in [k for k in os.environ if k.startswith("AIMAIL_")]:
        os.environ.pop(k, None)
    os.environ.update(saved_env)


@pytest.fixture()
def home(tmp_path, monkeypatch):
    aimail = tmp_path / "aimail"
    monkeypatch.setenv("AIMAIL_HOME", str(aimail))
    monkeypatch.setenv("HOME", str(tmp_path / "userhome"))
    (tmp_path / "userhome").mkdir()
    return aimail


def _binding(root: Path, system_id: str, email: str, **extra) -> dict:
    cfg = {"email": email, "gateway_url": "http://gw", "system_id": system_id,
           "domain": email.rsplit("@", 1)[-1], "api_key": "k"}
    agent_id = extra.pop("agent_id", email.split("@")[0])
    cfg.update(extra)
    base.save_agent_config(agent_id, cfg, system_id)
    return cfg


# ── H-05: validated identities and AIMAIL_HOME containment ────────────────────


@pytest.mark.parametrize("bad", ["../escape", "..", ".", "/tmp/evil", "a/b", "a\\b", "x\n"])
def test_system_id_paths_reject_traversal(home, tmp_path, bad):
    from aimail.tools.aimail_tools import _GatewayClient

    with pytest.raises(ValueError):
        base._aimail_system_dir(bad)
    with pytest.raises(ValueError):
        base._gateway_config_path(bad)
    with pytest.raises(ValueError):
        base._aimail_gateway_config_path(bad)
    with pytest.raises(ValueError):
        base._write_pointer(tmp_path / "profile" / POINTER_FILE, bad, "a@test.local")
    with pytest.raises(ValueError):
        base.save_agent_config("a", {"email": "a@test.local"}, bad)
    # Read helpers fail closed instead of raising.
    assert base._load_agent_config("a", bad) is None
    assert base.iter_agentmail_configs(bad) == []
    assert base._scan_systems_for_agent("a", bad) is None

    # The activation response is remote input: an unsafe system_id must not reach path code.
    def fake_bind(*_a):
        return json.dumps({"success": True, "system_id": bad,
                           "email_address": "a@test.local", "binding_path": ""})

    monkeypatch = pytest.MonkeyPatch()
    try:
        monkeypatch.setattr(tools._ffi, "bind_address", fake_bind)
        client = _GatewayClient("http://gw")
        res = client.activate_address_code_persist(
            "code", "a@test.local", profile_dir=str(tmp_path / "profile"),
            host_did="z6MkfEZ8BR24TVmqYmjUoj2vMz7LHNPTdmhYMXfnrGjUdbj1",
            host_id="host_0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef")
        assert res.get("success") is False, res
    finally:
        monkeypatch.undo()
    assert not (tmp_path / "escape").exists()


@pytest.mark.parametrize("bad", ["..", "../x@test.local", "a@../evil", "a@b/c",
                                 "a@b..c", ".a@test.local", "a.@test.local", "a@b."])
def test_invalid_email_never_becomes_a_path_component(home, tmp_path, bad):
    with pytest.raises(ValueError):
        base._write_pointer(tmp_path / "profile" / POINTER_FILE, "system-1", bad)
    with pytest.raises(ValueError):
        base.save_agent_config("a", {"email": bad}, "system-1")
    # The live config is also the only source for _aimail_dir(); a bad address fails closed.
    with base.config_scope({"email": bad, "system_id": "system-1"}):
        with pytest.raises((ValueError, RuntimeError)):
            tools._aimail_dir()
    assert base.find_binding_by_email(bad)["active"] is None


def test_pointer_with_traversal_system_id_cannot_locate_gateway_config(home, tmp_path, monkeypatch):
    profile = tmp_path / "profile"
    profile.mkdir()
    (profile / POINTER_FILE).write_text(json.dumps(
        {"system_id": "../escape", "email": "a@test.local"}), encoding="utf-8")
    monkeypatch.setattr(base, "_PROFILE_DIR_RESOLVER", lambda: str(profile))
    monkeypatch.delenv("AIMAIL_GATEWAY_URL", raising=False)
    assert base._load_gateway_config() is None


def test_message_id_dot_components_cannot_escape_the_shard_dir(home):
    with base.config_scope({"email": "a@test.local", "system_id": "system-1"}):
        assert tools._sanitize_message_id("..") == "unnamed"
        assert tools._sanitize_message_id("...") == "unnamed"
        assert tools._sanitize_message_id(".") == "unnamed"
        assert tools._sanitize_message_id("") == ""
        assert tools._sanitize_message_id("  <a/b@c>  ") == "a_b_c"
        leaf = tools._aimail_dir().resolve(strict=False)
        for bad in ("..", ".", "..."):
            meta = tools._local_meta_path(bad).resolve(strict=False)
            assert leaf in meta.parents, (bad, meta)
        # A malicious system_id in the active config never escapes AIMAIL_HOME either.
        with base.config_scope({"email": "a@test.local", "system_id": "../escape"}):
            with pytest.raises(ValueError):
                tools._aimail_dir()


def test_kernel_identifier_rules_are_the_single_source(home):
    """The Python wrappers are the kernel's predicates, not a second regex copy (H-05)."""
    assert base._is_safe_system_id("a..b") is False
    assert base._is_safe_system_id("a" * 128) is True
    assert base._is_safe_system_id("a" * 129) is False
    assert base._is_safe_system_id(" system-1") is False
    # The TS canonical address rule allows a leading `_` atom and refuses surrounding whitespace.
    assert base._is_safe_email("_local@example.com") is True
    assert base._is_safe_email(" a@example.com") is False
    assert base._is_safe_email("a" * 64 + "@b.c") is True
    assert base._is_safe_email("a" * 65 + "@b.c") is False
    # host_did now carries the current HostDID; legacy selectors are refused.
    assert base._is_safe_client_ref("z6Mkib6FoZ6kVqneVetYQQ3tzmQM3Q7YuAsyp319hrRNeKSh") is True
    assert base._is_safe_client_ref("z6MktvdKuRtW7PYT2yFaS2bVHt4G2EvuRrwfKr6CvcedZEoA") is True
    assert base._is_safe_client_ref("did:key:z6MktvdKuRtW7PYT2yFaS2bVHt4G2EvuRrwfKr6CvcedZEoA") is True
    assert base._is_safe_client_ref("asid_test_0001") is False
    assert base._is_safe_client_ref("z6MkTestClient") is False
    assert base._is_safe_client_ref("../x") is False
    assert base._is_safe_client_ref("a" * 257) is False
    # Empty / dot-only directory names take the kernel fallback, not a local `_`.
    assert base._clean_agent_dir_name("") == "unnamed"
    assert base._clean_agent_dir_name(".") == "unnamed"
    assert base._clean_agent_dir_name("..") == "unnamed"
    assert base._clean_agent_dir_name("A+B@c") == "A_B_c"


def test_workspace_roots_use_scoped_workspace_and_exclude_home_and_aimail(home, tmp_path,
                                                                         monkeypatch):
    ws = tmp_path / "project"
    ws.mkdir()
    monkeypatch.chdir(ws)
    userhome = (tmp_path / "userhome").resolve()
    aimail_root = home.resolve()

    with base.config_scope({"email": "a@test.local", "system_id": "system-1",
                            "workspace_path": str(ws)}):
        roots = [p.resolve() for p in tools._workspace_roots()]
        assert ws.resolve() in roots
        assert userhome not in roots and aimail_root not in roots

    # Even a config that names $HOME or ~/.aimail as workspace must not turn it into a root.
    with base.config_scope({"email": "a@test.local", "system_id": "system-1",
                            "workspace_path": str(userhome)}):
        roots = [p.resolve() for p in tools._workspace_roots()]
        assert userhome not in roots
    with base.config_scope({"email": "a@test.local", "system_id": "system-1",
                            "workspace_path": str(aimail_root)}):
        roots = [p.resolve() for p in tools._workspace_roots()]
        assert aimail_root not in roots


# ── H-08: Hermes per-turn resolver + tool handler pinning ─────────────────────


class _HermesCtx:
    def __init__(self):
        self.tools = []
        self.platforms = []
        self.unload = []
        self.profile_name = "default"
        self.plugin_id = "aimail"

    def register_tool(self, **kwargs):
        self.tools.append(kwargs)

    def register_platform(self, **kwargs):
        self.platforms.append(kwargs)

    def on_unload(self, cb):
        self.unload.append(cb)

    def get_config(self, key, default=None):
        return default


def test_hermes_resolver_uses_exact_email_and_system_not_sorted_first(home, tmp_path, monkeypatch):
    from aimail.hosts.hermes_plugin import identity as hermes_identity
    from aimail.hosts.hermes_plugin import register as register_hermes

    profile = tmp_path / "profile"
    profile.mkdir()
    monkeypatch.setenv("HERMES_PROFILE_DIR", str(profile))
    monkeypatch.setenv("AIMAIL_MACHINE_HOME", str(tmp_path / "machine"))
    # Same agent_id and same system: only the email distinguishes the mailbox.
    _binding(home, "shared_addr_a", "first@test.local", agent_id="default")
    _binding(home, "shared_addr_a", "target@test.local", agent_id="default")
    base._write_pointer(profile / POINTER_FILE, "shared_addr_a", "target@test.local")

    ctx = _HermesCtx()
    register_hermes(ctx)
    resolver = base.get_config_resolver()
    assert resolver is not None
    cfg = resolver()
    assert cfg is not None and cfg["email"] == "target@test.local", cfg

    # The tool handler pins that config for the call.
    seen = {}

    def fake_send_mail(**kwargs):
        seen["cfg"] = base._load_profile_config()
        seen["scope"] = base._CONFIG_SCOPE.get()
        return {"success": True}

    monkeypatch.setattr(tools, "send_mail", fake_send_mail)
    handler = {t["name"]: t["handler"] for t in ctx.tools}["send_mail"]
    out = json.loads(handler({"to": "x@y", "subject": "s", "body": "b"}))
    assert out.get("success") is True, out
    assert seen["cfg"]["email"] == "target@test.local"
    assert seen["scope"]["email"] == "target@test.local"

    # No resolver ⇒ no identity ⇒ fail closed, the tool body is not invoked.
    base.set_config_resolver(None)
    seen.clear()
    out = json.loads(handler({"to": "x@y", "subject": "s", "body": "b"}))
    assert out.get("ok") is False and not seen

    # A stale pointer must not fall through to the sorted first binding.
    base._write_pointer(profile / POINTER_FILE, "shared_addr_a", "missing@test.local")
    assert hermes_identity.config_for_email_and_system(
        "missing@test.local", "shared_addr_a") is None


def test_activation_does_not_override_resolver_or_installed_loader(home):
    calls = []

    def resolver():
        return {"email": "resolved@test.local", "system_id": "shared_addr_a"}

    base.set_config_resolver(resolver)
    before_loader = base._CONFIG_LOADER
    base.on_binding_added({"email": "activated@test.local", "system_id": "shared_addr_a"})
    assert base.get_config_resolver() is resolver
    assert base._CONFIG_LOADER is before_loader
    assert (base._load_profile_config() or {}).get("email") == "resolved@test.local"
    assert calls == []
    assert "AIMAIL_AGENT_EMAIL" not in os.environ


# ── H-08: DeerFlow thread identity ────────────────────────────────────────────


def test_deerflow_thread_identity_is_per_thread_and_fails_closed(home, tmp_path,
                                                                  monkeypatch):
    from aimail.hosts.deerflow_plugin import identity as df_identity
    from aimail.hosts.deerflow_plugin import runtime as df_runtime
    from aimail.hosts.deerflow_plugin import tools as df_tools
    from aimail.com import host_identity as _asid

    _asid.initialize_host_identity(str(tmp_path))
    df_identity.reset_threads_for_tests()
    cfg_a = {"email": "a@test.local", "system_id": "sys-a", "gateway_url": "http://gw"}
    cfg_b = {"email": "b@test.local", "system_id": "sys-b", "gateway_url": "http://gw"}
    df_identity.remember_thread("thread-a", cfg_a, "a@test.local")
    df_identity.remember_thread("thread-b", cfg_b, "b@test.local")

    seen = []

    def fake_send_mail(**kwargs):
        seen.append((base._load_profile_config() or {}).get("email"))
        return {"success": True}

    monkeypatch.setattr(tools, "send_mail", fake_send_mail)
    handler = mcp.HANDLERS["send_mail"]

    def call(thread_id):
        ctx = SimpleNamespace(thread_id=thread_id) if thread_id is not None else None
        return asyncio.run(df_tools._invoke(
            handler, {"to": "x@y", "subject": "s", "body": "b"}, ctx, "send_mail"))

    assert call("thread-a")["success"] is True
    assert call("thread-b")["success"] is True
    assert seen == ["a@test.local", "b@test.local"]
    seen.clear()
    assert call(None).get("ok") is False
    assert call("unknown-thread").get("ok") is False
    assert seen == []

    # runtime.deliver records thread_id → binding so later tool calls on that thread find it.
    def fake_post(url, payload, headers=None, timeout=60.0):
        if url.endswith("/api/threads"):
            return 200, {"thread_id": payload["thread_id"]}
        return 200, {"run_id": "run-1", "status": "pending"}

    monkeypatch.setattr(df_runtime, "_post", fake_post)
    monkeypatch.setattr(df_runtime, "_get",
                        lambda url, timeout=30.0: (200, {"status": "pending"}))
    rt = df_runtime.DeerFlowRuntime({"api_base": "http://api"}, agent_home=str(tmp_path))
    res = rt.deliver(cfg_a, {"id": 1, "email": "a@test.local", "headers": {},
                             "body": {"message_id": "<m1@x>"}})
    assert res["status"] == "accepted"
    thread_id = res["detail"]
    assert (df_identity.config_for_thread(thread_id) or {}).get("email") == "a@test.local"
    assert call(thread_id)["success"] is True
    assert seen == ["a@test.local"]


# ── H-08: MCP connection identity cannot be switched by the caller ────────────


def _mcp_home(tmp_path, monkeypatch):
    monkeypatch.setenv("AIMAIL_HOME", str(tmp_path / "aimail"))
    monkeypatch.setenv("AIMAIL_AGENT_ID", "agentA")
    monkeypatch.setenv("AIMAIL_SYSTEM_ID", "sys-a")
    home = tmp_path / "aimail"
    _binding(home, "sys-a", "a@test.local", agent_id="agentA")
    _binding(home, "sys-b", "b@test.local", agent_id="agentB")
    return home


def test_mcp_rejects_agentid_override_and_pins_connection_config(tmp_path, monkeypatch):
    _mcp_home(tmp_path, monkeypatch)
    called = []

    def fake_send_mail(**kwargs):
        cfg = base._load_profile_config() or {}
        scope = base._CONFIG_SCOPE.get()
        called.append((cfg.get("email"),
                       (scope or {}).get("email") if isinstance(scope, dict) else None))
        return {"success": True, "message_id": "<m@x>"}

    monkeypatch.setattr(tools, "send_mail", fake_send_mail)
    msgs = [
        {"jsonrpc": "2.0", "id": 1, "method": "tools/call",
         "params": {"name": "send_mail",
                    "arguments": {"agentId": "agentB", "to": "x@y", "subject": "s",
                                  "body": "b"}}},
        {"jsonrpc": "2.0", "id": 2, "method": "tools/call",
         "params": {"name": "send_mail",
                    "arguments": {"to": "x@y", "subject": "s", "body": "b"}}},
    ]
    out = []
    monkeypatch.setattr(mcp, "read_msg", lambda: msgs.pop(0) if msgs else None)
    monkeypatch.setattr(mcp, "write_msg", out.append)
    assert mcp.main() == 0
    assert out[0].get("error", {}).get("code") == -32000
    assert called, "the connection's own identity must still work"
    # The wrapper pins the scoped config; the launch/global config cannot answer for it.
    assert called == [("a@test.local", "a@test.local")]


def test_mcp_agent_ctx_ignores_caller_supplied_id(tmp_path, monkeypatch):
    _mcp_home(tmp_path, monkeypatch)
    assert mcp._agent_ctx("agentB") == "agentA"
    assert base._ACTIVE_AGENT_CONFIG["email"] == "a@test.local"


def test_host_first_bind_uses_binding_context_without_a_binding(home, tmp_path, monkeypatch):
    """H-08's first-bind exception must survive the shared connection-identity wrapper.

    Hermes and DeerFlow register the shared HANDLERS in-process. A brand-new mailbox has no
    binding and no connection config yet; their host runtime installs the binding-context
    provider with the new binding's system/workspace identity. Without this exception the
    wrapper returns "aimail identity unresolved for this connection" and the model cannot
    bind at all (observed by L2 DeerFlow on 2026-12-19).
    """
    workspace = tmp_path / "ws"
    workspace.mkdir()
    base.set_binding_context_provider(lambda: {
        "host_did": "z6MkgCHN1m5D8m9e5LcnDrdMBMNKthqqkS4SNCwci555YZHo",
        "workspace_path": str(workspace),
        "address_model": "multi",
    })
    called = []

    def fake_aimail_address(**kwargs):
        called.append(kwargs)
        return {"success": True, "action": "bind", "email": kwargs.get("email")}

    monkeypatch.setattr(tools, "aimail_address", fake_aimail_address)
    out = mcp.HANDLERS["aimail_address"]({
        "action": "bind", "code": "code-1", "email": "new@test.local",
        "gateway_url": "http://gw",
    })
    assert out.get("success") is True, out
    assert called and called[0]["email"] == "new@test.local"

    # Only the brand-new bind is exempt; an existing-binding lifecycle action must still fail
    # closed when there is no connection/binding config.
    called.clear()
    out = mcp.HANDLERS["aimail_address"]({"action": "pause", "email": "new@test.local"})
    assert out.get("ok") is False and not called


# ── H-03: ServiceConfig carries the attestation trust root; activation pins the env ──


def test_service_config_attestation_trust_root_config_then_env_then_blank(monkeypatch):
    from aimail.tools.aimail_tools import _GatewayClient

    monkeypatch.delenv("AIMAIL_ATTESTATION_TRUST_ROOT", raising=False)
    client = _GatewayClient("http://gw")
    base_cfg = json.loads(client._service_config(30.0, 20, "auto"))
    assert "attestation_trust_root" in base_cfg
    assert base_cfg["attestation_trust_root"] == ""

    monkeypatch.setenv("AIMAIL_ATTESTATION_TRUST_ROOT", "did:key:z6MkEnv")
    with base.config_scope({"email": "a@test.local", "system_id": "system-1"}):
        cfg = json.loads(client._service_config(30.0, 20, "auto"))
    assert cfg["attestation_trust_root"] == "did:key:z6MkEnv"

    with base.config_scope({"email": "a@test.local", "system_id": "system-1",
                            "attestation_trust_root": "did:key:z6MkConfig"}):
        cfg = json.loads(client._service_config(30.0, 20, "auto"))
    assert cfg["attestation_trust_root"] == "did:key:z6MkConfig"
    # ServiceConfig JSON consumers can pin a config without touching the native env.
    assert base.attestation_trust_root({"attestation_trust_root": " did:key:z6MkCfg "}) \
        == "did:key:z6MkCfg"


def test_service_config_json_fallback_carries_attestation_trust_root(monkeypatch):
    from aimail.com import system_pull

    monkeypatch.setenv("AIMAIL_ATTESTATION_TRUST_ROOT", "did:key:z6MkEnv")

    class _PlainClient:
        gateway_url = "http://gw"
        identity = "a@test.local"
        extra_headers = {}
        timeout = 30

    with base.config_scope({"email": "a@test.local", "system_id": "system-1",
                            "attestation_trust_root": "did:key:z6MkCfg"}):
        doc = json.loads(system_pull._service_config_json(
            _PlainClient(), {"interval": 30, "limit": 20, "mode": "auto"}))
        assert doc["attestation_trust_root"] == "did:key:z6MkCfg"
    doc = json.loads(system_pull._service_config_json(
        _PlainClient(), {"interval": 30, "limit": 20, "mode": "auto"}))
    assert doc["attestation_trust_root"] == "did:key:z6MkEnv"
    assert "attestation_trust_root" in doc


def test_activation_and_agent_context_pin_attestation_env(home, monkeypatch):
    monkeypatch.delenv("AIMAIL_ATTESTATION_TRUST_ROOT", raising=False)
    base.on_binding_added({
        "email": "a@test.local", "system_id": "shared_addr_a",
        "attestation_trust_root": "did:key:z6MkActivated",
    })
    assert os.environ.get("AIMAIL_ATTESTATION_TRUST_ROOT") == "did:key:z6MkActivated"

    monkeypatch.delenv("AIMAIL_ATTESTATION_TRUST_ROOT", raising=False)
    _binding(home, "shared_addr_b", "b@test.local", agent_id="agent-b",
             attestation_trust_root="did:key:z6MkBinding")
    base.set_agent_context("agent-b", "shared_addr_b")
    assert os.environ.get("AIMAIL_ATTESTATION_TRUST_ROOT") == "did:key:z6MkBinding"
