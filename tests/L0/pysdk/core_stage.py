# -*- coding: utf-8 -*-
"""Load the kernel extension in a **source checkout** (prerequisite for S7).

`python/aimail/_ffi.py` imports the *installed* layout (`aimail/_core.<abi>.so`), which is right for a
wheel — a wrong-ABI or missing extension must fail at import, not at the first call. A checkout has no
such file, so anything that routes through the FFI (which is what S7 makes the SDK do) needs the
cdylib staged next to the package first.

Why a staged copy rather than `maturin develop`: maturin builds a wheel, installs it and resolves
dependencies, which is minutes per run; L0 runs on every commit. Why rather than a runtime fallback
inside `_ffi`: a "load it from target/debug if the package copy is missing" branch would also fire on
an installed package whose wheel lost its extension — exactly the failure the import-time check exists
to catch. The seam therefore lives **here**, in the test harness, and never in shipped code.

Callers: `tests/L0/pysdk/conftest.py` (so a bare `pytest` works too) and `tests/L0/run.sh`.
"""

from __future__ import annotations

import os
import shutil
from pathlib import Path

#: The package directory the extension is staged into.
PACKAGE = Path(__file__).resolve().parents[3] / "python" / "aimail"

#: The ABI tag the staged name uses. `abi3` is what pyo3's `abi3-py39` produces, and it is what the
#: wheel carries, so the source checkout and the installed package agree on the import path.
STAGED_NAME = "_core.abi3.so"

#: The cdylibs cargo produces, per platform (L0 only builds linux-amd64; the rest are for developers).
CANDIDATES = (
    ("rust/target/debug/lib_core.so", STAGED_NAME),
    ("rust/target/debug/lib_core.dylib", "_core.abi3.so"),
    ("rust/target/debug/core.dll", "_core.abi3.pyd"),
)


def repo_root() -> Path:
    return PACKAGE.parents[1]


def staged_path() -> Path:
    """Where the staged extension would be (whether or not it exists)."""
    return PACKAGE / STAGED_NAME


def stage_core(verbose: bool = False) -> Path | None:
    """Copy the freshly built cdylib into the package, if there is one to copy.

    Returns the staged path, or `None` when no cdylib exists (cargo has not built it yet). A `None`
    is not an error here: most of the suite does not need the kernel yet, and the tests that do say
    so themselves. Once S7 is complete, a `None` becomes a real failure — at which point this should
    raise, not return quietly.
    """
    root = repo_root()
    for relative, name in CANDIDATES:
        source = root / relative
        if not source.is_file():
            continue
        target = PACKAGE / name
        # Re-stage when the source is newer: a stale copy would make a green run lie about the build.
        if target.is_file() and target.stat().st_mtime >= source.stat().st_mtime:
            if verbose:
                print(f"[core-stage] up to date: {target}")
            return target
        shutil.copyfile(source, target)
        os.chmod(target, 0o755)
        if verbose:
            print(f"[core-stage] staged {source.name} → {target.name}")
        return target
    if verbose:
        print(
            "[core-stage] no cdylib found — run `cargo build -p aimail-py` "
            "(a test that needs the kernel will fail with its own message)"
        )
    return None
