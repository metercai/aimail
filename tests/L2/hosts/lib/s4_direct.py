#!/usr/bin/env python3
"""Deterministic S4 second-address bind for the Python hosts.

S4 proves the HOST BINDING LAYER (two bindings coexist on a multi-address host; a single-address
host refuses before spending the code), not whether the model emits a tool call. This calls the
SAME `aimail_address` handler the model would call, with the host's binding context installed:
- address_model: single (hermes) -> the kernel's SINGLE_ADDRESS_HOST refusal;
- multi (deerflow) -> the second binding, pinned to the first binding's AgentSystemId and anchor
  (a standalone process would otherwise derive a different id/workspace).
"""
import glob
import json
import os
import sys

import sys

from aimail.com import aimail_base as _base
from aimail.tools.aimail_tools import aimail_address

code, email, gateway = sys.argv[1], sys.argv[2], sys.argv[3]
home = os.environ.get("AIMAIL_HOME") or ""
model = os.environ.get("S4_MODEL", "multi")
cfg = {}
for path in sorted(glob.glob(os.path.join(home, "systems", "*", "*", "agentmail.json"))):  # contract-allowed: in-container fixture glob
    try:
        cfg = json.load(open(path, encoding="utf-8"))
    except Exception:
        continue
    break
_base.set_binding_context_provider(lambda: {
    "address_model": model,
    "agent_system_id": str(cfg.get("agent_system_id") or ""),
    # Host identity/host-home equivalent for the standalone helper: the first binding's stable
    # HostID, not the retired AgentSystemId environment override.
    "host_id": str(cfg.get("host_id") or ""),
    "workspace_path": str(cfg.get("workspace_path") or ""),
})
print(json.dumps(aimail_address(action="bind", code=code, email=email, gateway_url=gateway), default=str))
