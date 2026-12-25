"""hermes multiplex = one agent system, many workspaces (owner ruling 2026-11-29).

A multiplexed gateway serves several profiles in one process and routes an inbound event to the profile
that owns it (`gateway.profile_routes`: `user_id` 16 / `thread_id` 8 / `chat_id` 4 / `guild_id` 2, most
specific wins, then `_profile_runtime_scope` runs the turn there). Consequences the SDK must honour:

* the HostDID is the MACHINE's (one per gateway), not the profile's — otherwise each profile
  would be its own agent system and need its own stream;
* an address belongs to a profile by ROUTE, so the anchor of a delivery is the routed profile's
  workspace, resolved per event (not once at plugin register);
* the address travels in the event's `user_id`, which is the field `profile_routes` matches;
* an address moving to another profile is a route change: the same stream keeps pulling, the turn
  lands in the new workspace, and the old thread's anchor mismatch is recorded as `anchor-moved`.
"""
from __future__ import annotations

from _anchor import write_trust_roots_file

import json
import sys
from pathlib import Path

import pytest
from aimail.com.aimail_contract import BINDING_FILE  # single source of the binding file name

REPO = Path(__file__).resolve().parents[3]
sys.path.insert(0, str(REPO / "pysdk/aimail"))

from aimail.hosts.hermes_plugin import identity  # noqa: E402
from aimail.hosts.hermes_plugin.runtime import HermesRuntime  # noqa: E402
from aimail.com import host_identity as _asid  # noqa: E402
from aimail.com import thread as thread_mod  # noqa: E402


@pytest.fixture()
def machine(tmp_path, monkeypatch):
    """A machine home with a gateway config: multiplex on, one address routed to `l2b`."""
    monkeypatch.setenv("AIMAIL_MACHINE_HOME", str(tmp_path))
    monkeypatch.setenv("AIMAIL_HOME", str(tmp_path / "aimail"))
    _asid.reset_for_tests()
    _asid.initialize_host_identity(str(tmp_path), write_trust_roots_file(tmp_path))
    (tmp_path / "config.yaml").write_text(
        "gateway:\n"
        "  multiplex_profiles: true\n"
        "  profile_routes:\n"
        "    - {platform: aimail, user_id: owner@test.local, profile: l2b}\n"
        "    - {platform: telegram, user_id: someone, profile: l2b}\n"
        "    - {platform: aimail, user_id: off@test.local, profile: l2b, enabled: false}\n",
        encoding="utf-8")
    return tmp_path


class Bridge:
    def __init__(self, accepted=True):
        self.accepted = accepted
        self.calls = []

    def deliver(self, *, text, chat_id, meta=None, user_id=""):
        self.calls.append({"chat_id": chat_id, "user_id": user_id, "meta": meta or {}})
        return self.accepted


def _deliver(rt, address, message_id="<m1@ext>", **route):
    """One kernel delivery, as the pull loop hands it over.

    `route` carries what the kernel decided (`session_id`, `resolution`, `moved_from`); a test that
    wants the host's reaction to a routed move must say so, because the host no longer decides it.
    """
    payload = {"subject": "Hi", "from": "x@ext", "body": "b", "message_id": message_id}
    mail = {"id": 1, "email": address, "headers": {}, "body": payload,
            "session_id": "", "resolution": "new", "moved_from": ""}
    mail.update(route)
    return rt.deliver({"email": address, "gateway_url": "http://gw"}, mail)


def test_host_did_and_host_id_are_shared_across_profiles_of_one_gateway(machine, monkeypatch, tmp_path):
    monkeypatch.setenv("AIMAIL_HOME", str(tmp_path / "aimail"))
    a = identity.host_did(None, str(machine))
    b = identity.host_did(None, str(machine / "profiles" / "l2b"))
    assert a == b, "one gateway ⇒ one client key; a per-profile id forces a stream per profile"
    assert a.startswith("z6Mk")
    # One gateway instance is one Host for the same reason: multiplex keeps one Host identity and
    # isolates profiles by their per-workspace binding ownership, not by minting a Host per profile.
    ha = identity.host_id(None, str(machine))
    hb = identity.host_id(None, str(machine / "profiles" / "l2b"))
    assert ha == hb and ha.startswith("did:key:")


def test_routes_are_read_from_the_owner_config(machine):
    assert identity.multiplexed() is True
    assert identity.route_profile("OWNER@test.local") == "l2b"
    assert identity.route_profile("nobody@test.local") == "default"
    # A route for another platform must not re-home our mail.
    assert identity.route_profile("someone") == "default"
    # A disabled route is inert.
    assert identity.route_profile("off@test.local") == "default"
    assert identity.profile_home("l2b") == str(machine / "profiles" / "l2b")
    assert identity.profile_home("default") == str(machine)


def test_a_single_profile_gateway_stays_single(machine):
    (machine / "config.yaml").write_text("gateway:\n  multiplex_profiles: false\n", encoding="utf-8")
    assert identity.multiplexed() is False
    assert identity.route_profile("owner@test.local") == "default"


def test_delivery_runs_in_the_routed_workspace(machine):
    bridge = Bridge()
    rt = HermesRuntime(bridge, agent_home=str(machine))
    _deliver(rt, "owner@test.local")
    routed_anchor = thread_mod.anchor_of("owner@test.local", str(machine / "profiles" / "l2b"))
    assert bridge.calls[0]["user_id"] == "owner@test.local"
    assert bridge.calls[0]["chat_id"] == thread_mod.chat_id_for("m1@ext", routed_anchor)
    other = Bridge()
    _deliver(HermesRuntime(other, agent_home=str(machine)),
             "nobody@test.local")
    default_anchor = thread_mod.anchor_of("nobody@test.local", str(machine))
    assert other.calls[0]["chat_id"] == thread_mod.chat_id_for("m1@ext", default_anchor)


def test_a_route_change_is_an_anchor_move(machine, monkeypatch):
    monkeypatch.setenv("AIMAIL_HOME", str(machine / "aimail"))
    address = "owner@test.local"
    # First the address lives in the default profile (no route yet).
    (machine / "config.yaml").write_text("gateway:\n  multiplex_profiles: true\n", encoding="utf-8")
    rt = HermesRuntime(Bridge(), agent_home=str(machine))
    _deliver(rt, address, "<m1@ext>")
    first = rt._bridge.calls[0]["chat_id"]  # noqa: SLF001 - the evidence is the call

    # Then it is routed to profile l2b: same stream, different workspace ⇒ the old edge is abandoned.
    (machine / "config.yaml").write_text(
        "gateway:\n  multiplex_profiles: true\n  profile_routes:\n"
        "    - {platform: aimail, user_id: owner@test.local, profile: l2b}\n", encoding="utf-8")
    bridge = Bridge()
    rt2 = HermesRuntime(bridge, agent_home=str(machine))
    # Same thread root (the mail is a reply in that thread), new workspace: the kernel abandons the
    # old edge and says so — the host's job is to record the marker, not to notice the move.
    _deliver(rt2, address, "<m1@ext>", resolution="anchor-moved",
             moved_from="deadbeefdeadbeef")
    assert bridge.calls[0]["chat_id"] != first, "a routed move must not reuse the old workspace's session"

    ledger = machine / "aimail"
    moved = []
    for path in ledger.rglob("agentmail.log"):
        for line in path.read_text(encoding="utf-8").splitlines():
            rec = json.loads(line)
            if rec.get("event") == "anchor" and rec.get("moved"):
                moved.append(rec)
    assert moved, "the abandonment must be recorded (a silent re-rank is unobservable to ops)"
    assert moved[-1]["edge"] == "thread"
    assert moved[-1]["moved_from"], "the marker must name the foreign anchor"


def test_a_binding_is_found_by_its_exact_address(machine, monkeypatch):
    """The reply path names the mailbox, so nothing has to be inferred from routing or the profile."""
    home = machine / "aimail"
    monkeypatch.setenv("AIMAIL_HOME", str(home))
    leaf = home / "systems" / "system-1" / "owner_test.local"
    leaf.mkdir(parents=True)
    (leaf / BINDING_FILE).write_text(
        json.dumps({"email": "owner@test.local", "system_id": "system-1",
                    "api_key": "k", "gateway_url": "http://gw"}), encoding="utf-8")
    assert identity.config_for_address("OWNER@test.local")["api_key"] == "k"
    assert identity.config_for_address("nobody@test.local") is None
    assert identity.config_for_address("") is None
