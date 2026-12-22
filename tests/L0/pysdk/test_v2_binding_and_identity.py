# -*- coding: utf-8 -*-
"""V2 core: AgentSystemId derivation and binding selection/grouping (contract §5/§6).

These pin the behaviours the release must keep, mirroring the TS suite item by item
(``agent-system-id`` / ``poll-entry`` / ``stream/plan``) so a py/ts drift is a red test
rather than a field bug.
"""
import json
import os

import pytest

from aimail.com import aimail_base as base
from aimail.com import agent_system_id as asid_mod
from aimail.com import binding as binding_mod
from _anchor import ACTIVATION_STAMP, ANCHOR_PATH, HOST_ID, WORKSPACE_BINDING  # noqa: E402


# ── Host identity (SelfIdentity stable HostID + current HostDID) ─────────────────

def _profile(tmp_path, name="profile"):
    path = tmp_path / name
    path.mkdir(exist_ok=True)
    return str(path)


def test_host_identity_is_stable_and_prefixed(tmp_path, monkeypatch):
    monkeypatch.setenv("AIMAIL_HOME", str(tmp_path / "aimail"))
    monkeypatch.setenv("AIMAIL_HARDWARE_FINGERPRINT", "fp-host")
    profile = _profile(tmp_path)
    asid_mod.reset_for_tests()
    host = asid_mod.get_host_identity(profile)
    assert host["host_id"].startswith("host_") and len(host["host_id"]) == 69
    assert host["host_did"].startswith("z6Mk")
    assert asid_mod.derive_host_id(profile) == host["host_id"]
    asid_mod.reset_for_tests()
    assert asid_mod.get_host_identity(profile) == host


def test_host_id_changes_with_home_and_fingerprint(tmp_path, monkeypatch):
    monkeypatch.setenv("AIMAIL_HOME", str(tmp_path / "aimail"))
    one_profile = _profile(tmp_path, "home-a")
    other_profile = _profile(tmp_path, "home-b")

    def ident(profile, fp):
        monkeypatch.setenv("AIMAIL_HARDWARE_FINGERPRINT", fp)
        asid_mod.reset_for_tests()
        return asid_mod.get_host_identity(profile)

    one = ident(one_profile, "fp-1")
    other_home = ident(other_profile, "fp-1")
    other_fp = ident(one_profile, "fp-2")
    assert len({one["host_id"], other_home["host_id"], other_fp["host_id"]}) == 3
    # The HostDID is the current key; the HostID is the stable identity.
    assert one["host_id"] != other_home["host_id"]


def test_missing_host_home_fails_closed(tmp_path):
    with pytest.raises(Exception):
        asid_mod.derive_host_id(str(tmp_path / "missing-profile"))


def test_lost_host_key_rekeys_under_the_same_host_id(tmp_path, monkeypatch):
    monkeypatch.setenv("AIMAIL_HOME", str(tmp_path / "aimail"))
    monkeypatch.setenv("AIMAIL_HARDWARE_FINGERPRINT", "fp-rekey")
    profile = _profile(tmp_path)
    asid_mod.reset_for_tests()
    first = asid_mod.get_host_identity(profile)
    seeds = list(
        (tmp_path / "aimail" / "hosts" / first["host_id"] / "did" / "keys").glob("*/seed")
    )
    assert seeds, "the Host SelfIdentity should have a local key seed"
    for seed in seeds:
        seed.unlink()

    asid_mod.reset_for_tests()
    recovered = asid_mod.get_host_identity(profile)
    assert recovered["host_id"] == first["host_id"]
    assert recovered["host_did"] != first["host_did"]
    assert recovered["host_did"].startswith("z6Mk")


def test_home_resolver_is_the_host_seam(tmp_path, monkeypatch):
    """Hosts select a separate Host identity from THEIR home/profile."""
    monkeypatch.delenv("AIMAIL_AGENT_HOME", raising=False)
    monkeypatch.setenv("AIMAIL_HOME", str(tmp_path / "aimail"))
    monkeypatch.setenv("AIMAIL_HARDWARE_FINGERPRINT", "fp-fixed")
    one_profile = _profile(tmp_path, "one")
    other_profile = _profile(tmp_path, "other")
    asid_mod.set_agent_home_resolver(lambda: one_profile)
    try:
        got = asid_mod.get_agent_system_id()
        assert got.startswith("z6Mk")
        asid_mod.reset_for_tests()
        asid_mod.set_agent_home_resolver(lambda: other_profile)
        other = asid_mod.get_agent_system_id()
        assert other.startswith("z6Mk")
        assert other != got
    finally:
        asid_mod.set_agent_home_resolver(None)
        asid_mod.reset_for_tests()


# ── binding predicates (B1 regression) ───────────────────────────────────────────

def _cfg(**over):
    """A binding as the ACTIVATION chain writes it (provenance stamp included).

    `is_armable` refuses anything without the stamp — that is the point of
    tests/L0/pysdk/aimail/test_binding_provenance.py; fixtures here model the real thing.
    """
    cfg = {"email": "a@test.local", "gateway_url": "http://gw", "system_id": "system-1",
           "domain": "test.local", "agent_id": "a", "did_mail": "did:key:test",
           "did_api": "did:key:test-api",
           "workspace_id": ANCHOR_PATH, "workspace_path": ANCHOR_PATH,
           "host_id": HOST_ID, "workspace_binding": WORKSPACE_BINDING, "mapping_version": 1,
           "binding_source": "activate-address-code", "activated_at": "2026-11-25T10:00:00Z"}
    cfg.update(over)
    return cfg


@pytest.mark.parametrize("field, value", (
    ("host_id", ""),
    ("workspace_binding", ""),
    ("mapping_version", None),
))
def test_legacy_host_binding_fields_do_not_arm(field, value):
    cfg = _cfg(agent_system_id="z6MkfX9ycHVScqEbJ9s8iL33WbnjqS616ipSWfJcbSbz7mn2")
    if value is None:
        del cfg[field]
    else:
        cfg[field] = value
    assert binding_mod.is_groupable(cfg, "z6MkfX9ycHVScqEbJ9s8iL33WbnjqS616ipSWfJcbSbz7mn2") is False
    assert binding_mod.is_armable(cfg, "z6MkfX9ycHVScqEbJ9s8iL33WbnjqS616ipSWfJcbSbz7mn2") is False


def test_v2_binding_is_agent_scope_even_without_v1_prefix():
    """B1: a V2 binding's system_id is ``system-*`` — the V1 prefix alone rejected it."""
    cfg = _cfg(agent_system_id="z6MkfX9ycHVScqEbJ9s8iL33WbnjqS616ipSWfJcbSbz7mn2")
    assert base.is_v1_agent_scope_binding(cfg) is False
    assert base.is_v2_agent_scope_binding(cfg) is True
    assert base.is_agent_scope_binding(cfg) is True


def test_v1_binding_still_recognised():
    cfg = _cfg(system_id="shared_addr_abc123")
    assert base.is_v1_agent_scope_binding(cfg) is True
    assert base.is_v2_agent_scope_binding(cfg) is False
    assert base.is_agent_scope_binding(cfg) is True


def test_binding_without_system_is_not_agent_scope():
    assert base.is_agent_scope_binding(_cfg(system_id="")) is False
    assert base.is_agent_scope_binding({}) is False


# ── grouping / representative / counts ───────────────────────────────────────────

def test_is_armable_filters_paused_keyless_and_foreign(tmp_path, monkeypatch):
    monkeypatch.setenv("AIMAIL_HOME", str(tmp_path))
    asid = "z6MktZAWNYzNwtSdsnVqzPVT9msZB9WtKjBqHNYNUqTtGeGw"
    assert binding_mod.is_armable(_cfg(agent_system_id=asid), asid) is True
    assert binding_mod.is_armable(_cfg(agent_system_id=asid, paused=True), asid) is False
    assert binding_mod.is_armable(_cfg(agent_system_id=asid, did_mail=""), asid) is False
    assert binding_mod.is_armable(_cfg(agent_system_id=asid, did_api=""), asid) is False
    assert binding_mod.is_armable(_cfg(agent_system_id="z6Mkp1GM6Cpf7LUSKxSssfGMfX7uENJD3xG6yRS7yKyAQUrS"), asid) is False
    assert binding_mod.is_armable(_cfg(system_id="shared_addr_x"), asid) is False


def test_group_by_gateway_uses_host_did_and_normalised_url():
    a = _cfg(email="b@test.local", agent_system_id="z6MkfEZ8BR24TVmqYmjUoj2vMz7LHNPTdmhYMXfnrGjUdbj1", gateway_url="http://gw/")
    b = _cfg(email="a@test.local", agent_system_id="z6MkfEZ8BR24TVmqYmjUoj2vMz7LHNPTdmhYMXfnrGjUdbj1", gateway_url="http://gw")
    c = _cfg(email="c@test.local", agent_system_id="z6MkfEZ8BR24TVmqYmjUoj2vMz7LHNPTdmhYMXfnrGjUdbj1", gateway_url="http://gw2")
    groups = binding_mod.group_by_gateway([a, b, c])
    assert set(groups) == {("z6MkfEZ8BR24TVmqYmjUoj2vMz7LHNPTdmhYMXfnrGjUdbj1", "http://gw"), ("z6MkfEZ8BR24TVmqYmjUoj2vMz7LHNPTdmhYMXfnrGjUdbj1", "http://gw2")}
    gw_members = groups[("z6MkfEZ8BR24TVmqYmjUoj2vMz7LHNPTdmhYMXfnrGjUdbj1", "http://gw")]
    assert [m["email"] for m in gw_members] == ["a@test.local", "b@test.local"]  # sorted
    assert binding_mod.representative(gw_members) is gw_members[0]


def test_representative_skips_paused_and_reports_all_paused():
    paused = _cfg(email="a@test.local", agent_system_id="z6MkfEZ8BR24TVmqYmjUoj2vMz7LHNPTdmhYMXfnrGjUdbj1", paused=True)
    active = _cfg(email="b@test.local", agent_system_id="z6MkfEZ8BR24TVmqYmjUoj2vMz7LHNPTdmhYMXfnrGjUdbj1")
    assert binding_mod.representative([paused, active]) is active
    assert binding_mod.representative([paused]) is None


def test_iter_active_reads_disk_and_dedupes(tmp_path, monkeypatch):
    monkeypatch.setenv("AIMAIL_HOME", str(tmp_path))
    asid = "z6MktZAWNYzNwtSdsnVqzPVT9msZB9WtKjBqHNYNUqTtGeGw"
    for sid, addr, extra in (
        ("system-1", "a@test.local", {"agent_system_id": asid}),
        ("system-1", "b@test.local", {"agent_system_id": asid}),
        ("system-2", "a@test.local", {"agent_system_id": asid}),      # copied file
        ("system-1", "c@test.local", {"agent_system_id": "z6Mkp1GM6Cpf7LUSKxSssfGMfX7uENJD3xG6yRS7yKyAQUrS"}),  # foreign
        ("system-1", "d@test.local", {"agent_system_id": asid, "paused": True}),
    ):
        cfg = _cfg(email=addr, system_id=sid, **extra)
        base.save_agent_config(addr.split("@")[0], cfg, sid)
          # activation records the anchor relation next to the binding
    got = [c["email"] for c in binding_mod.iter_active(asid)]
    assert got == ["a@test.local", "b@test.local"]  # deduped, sorted, paused/foreign dropped
    assert binding_mod.count_active(asid) == 2


def test_iter_active_include_paused_still_filters_unproven_and_refused(tmp_path, monkeypatch):
    monkeypatch.setenv("AIMAIL_HOME", str(tmp_path))
    asid = "z6MktZAWNYzNwtSdsnVqzPVT9msZB9WtKjBqHNYNUqTtGeGw"
    for prefix, email, extra in (
        ("active", "active@test.local", {}),
        ("paused", "paused@test.local", {"paused": True}),
        ("unproven", "unproven@test.local", {"binding_source": ""}),
        ("refused", "refused@test.local", {}),
    ):
        base.save_agent_config(prefix, _cfg(email=email, agent_system_id=asid, **extra), "system-1")
    binding_mod.refuse_after_gateway_rejection("refused@test.local")
    try:
        got = [c["email"] for c in binding_mod.iter_active(asid, include_paused=True)]
    finally:
        binding_mod.reset_gateway_rejections()
    assert got == ["active@test.local", "paused@test.local"]


# ── fresh delivery lookup (P0-6/P0-7) ───────────────────────────────────────────

def test_fresh_target_skip_reasons(tmp_path, monkeypatch):
    monkeypatch.setenv("AIMAIL_HOME", str(tmp_path))
    base.save_agent_config("a", _cfg(email="a@test.local", agent_system_id="z6MkfEZ8BR24TVmqYmjUoj2vMz7LHNPTdmhYMXfnrGjUdbj1"), "system-1")
    base.save_agent_config("p", _cfg(email="p@test.local", agent_system_id="z6MkfEZ8BR24TVmqYmjUoj2vMz7LHNPTdmhYMXfnrGjUdbj1", paused=True),
                           "system-1")

    cfg, skip = binding_mod.fresh_target("a@test.local", "http://gw")
    assert cfg is not None and skip is None

    _, skip = binding_mod.fresh_target("p@test.local", "http://gw")
    assert skip == binding_mod.SKIP_PAUSED

    cfg, skip = binding_mod.fresh_target("nobody@test.local", "http://gw")
    assert cfg is None and skip == binding_mod.SKIP_UNKNOWN

    # same address, another Gateway ⇒ this delivery is not addressed here (contract §9.2 I2: keys carry the anchor + gateway)
    _, skip = binding_mod.fresh_target("a@test.local", "http://other-gw")
    assert skip == binding_mod.SKIP_UNKNOWN


def test_fresh_target_skips_an_unproven_v2_binding(tmp_path, monkeypatch):
    monkeypatch.setenv("AIMAIL_HOME", str(tmp_path))
    base.save_agent_config(
        "u",
        _cfg(email="unproven@test.local", agent_system_id="z6MkfEZ8BR24TVmqYmjUoj2vMz7LHNPTdmhYMXfnrGjUdbj1", binding_source=""),
        "system-1",
    )
    cfg, skip = binding_mod.fresh_target("unproven@test.local", "http://gw")
    assert cfg is None
    assert skip == binding_mod.SKIP_UNPROVEN


def test_skip_and_accepted_result_shapes():
    assert binding_mod.skip_result(binding_mod.SKIP_PAUSED) == {"status": "skip", "reason": "paused"}
    assert binding_mod.accepted_result()["status"] == "accepted"


# ── contract C1: single-address hosts refuse a second mailbox ────────────────────

def test_single_address_host_refuses_second_bind_without_spending_the_code(tmp_path, monkeypatch):
    """§11.2/C1: refusal is LOCAL and happens BEFORE the activation call."""
    monkeypatch.setenv("AIMAIL_HOME", str(tmp_path))
    from aimail.tools import aimail_tools as tools
    from aimail.com import aimail_base as base_mod

    base_mod.save_agent_config("first", _cfg(email="first@test.local",
                                             agent_system_id="z6MktZAWNYzNwtSdsnVqzPVT9msZB9WtKjBqHNYNUqTtGeGw"), "system-1")
    calls = []

    class _Client:
        def __init__(self, *a, **k):
            pass

        def activate_address_code_persist(self, *a, **k):
            calls.append((a, k))
            return {"success": True, "system_id": "system-2"}

    monkeypatch.setattr(tools, "_GatewayClient", _Client)
    monkeypatch.setattr(base_mod, "get_binding_context",
                        lambda: {"agent_system_id": "z6MktZAWNYzNwtSdsnVqzPVT9msZB9WtKjBqHNYNUqTtGeGw", "address_model": "single"})
    out = tools.aimail_address(action="bind", code="addr-x", email="second@test.local",
                               gateway_url="http://gw")
    assert out["success"] is False and out["reason"] == "second-address"
    assert out["error_code"] == "SINGLE_ADDRESS_HOST" and out["retryable"] is False
    # Contract C18: the refusal names the first unmet layer of §11.2 (wake), so the user can
    # tell "this host can never wake another session" from "this host has no anchors".
    assert out["failed"] == "wake"
    assert calls == [], "the activation code must not be spent on a refused bind"
