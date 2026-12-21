# -*- coding: utf-8 -*-
"""The kernel is reachable from a source checkout (S7 prerequisite).

S7 makes the SDK stop implementing the contract and start calling it. That is only observable if the
FFI is loadable **in a checkout**, so this suite pins the seam rather than the behaviour:

1. `aimail._ffi` imports — the same import path a wheel takes, from the staged cdylib;
2. the ABI pair is what `_contract_generated` expects (a mismatch is the wheel-from-another-release
   failure, and it must be visible here before it is visible to a user);
3. the staged artifact is **not** tracked by git — a build product inside the package directory that
   got committed would be the first file a second machine disagrees about.

Why this is not "testing the build": the build is covered by `tests/L0/pysdk/core-smoke.py` (which
loads the cdylib by path). This suite covers *the thing the SDK will call*, including the import-time
ABI check that `_ffi.py` exists to enforce.
"""
from __future__ import annotations

import subprocess
import sys
from pathlib import Path

import pytest

_REPO = Path(__file__).resolve().parents[3]
sys.path.insert(0, str(_REPO / "pysdk"))
sys.path.insert(0, str(Path(__file__).resolve().parent))

from core_stage import STAGED_NAME, stage_core  # noqa: E402


@pytest.fixture(scope="module")
def ffi():
    if stage_core() is None:
        pytest.skip("no cdylib built yet (cargo build -p aimail-py) — L0 always builds it")
    from aimail.com import _ffi as module  # noqa: PLC0415

    return module


def test_the_ffi_imports_from_a_checkout(ffi) -> None:
    value = ffi.abi_version()
    assert isinstance(value, tuple) and len(value) == 2, value
    assert value[0] == ffi.EXPECTED_ABI_MAJOR, (
        f"abi major {value[0]} != {ffi.EXPECTED_ABI_MAJOR}: the live extension disagrees with the "
        "generated constant, i.e. the wheel and the code come from different releases"
    )


def test_the_capability_bits_are_on_in_m3(ffi) -> None:
    caps = ffi.capabilities()
    assert set(caps) == set(ffi.CAPABILITY_BITS), caps
    assert all(caps.values()), "M3 implements the four capability bits"


def test_an_abi_major_mismatch_is_a_diagnostic_error(ffi) -> None:
    with pytest.raises(ffi.CoreUnavailable) as caught:
        ffi._assert_abi_version((1, 29))
    message = str(caught.value)
    assert "ABI major is 1" in message and "expects ABI 2.x" in message
    assert ffi._assert_abi_version((2, 0)) == (2, 0)


def test_removed_ffi_exports_are_gone(ffi) -> None:
    """ABI 2.0 removed these; no compatibility shim may keep them alive."""
    removed = (
        "anchor_id",
        "anchor_header",
        "derive_agent_system_id",
        "ensure_client_identity",
        "tool_role_calibrator",
    )
    for name in removed:
        assert not hasattr(ffi, name), f"_ffi still exposes removed export {name}"
        assert not hasattr(ffi._core, name), f"_core still exports removed function {name}"


def test_the_staged_extension_is_not_committed() -> None:
    staged = _REPO / "pysdk" / "aimail" / STAGED_NAME
    if not staged.is_file():
        pytest.skip("nothing staged in this run")
    tracked = subprocess.run(
        ["git", "-C", str(_REPO), "ls-files", "--error-unmatch", str(staged.relative_to(_REPO))],
        capture_output=True,
        text=True,
        check=False,
    )
    assert tracked.returncode != 0, (
        f"{staged.relative_to(_REPO)} is tracked by git — a build product inside the package "
        "directory must never be committed (it is .gitignore'd; check for a force-add)"
    )
