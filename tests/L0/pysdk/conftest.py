# Shared fixtures for the aimail SDK (pysdk) behavior baseline.
#
# These tests pin SDK-side behaviors the release must keep: v1 signature
# protocol, check JSON/probe semantics, binding-file ownership, and the
# hermes patch byte-round-trip. They run against the repo sources (python/aimail/)
# — no install needed.
import os
import sys

_REPO = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
# S7 prerequisite: the SDK is about to call the kernel, and `aimail._ffi` imports the *installed*
# layout. Stage the built cdylib next to the package so a checkout exercises the same import path a
# wheel does (see tests/L0/pysdk/core_stage.py for why this is not a fallback inside `_ffi`).
sys.path.insert(0, os.path.join(_REPO, "python"))
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
try:
    from core_stage import stage_core  # noqa: E402  (tests/L0/pysdk)
    stage_core()
except Exception as _stage_error:  # noqa: BLE001 — a staging problem must not fail unrelated suites
    print(f"[conftest] core staging skipped: {_stage_error}")
sys.path.pop(0)
for _d in ("python/aimail", os.path.join("python/aimail", "hermes"), os.path.join("python/aimail", "deer-flow")):
    _p = os.path.join(_REPO, _d)
    if _p not in sys.path:
        sys.path.insert(0, _p)
