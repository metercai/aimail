"""Address-code activation self-service chain — **hermetic** (2026-09-27).

The agent-facing ``activate_address_code`` tool is the only path by which an
agent turns a one-time code (``addr-…``) into a working mailbox with **no
CLI and no admin credentials**.  This file pins the whole local landing:

1. the address-keyed binding file (``BINDING_FILE``) is written **0600** in a
   **0700** address dir,
   with register-isomorphic fields (the file the other 6 tools and the
   preprocess/pull path read the key from);
2. the ``aimail_gateway.json`` connection file is created **agent-scope** and
   never clobbers an existing system file;
3. the discovery pointer is written at
   ``<profile_home>/<POINTER_FILE>`` — the exact landing deer-flow / hermes /
   dsh / pi resolve, and where a ``~``/relative ``profile_home`` must be
   expanded+absolutised first (a relative path would otherwise resolve against
   whatever cwd the agent process happens to have);
4. the returned ``system_id`` is an **agent-scope** id (``shared_addr_``
   prefix) — that prefix is what enables the pull entry
   (``aimail_base.is_agent_scope_binding``);
5. a failed activation persists **nothing**;
6. the MCP-facing wrapper (wire parameter ``profile_home``) drives the same
   chain — i.e. the parameter the tool registry advertises is really wired.

Hermetic by construction: the "gateway" is a loopback ``http.server`` on an
ephemeral port (no external network, no relay, no containers), ``HOME`` and
``AIMAIL_HOME`` both point into ``tmp_path``.

Contract literals (binding / pointer filenames) always come from
``aimail_contract`` — never spelled out here (the literal ratchet gate).
"""
from _anchor import write_trust_roots_file

import json
import os
import stat
import sys
import threading
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

import pytest

sys.path.insert(0, "pysdk/aimail")  # ensure repo pysdk wins over any cli/ shadow

from aimail.com import aimail_base as base  # noqa: E402
from aimail.tools import aimail_mcp_server as mcp  # noqa: E402
from aimail.com.aimail_contract import BINDING_FILE, POINTER_FILE  # noqa: E402
from aimail.tools.aimail_tools import activate_address_code  # noqa: E402

AGENT_SCOPE_SID = "shared_addr_abc123"
ADDR = "agent.demo@example.test"
RAW_KEY = "raw-agent-key-from-code"


class _FakeGateway(BaseHTTPRequestHandler):
    """Loopback stand-in for ``POST /api/v1/activate-address-code``."""

    status = 200
    response: dict = {}
    seen: list = []

    def do_POST(self):  # noqa: N802 (http.server API)
        n = int(self.headers.get("Content-Length") or 0)
        raw = self.rfile.read(n)
        try:
            body = json.loads(raw.decode("utf-8") or "{}")
        except ValueError:
            body = {"_unparsed": raw.decode("utf-8", "replace")}
        if self.path.endswith("/public/activation-code/preflight"):
            self._reply({"valid": True, "system_id": AGENT_SCOPE_SID})
            return
        _FakeGateway.seen.append({"path": self.path, "body": body})
        payload_data = dict(_FakeGateway.response)
        if self.path.endswith("/activate-address-code") and payload_data.get("success") is True:
            payload_data.update({
                "host_id": body.get("host_id"),
                "workspace_binding": body.get("workspace_binding"),
                "mapping_version": 1,
                "binding_state": "active",
            })
        payload = json.dumps(payload_data).encode("utf-8")
        self.send_response(_FakeGateway.status)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(payload)))
        self.end_headers()
        self.wfile.write(payload)

    def log_message(self, *_a):  # keep pytest output clean
        pass

    def _reply(self, obj, status=200):  # same response writing style as do_POST
        payload = json.dumps(obj).encode("utf-8")
        self.send_response(status)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(payload)))
        self.end_headers()
        self.wfile.write(payload)

    def do_GET(self):  # noqa: N802 (http.server API)
        if self.path.endswith("/domains"):
            self._reply({"data": [{"id": "1", "domain": ADDR}]})
        else:
            self._reply({"error": "not found"}, status=404)

    def do_PUT(self):  # noqa: N802 (http.server API)
        n = int(self.headers.get("Content-Length") or 0)
        raw = self.rfile.read(n)
        try:
            body = json.loads(raw.decode("utf-8") or "{}")
        except ValueError:
            body = {"_unparsed": raw.decode("utf-8", "replace")}
        _FakeGateway.seen.append({"path": self.path, "body": body})
        self._reply({"status": 200})


@pytest.fixture
def gateway():
    """Ephemeral loopback gateway; returns ``(url, seen)``."""
    _FakeGateway.seen = []
    _FakeGateway.status = 200
    _FakeGateway.response = {
        "success": True,
        "status": "activated",
        "system_id": AGENT_SCOPE_SID,
        "email_address": ADDR,
        "expires_at": "2026-12-31T00:00:00Z",
        "did_anchor_id": "did-anchor-1",
        "did_state": "bound",
        "issuer_did": "did:web:gw.test",
        "kind": "new",
    }
    srv = ThreadingHTTPServer(("127.0.0.1", 0), _FakeGateway)
    th = threading.Thread(target=srv.serve_forever, daemon=True)
    th.start()
    try:
        yield f"http://127.0.0.1:{srv.server_address[1]}", _FakeGateway.seen
    finally:
        srv.shutdown()
        srv.server_close()
        th.join(5.0)


@pytest.fixture
def hermes_home(tmp_path, monkeypatch):
    """Fully private HOME + AIMAIL_HOME (no host state can leak in)."""
    from aimail.com import host_identity as _asid

    home = tmp_path / "home"
    ai = tmp_path / "aimail-home"
    workspace = tmp_path / "workspace"
    home.mkdir()
    ai.mkdir()
    workspace.mkdir()
    monkeypatch.setenv("HOME", str(home))
    monkeypatch.setenv("AIMAIL_HOME", str(ai))
    monkeypatch.delenv("AIMAIL_AGENT_SYSTEM_ID", raising=False)
    monkeypatch.delenv("AIMAIL_GW_URL", raising=False)
    _asid.set_agent_home_resolver(None)
    _asid.reset_for_tests()
    host = _asid.initialize_host_identity(str(home), write_trust_roots_file(home))
    saved_provider = base._BINDING_CONTEXT_PROVIDER
    base.set_binding_context_provider(lambda: {
        "host_did": host["host_did"],
        "host_id": host["host_id"],
        "workspace_path": str(workspace),
        "address_model": "multi",
    })
    try:
        yield {"home": home, "aimail": ai, "tmp": tmp_path, "workspace": workspace}
    finally:
        base._BINDING_CONTEXT_PROVIDER = saved_provider
        _asid.set_agent_home_resolver(None)
        _asid.reset_for_tests()


def _mode(p: Path) -> int:
    return stat.S_IMODE(p.stat().st_mode)


def _binding(hermes_home) -> Path:
    hits = list((hermes_home["aimail"] / "systems" / AGENT_SCOPE_SID).glob(
        "*/" + BINDING_FILE))
    assert len(hits) == 1, f"expected exactly one binding, got {hits}"
    return hits[0]


def _pointer(profile_home: Path) -> Path:
    return profile_home / POINTER_FILE


# ── 1. success: binding 0600 + isomorphic fields + shared_addr_ id ─────────

def test_activation_lands_private_binding_with_register_isomorphic_fields(
        hermes_home, gateway):
    url, seen = gateway
    pf = hermes_home["tmp"] / "deer" / ".deer-flow"

    res = activate_address_code("addr-CODE", ADDR, gateway_url=url,
                                profile_home=str(pf))

    assert res["success"] is True, res
    assert res["system_id"].startswith("shared_addr_"), res["system_id"]
    assert res["email_address"] == ADDR
    assert res["expires_at"] == "2026-12-31T00:00:00Z"

    # the wire call really happened, lowercased address (pull matches exact SQL)
    # 2026-10-01 owner Plan A (Activation Station): after activation, one extra **narrow sync** aligns the local secret to the gateway
    # (Defect 10: gateway holds another key ⇒ D2B sides never equal) ⇒ gateway call 1 time → 2 times.
    # First call (activation) asserts no change; second call must be PUT system-domains and **carry the same secret persisted to disk**.
    assert len(seen) == 1, seen
    assert seen[0]["path"] == "/api/v1/activate-address-code"
    assert seen[0]["body"]["code"] == "addr-CODE"
    assert seen[0]["body"]["email_address"] == ADDR.lower()
    assert str(seen[0]["body"]["did"]).startswith("did:key:z")
    assert seen[0]["body"]["key_agreement_public_key"]
    assert seen[0]["body"]["proof_signature"]

    p = _binding(hermes_home)
    assert res["config_path"] == str(p)
    assert _mode(p) == 0o600, oct(_mode(p))
    assert _mode(p.parent) == 0o700, oct(_mode(p.parent))
    cfg = json.loads(p.read_text())
    assert cfg["agent_id"] == "agent.demo"    # defaults to the local-part
    assert cfg["email"] == ADDR
    assert cfg["gateway_url"] == url
    assert cfg["domain"] == "example.test"
    assert cfg["system_id"] == AGENT_SCOPE_SID
    assert cfg["did_mail"] == seen[0]["body"]["did"]
    assert cfg["did_anchor_id"] == "did-anchor-1"
    assert "api_key" not in cfg
    assert cfg["expires_at"] == "2026-12-31T00:00:00Z"
    # Provenance stamp (2026-11-25): activation is the only path that mints a binding, and the
    # stamp is what lets pysdk/aimail/com/binding.py report a hand-written file.
    assert cfg["binding_source"] == "activate-address-code"
    assert cfg["activated_at"]
    # a real RFC3339 instant, not a constant
    from datetime import datetime
    datetime.fromisoformat(cfg["activated_at"].replace("Z", "+00:00"))
    # no local inbound endpoint in the binding: the retired push path owned those fields
    assert not [k for k in cfg if k.startswith("webhook")], cfg
    # the shared binding format: JSON indent=2, UTF-8 as-is, trailing newline
    assert p.read_text() == json.dumps(cfg, indent=2, ensure_ascii=False) + "\n"
    # the gateway was never asked to store an inbound endpoint either
    assert all("webhook" not in k for k in seen[0]["body"]), seen[0]["body"]
    # the atomic writer must not leave a partially-written tmp behind
    assert not (p.parent / (p.name + ".tmp")).exists()


def test_agent_scope_prefix_is_what_enables_the_pull_entry(hermes_home, gateway):
    """Wiring proof: the persisted sid drives ``is_agent_scope_binding``."""
    url, _ = gateway
    res = activate_address_code("c", ADDR, gateway_url=url)
    cfg = json.loads(_binding(hermes_home).read_text())
    assert cfg["system_id"] == res["system_id"]
    assert base.is_agent_scope_binding(cfg) is True
    assert base.resolve_agent_pull_settings(cfg, env={})["enabled"] is True


def test_gateway_connection_file_is_agent_scope_and_never_clobbers(
        hermes_home, gateway):
    url, _ = gateway
    activate_address_code("c", ADDR, gateway_url=url)

    gp = hermes_home["aimail"] / "systems" / AGENT_SCOPE_SID / "aimail_gateway.json"
    assert _mode(gp) == 0o600
    got = json.loads(gp.read_text())
    assert got == {"gateway_url": url, "system_id": AGENT_SCOPE_SID,
                   "domain": "example.test", "scope": "agent"}
    # the agent key lives in ONE place only — never in this connection file
    assert "api_key" not in got and "admin_key" not in got

    # create-if-absent: an existing system file stays; legacy credential fields are ignored on load
    gp.write_text('{"gateway_url": "http://old", "system_name": "keep-me", "admin_key": "legacy"}')
    activate_address_code("c2", ADDR, gateway_url=url)
    kept = json.loads(gp.read_text())
    assert kept["gateway_url"] == "http://old"
    assert kept["system_name"] == "keep-me"
    loaded = base._load_gateway_config(AGENT_SCOPE_SID)
    assert loaded["gateway_url"] == "http://old"
    assert "admin_key" not in loaded


# ── 2. the pointer really lands at profile_home/POINTER_FILE ───────────────

def test_pointer_is_written_private_and_correct(hermes_home, gateway):
    url, _ = gateway
    pf = hermes_home["tmp"] / "deer" / ".deer-flow"

    res = activate_address_code("c", ADDR, gateway_url=url,
                                profile_home=str(pf))

    assert res["pointer_written"] is True
    ptr = _pointer(pf)
    assert res["pointer_path"] == str(ptr)
    assert ptr.is_file(), f"pointer not landed at {ptr}"
    assert _mode(ptr) == 0o600, oct(_mode(ptr))
    assert _mode(ptr.parent) == 0o700, oct(_mode(ptr.parent))
    assert json.loads(ptr.read_text()) == {"system_id": AGENT_SCOPE_SID,
                                           "email": ADDR}
    assert not (ptr.parent / (ptr.name + ".tmp")).exists()


def test_pointer_home_expands_tilde_and_absolutises_relative_paths(
        hermes_home, gateway, monkeypatch):
    url, _ = gateway

    # `~` → $HOME (which is the scratch dir), never the operator's real home
    res = activate_address_code("c", ADDR, gateway_url=url, profile_home="~/pf")
    assert res["pointer_path"] == str(hermes_home["home"] / "pf" / POINTER_FILE)
    assert json.loads(_pointer(hermes_home["home"] / "pf").read_text()) == {
        "system_id": AGENT_SCOPE_SID, "email": ADDR}

    # relative → absolute against the *current* cwd, not left relative
    monkeypatch.chdir(hermes_home["tmp"])
    res = activate_address_code("c", ADDR, gateway_url=url, profile_home="relhome")
    want = hermes_home["tmp"] / "relhome" / POINTER_FILE
    assert res["pointer_path"] == str(want)
    assert want.is_file()


def test_pointer_omitted_skips_pointer_but_keeps_the_binding(hermes_home, gateway):
    url, _ = gateway
    res = activate_address_code("c", ADDR, gateway_url=url)

    assert res["success"] is True
    assert res["pointer_written"] is False and res["pointer_path"] == ""
    assert _binding(hermes_home).is_file()          # binding still landed
    assert list(hermes_home["tmp"].rglob(POINTER_FILE)) == []


def test_gateway_url_falls_back_to_env(hermes_home, gateway, monkeypatch):
    url, _ = gateway
    monkeypatch.setenv("AIMAIL_GW_URL", url)
    pf = hermes_home["tmp"] / "pf"
    res = activate_address_code("c", ADDR, profile_home=str(pf))
    assert res["success"] is True and _pointer(pf).is_file()


def test_missing_gateway_url_is_an_error(hermes_home, gateway):
    with pytest.raises(ValueError):
        activate_address_code("c", ADDR)


# ── 3. failure ⇒ nothing persisted ─────────────────────────────────────────

def test_rejected_code_persists_nothing(hermes_home, gateway):
    url, _ = gateway
    _FakeGateway.status = 400
    _FakeGateway.response = {"error": "code expired"}   # no raw_key ⇒ failure
    pf = hermes_home["tmp"] / "pf"

    res = activate_address_code("bad", ADDR, gateway_url=url,
                                profile_home=str(pf))

    assert res["success"] is False and res["status"] == 400, res
    assert "code expired" in res["error"]
    assert not (hermes_home["aimail"] / "systems" / AGENT_SCOPE_SID).exists()
    assert not _pointer(pf).exists()
    assert list(hermes_home["aimail"].rglob(BINDING_FILE)) == []


# ── 4. MCP-facing wire parameter is really wired ───────────────────────────

def test_mcp_tool_wrapper_drives_the_same_chain(hermes_home, gateway):
    """The registry advertises ``profile_home``; the wrapper must honour it."""
    url, _ = gateway
    pf = hermes_home["tmp"] / "mcp-home"

    out = mcp.tool_activate_address_code({
        "code": "addr-CODE", "address": ADDR,
        "gateway_url": url, "profile_home": str(pf),
    })

    assert out["ok"] is True, out
    assert out["pointer_written"] is True
    assert out["system_id"].startswith("shared_addr_")
    assert json.loads(_pointer(pf).read_text()) == {
        "system_id": AGENT_SCOPE_SID, "email": ADDR}
    assert _binding(hermes_home).is_file()


def test_mcp_registry_advertises_aimail_address(hermes_home):
    """Discoverability: the agent-visible tool is aimail_address and its
    schema carries NO profile parameter (owner ruling 2026-10-27: the
    pointer is owned by the executing profile, auto-resolved)."""
    tool = next(t for t in mcp.TOOLS if t["name"] == "aimail_address")
    props = tool["inputSchema"]["properties"]
    assert set(props) == {"action", "code", "email", "gateway_url", "workspace_path"}, sorted(props)
    assert "profile" not in " ".join(props) and "profile_home" not in props
    assert props["action"]["enum"] == ["bind", "pause", "resume", "unbind", "move"]
    assert tool["inputSchema"]["required"] == ["action", "email"]
    # The legacy alias handler still exists (call-surface compatibility)
    # but is NOT advertised as a tool.
    assert "activate_address_code" in mcp.HANDLERS
    assert not any(t["name"] == "activate_address_code" for t in mcp.TOOLS)


# ── 5. manager = the value the gateway stored (first source) ───────────────

@pytest.fixture(autouse=True)
def _isolate_agent_ctx():
    """Every test here activates an address, and activation injects the agent
    context into the shared core (G2). Snapshot/clear/restore so neither the
    process globals nor the AIMAIL_AGENT_* env can leak into other test files."""
    saved = (base._ACTIVE_AGENT_CONFIG, base._CONFIG_LOADER, base._CONFIG_RESOLVER)
    saved_env = {k: os.environ.get(k) for k in
                 ("AIMAIL_AGENT_EMAIL", "AIMAIL_AGENT_ID", "AIMAIL_SYSTEM_ID")}
    base._ACTIVE_AGENT_CONFIG = None
    base._CONFIG_LOADER = None
    base._CONFIG_RESOLVER = None
    for k in saved_env:
        os.environ.pop(k, None)
    yield
    base._ACTIVE_AGENT_CONFIG, base._CONFIG_LOADER, base._CONFIG_RESOLVER = saved
    for k, v in saved_env.items():
        if v is None:
            os.environ.pop(k, None)
        else:
            os.environ[k] = v


def test_binding_carries_the_manager_the_gateway_stored(hermes_home, gateway):
    """The activation response is the agent-side first source for the manager:
    the gateway returns the value it wrote in that transaction, and the binding
    keeps it so manage_contacts(add) has a recipient (no later whoami guess)."""
    url, _ = gateway
    _FakeGateway.response = {**_FakeGateway.response,
                             "manager_address": "mgr@example.test"}

    res = activate_address_code("c", ADDR, gateway_url=url)

    assert res["manager_address"] == "mgr@example.test", res
    assert json.loads(_binding(hermes_home).read_text())["manager_address"] == \
        "mgr@example.test"


def test_binding_omits_manager_when_the_gateway_has_none(hermes_home, gateway):
    url, _ = gateway
    _FakeGateway.response = {**_FakeGateway.response, "manager_address": ""}

    activate_address_code("c", ADDR, gateway_url=url)

    assert not json.loads(_binding(hermes_home).read_text()).get("manager_address")


# ── 6. activation fires the pull hook, but never rewrites process identity ─

def test_activation_fires_pull_hook_without_installing_process_context(hermes_home, gateway):
    """H-08: activation only starts the pull runtime. It must NOT install the new binding as
    the process-wide agent context (that would re-point every later multi-profile tool call)."""
    url, _ = gateway
    assert base._load_profile_config() is None
    seen = []
    base.register_binding_created_hook(seen.append)
    try:
        res = activate_address_code("c", ADDR, gateway_url=url)
    finally:
        base.unregister_binding_created_hook(seen.append)

    assert res["success"] is True
    assert any(str(c.get("email") or "") == ADDR for c in seen), seen
    assert base._load_profile_config() is None
    assert base._CONFIG_LOADER is None
    assert "AIMAIL_AGENT_EMAIL" not in os.environ
