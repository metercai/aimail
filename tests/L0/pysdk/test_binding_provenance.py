"""Binding provenance — can this binding file be trusted to arm a mailbox?

The file is a CACHE of a capability, not the capability: the authority is the agent-scope key the
gateway issued when an activation code was consumed (``activate-address-code``), and every pull is
authenticated with it. So a hand-written file buys nothing —

  * without a real key the gateway answers 401 and no mail is delivered;
  * with a real key for THAT address it is the same capability an activation would have granted;
  * a forged ``email`` fetches nothing, because the gateway resolves the address from the key.

What was missing is the diagnostic half: a half-invented file armed silently. The activation chain
now stamps ``binding_source`` + ``activated_at``, and ``pysdk/aimail/com/binding.py`` refuses any binding
that lacks them — unconditionally (nothing has shipped yet, so an unstamped file is hand-written or
a writer bug, never a legacy artefact) — and says why. This suite pins both halves.
"""
import json
import os
import sys

import pytest

sys.path.insert(0, os.path.join(os.path.dirname(__file__), "..", "..", "pysdk/aimail"))

import aimail.com.binding as B  # noqa: E402
from aimail.com import _ffi  # noqa: E402
from _anchor import ANCHOR_PATH, HOST_ID, WORKSPACE_BINDING  # noqa: E402


def _activated(**over):
    cfg = {
        "email": "agent@example.com",
        "gateway_url": "https://gw.test",
        "domain": "example.com",
        "system_id": "sys-1",
        "host_did": "z6MkgBP4vw43KWg2aFubmxLMWojscZguXcyXXPxcD4f8FXv1",
        "did_mail": "did:key:test",
        "key_agreement_public_key": "BwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwc",
        "agent_id": "agent",
        "binding_source": "activate-address-code",
        "activated_at": "2026-11-25T10:00:00Z",
        "host_id": HOST_ID,
        "workspace_binding": WORKSPACE_BINDING,
        "mapping_version": 1,
        # The anchor this address is bound to (contract §7.1). Its IDENTIFIER is registered with
        # the gateway at activation; nothing about it is judged locally any more.
        "workspace_id": ANCHOR_PATH,
        "workspace_path": ANCHOR_PATH,
    }
    cfg.update(over)
    return cfg


@pytest.fixture(autouse=True)
def _clean_state(tmp_path, monkeypatch):
    monkeypatch.setenv("AIMAIL_HOME", str(tmp_path))
    B._REPORTED_PROVENANCE.clear()
    yield
    B._REPORTED_PROVENANCE.clear()


def test_activation_stamped_binding_is_proven():
    assert B.binding_provenance(_activated()) == (True, "")


def test_retired_agent_system_id_does_not_satisfy_host_did():
    cfg = _activated()
    cfg["agent_system_id"] = cfg.pop("host_did")
    ok, reason = B.binding_provenance(cfg)
    assert ok is False
    assert "host_did" in reason


def test_hand_written_binding_has_no_stamp():
    cfg = _activated()
    del cfg["binding_source"]
    ok, reason = B.binding_provenance(cfg)
    assert ok is False
    assert "no activation stamp" in reason


def test_forged_stamp_is_not_trusted():
    ok, reason = B.binding_provenance(_activated(binding_source="register-address"))
    assert ok is False and "unknown binding_source" in reason


def test_stamp_needs_a_real_timestamp():
    assert B.binding_provenance(_activated(activated_at=""))[0] is False
    assert B.binding_provenance(_activated(activated_at="yesterday"))[0] is False


def test_binding_verdict_ffi_is_the_shared_admission_decision():
    """The verdict the adapters call: scope, provenance and both admission answers, one FFI."""
    verdict = json.loads(_ffi.binding_verdict_json(json.dumps(_activated()), "z6MkgBP4vw43KWg2aFubmxLMWojscZguXcyXXPxcD4f8FXv1", False))
    assert verdict["v1"] is False
    assert verdict["v2"] is True
    assert verdict["agent_scope"] is True
    assert verdict["provenance"] == {"ok": True, "reason": ""}
    assert verdict["groupable"] == {"ok": True, "code": "", "detail": ""}
    assert verdict["armable"] == {"ok": True, "code": "", "detail": ""}

    paused = json.loads(
        _ffi.binding_verdict_json(json.dumps(_activated(paused=True)), "z6MkgBP4vw43KWg2aFubmxLMWojscZguXcyXXPxcD4f8FXv1", False))
    assert paused["groupable"]["ok"] is True
    assert paused["armable"] == {"ok": False, "code": "paused", "detail": "paused"}

    unproven = json.loads(_ffi.binding_verdict_json(
        json.dumps(_activated(binding_source="hand-written")), "", False))
    assert unproven["groupable"]["code"] == "not-provenanced"
    assert unproven["groupable"]["detail"] == unproven["provenance"]["reason"]


@pytest.mark.parametrize("field", (
    "email", "gateway_url", "domain", "system_id",
    "host_did", "did_mail", "key_agreement_public_key", "agent_id",
    "host_id", "workspace_binding", "mapping_version",
))
def test_every_contract_7_1_field_is_required(field):
    cfg = _activated()
    del cfg[field]
    ok, reason = B.binding_provenance(cfg)
    assert ok is False, f"{field} must be required"
    assert field in reason


@pytest.mark.parametrize("override", (
    {"host_id": "host_ABC"},
    {"workspace_binding": "A" * 64},
    {"mapping_version": 0},
))
def test_new_host_binding_fields_must_be_valid(override):
    ok, reason = B.binding_provenance(_activated(**override))
    assert ok is False
    assert list(override)[0] in reason


def test_arming_refuses_an_unstamped_binding():
    # stamp removed ⇒ the provenance check is what refuses (the anchor is the gateway's business)
    cfg = _activated()
    del cfg["binding_source"]
    assert B.is_armable(cfg, "z6MkgBP4vw43KWg2aFubmxLMWojscZguXcyXXPxcD4f8FXv1") is False
    assert B._REPORTED_PROVENANCE, "the refusal must be reported, not silent"
    # …once per address, not on every beat
    B.is_armable(cfg, "z6MkgBP4vw43KWg2aFubmxLMWojscZguXcyXXPxcD4f8FXv1")
    assert len(B._REPORTED_PROVENANCE) == 1


def test_a_stamped_binding_still_arms():
    assert B.is_armable(_activated(), "z6MkgBP4vw43KWg2aFubmxLMWojscZguXcyXXPxcD4f8FXv1") is True


def test_paused_binding_is_groupable_but_not_armable():
    cfg = _activated(paused=True)
    assert B.is_groupable(cfg, "z6MkgBP4vw43KWg2aFubmxLMWojscZguXcyXXPxcD4f8FXv1") is True
    assert B.is_armable(cfg, "z6MkgBP4vw43KWg2aFubmxLMWojscZguXcyXXPxcD4f8FXv1") is False


def test_paused_but_unproven_binding_is_not_even_groupable():
    cfg = _activated(paused=True)
    del cfg["binding_source"]
    assert B.is_groupable(cfg, "z6MkgBP4vw43KWg2aFubmxLMWojscZguXcyXXPxcD4f8FXv1") is False


def test_no_escape_hatch_in_the_environment(monkeypatch):
    """Guards the removal of the old opt-in switch: setting it must change nothing."""
    monkeypatch.setenv("AIMAIL_STRICT_BINDING", "0")
    cfg = _activated()
    del cfg["binding_source"]
    assert B.is_armable(cfg, "z6MkgBP4vw43KWg2aFubmxLMWojscZguXcyXXPxcD4f8FXv1") is False


def test_a_binding_owned_by_another_agent_system_never_arms():
    assert B.is_armable(_activated(), "z6Mkp1GM6Cpf7LUSKxSssfGMfX7uENJD3xG6yRS7yKyAQUrS") is False


# ── gateway verdict: the authority, reflected back into arming ────────────────────

def test_gateway_rejection_stops_rearming():
    """401/403 from the gateway is the authoritative verdict — the binding must not re-arm."""
    cfg = _activated()
    assert B.is_armable(cfg, "z6MkgBP4vw43KWg2aFubmxLMWojscZguXcyXXPxcD4f8FXv1") is True
    B.refuse_after_gateway_rejection(cfg["email"])
    assert B.is_refused_by_gateway(cfg["email"]) is True
    assert B.is_armable(cfg, "z6MkgBP4vw43KWg2aFubmxLMWojscZguXcyXXPxcD4f8FXv1") is False
    B.reset_gateway_rejections()
    assert B.is_armable(cfg, "z6MkgBP4vw43KWg2aFubmxLMWojscZguXcyXXPxcD4f8FXv1") is True


def test_gateway_rejection_is_case_insensitive():
    B.refuse_after_gateway_rejection("Agent@Example.COM")
    assert B.is_refused_by_gateway("agent@example.com") is True
    B.reset_gateway_rejections()


def test_gateway_rejection_of_one_address_does_not_affect_another():
    B.refuse_after_gateway_rejection("other@example.com")
    assert B.is_armable(_activated(), "z6MkgBP4vw43KWg2aFubmxLMWojscZguXcyXXPxcD4f8FXv1") is True
    B.reset_gateway_rejections()
