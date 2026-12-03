# -*- coding: utf-8 -*-
"""DeerFlow extension under fake-host conditions (contract §9, §11.1, §14).

The real host is not importable here, so these tests reconstruct the exact surface the
extension is allowed to touch — `registry.plugin(PluginContribution(...))`, the host's
`deerflow_extension_api.plugins` dataclasses, and its HTTP run API — and assert the
behaviour through it. The two measured traps are pinned explicitly:

  * a contribution with ``enabled=False`` (or a rejected registry) must NOT look installed;
  * a refused run must RAISE, because the shared client acks every normal return.
"""
import asyncio
import json
import sys
import types

import pytest

import aimail_base as base
from deerflow_plugin import install
from deerflow_plugin import identity as identity_mod
from deerflow_plugin import tools as tools_mod
from deerflow_plugin import runtime
from deerflow_plugin.runtime import DeerFlowRuntime, render_inbound
from v2 import binding as binding_mod
from v2 import thread as thread_mod


# ── fake host API ───────────────────────────────────────────────────────────────

class _ModelTool:
    def __init__(self, name, description, input_schema, handler, group="extensions"):
        self.name = name
        self.description = description
        self.input_schema = input_schema
        self.handler = handler
        self.group = group


class _Contribution:
    def __init__(self, namespace, title, description="", enabled=False, tools=()):
        self.namespace = namespace
        self.title = title
        self.description = description
        self.enabled = enabled
        self.tools = tuple(tools)


class _Registry:
    def __init__(self, accept=True):
        self.accept = accept
        self.contributions = []

    def plugin(self, contribution):
        if not self.accept:
            return False
        self.contributions.append(contribution)
        return True


@pytest.fixture(autouse=True)
def fake_extension_api(monkeypatch):
    mod = types.ModuleType("deerflow_extension_api")
    plugins = types.ModuleType("deerflow_extension_api.plugins")
    plugins.ModelTool = _ModelTool
    plugins.PluginContribution = _Contribution
    mod.plugins = plugins
    monkeypatch.setitem(sys.modules, "deerflow_extension_api", mod)
    monkeypatch.setitem(sys.modules, "deerflow_extension_api.plugins", plugins)
    yield


@pytest.fixture()
def home(tmp_path, monkeypatch):
    monkeypatch.setenv("AIMAIL_HOME", str(tmp_path / "aimail"))
    monkeypatch.setenv("DEERFLOW_HOME", str(tmp_path))
    monkeypatch.setenv("AIMAIL_HARDWARE_FINGERPRINT", "fp-deerflow")
    monkeypatch.delenv("AIMAIL_AGENT_SYSTEM_ID", raising=False)
    monkeypatch.delenv("AIMAIL_DEERFLOW_API", raising=False)
    return tmp_path


# ── install(): contribution shape + tool surface ────────────────────────────────

def test_install_registers_one_enabled_contribution_with_the_shared_toolset(home):
    reg = _Registry()
    install(reg, {"inbound": False})
    assert len(reg.contributions) == 1
    c = reg.contributions[0]
    assert c.namespace == "aimail" and c.title == "AIMail"
    assert c.enabled is True, "a disabled contribution is silently dropped by the host"
    names = {t.name for t in c.tools}
    assert "aimail_address" in names and len(names) == 15
    assert all(t.group == tools_mod.TOOL_GROUP for t in c.tools)


def test_rejected_contribution_does_not_look_installed(home):
    reg = _Registry(accept=False)
    assert tools_mod.register_tools(reg) == []


def test_tool_descriptions_carry_the_intent_because_names_are_hashed(home):
    """The host hashes model-facing names, so the description is the trigger (R15)."""
    reg = _Registry()
    tools_mod.register_tools(reg)
    spec = {t.name: t for t in reg.contributions[0].tools}
    assert "bind" in spec["aimail_address"].description.lower()
    assert "mailbox" in spec["aimail_address"].description.lower()


def test_tool_handlers_await_the_shared_dict_handler(home):
    reg = _Registry()
    tools_mod.register_tools(reg)
    handler = {t.name: t for t in reg.contributions[0].tools}["search_mail"].handler
    out = asyncio.run(handler({"query": "probe"}, None))
    assert isinstance(out, dict)


# ── identity ───────────────────────────────────────────────────────────────────

def test_identity_is_instance_scoped_and_multi_address(home):
    asid = identity_mod.agent_system_id({"home": str(home)})
    assert asid.startswith("asid_")
    assert identity_mod.address_model() == "multi"
    assert identity_mod.workspace_path({"home": str(home)}) == str(home)


# ── delivery: thread idempotency, accepted/refused ─────────────────────────────

def _seed(tmp_path, monkeypatch, **over):
    monkeypatch.setenv("AIMAIL_HOME", str(tmp_path / "aimail"))
    cfg = {"email": "a@test.local", "gateway_url": "http://gw", "system_id": "system-1",
           "api_key": "sk-x", "agent_system_id": "asid_self"}
    cfg.update(over)
    base.save_agent_config("a", cfg, cfg["system_id"])
    return cfg


def test_host_api_calls_go_through_the_kernel_client(monkeypatch):
    """``_post``/``_get`` are policy only: the socket is the kernel's.

    The URL is handed over as an absolute path (empty base) so DeerFlow's own port/route is the
    caller's, and the answer keeps the host's body verbatim — a status/run_id field in it must not
    be reinterpreted by an aimail envelope.
    """
    seen = []

    def fake_bytes(base_url, method, path, body=None, headers_json="{}", timeout_ms=0):
        seen.append((base_url, method, path, headers_json, timeout_ms))
        return 200, b'{"run_id": "run-1", "status": "pending"}'

    monkeypatch.setattr(runtime._ffi, "http_request_bytes", fake_bytes)
    status, body = runtime._post("http://127.0.0.1:8001/api/threads", {"thread_id": "t1"},
                                 headers={"Idempotency-Key": "k1"}, timeout=5.0)
    assert (status, body) == (200, {"run_id": "run-1", "status": "pending"})
    base_url, method, path, headers_json, timeout_ms = seen[0]
    assert base_url == "" and method == "POST"
    assert path == "http://127.0.0.1:8001/api/threads"
    assert json.loads(headers_json)["Idempotency-Key"] == "k1"
    assert timeout_ms == 5000

    status, body = runtime._get("http://127.0.0.1:8001/api/threads/t1", timeout=3.0)
    assert (status, body) == (200, {"run_id": "run-1", "status": "pending"})
    assert seen[1][1] == "GET" and seen[1][4] == 3000


def test_deliver_creates_thread_then_run_with_idempotency_key(home, monkeypatch):
    cfg = _seed(home, monkeypatch)
    calls = []

    def fake_post(url, payload, headers=None, timeout=60.0):
        calls.append((url, payload, headers or {}))
        if url.endswith("/api/threads"):
            return 200, {"thread_id": payload["thread_id"]}
        return 200, {"run_id": "run-1", "status": "pending"}

    monkeypatch.setattr("deerflow_plugin.runtime._post", fake_post)
    # Post-delivery read-back (landing verification): the run record is healthy.
    monkeypatch.setattr("deerflow_plugin.runtime._get",
                        lambda url, timeout=30.0: (200, {"run_id": "run-1", "status": "pending"}))
    rt = DeerFlowRuntime({"api_base": "http://api"}, agent_home=str(home))
    payload = {"subject": "Hi", "from": "x@ext", "body": "b", "message_id": "<m1@ext>"}
    res = rt.deliver(cfg, {"id": 7, "email": "a@test.local", "headers": {}, "body": payload})
    assert res["status"] == "accepted"
    assert calls[0][0].endswith("/api/threads")
    assert calls[1][0].endswith("/runs")
    assert calls[1][1]["metadata"]["aimail_thread_root"] == "m1@ext"
    assert calls[1][2]["Idempotency-Key"] == "aimail:<m1@ext>"
    # The thread identity carries the ANCHOR (contract §9.2 I2): the same thread under another
    # workspace must resolve to a different host thread, so the id is keyed by (…, anchor).
    _anchor = thread_mod.anchor_of("a@test.local", rt.workspace_path)
    assert _anchor, "this host has a workspace, so an anchor must be computed"
    assert calls[0][1]["thread_id"] == thread_mod.thread_id_for(
        "system-1", "a@test.local", "m1@ext", _anchor)


def test_deliver_raises_when_the_run_is_refused(home, monkeypatch):
    cfg = _seed(home, monkeypatch)

    def fake_post(url, payload, headers=None, timeout=60.0):
        if url.endswith("/api/threads"):
            return 200, {"thread_id": payload["thread_id"]}
        return 500, {"error": "boom"}

    monkeypatch.setattr("deerflow_plugin.runtime._post", fake_post)
    monkeypatch.setattr("deerflow_plugin.runtime._get",
                        lambda url, timeout=30.0: (200, {"run_id": "run-1", "status": "pending"}))
    rt = DeerFlowRuntime({"api_base": "http://api"}, agent_home=str(home))
    with pytest.raises(RuntimeError):
        rt.deliver(cfg, {"id": 8, "email": "a@test.local", "headers": {}, "body": {"message_id": "<m@x>"}})


def test_consumed_pipeline_is_accepted_without_a_run(home, monkeypatch):
    cfg = _seed(home, monkeypatch)
    calls = []
    monkeypatch.setattr("deerflow_plugin.runtime._post",
                        lambda *a, **k: calls.append(a) or (200, {}))
    monkeypatch.setattr("deerflow_plugin.runtime._base.process_inbound_mail",
                        lambda payload, headers: None)
    rt = DeerFlowRuntime({"api_base": "http://api"}, agent_home=str(home))
    res = rt.deliver(cfg, {"id": 9, "email": "a@test.local", "headers": {}, "body": {"message_id": "<p@x>"}})
    assert res["status"] == "accepted" and calls == []


def test_render_inbound_marks_external_provenance():
    text = render_inbound({"subject": "s", "from": "x@ext", "body": "b"})
    assert text.startswith("[AIMail inbound]") and text.rstrip().endswith("b")


def _run_ok_post(calls):
    def fake_post(url, payload, headers=None, timeout=60.0):
        calls.append(url)
        if url.endswith("/api/threads"):
            return 200, {"thread_id": payload["thread_id"]}
        return 200, {"run_id": "run-9", "status": "pending"}
    return fake_post


def test_deliver_reads_back_the_run_before_acking(home, monkeypatch):
    """Landing verification: a persisted, healthy run record ⇒ accepted."""
    cfg = _seed(home, monkeypatch)
    calls = []
    gets = []
    monkeypatch.setattr("deerflow_plugin.runtime._post", _run_ok_post(calls))
    monkeypatch.setattr("deerflow_plugin.runtime._get",
                        lambda url, timeout=30.0: gets.append(url) or (200, {"status": "running"}))
    rt = DeerFlowRuntime({"api_base": "http://api"}, agent_home=str(home))
    res = rt.deliver(cfg, {"id": 11, "email": "a@test.local", "headers": {},
                           "body": {"message_id": "<m11@x>"}})
    assert res["status"] == "accepted"
    assert gets and gets[-1].endswith("/api/threads/%s/runs/run-9"
                                      % thread_mod.thread_id_for(
                                          "system-1", "a@test.local", "m11@x",
                                          thread_mod.anchor_of("a@test.local", rt.workspace_path)))


def test_deliver_does_not_ack_a_run_the_host_marked_failed(home, monkeypatch):
    """A run row exists but is terminal-failed: the mail did not land ⇒ raise (no ack)."""
    cfg = _seed(home, monkeypatch)
    monkeypatch.setattr("deerflow_plugin.runtime._post", _run_ok_post([]))
    monkeypatch.setattr("deerflow_plugin.runtime._get",
                        lambda url, timeout=30.0: (200, {"status": "failed"}))
    rt = DeerFlowRuntime({"api_base": "http://api"}, agent_home=str(home))
    with pytest.raises(RuntimeError) as e:
        rt.deliver(cfg, {"id": 12, "email": "a@test.local", "headers": {},
                         "body": {"message_id": "<m12@x>"}})
    assert "did not land" in str(e.value)


def test_deliver_does_not_ack_when_the_read_back_errors(home, monkeypatch):
    cfg = _seed(home, monkeypatch)
    monkeypatch.setattr("deerflow_plugin.runtime._post", _run_ok_post([]))
    monkeypatch.setattr("deerflow_plugin.runtime._get",
                        lambda url, timeout=30.0: (500, {"error": "boom"}))
    rt = DeerFlowRuntime({"api_base": "http://api"}, agent_home=str(home))
    with pytest.raises(RuntimeError) as e:
        rt.deliver(cfg, {"id": 13, "email": "a@test.local", "headers": {},
                         "body": {"message_id": "<m13@x>"}})
    assert "landing unverified" in str(e.value)


def test_missing_read_back_route_falls_back_with_a_visible_marker(home, monkeypatch):
    """Older host without the route: accept, but log that landing was not verified."""
    cfg = _seed(home, monkeypatch)
    logs = []
    monkeypatch.setattr("deerflow_plugin.runtime._post", _run_ok_post([]))
    monkeypatch.setattr("deerflow_plugin.runtime._get",
                        lambda url, timeout=30.0: (404, {"error": "no route"}))
    rt = DeerFlowRuntime({"api_base": "http://api"}, agent_home=str(home), log=logs.append)
    res = rt.deliver(cfg, {"id": 14, "email": "a@test.local", "headers": {},
                           "body": {"message_id": "<m14@x>"}})
    assert res["status"] == "accepted"
    assert any("landing-unverified" in line for line in logs)


def test_landing_verification_can_be_disabled(home, monkeypatch):
    cfg = _seed(home, monkeypatch)
    monkeypatch.setenv("AIMAIL_DEERFLOW_VERIFY_LANDING", "0")
    monkeypatch.setattr("deerflow_plugin.runtime._post", _run_ok_post([]))

    def boom(url, timeout=30.0):
        raise AssertionError("read-back must not run when verification is disabled")

    monkeypatch.setattr("deerflow_plugin.runtime._get", boom)
    rt = DeerFlowRuntime({"api_base": "http://api"}, agent_home=str(home))
    assert rt.deliver(cfg, {"id": 15, "email": "a@test.local", "headers": {},
                            "body": {"message_id": "<m15@x>"}})["status"] == "accepted"


@pytest.mark.parametrize("status", ["timeout", "interrupted"])
def test_deliver_does_not_ack_host_terminal_failure_statuses(home, monkeypatch, status):
    """DeerFlow's RunStatus spells failure as timeout/interrupted too, not just error."""
    cfg = _seed(home, monkeypatch)
    monkeypatch.setattr("deerflow_plugin.runtime._post", _run_ok_post([]))
    monkeypatch.setattr("deerflow_plugin.runtime._get",
                        lambda url, timeout=30.0: (200, {"status": status}))
    rt = DeerFlowRuntime({"api_base": "http://api"}, agent_home=str(home))
    with pytest.raises(RuntimeError) as e:
        rt.deliver(cfg, {"id": 16, "email": "a@test.local", "headers": {},
                         "body": {"message_id": "<m16@x>"}})
    assert "did not land" in str(e.value) and status in str(e.value)


@pytest.mark.parametrize("code", [401, 403])
def test_unreadable_read_back_accepts_on_admission(home, monkeypatch, code):
    """No read grant (auth-scoped deployment) must not strand the mail: accept, but log it."""
    cfg = _seed(home, monkeypatch)
    logs = []
    monkeypatch.setattr("deerflow_plugin.runtime._post", _run_ok_post([]))
    monkeypatch.setattr("deerflow_plugin.runtime._get",
                        lambda url, timeout=30.0: (code, {"detail": "nope"}))
    rt = DeerFlowRuntime({"api_base": "http://api"}, agent_home=str(home), log=logs.append)
    res = rt.deliver(cfg, {"id": 17, "email": "a@test.local", "headers": {},
                           "body": {"message_id": "<m17@x>"}})
    assert res["status"] == "accepted"
    assert any("landing-unverified" in line and str(code) in line for line in logs)



# ── C17 §9.3: the session-gone redirect must be observable, not inferred ───────

def test_thread_probe_tells_a_deleted_thread_from_a_missing_route(monkeypatch):
    """404 naming the thread = gone; a generic 404 (no route) or an auth refusal = unknown."""
    from deerflow_plugin import runtime as runtime_mod

    monkeypatch.setattr(runtime_mod, "_get",
                        lambda url, timeout=30.0: (404, {"detail": "Thread not found"}))
    assert runtime_mod._thread_presence("http://api", "t1") == "gone"

    monkeypatch.setattr(runtime_mod, "_get",
                        lambda url, timeout=30.0: (404, {"detail": "Not Found"}))
    assert runtime_mod._thread_presence("http://api", "t1") == "unknown"

    monkeypatch.setattr(runtime_mod, "_get", lambda url, timeout=30.0: (403, {"detail": "nope"}))
    assert runtime_mod._thread_presence("http://api", "t1") == "unknown"


def test_deliver_records_session_gone_when_the_thread_was_deleted(home, monkeypatch):
    """The probe fires before the (idempotent) create, so the re-attach carries a reason."""
    cfg = _seed(home, monkeypatch)
    logs = []
    seen = []

    def fake_get(url, timeout=30.0):
        seen.append(url)
        return (200, {"status": "running"}) if "/runs/" in url else (404, {"detail": "Thread not found"})

    monkeypatch.setattr("deerflow_plugin.runtime._post", _run_ok_post([]))
    monkeypatch.setattr("deerflow_plugin.runtime._get", fake_get)
    rt = DeerFlowRuntime({"api_base": "http://api"}, agent_home=str(home), log=logs.append)
    res = rt.deliver(cfg, {"id": 21, "email": "a@test.local", "headers": {},
                           "body": {"message_id": "<m21@x>"}})
    assert res["status"] == "accepted"
    thread_url = next(url for url in seen if "/runs/" not in url)
    tid = thread_url.rsplit("/", 1)[-1]
    assert any("session-gone" in line and tid in line for line in logs), logs
    # Order matters: the probe must happen BEFORE the create, otherwise the redirect is invisible.
    assert seen[0] == thread_url


def test_deliver_does_not_ack_a_run_that_is_missing_after_admission(home, monkeypatch):
    """2xx admission + a 404 naming the RUN = "acked and dropped": refuse to ack, let it re-pull."""
    cfg = _seed(home, monkeypatch)

    def fake_get(url, timeout=30.0):
        return (200, {"thread_id": "t"}) if "/runs/" not in url else (404, {"detail": "Run not found"})

    monkeypatch.setattr("deerflow_plugin.runtime._post", _run_ok_post([]))
    monkeypatch.setattr("deerflow_plugin.runtime._get", fake_get)
    rt = DeerFlowRuntime({"api_base": "http://api"}, agent_home=str(home))
    with pytest.raises(RuntimeError) as e:
        rt.deliver(cfg, {"id": 22, "email": "a@test.local", "headers": {},
                         "body": {"message_id": "<m22@x>"}})
    assert "not readable" in str(e.value)
