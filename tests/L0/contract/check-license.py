#!/usr/bin/env python3
"""License-policy gate (audit M-05; owner decision 2026-12-18: Apache-2.0 only).

Checks the LICENSE and NOTICE texts, every published package's license metadata and packaging
inputs. It does not build artifacts; the artifact layer is covered by
tests/L0/artifacts/l2-check-tarball.sh (npm tarball carries LICENSE and NOTICE) and
tests/L0/artifacts/l2-verify-wheel.sh (wheel/sdist carry LICENSE and NOTICE).

Exit codes: 0 pass, 1 violation, 2 cannot-judge (fail-closed).
"""
from __future__ import annotations

import json
import re
import sys
import tomllib
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
FAIL: list[str] = []
JUDGE_ERR: list[str] = []


def _need(ok: bool, msg: str) -> None:
    if not ok:
        FAIL.append(msg)


def _read(p: Path) -> str:
    return p.read_text(encoding="utf-8")


# 1) root LICENSE text ---------------------------------------------------------
lic = ROOT / "LICENSE"
if not lic.is_file():
    JUDGE_ERR.append("root LICENSE missing")
else:
    text = _read(lic)
    _need("Apache License" in text and "Version 2.0" in text,
          "root LICENSE is not the Apache License, Version 2.0 text")
    _need("GNU GENERAL PUBLIC LICENSE" not in text, "root LICENSE still contains GPL text")
    _need((ROOT / "COPYING").exists() is False,
          "COPYING still exists alongside LICENSE (single license policy: Apache-2.0 only)")

# 1b) root NOTICE (did-sdk attribution, audit M-05 follow-up) ------------------
notice = ROOT / "NOTICE"
if not notice.is_file():
    JUDGE_ERR.append("root NOTICE missing")
else:
    ntext = _read(notice)
    _need("did-sdk" in ntext, "root NOTICE does not attribute did-sdk")
    _need("https://github.com/metercai/did-sdk" in ntext,
          "root NOTICE does not carry the did-sdk repository URL")
    _need("Apache License" in ntext and "Version 2.0" in ntext,
          "root NOTICE does not state the Apache License, Version 2.0")
    _need("GNU GENERAL PUBLIC LICENSE" not in ntext, "root NOTICE contains GPL text")

# 2) pyproject.toml (wheel/sdist metadata) ------------------------------------
try:
    pyproj = tomllib.loads(_read(ROOT / "pyproject.toml"))
    project = pyproj.get("project", {})
    lic_meta = project.get("license")
    if isinstance(lic_meta, dict):
        lic_value = str(lic_meta.get("text", ""))
    else:
        lic_value = str(lic_meta or "")
    _need(lic_value == "Apache-2.0", f"pyproject project.license is {lic_value!r}, expected 'Apache-2.0'")
    license_files = project.get("license-files") or []
    _need("LICENSE" in license_files,
          "pyproject project.license-files must include LICENSE")
    _need("NOTICE" in license_files,
          "pyproject project.license-files must include NOTICE")
    classifiers = project.get("classifiers") or []
    _need(not any("GPL" in c or "General Public License" in c for c in classifiers),
          "pyproject still declares a GPL classifier")
    _need(any("Apache" in c for c in classifiers),
          "pyproject has no Apache license classifier")
    tool = pyproj.get("tool", {}).get("maturin", {})
    sdist_include = tool.get("sdist-include") or []
    _need("LICENSE" in sdist_include,
          "pyproject tool.maturin.sdist-include must include LICENSE")
    _need("NOTICE" in sdist_include,
          "pyproject tool.maturin.sdist-include must include NOTICE")
    _need(any("pysdk/aimail/resources" in x for x in sdist_include),
          "pyproject sdist-include must carry the staged pysdk resources (audit H-11)")
    _need(any("pysdk/aimail/resources" in x for x in (tool.get("include") or [])),
          "pyproject maturin include must force-include the staged pysdk resources (audit H-11)")
except FileNotFoundError:
    JUDGE_ERR.append("pyproject.toml missing")
except Exception as exc:  # noqa: BLE001 - fail-closed on unparsable metadata
    JUDGE_ERR.append(f"cannot parse pyproject.toml: {exc}")

# 3) Rust workspace crates -----------------------------------------------------
try:
    cargo = tomllib.loads(_read(ROOT / "rust" / "Cargo.toml"))
    cargo_lic = cargo.get("workspace", {}).get("package", {}).get("license")
    _need(cargo_lic == "Apache-2.0", f"rust workspace license is {cargo_lic!r}, expected 'Apache-2.0'")
except FileNotFoundError:
    JUDGE_ERR.append("rust/Cargo.toml missing")
except Exception as exc:  # noqa: BLE001
    JUDGE_ERR.append(f"cannot parse rust/Cargo.toml: {exc}")
for crate in sorted((ROOT / "rust").rglob("Cargo.toml")):
    if crate == ROOT / "rust" / "Cargo.toml":
        continue
    try:
        meta = tomllib.loads(_read(crate))
        pkg = meta.get("package") or {}
        if "license" in pkg:
            val = pkg["license"]
            if isinstance(val, dict) and val.get("workspace") is True:
                pass  # inherits the already-checked [workspace.package] license
            else:
                _need(val == "Apache-2.0",
                      f"{crate.relative_to(ROOT)} license is {val!r}, expected 'Apache-2.0'")
        if "license-file" in pkg:
            FAIL.append(f"{crate.relative_to(ROOT)} uses license-file instead of Apache-2.0 metadata")
    except Exception as exc:  # noqa: BLE001
        JUDGE_ERR.append(f"cannot parse {crate.relative_to(ROOT)}: {exc}")

# 4) published npm packages ----------------------------------------------------
root_lic_bytes = lic.read_bytes() if lic.is_file() else b""
root_notice_bytes = notice.read_bytes() if notice.is_file() else b""
pkgs = sorted((ROOT / "tssdk" / "packages").glob("*/package.json"))
_need(bool(pkgs), "no tssdk package.json files found")
for pj in pkgs:
    d = json.loads(_read(pj))
    name = d.get("name", pj.parent.name)
    _need(d.get("license") == "Apache-2.0",
          f"{name}: license is {d.get('license')!r}, expected 'Apache-2.0'")
    pkg_lic = pj.parent / "LICENSE"
    if not pkg_lic.is_file():
        FAIL.append(f"{name}: package LICENSE file missing (tarball would ship no license text)")
    else:
        _need(pkg_lic.read_bytes() == root_lic_bytes,
              f"{name}: package LICENSE differs from root LICENSE")
    pkg_notice = pj.parent / "NOTICE"
    if not pkg_notice.is_file():
        FAIL.append(f"{name}: package NOTICE file missing (tarball would ship no did-sdk attribution)")
    else:
        _need(pkg_notice.read_bytes() == root_notice_bytes,
              f"{name}: package NOTICE differs from root NOTICE")
    files = d.get("files")
    if isinstance(files, list):
        _need("LICENSE" in files, f"{name}: files[] does not include LICENSE")
        _need("NOTICE" in files, f"{name}: files[] does not include NOTICE")

# 5) resource/skill metadata shipped inside packages --------------------------
for sk in sorted((ROOT / "resources" / "skills").glob("*/SKILL.md")):
    head = "\n".join(_read(sk).splitlines()[:12])
    m = re.search(r"(?m)^license:\s*(\S+)\s*$", head)
    _need(m is not None and m.group(1) == "Apache-2.0",
          f"{sk.relative_to(ROOT)} frontmatter license is {m.group(1) if m else 'absent'!r}, expected Apache-2.0")
for pyaml in sorted((ROOT / "pysdk" / "aimail" / "hosts").glob("*/plugin.yaml")):
    m = re.search(r"(?m)^license:\s*(\S+)\s*$", _read(pyaml))
    _need(m is not None and m.group(1) == "Apache-2.0",
          f"{pyaml.relative_to(ROOT)} license is {m.group(1) if m else 'absent'!r}, expected Apache-2.0")

# 6) docs must not keep the old license claim (the audit itself may quote it) ---
for md in sorted((ROOT / "docs").glob("*.md")):
    if md.name.startswith("aimail-code-audit-"):
        continue
    txt = _read(md)
    for token in ("GPL-3.0", "GPLv3", "GNU General Public License"):
        if token in txt:
            FAIL.append(f"{md.relative_to(ROOT)} still mentions {token!r} as a license (policy is Apache-2.0)")

if JUDGE_ERR:
    for e in JUDGE_ERR:
        print(f"[license] CANNOT JUDGE: {e}")
    sys.exit(2)
if FAIL:
    for f in FAIL:
        print(f"[license] FAIL: {f}")
    sys.exit(1)
print(f"[license] PASS: Apache-2.0 metadata + LICENSE/NOTICE text consistent across root, pyproject, rust and {len(pkgs)} npm packages")
