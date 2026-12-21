# -*- coding: utf-8 -*-
"""The old direct ``_GatewayClient.activate_address_code`` helper is gone.

Every activation now goes through ``aimail_address(action="bind", ...)`` -> the kernel
``bind_address`` primitive, which sends the AIMail-ClientJoin-v2 proof, the stable HostID and the
AddressWorkspaceBinding-v1 digest. The old helper sent the pre-v2 request and must not survive as
a second activation surface.
"""
from aimail.tools import aimail_tools as T
from aimail.tools.aimail_tools import _GatewayClient


def test_direct_activation_helper_is_removed():
    assert not hasattr(_GatewayClient, "activate_address_code")
    assert hasattr(_GatewayClient, "activate_address_code_persist")


def test_workspace_binding_conflict_has_its_own_code_and_hint():
    result = T._activate_failure_envelope({
        "status": 409,
        "error": "workspace_binding_conflict",
    })
    assert result["error_code"] == "WORKSPACE_BINDING_CONFLICT"
    assert result["retryable"] is False
    assert "NOT consumed" in result["hint"]
    assert "unbind" in result["hint"] and "re-activate" in result["hint"]
    # A plain 409 remains the already-active address class.
    active = T._activate_failure_envelope({
        "status": 409,
        "error": "address already has an active key",
    })
    assert active["error_code"] == "ADDRESS_ACTIVE"
