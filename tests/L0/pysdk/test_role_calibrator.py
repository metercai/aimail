# -*- coding: utf-8 -*-
"""role_calibrator removal contract.

The Gateway now sends the identity-calibration welcome automatically after the first successful
new-address activation. The agent-side tool / FFI trigger is removed; the RoleCalibrator prompt
template remains for the inbound welcome mail.
"""
from pathlib import Path

from aimail.tools import aimail_agent as A
from aimail.tools import aimail_mcp_server as m
from aimail.tools import aimail_tools as T


def test_role_calibrator_absent_from_agent_toolset():
    names = [t["name"] for t in A.agent_toolset()]
    assert "role_calibrator" not in names
    assert len(names) == 14


def test_role_calibrator_absent_from_mcp_tool_surface():
    names = {str(t.get("name") or "") for t in m.TOOLS}
    assert "role_calibrator" not in names
    assert "role_calibrator" not in m.HANDLERS


def test_role_calibrator_python_callable_removed():
    assert not hasattr(T, "role_calibrator")


def test_activation_skill_does_not_call_role_calibrator():
    skill = (Path(__file__).resolve().parents[3] / "resources" / "skills" / "activation" / "SKILL.md").read_text(
        encoding="utf-8"
    )
    assert "role_calibrator()" not in skill
    assert "[AIMail] Persona applied" in skill
    assert "wait" in skill.lower()
