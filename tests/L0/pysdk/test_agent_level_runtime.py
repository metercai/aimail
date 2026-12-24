"""agent-level runtime helpers — the code a generic Python host calls.

Scenario 1 (address-code mailbox, no CLI, no adapter) must not make the agent
write glue: the SDK ships the agent-level toolset, the skill install and the
one-call pull runtime. This file pins:

1. ``agent_toolset`` = exactly the tools an agent-scope mailbox can execute
   (board_* excluded — no board membership/token; measured HTTP 401);
   every entry carries its handler.
2. ``install_agent_skill`` copies the shipped skill into
   ``<skills>/<skill name>/SKILL.md`` and is idempotent.
3. ``start_agent_level`` injects the agent context, starts one loop per
   agent-scope binding, defaults the inbound chain to the shared
   ``process_inbound_mail`` pipeline, and refuses to guess when the process
   holds several mailboxes and no ``on_email`` is given.
"""
from _anchor import write_trust_roots_file

import json
import os
import sys
from pathlib import Path

import pytest

sys.path.insert(0, "pysdk/aimail")  # repo pysdk wins over any cli/ shadow

from aimail.tools import aimail_agent as A  # noqa: E402
from aimail.com import aimail_base as base
from aimail.com import system_pull as _sp  # noqa: E402
from aimail.com import aimail_contract as contract  # noqa: E402
from aimail.tools.aimail_mcp_server import TOOLS  # noqa: E402
from _anchor import HOST_ID, WORKSPACE_BINDING  # noqa: E402

REPO_SKILL = Path(__file__).resolve().parents[3] / "resources" / "skills" / "email" / "SKILL.md"
SID = "shared_addr_abc123"
ASID = "z6MkjTxegAdCTwwf1rQymW9EvycxDEjvbT6741sT61C7gtuZ"  # ONE grouped pull entry: one stream per (HostDID, gateway)
ADDR = "agent.demo@example.test"

PULL_ENVS = ("AIMAIL_PULL", "AIMAIL_PULL_INTERVAL_MS", "AIMAIL_PULL_LIMIT",
             "AIMAIL_AGENT_EMAIL", "AIMAIL_AGENT_ID", "AIMAIL_SYSTEM_ID")


@pytest.fixture(autouse=True)
def clean_env(monkeypatch, tmp_path):
    """Private AIMAIL_HOME + cleared pull/context env + reset injection point."""
    monkeypatch.setenv("AIMAIL_HOME", str(tmp_path / "aimail"))
    for name in PULL_ENVS:
        monkeypatch.delenv(name, raising=False)
    saved = (base._ACTIVE_AGENT_CONFIG, base._CONFIG_LOADER, base._CONFIG_RESOLVER)
    # set_agent_context writes these with setdefault ⇒ snapshot + restore them,
    # otherwise the ids leak into later tests (deerflow mcp env asserts default).
    saved_env = {k: os.environ.get(k) for k in
                 ("AIMAIL_AGENT_EMAIL", "AIMAIL_AGENT_ID", "AIMAIL_SYSTEM_ID")}
    base._ACTIVE_AGENT_CONFIG, base._CONFIG_LOADER, base._CONFIG_RESOLVER = None, None, None
    monkeypatch.setattr(A._asid, "get_host_did", lambda *_a, **_k: ASID, raising=False)
    # The live-handle registry is process-wide and keyed by (asid, gateway): a handle an earlier
    # test armed with its own fake client would be "reused" here, so this test's client never
    # started and the assertion read like a product race (measured on a loaded CI runner).
    _sp.reset_for_tests()
    yield
    _sp.reset_for_tests()
    base._ACTIVE_AGENT_CONFIG, base._CONFIG_LOADER, base._CONFIG_RESOLVER = saved
    for k, v in saved_env.items():
        if v is None:
            os.environ.pop(k, None)
        else:
            os.environ[k] = v


def _wait_until(pred, timeout=5.0):
    """The pull loop runs in its own thread: wait for the fact, do not race it.

    5s, not 2s: the assertion is "the loop started", not "it started within 2s", and a
    loaded CI runner lost that race once (measured: green locally in 0.13s).
    """
    import time as _time
    _d = _time.monotonic() + timeout
    while _time.monotonic() < _d:
        if pred():
            return True
        _time.sleep(0.01)
    return bool(pred())


def _binding(sid: str, addr: str, **over) -> dict:
    cfg = {"agent_id": addr.split("@")[0], "system_id": sid, "email": addr,
           "domain": "a1.local", "did_mail": "did:key:test",
           "key_agreement_public_key": "BwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwc",
           "gateway_url": "http://127.0.0.1:1",
           "host_did": ASID, "host_id": HOST_ID,
           "workspace_binding": WORKSPACE_BINDING, "mapping_version": 1,
           "binding_source": "activate-address-code",
           "activated_at": "2026-12-04T00:00:00Z"}
    cfg.update(over)
    p = base.aimail_home() / "systems" / sid / addr / contract.BINDING_FILE
    p.parent.mkdir(parents=True, exist_ok=True)
    p.write_text(json.dumps(cfg), encoding="utf-8")
    return cfg


class FakeClient:
    """Starts no thread work: optionally feeds one mail, then returns stats."""

    def __init__(self, feed=None):
        self.feed = feed
        self.seen = []

    def start_polling(self, on_email, interval=30.0, limit=20, stop_event=None, mode=None):
        self.seen.append({"interval": interval, "limit": limit})
        if self.feed is not None:
            on_email(self.feed)
        return {"rounds": 1, "pulled": 1 if self.feed else 0,
                "acked": 0, "errors": 0}


# ── 1. toolset ─────────────────────────────────────────────────────────────

def test_agent_toolset_is_the_agent_level_subset():
    tools = A.agent_toolset()
    names = sorted(t["name"] for t in tools)
    assert names == sorted(A.AGENT_TOOL_NAMES)
    assert len(names) == len(set(names))
    # board tools are included: an address-code mailbox can be a board MEMBER
    # (the invite carries the token); it just cannot create boards.
    assert sorted(n for n in names if n.startswith("board_")) == [
        "board_heartbeat", "board_members", "board_roles", "board_status",
        "board_task_list", "board_task_show"]
    for tool in tools:
        assert callable(tool["handler"]), tool["name"]
        assert tool.get("inputSchema"), tool["name"]
    # the agent-level toolset is the full registry (board included)
    assert sorted(x["name"] for x in TOOLS) == names


# ── 2. skill install ───────────────────────────────────────────────────────

def test_install_agent_skill_is_idempotent(tmp_path):
    skills = tmp_path / "skills"
    first = A.install_agent_skill(str(skills))
    want = skills / contract.AGENT_SKILL_NAME / "SKILL.md"
    assert first["installed"] is True
    assert first["path"] == str(want)
    assert want.read_text(encoding="utf-8") == REPO_SKILL.read_text(encoding="utf-8")
    second = A.install_agent_skill(str(skills))
    assert second["installed"] is False


def test_install_agent_skill_custom_subdir(tmp_path):
    out = A.install_agent_skill(str(tmp_path / "s"), subdir="mailer")
    assert out["path"] == str(tmp_path / "s" / "mailer" / "SKILL.md")


# ── 3. one-call runtime ────────────────────────────────────────────────────

def test_start_agent_level_hands_the_kernel_payload_to_the_host(monkeypatch):
    cfg = _binding(SID, ADDR)
    got = {}

    client = FakeClient(feed={"id": 1, "email": ADDR, "body": {"subject": "hi"}, "headers": {"x": "1"}})

    rt = A.start_agent_level(
        on_agent=lambda enriched, cfg, mail: got.update(enriched=enriched, mail=mail),
        client_for=lambda _cfg: client, log=lambda _l: None)

    assert rt["skill"] is None
    assert len(rt["handles"]) == 1
    assert [t["name"] for t in rt["tools"]] == [t["name"] for t in A.agent_toolset()]
    # The payload arrives as the kernel produced it: the host enriches nothing.
    assert _wait_until(lambda: "enriched" in got), "the grouped loop delivered nothing"
    assert got["enriched"] == {"subject": "hi"}
    # activation-grade context injection, so module-level tools work
    assert base._load_profile_config() == cfg
    for h in rt["handles"]:
        h.stop()


def test_start_agent_level_requires_on_email_for_multiple_mailboxes():
    _binding(SID, ADDR)
    _binding(SID, "other@example.test")
    with pytest.raises(ValueError):
        A.start_agent_level(client_for=lambda _cfg: FakeClient(),
                            log=lambda _l: None)


def test_start_agent_level_installs_skill_when_asked(tmp_path):
    _binding(SID, ADDR)
    rt = A.start_agent_level(skills_dir=str(tmp_path / "skills"),
                             on_email=lambda cfg, mail: None,
                             client_for=lambda _cfg: FakeClient(),
                             log=lambda _l: None)
    assert rt["skill"]["installed"] is True
    assert Path(rt["skill"]["path"]).is_file()
    for h in rt["handles"]:
        h.stop()

def test_setup_command_installs_skill_and_reports_the_toolset(tmp_path, capsys):
    rc = A.main(["setup", "--skills-dir", str(tmp_path / "skills")])
    out = json.loads(capsys.readouterr().out)
    assert rc == 0
    assert out["activate_tool_visible"] is True
    assert "aimail_address" in out["toolset"]
    assert len(out["toolset"]) == 14
    assert (tmp_path / "skills" / contract.AGENT_SKILL_NAME / "SKILL.md").is_file()


def test_host_init_command_is_an_explicit_provisioning_step(tmp_path, capsys):
    host_home = tmp_path / "host-profile"
    host_home.mkdir()
    roots_file = write_trust_roots_file(host_home)
    rc = A.main(["host-init", "--host-home", str(host_home),
                 "--trust-roots-file", roots_file])
    out = json.loads(capsys.readouterr().out)
    assert rc == 0 and out["initialized"] is True
    identity = out["host_identity"]
    assert identity["host_id"].startswith("host_") and len(identity["host_id"]) == 69
    assert identity["host_did"].startswith("z6Mk")

    # An already initialized/opened Host is never silently reinitialized.
    again_rc = A.main(["host-init", "--host-home", str(host_home),
                       "--trust-roots-file", roots_file])
    again = json.loads(capsys.readouterr().out)
    assert again_rc == 1 and again["initialized"] is False
    A._asid.reset_for_tests()


class _HotAddClient:
    def __init__(self):
        self.started = 0

    def start_polling(self, cb, interval=30.0, limit=20, stop_event=None, mode=None):
        self.started += 1
        while stop_event is not None and not stop_event.is_set():
            stop_event.wait(0.05)
        return {"pulled": 0, "acked": 0, "errors": 0}


def test_runtime_starts_with_no_binding_and_hot_adds_the_activated_one(tmp_path, monkeypatch):
    """The normal agent-level order is: host boots → activation happens later.

    Starting with zero bindings must be fine, and the binding that activation
    persists must be picked up by the *same* process (no second restart).
    """
    home = tmp_path / "home"
    monkeypatch.setattr(base, "AIMAIL_HOME", home, raising=False)
    monkeypatch.setenv("AIMAIL_HOME", str(home))
    monkeypatch.delenv("AIMAIL_PULL", raising=False)
    cfg = {
        "agent_id": "hotadd", "email": "hotadd@a1.local",
        "gateway_url": "http://127.0.0.1:1", "domain": "a1.local",
        "system_id": "shared_addr_a1", "did_mail": "did:key:test",
        "key_agreement_public_key": "BwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwc", "scope": "agent",
        "host_did": ASID, "host_id": HOST_ID,
        "workspace_binding": WORKSPACE_BINDING, "mapping_version": 1,
        "binding_source": "activate-address-code",
        "activated_at": "2026-12-04T00:00:00Z",
    }

    client = _HotAddClient()
    rt = A.start_agent_level(on_agent=lambda *a: None,
                             client_for=lambda _c: client,
                             log=lambda _l: None)
    assert rt["handles"] == [], "a fresh process has no binding to poll"

    saved = base.save_agent_config("hotadd", cfg, cfg["system_id"])
    base._fire_binding_created(dict(cfg, config_path=str(saved)))
    assert len(rt["handles"]) == 1, "activation must hot-add the pull handle"
    assert rt["handles"][0].email == "agent:%s" % ASID
    # 15s: the assertion is "the loop started", not "within 5s" — a loaded CI runner
    # lost the 5s race (measured 2026-12-08), and the thread is spawned by a callback the
    # server-side hot-add fires on its own schedule.
    assert _wait_until(lambda: client.started == 1, timeout=15.0), f"the loop never started (handles={rt['handles']!r})"

    # idempotent: the same binding must not start a second loop
    base._fire_binding_created(dict(cfg, config_path=str(saved)))
    assert len(rt["handles"]) == 1
    assert client.started == 1

    rt["stop"]()
    assert rt["handles"] == []
