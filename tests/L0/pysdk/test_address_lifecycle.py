"""Address-level local lifecycle (owner rulings 2026-10-27).

`aimail_address(action=bind|pause|resume|unbind)` — the single agent-facing
lifecycle entry. A supplied code always goes to the Gateway; no-code bind is
`already_bound` for an active binding and `code_required` for an archive. Unbind
requires a Gateway owner release before the local archive. Pause/resume/unbind
require the current workspace and Host identity to own the binding.

Covered here:
- bind mode ① idempotent (already bound ⇒ 0 gateway calls, code not consumed)
- bind with a code (activation / renewal) always reaches the Gateway
- bind mode ③ cloud activation (the existing persist chain, unchanged shape)
- pause / resume (local flag only; no gateway call; resume re-fires hot-add)
- unbind (Gateway release, then archive + this profile's pointer cleared only on email match)
- lifecycle ownership (foreign HostID/HostDID or workspace is refused before mutation/release)
- pointer ownership = the executing profile (resolver injection, not a
  schema parameter)
- file-as-signal: a running loop stops on pause/archive within a beat
"""
from __future__ import annotations

from _anchor import write_trust_roots_file

import json
import os
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
import threading

import pytest

from aimail.com import aimail_base as base
from aimail.com import host_identity as _asid
from aimail.com.aimail_base import (
    BINDING_FILE,
    POINTER_FILE,
)

ADDR = "agent.demo@example.test"
ASID = ""
HOST_ID = ""
WORKSPACE_BINDING = "1ab7996757517a040ef6abd0680138d771664c709dd13f3d732c2a8f900b2ebc"
RELEASE_URL = ""
SID = "shared_addr_example.test"


@pytest.fixture
def env_home(tmp_path, monkeypatch):
    """Isolated AIMAIL_HOME + profile dirs; no resolver injected (generic
    host ⇒ pointer effects only when profile_home is explicit). The
    process-wide agent context is snapshotted/restored: the lifecycle
    bind path injects it, and a leak would re-aim later tests in this
    process (same isolation the persist test uses)."""
    aimail_home = tmp_path / "aimail"
    prof_a = tmp_path / "profA"
    prof_b = tmp_path / "profB"
    monkeypatch.setenv("AIMAIL_HOME", str(aimail_home))
    monkeypatch.delenv("AIMAIL_GW_URL", raising=False)
    saved_resolver = base._PROFILE_DIR_RESOLVER
    base._PROFILE_DIR_RESOLVER = None
    saved_ctx = base._ACTIVE_AGENT_CONFIG
    saved_provider = base._BINDING_CONTEXT_PROVIDER
    saved_config_resolver = base._CONFIG_RESOLVER
    host_home = tmp_path / "host-profile"
    workspace = tmp_path / "workspace"
    host_home.mkdir()
    workspace.mkdir()
    monkeypatch.setenv("AIMAIL_AGENT_HOME", str(host_home))
    _asid.set_agent_home_resolver(None)
    _asid.reset_for_tests()
    aimail_home.mkdir()
    host = _asid.initialize_host_identity(str(host_home), write_trust_roots_file(host_home))
    global ASID, HOST_ID, RELEASE_URL
    ASID = host["host_did"]
    HOST_ID = host["host_id"]

    class _ReleaseHandler(BaseHTTPRequestHandler):
        def do_POST(self):  # noqa: N802
            length = int(self.headers.get("content-length") or 0)
            self.rfile.read(length)
            payload = json.dumps({
                "status": "released",
                "binding_state": "unbound",
                "mapping_version": 1,
            }).encode()
            self.send_response(200)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(payload)))
            self.end_headers()
            self.wfile.write(payload)

        def log_message(self, *_args):
            pass

    release_server = ThreadingHTTPServer(("127.0.0.1", 0), _ReleaseHandler)
    release_thread = threading.Thread(target=release_server.serve_forever, daemon=True)
    release_thread.start()
    RELEASE_URL = f"http://127.0.0.1:{release_server.server_address[1]}"
    base.set_binding_context_provider(lambda: {
        "host_did": host["host_did"],
        "host_id": host["host_id"],
        "workspace_path": str(workspace),
        "address_model": "multi",
    })
    base._ACTIVE_AGENT_CONFIG = None
    base._CONFIG_RESOLVER = None
    saved_loader = base._CONFIG_LOADER
    base._CONFIG_LOADER = None
    # set_agent_context (the bind path) also touches these env vars + the
    # loader; snapshot all of them so a later test in this process sees the
    # environment as it was before this file ran.
    _CTX_ENV = ("AIMAIL_AGENT_EMAIL", "AIMAIL_AGENT_ID", "AIMAIL_SYSTEM_ID")
    saved_env = {k: os.environ.get(k) for k in _CTX_ENV}
    for k in _CTX_ENV:
        os.environ.pop(k, None)
    yield {"aimail": aimail_home, "a": prof_a, "b": prof_b, "workspace": workspace}
    base._BINDING_CONTEXT_PROVIDER = saved_provider
    base._CONFIG_RESOLVER = saved_config_resolver
    _asid.set_agent_home_resolver(None)
    _asid.reset_for_tests()
    release_server.shutdown()
    release_server.server_close()
    release_thread.join(timeout=5)
    for k, v in saved_env.items():
        if v is None:
            os.environ.pop(k, None)
        else:
            os.environ[k] = v
    base._ACTIVE_AGENT_CONFIG = saved_ctx
    base._CONFIG_LOADER = saved_loader
    base._PROFILE_DIR_RESOLVER = saved_resolver


def _binding_dir(aimail_home: Path) -> Path:
    # Same cleaning rule the SDK uses (address → dir name, @ ⇒ _).
    return aimail_home / "systems" / SID / base._clean_agent_dir_name(ADDR)


def _write_binding(aimail_home: Path, *, paused: bool = False,
                   archive: bool = False, key: str = "sk-test-1") -> Path:
    d = _binding_dir(aimail_home)
    d.mkdir(parents=True, exist_ok=True)
    p = d / BINDING_FILE
    cfg = {
        "agent_id": "agent.demo",
        "email": ADDR,
        "gateway_url": RELEASE_URL or "http://127.0.0.1:1",
        "domain": "example.test",
        "system_id": SID,
        "did_mail": key,
        "key_agreement_public_key": "BwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwc",
        "did_anchor_id": "anchor-" + key,
        # V2 shape: the one pull entry groups by HostDID and refuses an unstamped binding.
        "host_did": ASID,
        "host_id": HOST_ID,
        "workspace_binding": WORKSPACE_BINDING,
        "mapping_version": 1,
        "workspace_path": str((base.get_binding_context() or {}).get("workspace_path") or ""),
        "binding_source": "activate-address-code",
        "activated_at": "2026-12-04T00:00:00Z",
    }
    if paused:
        cfg["paused"] = True
    p.write_text(json.dumps(cfg, indent=2, ensure_ascii=False) + "\n")
    os.chmod(p, 0o600)
    if archive:
        a = d / (BINDING_FILE + base.BINDING_ARCHIVED_SUFFIX)
        os.rename(p, a)
        return a
    return p


def _write_pointer(prof: Path, email: str = ADDR, sid: str = SID) -> Path:
    prof.mkdir(parents=True, exist_ok=True)
    p = prof / POINTER_FILE
    p.write_text(json.dumps({"system_id": sid, "email": email}) + "\n")
    return p


class _NoNetwork:
    """Fail loudly if the lifecycle ever touches the gateway."""

    def __getattr__(self, name):
        def _boom(*a, **k):
            raise AssertionError("lifecycle action must not call the gateway")
        return _boom


def test_bind_idempotent_never_calls_gateway(env_home):
    """An existing active binding without a code ⇒ already_bound, 0 gateway
    calls, the key is untouched."""
    from aimail.tools.aimail_tools import aimail_address
    home = env_home["aimail"]
    p = _write_binding(home, key="sk-keep-me")
    before = p.read_text()

    res = aimail_address("bind", email=ADDR)

    assert res["success"] is True, res
    assert res["reason"] == "already_bound", res
    assert res["gateway_calls"] == 0
    assert p.read_text() == before, "binding file must be untouched"
    # no archive side effect
    assert not (p.parent / (BINDING_FILE + base.BINDING_ARCHIVED_SUFFIX)).exists()


def test_bind_archive_requires_a_new_activation_code(env_home):
    """An archived binding is not a local restore source."""
    from aimail.tools.aimail_tools import aimail_address
    home = env_home["aimail"]
    a = _write_binding(home, key="sk-restored", archive=True)
    assert a.is_file() and not a.with_name(BINDING_FILE).is_file()

    res = aimail_address("bind", email=ADDR, profile_home=str(env_home["a"]))

    assert res["success"] is False, res
    assert res["reason"] == "code_required", res
    assert res["error_code"] == "CODE_REQUIRED", res
    assert a.is_file() and not a.with_name(BINDING_FILE).is_file()
    assert not _pointer_file(env_home["a"]).exists()


def test_a_supplied_code_reaches_the_gateway_even_when_bound(env_home):
    from aimail.tools.aimail_tools import aimail_address
    p = _write_binding(env_home["aimail"], key="sk-keep-me")
    before = p.read_text()
    res = aimail_address("bind", code="addr-RENEW", email=ADDR)
    # No gateway URL was supplied, so the code path reaches the gateway step and stops there —
    # it must NOT be short-circuited as already_bound.
    assert res["success"] is False, res
    assert res["reason"] == "gateway-url-required", res
    assert p.read_text() == before


def test_lifecycle_refuses_another_profile_host_identity(env_home, tmp_path):
    """A profile naming another profile's address must be refused before mutation/release."""
    from aimail.tools.aimail_tools import aimail_address

    home = env_home["aimail"]
    p = _write_binding(home)
    before = p.read_text()
    foreign_home = tmp_path / "foreign-host"
    foreign_home.mkdir()
    _asid.reset_for_tests()
    foreign = _asid.initialize_host_identity(str(foreign_home), write_trust_roots_file(foreign_home))
    base.set_binding_context_provider(lambda: {
        "host_did": foreign["host_did"],
        "host_id": foreign["host_id"],
        "workspace_path": str(env_home["workspace"]),
        "address_model": "multi",
    })

    for action in ("pause", "resume", "unbind"):
        r = aimail_address(action, email=ADDR)
        assert r["success"] is False, (action, r)
        assert r["reason"] == "not-owner", (action, r)
        assert r["error_code"] == "HOST_ID_MISMATCH", (action, r)
        assert p.read_text() == before, action
    r = aimail_address("bind", email=ADDR)
    assert r["reason"] == "not-owner" and r["error_code"] == "HOST_ID_MISMATCH"
    assert p.read_text() == before


def test_lifecycle_refuses_another_workspace_for_the_same_host(env_home, tmp_path):
    from aimail.tools.aimail_tools import aimail_address

    home = env_home["aimail"]
    p = _write_binding(home)
    before = p.read_text()
    foreign_workspace = tmp_path / "foreign-workspace"
    foreign_workspace.mkdir()
    base.set_binding_context_provider(lambda: {
        "host_did": ASID,
        "host_id": HOST_ID,
        "workspace_path": str(foreign_workspace),
        "address_model": "multi",
    })

    for action in ("pause", "resume", "unbind"):
        r = aimail_address(action, email=ADDR)
        assert r["success"] is False, (action, r)
        assert r["reason"] == "not-owner", (action, r)
        assert r["error_code"] == "WORKSPACE_MISMATCH", (action, r)
        assert p.read_text() == before, action
        assert not (p.parent / (BINDING_FILE + base.BINDING_ARCHIVED_SUFFIX)).exists()
    r = aimail_address("bind", email=ADDR)
    assert r["reason"] == "not-owner" and r["error_code"] == "WORKSPACE_MISMATCH"
    assert p.read_text() == before


def test_lifecycle_uses_the_current_binding_workspace(env_home, tmp_path):
    """The adapter passes the CURRENT profile/thread workspace, not a process default."""
    from aimail.tools.aimail_tools import aimail_address

    home = env_home["aimail"]
    p = _write_binding(home)
    cfg = json.loads(p.read_text())
    cfg["_config_path"] = str(p)
    wrong_workspace = tmp_path / "wrong-workspace"
    wrong_workspace.mkdir()
    base.set_binding_context_provider(lambda: {
        "host_did": ASID,
        "host_id": HOST_ID,
        "workspace_path": str(wrong_workspace),
        "address_model": "multi",
    })
    with base.config_scope(cfg):
        r = aimail_address("pause", email=ADDR)
    assert r["success"] is True, r
    assert json.loads(p.read_text()).get("paused") is True


def test_bind_cloud_activation_requires_code_and_gateway(env_home):
    """D3 mode ③: nothing local + no code ⇒ not-bound (never guessed)."""
    from aimail.tools.aimail_tools import aimail_address
    home = env_home["aimail"]
    (home / "systems").mkdir(parents=True, exist_ok=True)

    res = aimail_address("bind", email=ADDR)
    assert res["success"] is False
    assert res["reason"] == "not-bound", res

    # code given but no gateway url (and no env) ⇒ explicit failure
    res = aimail_address("bind", code="addr-X", email=ADDR)
    assert res["success"] is False
    assert res["reason"] == "gateway-url-required", res


def test_pause_resume_local_only(env_home):
    """D4: pause/resume flip the local flag; no gateway call; idempotent
    states reported; resume re-fires the hot-add hook."""
    from aimail.tools.aimail_tools import aimail_address
    home = env_home["aimail"]
    p = _write_binding(home)

    fired = []
    hook = lambda cfg: fired.append(cfg.get("email"))  # noqa: E731
    base.register_binding_created_hook(hook)
    try:
        r = aimail_address("pause", email=ADDR)
        assert r["success"] is True and r["reason"] == "paused", r
        assert json.loads(p.read_text())["paused"] is True

        # idempotent
        r = aimail_address("pause", email=ADDR)
        assert r["success"] is True and r["reason"] == "already-paused", r

        r = aimail_address("resume", email=ADDR)
        assert r["success"] is True and r["reason"] == "resumed", r
        assert "paused" not in json.loads(p.read_text())
        assert fired == [ADDR], "resume must re-fire the hot-add hook"

        r = aimail_address("resume", email=ADDR)
        assert r["reason"] == "already-active", r
    finally:
        base.unregister_binding_created_hook(hook)


def test_pause_resume_refuse_when_not_bound(env_home):
    from aimail.tools.aimail_tools import aimail_address
    home = env_home["aimail"]
    (home / "systems").mkdir(parents=True, exist_ok=True)

    r = aimail_address("pause", email=ADDR)
    assert r["success"] is False and r["reason"] == "not-bound", r

    # an archived binding exists ⇒ the error names the restore path
    _write_binding(home, archive=True)
    r = aimail_address("resume", email=ADDR)
    assert r["success"] is False and r["reason"] == "not-bound", r
    assert "bind" in r["error"]


def test_unbind_archives_and_clears_this_profile_pointer(env_home):
    """D2 + pointer ruling: unbind archives (key bytes survive) and clears
    ONLY this profile's pointer when its email matches."""
    from aimail.tools.aimail_tools import aimail_address
    home = env_home["aimail"]
    p = _write_binding(home, key="sk-survivor")
    ptr_a = _write_pointer(env_home["a"], email=ADDR)
    # a DIFFERENT profile's pointer (another mailbox) must never be touched
    ptr_b = _write_pointer(env_home["b"], email="other@example.test")

    r = aimail_address("unbind", email=ADDR, profile_home=str(env_home["a"]))

    assert r["success"] is True and r["reason"] == "archived", r
    a = p.with_name(BINDING_FILE + base.BINDING_ARCHIVED_SUFFIX)
    assert a.is_file() and not p.is_file()
    assert json.loads(a.read_text())["did_mail"] == "sk-survivor", \
        "the DID binding must survive the archive"
    assert r["pointer_cleared"] is True
    assert not ptr_a.is_file()
    assert ptr_b.is_file(), "another mailbox's pointer must not be touched"

    # unbind again: no ACTIVE binding left ⇒ not-bound, and the hint
    # names the restore path (idempotent at the file level: the archive
    # is never destroyed by a second unbind)
    r = aimail_address("unbind", email=ADDR, profile_home=str(env_home["a"]))
    assert r["success"] is False and r["reason"] == "not-bound", r
    assert "bind" in r["error"]
    assert a.is_file(), "the archive must survive a second unbind attempt"

    # unbind with no local trace at all
    r = aimail_address("unbind", email="ghost@example.test",
                       profile_home=str(env_home["a"]))
    assert r["success"] is False and r["reason"] == "not-bound", r


def test_unbind_clears_pointer_only_on_email_match(env_home):
    from aimail.tools.aimail_tools import aimail_address
    home = env_home["aimail"]
    p = _write_binding(home)
    # pointer points at ANOTHER mailbox of the same profile
    ptr = _write_pointer(env_home["a"], email="other@example.test")

    r = aimail_address("unbind", email=ADDR, profile_home=str(env_home["a"]))
    assert r["success"] is True
    assert r["pointer_cleared"] is False
    assert ptr.is_file(), "email-mismatched pointer must stay"


def test_bad_action_and_missing_email(env_home):
    from aimail.tools.aimail_tools import aimail_address
    assert aimail_address("explode", email=ADDR)["reason"] == "bad-action"
    assert aimail_address("pause", email="")["reason"] == "missing-email"


def test_paused_binding_not_polled(env_home):
    """A paused binding is a not-enabled pull decision (reason=paused)."""
    home = env_home["aimail"]
    p = _write_binding(home, paused=True)
    cfg = json.loads(p.read_text())
    cfg["_config_path"] = str(p)
    d = base.resolve_agent_pull_settings(cfg, env={})
    assert d["enabled"] is False and d["reason"] == "paused", d


# ── failure feedback: the typed envelope (design 2026-11-03 §1) ────────────

def test_bind_no_local_trace_no_code_is_no_activation_context(env_home):
    """Tool level: nothing local + no code ⇒ NO_ACTIVATION_CONTEXT (retryable
    False). The envelope carries the stable code + a behaviour hint — the LLM
    must not retry or try other paths."""
    from aimail.tools.aimail_tools import aimail_address
    r = aimail_address("bind", email=ADDR)

    assert r["success"] is False
    assert r["reason"] == "not-bound", r
    assert r["error_code"] == "NO_ACTIVATION_CONTEXT", r
    assert r["retryable"] is False, r
    assert r["hint"], r


def test_bind_no_activation_context_writes_nothing(env_home):
    """④ no write on the failure path: no binding, no archive, no pointer."""
    from aimail.tools.aimail_tools import aimail_address
    r = aimail_address("bind", email=ADDR, profile_home=str(env_home["a"]))

    assert r["success"] is False
    assert r["error_code"] == "NO_ACTIVATION_CONTEXT", r
    assert not (env_home["aimail"] / "systems").exists()
    assert list(Path(env_home["a"]).rglob("*")) == []


def test_one_entry_arms_one_stream_for_the_bound_addresses(env_home):
    """The single poll entry, end to end (contract §5/§9).

    The entry tells the kernel WHERE to pull (`gw_url`) and WHICH addresses this profile holds (the
    bound address set); the kernel pulls, preprocesses, and hands the processed payload back; the host
    delivers it into that address's session. One stream serves the whole set — never one per address.
    """
    home = env_home["aimail"]
    p = _write_binding(home)
    cfg = json.loads(p.read_text())

    started: list = []
    delivered: list = []

    class _GroupClient:
        def start_polling(self, on_email, interval=30.0, limit=20, stop_event=None, mode=None):
            started.append({"interval": interval, "limit": limit})
            # The kernel handed a processed payload for THIS address; the host delivers it.
            on_email({"id": 1, "email": ADDR, "body": {"subject": "hi"}, "headers": {}})
            return {"pulled": 1, "acked": 1, "errors": 0}

    from aimail.com import system_pull as _sp
    handles = _sp.start_reconcile(
        host_did=ASID, on_email=lambda _c, m: delivered.append(m),
        client_for=lambda _c: _GroupClient(), log=lambda _l: None)
    try:
        assert len(handles) == 1, "one stream per (HostDID, Gateway), not one per address"
        for _ in range(200):
            if delivered:
                break
            time.sleep(0.01)
        assert started, "the entry must hand the kernel a client (gw_url + address set)"
        assert [m["email"] for m in delivered] == [ADDR], "the processed mail reaches the host"
    finally:
        _sp.stop_all(handles)


def test_a_paused_address_is_skipped_and_the_group_keeps_streaming(env_home):
    """A pause removes one address from delivery — it must NOT tear down the group's stream.

    The retired per-address entry watched its own binding file and killed its loop. One stream now
    serves a whole (HostDID, Gateway); stopping it because one address paused would strand every
    other address in the group, so the skip happens per delivery instead: the paused address's mail
    comes back as `skip` (left pending), the live sibling still gets its mail.
    """
    home = env_home["aimail"]
    _write_binding(home)  # ADDR: active
    paused_addr = "agent.paused@example.test"
    d = home / "systems" / SID / paused_addr
    d.mkdir(parents=True, exist_ok=True)
    (d / BINDING_FILE).write_text(json.dumps({
        "agent_id": "agent.paused", "email": paused_addr, "gateway_url": "http://127.0.0.1:1",
        "domain": "example.test", "system_id": SID, "did_mail": "did:key:test-2", "paused": True,
        "key_agreement_public_key": "BwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwc",
        "host_did": ASID, "host_id": HOST_ID,
        "workspace_binding": WORKSPACE_BINDING, "mapping_version": 1,
        "workspace_path": str(env_home["workspace"]),
        "binding_source": "activate-address-code",
        "activated_at": "2026-12-04T00:00:00Z",
    }, indent=2) + "\n", encoding="utf-8")

    delivered: list = []
    verdicts: list = []
    done = []

    class _GroupClient:
        def start_polling(self, on_email, interval=30.0, limit=20, stop_event=None, mode=None):
            verdicts.append(on_email({"id": 2, "email": paused_addr, "body": {"subject": "paused"}, "headers": {}}))
            verdicts.append(on_email({"id": 3, "email": ADDR, "body": {"subject": "live"}, "headers": {}}))
            done.append(True)
            return {"pulled": 1, "acked": 1, "errors": 0}

    from aimail.com import system_pull as _sp
    handles = _sp.start_reconcile(
        host_did=ASID, on_email=lambda c, m: (delivered.append(m), None)[1],
        client_for=lambda _c: _GroupClient(), log=lambda _l: None)
    try:
        for _ in range(200):
            if done:
                break
            time.sleep(0.01)
        # The fake returns at once, so `alive()` is about the thread, not the contract: what matters is
        # that the group was ARMED (one handle) and that only the live sibling's mail was delivered.
        assert handles and handles[0].started, "the group's stream must survive a skipped address"
        assert [(m.get("body") or {}).get("subject") for m in delivered] == ["live"], (
            "the paused address's mail must be skipped (it stays pending), the live one delivered")
        assert verdicts and verdicts[0] and str(verdicts[0].get("status")) == "skip"
    finally:
        _sp.stop_all(handles)

def _pointer_file(prof: Path) -> Path:
    return prof / POINTER_FILE


def test_one_gateway_is_one_poll_service_and_two_gateways_are_two(env_home):
    """Host-owned grouping (the rule the whole pull design rests on).

    One `gw_url` + its set of bound addresses ⇒ ONE poll service; a second gateway ⇒ a second one.
    The kernel is handed (gateway, address set) per service and owns the SSE/poll state machine plus
    preprocessing; deliver/mapping stays here. Never one service per address.
    """
    home = env_home["aimail"]
    _write_binding(home)  # ADDR on the default gateway
    second = "agent.second@example.test"
    d = home / "systems" / SID / second
    d.mkdir(parents=True, exist_ok=True)
    (d / BINDING_FILE).write_text(json.dumps({
        "agent_id": "agent.second", "email": second, "gateway_url": "http://127.0.0.1:2",
        "domain": "example.test", "system_id": SID, "did_mail": "did:key:test-3",
        "key_agreement_public_key": "BwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwc",
        "host_did": ASID, "host_id": HOST_ID,
        "workspace_binding": WORKSPACE_BINDING, "mapping_version": 1,
        "workspace_path": str(env_home["workspace"]),
        "binding_source": "activate-address-code",
        "activated_at": "2026-12-04T00:00:00Z",
    }, indent=2) + "\n", encoding="utf-8")

    class _Client:
        def start_polling(self, on_email, interval=30.0, limit=20, stop_event=None, mode=None):
            return {"pulled": 0, "acked": 0, "errors": 0}

    from aimail.com import system_pull as _sp
    handles = _sp.start_reconcile(
        host_did=ASID, on_email=lambda _c, _m: None,
        client_for=lambda _c: _Client(), log=lambda _l: None)
    try:
        assert len(handles) == 2, "one poll service per gateway, not per address"
        assert len({h.gateway_url for h in handles}) == 2
    finally:
        _sp.stop_all(handles)
