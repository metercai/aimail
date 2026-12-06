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

from aimail import aimail_base as _pkg_base

# aimail_tools imports the TOP-LEVEL name `aimail_base` inside aimail_address; registering the
# package module under that name makes both sides use ONE instance (otherwise the provider set here
# is invisible and a single-address host silently binds the second address).
sys.modules["aimail_base"] = _pkg_base
from aimail.aimail_tools import aimail_address

code, email, gateway = sys.argv[1], sys.argv[2], sys.argv[3]
home = os.environ.get("AIMAIL_HOME") or ""
model = os.environ.get("S4_MODEL", "multi")
cfg = {}
for path in sorted(glob.glob(os.path.join(home, "systems", "*", "*", "agentmail.json"))):
    try:
        cfg = json.load(open(path, encoding="utf-8"))
    except Exception:
        continue
    break
_pkg_base.set_binding_context_provider(lambda: {
    "address_model": model,
    "agent_system_id": str(cfg.get("agent_system_id") or ""),
    "workspace_path": str(cfg.get("workspace_path") or ""),
})
print(json.dumps(aimail_address(action="bind", code=code, email=email, gateway_url=gateway), default=str))
