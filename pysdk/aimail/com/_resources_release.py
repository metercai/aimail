#!/usr/bin/env python3
"""_resources_release — Local configuration directory expansion for SDK resources (python version).

Architecture: resources (board/role_prompt role prompts + skills) are public seeds, shipped with SDK
 distributed; released to ~/.aimail/systems/{sid}/board/ at startup for runtime reads
(pysdk and tssdk runtime same path). Only fill missing/update files, never overwrite content user has already
personalized in configuration directory.

The per-file decision and its `.aimail-resources.json` manifest live in the Rust kernel
(`aimail_store::resources`, exposed as `release_resource_dir`), the same rule the TypeScript SDK
calls. This module keeps only the Python-side paths, board validation and system enumeration.
"""
from __future__ import annotations

import json
import os
import sys

try:  # package context
    from . import _ffi as _ffi
except ImportError:  # checkout context (`pysdk/aimail` on sys.path)
    from aimail.com import _ffi as _ffi

# Dual-form bootstrap: core directory (containing this module and aimail_base.py) is _CORE
_CORE = os.path.dirname(os.path.abspath(__file__))

# Executable guidance when resources missing (repo state = read repo root resources/ directly, packaged state = wheel includes them)
_RESOURCE_HINT = ("Repo state: resources taken directly from repo root resources/ (no materialization step needed); pip state: reinstall agent-aimail (wheel includes resources)")

# Source subdirectory (in-package resources/board) → configuration directory target subdirectory
# 2026-09-25 User ruling: board keeps only en role prompts (source directory renamed role_prompt, no longer with _en suffix);
# role_prompt_zh / role_soul_en / role_soul_zh three directories have been deleted —— no runtime consumers.
_DIR_MAP = (
    ("role_prompt", "role_prompt"),
)

_AIMAIL_HOME = os.path.join(os.path.expanduser("~"), ".aimail")


def agentmail_home() -> str:
    return os.environ.get("AIMAIL_HOME", "") or _AIMAIL_HOME


def _is_repo_checkout() -> bool:
    """True when this module runs from the source tree (``pysdk/aimail/com/``).

    The module sits in ``com/`` since the three-dir move, so the *package* dir's parent is
    ``pysdk`` in a checkout and ``site-packages`` in an installed wheel. The old test
    (``basename(core_dir) == "aimail"``) was written for the flat layout and matched the
    wheel too, which resolved ``<venv>/lib/python3.11/resources`` — the clean-venv wheel
    verifier caught it.
    """
    package_dir = os.path.dirname(_CORE)          # .../aimail
    source_dir = os.path.dirname(package_dir)     # .../pysdk (checkout) or site-packages
    repo_root = os.path.dirname(source_dir)
    return (os.path.basename(source_dir) == "pysdk"
            and os.path.isdir(os.path.join(repo_root, "resources")))


def resources_root() -> str:
    """The resource root of this SDK — self-contained, no dependency on any external materialization steps.

    Repo checkout: use repo root resources/ directly (true source git tracked; preferred over any local residual copies);
    Packaged state: <package>/resources (wheel installs repo root resources/ as aimail/resources).
    """
    if _is_repo_checkout():
        # repo root = two levels above the core dir (pysdk/aimail/ → python/ → <repo>)
        return os.path.join(os.path.dirname(os.path.dirname(os.path.dirname(_CORE))), "resources")
    return os.path.join(os.path.dirname(_CORE), "resources")


def resources_board_dir() -> str:
    """The board directory in resources (packaged state aimail/resources/board; repo state <repo>/resources/board)."""
    return os.path.join(resources_root(), "board")


def resources_skills_dir() -> str:
    """The skills directory in resources (SKILL.md / DESCRIPTION.md)."""
    return os.path.join(resources_root(), "skills")


def release_resources(system_id: str, board_root: str | None = None) -> dict:
    """Release board resources to ~/.aimail/systems/{sid}/board/ (idempotent).

    Decision criteria (Audit D6, 2026-09-21): **by content** rather than mtime.
      · Target missing            → Release
      · Target content == package content      → Skip (same version)
      · Target content == last release hash (user has not modified) → Overwrite with new package content (SDK upgrade takes effect)
      · Otherwise (user has personalized/no record) → Skip, never overwrite user content
    mtime determination will miss releases: SDK upgrade unpacking timestamp is earlier than target file, or user has touched target,
    new content will never be released. Manifest is recorded in .aimail-resources.json in the target directory.
    """
    src_root = board_root or resources_board_dir()
    # Missing resources are no longer silently skipped (2026-09-25 single source of truth refactoring): package-bundled resources **must be complete**,
    # Otherwise it's a packaging/materialization defect — the silent consequence is "all gates green but zero host role resources", which is harder to debug.
    # Strict side = the default package-internal resources/board source (the path the retired CLI
    # installer also used); fixture/tool roots explicitly passed by callers only require existence
    # (allow local layout).
    if not os.path.isdir(src_root):
        raise RuntimeError(f"Resource directory missing: {src_root}({_RESOURCE_HINT})")
    if os.path.abspath(src_root) == os.path.abspath(resources_board_dir()):
        missing = [s for s, _ in _DIR_MAP if not os.path.isdir(os.path.join(src_root, s))]
        if missing:
            raise RuntimeError(
                f"Resources incomplete: {src_root} missing subdirectory {missing}({_RESOURCE_HINT})")
    board_dir = os.path.join(agentmail_home(), "systems", system_id, "board")
    counts = {"copied": 0, "updated": 0, "skipped": 0}
    for src_name, dst_name in _DIR_MAP:
        src_dir = os.path.join(src_root, src_name)
        if not os.path.isdir(src_dir):
            continue
        dst_dir = os.path.join(board_dir, dst_name)
        released = json.loads(_ffi.release_resource_dir(src_dir, dst_dir))
        for key in counts:
            counts[key] += int(released.get(key, 0))
    return {"board_dir": board_dir, **counts}


if __name__ == "__main__":
    # Convenience: python _resources_release.py [system_id...]
    sids = sys.argv[1:] or sorted(
        d for d in os.listdir(os.path.join(agentmail_home(), "systems"))
        if os.path.isdir(os.path.join(agentmail_home(), "systems", d))
    ) if os.path.isdir(os.path.join(agentmail_home(), "systems")) else []
    for sid in sids:
        r = release_resources(sid)
        print(f"{sid}: {r['board_dir']} (copied {r['copied']}, kept {r['skipped']})")
