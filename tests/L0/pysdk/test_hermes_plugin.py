# -*- coding: utf-8 -*-
"""Hermes plugin under fake-host conditions (contract §9, §14; plan §6).

The real host is not importable in this repo, so these tests reconstruct exactly the
surface the plugin is allowed to touch — `register_platform`, `register_tool`,
`on_unload`, `get_config`, `build_source`, `_mark_connected`, `handle_message` setting
`_gateway_accepted` — and assert the plugin's behaviour through it. That is also how the
ack rule is pinned: a host that does NOT set the flag must never produce an ack.
"""
from _anchor import write_trust_roots_file

from aimail.com.aimail_contract import AGENT_TOOLSET_NAME, BINDING_FILE
import asyncio
import types

import pytest

from aimail.com import aimail_base as base
from aimail.com import host_identity as _asid
from aimail.hosts.hermes_plugin import PLATFORM_NAME, is_connected, register
from aimail.hosts.hermes_plugin import identity as identity_mod
from aimail.hosts.hermes_plugin import tools as tools_mod
from aimail.hosts.hermes_plugin.adapter import build_adapter_class
from aimail.hosts.hermes_plugin.runtime import HermesRuntime, render_inbound
from aimail.com import thread as thread_mod

# ── fakes that mirror the measured host surface ─────────────────────────────────

class FakeMessageEvent:
    def __init__(self, *, text, message_type=None, source=None, internal=False,
                 allow_gateway_control=False, metadata=None, message_id=None):
        self.text = text
        self.source = source
        self.internal = internal
        self.metadata = metadata or {}
        self._gateway_accepted = False


class FakeMessageType:
    TEXT = "text"


class FakeSendResult:
    def __init__(self, ok=True, detail=""):
        self.ok = ok
        self.detail = detail


fake_event_module = types.SimpleNamespace(MessageEvent=FakeMessageEvent,
                                          MessageType=FakeMessageType,
                                          SendResult=FakeSendResult)


class FakeBaseAdapter:
    """The slice of BasePlatformAdapter the plugin uses."""

    def __init__(self, config=None):
        self.config = config
        self.connected = False
        self.handled = []

    def build_source(self, **kwargs):
        return types.SimpleNamespace(**kwargs)

    def _mark_connected(self, *, listener_base=None):
        # Host signature (measured): a keyword-only listener hint, no boolean flag.
        self.connected = True

    def _mark_disconnected(self):
        self.connected = False

    async def handle_message(self, event):          # host: accepted only when routed
        self.handled.append(event)
        if getattr(self, "accept_next", True):
            event._gateway_accepted = True


class FakeCtx:
    def __init__(self):
        self.platforms = []
        self.tools = []
        self.unload = []
        self.config = {}

    def register_platform(self, **kwargs):
        self.platforms.append(kwargs)

    def register_tool(self, **kwargs):
        self.tools.append(kwargs)

    def on_unload(self, cb):
        self.unload.append(cb)

    def get_config(self, key, default=None):
        return self.config.get(key, default)

    @property
    def profile_name(self):
        return "verifier"

    @property
    def plugin_id(self):
        return "aimail"


@pytest.fixture(autouse=True)
def fake_gateway(monkeypatch):
    """Install the host modules the plugin imports lazily (absent in this repo)."""
    import sys

    gateway = types.ModuleType("gateway")
    platforms = types.ModuleType("gateway.platforms")
    base_mod = types.ModuleType("gateway.platforms.base")
    base_mod.BasePlatformAdapter = FakeBaseAdapter
    base_mod.SendResult = FakeSendResult
    event_mod = types.ModuleType("gateway.platforms.event")
    event_mod.MessageEvent = FakeMessageEvent
    event_mod.MessageType = FakeMessageType
    platforms.base = base_mod
    platforms.event = event_mod
    gateway.platforms = platforms
    for name, mod in (("gateway", gateway), ("gateway.platforms", platforms),
                      ("gateway.platforms.base", base_mod),
                      ("gateway.platforms.event", event_mod)):
        monkeypatch.setitem(sys.modules, name, mod)
    yield


@pytest.fixture()
def home(tmp_path, monkeypatch):
    monkeypatch.setenv("AIMAIL_HOME", str(tmp_path / "aimail"))
    monkeypatch.setenv(identity_mod.ENV_PROFILE_HOME[0], str(tmp_path / "profile"))
    (tmp_path / "profile").mkdir()
    monkeypatch.setenv("AIMAIL_MACHINE_HOME", str(tmp_path / "profile"))
    _asid.reset_for_tests()
    _asid.initialize_host_identity(str(tmp_path / "profile"), write_trust_roots_file(tmp_path / "profile"))
    monkeypatch.delenv("AIMAIL_AGENT_SYSTEM_ID", raising=False)
    return tmp_path / "profile"

@pytest.fixture()
def home(tmp_path, monkeypatch):
    monkeypatch.setenv("AIMAIL_HOME", str(tmp_path / "aimail"))
    monkeypatch.setenv(identity_mod.ENV_PROFILE_HOME[0], str(tmp_path / "profile"))
    (tmp_path / "profile").mkdir()
    monkeypatch.setenv("AIMAIL_MACHINE_HOME", str(tmp_path / "profile"))
    _asid.reset_for_tests()
    _asid.initialize_host_identity(str(tmp_path / "profile"), write_trust_roots_file(tmp_path / "profile"))
    monkeypatch.delenv("AIMAIL_AGENT_SYSTEM_ID", raising=False)
    monkeypatch.setattr("gateway.platforms.base", types.SimpleNamespace(), raising=False)
    return tmp_path / "profile"


def _seed_binding(system_id="system-1", email="a@test.local", **over):
    cfg = {"email": email, "gateway_url": "http://gw", "system_id": system_id,
           "api_key": "sk-x", "host_did": identity_mod.host_did()}
    cfg.update(over)
    base.save_agent_config(email.split("@")[0], cfg, system_id)
    return cfg


# ── register(): platform + tools + unload ──────────────────────────────────────

def test_register_wires_platform_tools_and_unload(home):
    ctx = FakeCtx()
    register(ctx)
    assert [p["name"] for p in ctx.platforms] == [PLATFORM_NAME]
    platform = ctx.platforms[0]
    assert platform["trusted_inbound"] is True          # service-type inbound
    assert callable(platform["adapter_factory"])
    assert ctx.tools, "no tools registered"
    assert "aimail_address" in [t["name"] for t in ctx.tools]
    assert all(t["toolset"] == AGENT_TOOLSET_NAME for t in ctx.tools)
    assert ctx.unload, "no unload hook (streams would outlive the plugin)"


def test_tool_adapters_accept_both_host_call_conventions():
    """Hermes calls `handler(args_dict)` POSITIONALLY (measured); keyword calls also work.

    The keyword-only wrapper shipped first raised "takes 0 positional arguments but 1 was
    given" on every real call, so both shapes are pinned here.
    """
    specs = {s["name"]: s for s in tools_mod.tool_specs()}
    assert specs, "no tools projected from the shared spec"
    handler = specs["search_mail"]["handler"]
    # Results must be TEXT: the host rejects a dict with
    # "tool_result_contract / unsupported result type: dict" (also measured).
    for call in (lambda: handler({"query": "probe"}),
                 lambda: handler(query="probe"),
                 lambda: handler(args={"query": "probe"})):
        out = call()
        assert isinstance(out, str) and out.startswith("{"), out[:80]

def test_register_platform_reports_connected_without_waiting_for_a_binding(home):
    """The platform must be up BEFORE activation (the welcome mail has to arrive)."""
    ctx = FakeCtx()
    register(ctx)
    assert is_connected(None, ctx) is True
    _seed_binding(host_did=identity_mod.host_did(ctx))
    assert is_connected(None, ctx) is True

# ── thread identity ────────────────────────────────────────────────────────────

def test_thread_root_follows_references_then_in_reply_to_then_message_id():
    assert thread_mod.thread_root({"references": ["<r1@x>", "<r2@x>"],
                                   "in_reply_to": "<i@x>", "message_id": "<m@x>"}) == "r1@x"
    assert thread_mod.thread_root({"in_reply_to": "<i@x>", "message_id": "<m@x>"}) == "i@x"
    assert thread_mod.thread_root({"message_id": "<m@x>"}) == "m@x"
    assert thread_mod.thread_root({"headers": {}}) == ""


def test_chat_id_is_deterministic_and_session_safe():
    one = thread_mod.chat_id_for("root-1")
    two = thread_mod.chat_id_for("root-1")
    other = thread_mod.chat_id_for("root-2")
    assert one == two and one != other
    assert one.startswith(thread_mod.CHAT_ID_PREFIX)
    assert len(one) <= 32 and all(c.isalnum() or c in ":_-" for c in one)


# ── adapter: no listener, ack comes from the host flag ─────────────────────────

def test_adapter_connects_without_binding_a_port(home):
    Adapter = build_adapter_class(FakeBaseAdapter, event_module=fake_event_module)
    adapter = Adapter(None)
    adapter.runtime = types.SimpleNamespace(reconcile=lambda: [], stop=lambda: None)
    assert asyncio.run(adapter.connect()) is True
    assert adapter.connected is True
    assert not hasattr(adapter, "port"), "the adapter must not own a listener"
    asyncio.run(adapter.disconnect())
    assert adapter.connected is False


def test_adapter_deliver_returns_host_acceptance(home):
    Adapter = build_adapter_class(FakeBaseAdapter, event_module=fake_event_module)
    adapter = Adapter(None)
    assert asyncio.run(adapter.adeliver(text="hello", chat_id="aimail:abc")) is True
    assert adapter.handled[-1].text == "hello"
    assert adapter.handled[-1].metadata == {}


def test_adapter_deliver_reports_refusal_when_host_does_not_accept(home):
    Adapter = build_adapter_class(FakeBaseAdapter, event_module=fake_event_module)
    adapter = Adapter(None)
    adapter.accept_next = False
    assert asyncio.run(adapter.adeliver(text="hello", chat_id="aimail:abc")) is False


# ── runtime: preprocessing, ack, refusal ──────────────────────────────────────

class FakeBridge:
    def __init__(self, accepted=True):
        self.accepted = accepted
        self.calls = []

    def deliver(self, *, text, chat_id, meta=None, user_id=""):
        # user_id carries the MAILBOX ADDRESS: the multiplexed gateway routes an inbound event to a
        # profile by user_id (§ profile_routing), so the bridge must receive it.
        self.calls.append({"text": text, "chat_id": chat_id, "meta": meta or {},
                           "user_id": user_id})
        return self.accepted


def test_runtime_deliver_accepts_and_mentions_the_thread(home):
    bridge = FakeBridge()
    rt = HermesRuntime(bridge, agent_home=str(home))
    payload = {"subject": "Hello", "from": "x@ext", "body": "body text",
               "message_id": "<m1@ext>"}
    result = rt.deliver({"email": "a@test.local", "gateway_url": "http://gw"},
                        {"id": 1, "email": "a@test.local", "headers": {}, "body": payload})
    assert result["status"] == "accepted"
    call = bridge.calls[0]
    assert "Hello" in call["text"] and "body text" in call["text"]
    # hermes is single-address, but an address can move between profiles: the session id carries the
    # profile's anchor so a thread can never be reused across profiles (contract §9.2 I2 / C16).
    # No profile_routes in this fixture ⇒ the mailbox is executed by the default profile, whose
    # workspace is the machine home; the session id is keyed by (root, that anchor).
    assert call["chat_id"] == thread_mod.chat_id_for(
        "m1@ext", thread_mod.anchor_of("a@test.local", identity_mod.profile_home("default")))
    assert call["user_id"] == "a@test.local", "the address must travel as user_id for profile_routes"
    assert call["meta"]["aimail_email"] == "a@test.local"



def test_runtime_keeps_a_reply_to_our_reply_in_the_same_session(home):
    """P4/C8 through the real runtime: the alias decides the session identity.

    Sequence: an external mail opens the thread, we answer (``send_mail`` records the
    alias), the external party answers OUR answer — its ``references[0]`` is our own
    Message-ID, which must still resolve to the session the conversation started in.
    """
    from pathlib import Path

    from aimail.com import outbound

    bridge = FakeBridge()
    rt = HermesRuntime(bridge, agent_home=str(home))
    binding_dir = str(Path(home) / "aimail" / "systems" / "system-1" / "a_test.local")
    cfg = {"email": "a@test.local", "gateway_url": "http://gw", "system_id": "system-1",
           "config_path": str(Path(binding_dir) / BINDING_FILE)}

    first = {"subject": "Question", "from": "ext@outside", "body": "q",
             "message_id": "<a@ext>"}
    rt.deliver(cfg, {"id": 1, "email": "a@test.local", "headers": {}, "body": first})
    root = outbound.resolve_root({"message_id": "a@ext"}, {}, binding_dir)
    assert outbound.record(binding_dir, "<out-1@aimail.test>", root) is True

    back = {"subject": "Re: Question", "from": "ext@outside", "body": "follow-up",
            "message_id": "<b@ext>",
            "references": ["<out-1@aimail.test>", "<a@ext>"]}
    rt.deliver(cfg, {"id": 2, "email": "a@test.local", "headers": {}, "body": back})

    assert len(bridge.calls) == 2
    assert bridge.calls[1]["chat_id"] == bridge.calls[0]["chat_id"]  # same session
    # And without the alias it would NOT have been — the mechanism is what fixes it.
    assert thread_mod.chat_id_for("<out-1@aimail.test>") != bridge.calls[0]["chat_id"]
    assert bridge.calls[1]["meta"]["aimail_thread_root"] == "a@ext"


def test_runtime_opens_a_new_session_for_a_new_thread(home):
    """P4 anti-regression: an unrelated mail must NOT join the earlier session."""
    bridge = FakeBridge()
    rt = HermesRuntime(bridge, agent_home=str(home))
    rt.deliver({}, {"id": 1, "email": "a@test.local", "headers": {},
                    "body": {"subject": "one", "body": "1", "message_id": "<m1@ext>"}})
    rt.deliver({}, {"id": 2, "email": "a@test.local", "headers": {},
                    "body": {"subject": "two", "body": "2", "message_id": "<m2@ext>"}})
    assert len(bridge.calls) == 2
    assert bridge.calls[0]["chat_id"] != bridge.calls[1]["chat_id"]
def test_runtime_raises_when_host_refuses_so_nothing_is_acked(home):
    """A refusal must not return normally: the client acks every normal return."""
    bridge = FakeBridge(accepted=False)
    rt = HermesRuntime(bridge, agent_home=str(home))
    with pytest.raises(RuntimeError):
        rt.deliver({}, {"id": 2, "email": "a@test.local", "headers": {},
                        "body": {"subject": "s", "body": "b", "message_id": "<m2@x>"}})


def test_runtime_reconcile_arms_and_stops(home, monkeypatch):
    bridge = FakeBridge()
    rt = HermesRuntime(bridge, agent_home=str(home))
    armed = []

    def _fake_reconcile(**kwargs):
        armed.append(kwargs["host_did"])
        handle = types.SimpleNamespace(started=True, stop=lambda: armed.append("stopped"))
        return [handle]

    monkeypatch.setattr("aimail.hosts.hermes_plugin.runtime._system_pull.start_reconcile", _fake_reconcile)
    handles = rt.reconcile()
    assert armed[0] == identity_mod.host_did(None, str(home)) and len(handles) == 1
    rt.stop()
    assert "stopped" in armed


def test_runtime_start_keeps_discovering_out_of_process_bindings(home, monkeypatch):
    """The long-lived Hermes host must re-read bindings written by another process.

    The activation tool can run in a short-lived CLI process; its binding-created hook
    cannot reach the resident runtime. The welcome gate waits for a successful pull, so
    the resident runtime must persist a reconcile cadence rather than only react to
    in-process hooks.
    """
    import time

    bridge = FakeBridge()
    calls = []

    def _fake_reconcile(**kwargs):
        calls.append(kwargs["host_did"])
        return []

    monkeypatch.setattr(
        "aimail.hosts.hermes_plugin.runtime._system_pull.start_reconcile",
        _fake_reconcile,
    )
    rt = HermesRuntime(
        bridge, agent_home=str(home), reconcile_interval=0.05
    )
    rt.start()
    try:
        deadline = time.time() + 1.0
        while len(calls) < 2 and time.time() < deadline:
            time.sleep(0.02)
        assert len(calls) >= 2, "resident runtime did not re-reconcile"
    finally:
        rt.stop()
    settled = len(calls)
    time.sleep(0.2)
    assert len(calls) == settled, "reconcile timer kept running after stop()"


def test_render_inbound_marks_external_provenance():
    text = render_inbound({"subject": "s", "from": "x@ext", "body": "b"})
    assert text.startswith("[AIMail inbound]")
    assert "subject: s" in text and "from: x@ext" in text and text.rstrip().endswith("b")


# ── reply: which mailbox a session answers as (multiplex) ──────────────────────

def test_reply_answers_as_the_mailbox_that_received(home, monkeypatch):
    """The reply must go out AS the address this session received mail for.

    The gateway's reply path does not run inside a profile scope, so "the profile's address" is not
    knowable there: measured 2026-11-30 on the multiplexed host, the routed profile's inbound worked
    while its reply died twice with "aimail not configured for this profile" — the operator saw
    nothing and the mail looked answered. The session's own address is the only honest source.
    """
    from aimail.tools import aimail_tools
    _seed_binding(email="owner@test.local")
    Adapter = build_adapter_class(FakeBaseAdapter, event_module=fake_event_module)
    adapter = Adapter(None)
    asyncio.run(adapter.adeliver(text="hi", chat_id="aimail:abc",
                                 meta={"aimail_email": "owner@test.local",
                                       "aimail_message_id": "<m1@ext>"},
                                 user_id="owner@test.local"))
    seen = {}

    def fake_send_mail(**kwargs):
        seen.update(kwargs)
        seen["cfg"] = base._load_profile_config()
        return {"success": True}

    monkeypatch.setattr(aimail_tools, "send_mail", fake_send_mail)
    res = asyncio.run(adapter.send("aimail:abc", "the answer", to="ext@example.com",
                                   security_level="confidential"))
    assert getattr(res, "ok", False) is True, getattr(res, "detail", "")
    assert (seen["cfg"] or {}).get("email") == "owner@test.local", seen["cfg"]
    # §6.6: the reply is still threaded onto the mail it answers.
    assert seen["message_id"] == "<m1@ext>"
    assert seen["security_level"] == "confidential", "the host adapter forwards per-message security_level"
    # The pin is context-local and dies with the call: a second call cannot see the first one's.

    with base.config_scope({"email": "other@test.local"}):
        assert base._load_profile_config()["email"] == "other@test.local"


def test_config_scope_pins_one_call_only(home):
    with base.config_scope({"email": "a@test.local"}):
        assert base._load_profile_config()["email"] == "a@test.local"
    with base.config_scope({"email": "b@test.local"}):
        assert base._load_profile_config()["email"] == "b@test.local"
    # Nothing from either scope survives: no process-wide "current address" is left behind.
    assert (base._load_profile_config() or {}).get("email") not in ("a@test.local", "b@test.local")
