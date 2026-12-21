# -*- coding: utf-8 -*-
"""The old direct ``_GatewayClient.activate_address_code`` helper is gone.

Every activation now goes through ``aimail_address(action="bind", ...)`` -> the kernel
``bind_address`` primitive, which sends the AIMail-ClientJoin-v2 proof, the stable HostID and the
AddressWorkspaceBinding-v1 digest. The old helper sent the pre-v2 request and must not survive as
a second activation surface.
"""
from aimail.tools.aimail_tools import _GatewayClient


def test_direct_activation_helper_is_removed():
    assert not hasattr(_GatewayClient, "activate_address_code")
    assert hasattr(_GatewayClient, "activate_address_code_persist")
