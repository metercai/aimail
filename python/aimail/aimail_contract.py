# -*- coding: utf-8 -*-
"""aimail_contract — AIMail agent-side naming contract (Python face of the kernel's copy).

The naming surface (skill/toolset registration names, binding file name, pointer file name) is four
values. They live here as plain constants and nowhere else in this repository:

* the prose statement is in docs/aimail-host-sse-contract-v2.md ("Naming surface"),
* the TypeScript mirror ``tssdk/packages/agent-aimail/src/core/contract.ts`` must equal these values,
  enforced by ``tests/L0/contract/check-contract-single-source.py`` (rule a) in the L0 gate with file:line,
* this module is **not** read at runtime from a file: a wheel/pip install has no repository around it,
  so the values are hardcoded by design.

History: until 2026-11-28 the gate compared both mirrors against a JSON manifest at the repository
root. That file had no runtime consumer (this docstring used to say so), so it was deleted together
with the directory it lived in; the constants below became the source and the gate compares TS ↔ this
module instead of both ↔ JSON.

Boundary (owner ruling 2026-09-27): the legitimate ``aimail`` surface = product/repo/framework/CLI names +
``~/.aimail`` + ``AIMAIL_*`` environment variables —— these are **not** internal agent contract names, do not
judge violations based on this module. This module only constrains the agent internal contract surface: skill/toolset registration names, binding
filename, pointer filename.
"""

from __future__ import annotations

# Values come from the kernel now (M1.3): `cargo xtask gen` writes _contract_generated.py
# from rust/crates/aimail-contract, and tests/L0/contract/check-contract-single-source.py
# compares both sides against it. Nothing here may hardcode one of the four again.
# Load the generated shim by path: this module is imported three ways (flat via the package's
# sys.path bootstrap, as ``aimail.aimail_contract``, and by file path from the contract gate),
# and only the last one has no package context for a relative import.
import importlib.util as _ilu
import os as _os

_spec = _ilu.spec_from_file_location(
    "_aimail_contract_generated", _os.path.join(_os.path.dirname(__file__), "_contract_generated.py")
)
_generated = _ilu.module_from_spec(_spec)
_spec.loader.exec_module(_generated)


# ── Naming contract values (the source; TS mirror must equal them)─────────────────────
#
# Scope (trim 2026-11-25): this module carries NAMING values only. How a host must deliver mail
# lives in docs/aimail-host-sse-contract-v2.md (SSE + long-poll, §9 mapping edges).
#
# History, both retired the same day: the v1 hermes webhook path pair (with its adapter) and the
# loopback listener constants INBOUND_PATH / INBOUND_PORT + inbound_url() — SSE-V2 delivers by
# pulling, so no adapter binds a local port and there is no endpoint to name.

#: Internal agent skill registration name == SKILL.md frontmatter ``name:`` (directory name is the same).
AGENT_SKILL_NAME = _generated.AGENT_SKILL_NAME

#: agent internal toolset registration name == SKILL.md frontmatter ``toolset:`` / hermes
#: ``platform_toolsets`` key name.
AGENT_TOOLSET_NAME = _generated.AGENT_TOOLSET_NAME

#: Binding file name for each address (layout systems/{sid}/{cleaned_addr}/agentmail.json).
BINDING_FILE = _generated.BINDING_FILE

#: System pointer file name (e.g., ~/.hermes/.agentmail, ~/.deer-flow/.agentmail).
POINTER_FILE = _generated.POINTER_FILE

# Note: The former BRIDGE_DEFAULT_PATH constant was retired with the SDK de-bridging (owner decision 2026-09-28)—— SDK
# is bridge-agnostic, routing is self-held by CLI (cli/bridge_wire.py); contract true source no longer contains bridge keys.

#: Label → module attribute. The labels are how the gate and its literal-ratchet baseline name each
#: value; keeping them stable keeps the baseline valid across the JSON → constants move.
CONSTANT_LABELS = {
    "agent_skill_name": "AGENT_SKILL_NAME",
    "agent_toolset_name": "AGENT_TOOLSET_NAME",
    "binding_file": "BINDING_FILE",
    "pointer_file": "POINTER_FILE",
}


def as_dict() -> dict:
    """The naming surface as a dict keyed by the labels above (used by gates and fixtures)."""
    return {label: globals()[attr] for label, attr in CONSTANT_LABELS.items()}


if __name__ == "__main__":  # pragma: no cover - manual self-check
    for _label, _value in as_dict().items():
        print(f"{_label} = {_value!r}")
