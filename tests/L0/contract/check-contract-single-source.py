#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""check-contract-single-source.py — AIMail agent-side contract "no drift" gate (L0).

Single source of truth = the Python constant module ``pysdk/aimail/aimail_contract.py`` (the naming surface is
four values; the release wheel has no repository around it, so a JSON "manifest" could only ever be a
mirror with no consumer — it was deleted 2026-11-28 together with the contract/ directory). The prose
statement lives in docs/aimail-host-sse-contract-v2.md. This script implements four rules:

  (a) Constants consistent with the source: the TS mirror
      ``tssdk/packages/agent-aimail/src/core/contract.ts`` must be item-by-item == the Python constants.
      **Rust side not covered in this batch** (gateway/bridge two repos left for next batch) ⇒ registered as GAP in output.
  (b) Literal whitelist ratchet: the four contract values are only allowed in the whitelist (both
      constant modules, this gate directory, the adapter playbooks `DOCS_PLAYBOOK` (reason in their comments:
      they must quote them verbatim, enforced by rule (d) below), and lines with
      ``contract-allowed: <reason>`` comment).
      Other locations counted by "file × literal", compared with baseline
      ``tests/L0/contract/contract-literal-baseline.json`` comparison -- **only reductions allowed, no additions**;
      New location ⇒ FAIL and provide ``file:line`` + current/baseline count.
  (c) SKILL.md frontmatter contract name: single source of truth ``resources/skills/SKILL.md`` and
       the copy staged in the agent-aimail package prepack must have ``name:`` / ``toolset:``
      must == manifest's agent_skill_name / agent_toolset_name.
      (This is exactly the check that catches breaking changes like the rename commit d701dae(2026-09-03).)
  (d) Adapter playbooks quote every manifest value verbatim: the playbooks are the sole maintenance
      document of the SDK adapter layer, so a value paraphrased by one character there sends adapter
      authors to the wrong path. (This is what check-docs-consistency.py rule (c) used to enforce on
      docs/agent-self-setup.md; that doc was retired 2026-11-28 and the rule moved here.)

Exit codes:
  0 = all green;
  1 = drift or violation (takes precedence over 2 when definite violations exist —— both are non-zero, gates are red);
  2 = undecidable (manifest unreadable/unparseable/missing keys, materialized artifacts not yet materialized, git unavailable, baseline missing).

Discipline: diagnostic output must be printed as-is (never ``2>/dev/null`` or ``cut`` to swallow it); each conclusion must include
file:line or the original command. Baseline is generated with ``--update-baseline`` (re-run only after **intentional** reduction/addition
of the whitelist).

Usage:
  python3 tests/L0/contract/check-contract-single-source.py [--repo DIR]
        [--update-baseline] [--show-baseline-diff]
Environment:
  AIMAIL_CONTRACT_MANIFEST manifest path (used for tri-state self-verification "manifest unreadable ⇒ rc=2").
"""
from __future__ import annotations

import argparse
import json
import os
import re
import subprocess
import sys
from datetime import datetime, timezone
from pathlib import Path

REQUIRED_KEYS = (
    # 2026-11-25 trims: the v1 hermes webhook pair left with its adapter, then the loopback listener
    # keys (`inbound_path` / `inbound_port`) left when SSE-V2 stopped binding local ports. What
    # remains is the naming surface only; re-adding an endpoint key fails here (no mirror constant).
    "agent_skill_name", "agent_toolset_name", "binding_file", "pointer_file",
)

# ── Whitelist (files where literals are allowed; paths relative to repo root) ──────────────────────────────
TS_CONTRACT = "tssdk/packages/agent-aimail/src/com/contract.ts"
PY_CONTRACT = "pysdk/aimail/com/aimail_contract.py"
BASELINE_REL = "tests/L0/contract/contract-literal-baseline.json"
GATE_DIR = "tests/L0/contract/"          # The gate's own directory (including baseline) is whitelisted as a whole
# Run artifacts, not documentation: an evidence log quotes whatever the host printed
# (a binding path, a subject line), and "add a contract-allowed comment" is not an
# option for a captured log. The ratchet guards code and prose, so tests/evidence/ is out of
# scope — the same reason tests/L0/contract/ is.
DATA_DIRS = ("tests/evidence/",)
# Documentation surface whitelist (2026-09-27, user ruling "documentation capabilities must be backed by implementation"):
# a document that has to quote contract values verbatim (registration names, binding/pointer file names) is
# excluded from the "literal location count" ratchet and is validated by rule (d) instead — stronger, because a
# single wrong character is red. Since 2026-11-28 the whole whitelist is empty: docs/agent-self-setup.md was
# retired with the CLI-era activation flow it described, and cli/contract-boundary.md went with cli/.
# Any document added here must come with rule (d) coverage or be registered in DOCS_WHITELIST_GAPS.
DOCS_WHITELIST = (
                  # docs/agent-self-setup.md removed 2026-11-28 (owner: obsolete) together with the
                  # CLI-era activation flow it described, and with check-docs-consistency.py — the
                  # gate whose only subject it was. Its rule (c) lives on below as rule (d).
                  # 2026-10-06 added (owner signed contract v1.0): CLI↔SDK boundary specification document,
                  # must quote contract values verbatim (same as original cli/cli-sdk-bridge-boundaries.md fix A).
                  # 2026-10-08 moved from docs/contract-boundary_zh.md to cli/contract-boundary.md;
                  # old cli/cli-sdk-bridge-boundaries.md (2026-10-03 boundary draft) has been replaced and deleted by v1.0 contract.
                  # 2026-11-25 CLI component retired (owner ruling): cli/contract-boundary.md
                  # went away with cli/, so it is no longer scanned here.
                  )
#: 2026-10-23 addition: SDK adaptation layer sole maintenance document (original platform documentation retired
#: and deleted, its host-side contract facts migrated here). It quotes the contract surface verbatim, and rule
#: (d) below keeps it honest: a single character of drift turns the gate red.
#: ⇒ Do not register in DOCS_WHITELIST_GAPS (it has coverage).
_DOCS_PLAYBOOK = ("docs/agent-adapter-playbook.md",
                  "docs/agent-adapter-playbook_zh.md")
#: Documents in the whitelist with "no equivalent verbatim fallback" —— must be explicitly registered, no silent downgrade.
#: Empty because every document that quotes contract values is covered by rule (d).
DOCS_WHITELIST_GAPS = ()
WHITELIST_FILES = ((TS_CONTRACT, PY_CONTRACT, BASELINE_REL)
                   + DOCS_WHITELIST + _DOCS_PLAYBOOK)
ALLOW_MARKER = "contract-allowed:"    # Inline escape hatch (must include reason)

# ── Rule (c): SKILL.md frontmatter (1 source of truth + the copy staged by each package's prepack) ────────
SKILL_SOURCE = "resources/skills/email/SKILL.md"
# (path, expected frontmatter name). The contract names the MAIL skill; the board skill ships
# under its own name so a host can activate it independently — two skills with one name collide
# in the host's registry (they did: both said `agentmail`).
SKILL_MATERIALIZED = (
    # 2026-10-22 Single package merge: originally 4 packages each staged a copy (generic core + 3 host adapters)
     # Converged to one copy within the agent-aimail single package.
    ("tssdk/packages/agent-aimail/resources/skills/email/SKILL.md", "agentmail"),
    ("tssdk/packages/agent-aimail/resources/skills/board/SKILL.md", "agentmail-board"),
)

# Manifest key → (TS constant name, Python constant name)
# Manifest key → (TS constant name, Python constant name)
CONST_MAP = {
    "agent_skill_name": ("AGENT_SKILL_NAME", "AGENT_SKILL_NAME"),
    "agent_toolset_name": ("AGENT_TOOLSET_NAME", "AGENT_TOOLSET_NAME"),
    "binding_file": ("BINDING_FILE", "BINDING_FILE"),
    "pointer_file": ("POINTER_FILE", "POINTER_FILE"),
}

# Literal scanning strategy: path/filename type = substring count; single token skill/toolset name =
# word boundary count (otherwise agentmail.json / agentmail_home / .agentmail / AGENTMAIL_* would all be miscounted).
TOKEN_KEYS = ("agent_skill_name", "agent_toolset_name")


def _token_re(lit: str):
    """Word boundary regex (dynamically built based on manifest values, not hardcoded strings ⇒ contract rename gate follows automatically)."""
    return re.compile(r"(?<![A-Za-z0-9_.\-])%s(?![A-Za-z0-9_.\-])" % re.escape(lit))


class CannotJudge(Exception):
    """Cannot judge ⇒ rc=2 (fail-closed, never pretend to pass)."""


# ── Output ───────────────────────────────────────────────────────────────────
_VIOLATIONS: list = []
#: (Rule, Description) —— Uncovered/undecidable items, gate must register them honestly
_GAPS: list = []


def out(msg: str = "") -> None:
    print(msg)


def viol(rule: str, msg: str) -> None:
    _VIOLATIONS.append((rule, msg))


def gap(rule: str, msg: str) -> None:
    _GAPS.append((rule, msg))


# ── Manifest ───────────────────────────────────────────────────────────────────
def load_constants() -> tuple[dict, str]:
    """The naming surface as a dict keyed by the labels in CONST_MAP, read from the Python module.

    Same shape the deleted JSON manifest had, so every rule below (literal ratchet, SKILL frontmatter,
    playbook values) keeps working without knowing where the values come from.
    """
    path = REPO / PY_CONTRACT
    try:
        consts = _py_consts(path)
    except CannotJudge:
        raise
    except Exception as e:  # noqa: BLE001 — the source module itself is broken = undecidable
        raise CannotJudge(f"{PY_CONTRACT} cannot be read ({e.__class__.__name__}: {e})") from e
    man = {}
    for key, (_ts_name, py_name) in CONST_MAP.items():
        if py_name not in consts:
            raise CannotJudge(f"{PY_CONTRACT} does not define {py_name} (contract key {key})")
        man[key] = consts[py_name][0]
    return man, str(path)


# ── Rule (a): Constant consistency ───────────────────────────────────────────────────
_REEXPORT_RE = re.compile(r"^export \{ ([A-Z][A-Z0-9_]*) \} from '\./([\w.-]+)\.js'$")


def _ts_consts(path: Path) -> dict:
    """Grab export const values from the TS constants module (strings + numbers).

    Since M1.3 the naming values live in the kernel and `contract.ts` only re-exports the
    generated shim (`export { X } from './contract-generated.js'`). A re-export is followed
    here so the gate keeps comparing *values*: a module that hardcodes one of the four is
    compared exactly the same way, which is the point of keeping this rule shape-agnostic.
    """
    found = {}
    lines = path.read_text(encoding="utf-8").splitlines()
    str_re = re.compile(r"^export const ([A-Z][A-Z0-9_]*) = '([^']*)'")
    num_re = re.compile(r"^export const ([A-Z][A-Z0-9_]*)[^=]*= (\d+)")
    for i, line in enumerate(lines, 1):
        m = _REEXPORT_RE.match(line)
        if m:
            target = path.parent / (m.group(2) + ".ts")
            if not target.is_file():
                raise CannotJudge(f"{path}: re-export target {target.name} is missing")
            generated = {name: value for name, (value, *_rest) in _ts_consts(target).items()}
            if m.group(1) not in generated:
                raise CannotJudge(f"{path}: {m.group(1)} not found in {target.name}")
            found[m.group(1)] = (generated[m.group(1)], i, line.strip())
            continue
        m = str_re.match(line)
        if m:
            found[m.group(1)] = (m.group(2), i, line.strip())
            continue
        m = num_re.match(line)
        if m:
            found[m.group(1)] = (int(m.group(2)), i, line.strip())
    return found


def _py_consts(path: Path) -> dict:
    """Extract contract constants from Python constant module (execution module = truth, line numbers located separately via regex)."""
    import importlib.util

    spec = importlib.util.spec_from_file_location("_aimail_contract_probe", str(path))
    if spec is None or spec.loader is None:
        raise CannotJudge(f"Cannot load Python constant module: {path}")
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    found = {}
    lines = path.read_text(encoding="utf-8").splitlines()
    py_names = {py for _, py in CONST_MAP.values()}
    for i, line in enumerate(lines, 1):
        m = re.match(r"^([A-Z][A-Z0-9_]*) = (.*)$", line)
        if m and m.group(1) in py_names:
            found.setdefault(m.group(1), (None, i, line.strip()))
    for _, py_name in CONST_MAP.values():
        if hasattr(mod, py_name):
            _, line_no, src = found.get(py_name, (None, 1, py_name))
            found[py_name] = (getattr(mod, py_name), line_no, src)
    return found


def check_constants(man: dict) -> None:
    out("[contract] (a) TS mirror == python source")
    for label, rel, loader in (("python", PY_CONTRACT, _py_consts),
                               ("ts", TS_CONTRACT, _ts_consts)):
        path = REPO / rel
        if not path.is_file():
            viol("a", f"{rel}: constant module missing (contract requires it to exist; deleting = breach, not undecidable)")
            out(f"  ✗ {rel}: constant module missing")
            continue
        try:
            consts = loader(path)
        except CannotJudge:
            raise
        except Exception as e:  # noqa: BLE001 — constants module itself is broken = undecidable
            raise CannotJudge(f"{rel}: constant module cannot be parsed/executed ({e.__class__.__name__}: {e})") from e
        bad = 0
        for key, (ts_name, py_name) in CONST_MAP.items():
            name = ts_name if label == "ts" else py_name
            want = man[key]
            if name not in consts:
                viol("a", f"{rel}: contract constant {name} not found (contract key {key})")
                out(f"  ✗ {rel}: no constant {name} ← contract key {key}")
                bad += 1
                continue
            got, line_no, src = consts[name]
            if got != want:
                viol("a", f"{rel}:{line_no} {name} = {got!r} != python source {want!r}")
                out(f"  ✗ {rel}:{line_no} {name} = {got!r} != python source {want!r} (source: {src})")
                bad += 1
        if not bad:
            out(f"  ✓ {rel} == python source ({len(CONST_MAP)} items)")
    # Rust side not done in this batch ⇒ register GAP (no silent omission)
    gap("a", "rust: gateway/bridge Rust constants in both repos not covered in this batch (next batch follows ⇒ see record "
             "aimail-contract-hardening-pending.md); contract source of truth **contains no bridge keys** (owner ruling "
             "2026-09-28 SDK de-bridging): bridge = CLI's environmental responsibility, not part of agent internal contract surface")
    out("  · GAP rust: not covered (gateway/bridge left for next batch)")


 # ── Rule (b): Literal whitelist ratchet ────────────────────────────────────────────
def literal_specs(man: dict) -> dict:
    """Manifest key → literal value (deduplicate same values; merge same values into the same logical literal).

    Non-string contract values do not participate in
    literal scanning —— only the string surface is scanned.
    """
    specs: dict = {}
    for key, val in man.items():
        if key not in CONST_MAP:
            continue
        if not isinstance(val, str):
            continue
        group = "token" if key in TOKEN_KEYS else "substr"
        specs.setdefault((val, group), []).append(key)
    return specs


def _tracked_files() -> list:
    try:
        r = subprocess.run(["git", "-C", str(REPO), "ls-files", "-z"],
                           capture_output=True, check=False)
    except OSError as e:
        raise CannotJudge(f"git unavailable, cannot get tracked file manifest ({e.__class__.__name__}: {e})") from e
    if r.returncode != 0:
        raise CannotJudge(f"git ls-files failed (rc={r.returncode}): "
                          f"{r.stderr.decode('utf-8', 'replace').strip()}")
    return [p for p in r.stdout.decode("utf-8", "replace").split("\0") if p]


def scan_literals(man: dict) -> tuple[dict, dict]:
    """Returns (counts[path][literal] = n, hits[path] = [(lineno, literal, text)])."""
    specs = literal_specs(man)
    matchers = [(lit, group, keys[0], _token_re(lit) if group == "token" else None)
                for (lit, group), keys in specs.items()]
    counts: dict = {}
    hits: dict = {}
    for rel in _tracked_files():
        if rel.startswith(GATE_DIR) or rel.startswith(DATA_DIRS) or rel in WHITELIST_FILES:
            continue
        path = REPO / rel
        if not path.is_file():
            continue
        try:
            text = path.read_text(encoding="utf-8")
        except (OSError, UnicodeDecodeError):
            continue  # binary/unreadable = not participating (not undecidable)
        for lineno, line in enumerate(text.splitlines(), 1):
            if ALLOW_MARKER in line:
                continue
            for lit, group, key, rx in matchers:
                n = len(rx.findall(line)) if rx is not None else line.count(lit)
                if not n:
                    continue
                counts.setdefault(rel, {})[key] = counts.get(rel, {}).get(key, 0) + n
                hits.setdefault(rel, []).append((lineno, key, line.strip()[:160]))
    return counts, hits


def load_baseline() -> dict:
    p = REPO / BASELINE_REL
    if not p.is_file():
        raise CannotJudge(f"Baseline missing: {BASELINE_REL} (use --update-baseline to generate and commit)")
    try:
        data = json.loads(p.read_text(encoding="utf-8"))
    except ValueError as e:
        raise CannotJudge(f"Baseline is not valid JSON: {BASELINE_REL} ({e})") from e
    files = data.get("files")
    if not isinstance(files, dict):
        raise CannotJudge(f"Baseline missing files mapping: {BASELINE_REL}")
    return data


def check_literals(man: dict, update: bool, show_diff: bool) -> None:
    out("[contract] (b) Literal whitelist ratchet")
    # Documents in the whitelist with "no equivalent verbatim fallback" must be explicitly registered —— no silent downgrade coverage.
    for rel in DOCS_WHITELIST_GAPS:
        gap("b", f"{rel} is already in the document whitelist (owner 2026-10-03 approved fix A: boundary documents must quote contract values verbatim)"
                 f", but **no verbatim-value coverage** ⇒ contract values in that document drift from the source of truth"
                 f"are not constrained by this gate (registered, not a pass item)")
    counts, hits = scan_literals(man)
    if update:
        payload = {
            "_comment": ("Literal ratchet baseline (counted by file × manifest key). Rule = no new additions:"
                         "counts may only decrease, not increase; new locations must use the constant module, or add a "
                         "`contract-allowed: <reason>` comment on that line (test-only escape hatch)."
                         "Regenerate: python3 tests/L0/contract/check-contract-single-source.py "
                         "--update-baseline"),
            "generated_at": datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
            "tracked_files": len(_tracked_files()),
            "hits": sum(sum(v.values()) for v in counts.values()),
            "files": {k: dict(sorted(v.items())) for k, v in sorted(counts.items())},
        }
        (REPO / BASELINE_REL).write_text(
            json.dumps(payload, ensure_ascii=False, indent=1) + "\n", encoding="utf-8")
        out(f"  · Baseline rewritten: {BASELINE_REL} "
            f"(files {len(counts)}, hits {payload['hits']}, tracked files {payload['tracked_files']})")
        return

    base = load_baseline()
    base_files = base["files"]
    added = 0
    removed = 0
    for rel, cur in sorted(counts.items()):
        was = base_files.get(rel, {})
        for key, n in sorted(cur.items()):
            b = int(was.get(key, 0))
            if n > b:
                added += 1
                where = ", ".join(f"{rel}:{ln}" for ln, k, _ in hits.get(rel, []) if k == key)
                viol("b", f"{rel} {key}={man[key]!r} count {n} > baseline {b} "
                          f"(new locations: {where or '(unlocated)'}))")
                out(f"  ✗ {rel} {key}={man[key]!r}: current {n} > baseline {b} (+{n - b})")
                for ln, k, text in hits.get(rel, []):
                    if k == key:
                        out(f"      {rel}:{ln}: {text}")
    for rel, was in sorted(base_files.items()):
        for key, b in sorted(was.items()):
            n = int(counts.get(rel, {}).get(key, 0))
            if n < b:
                removed += 1
                if show_diff:
                    out(f"  · reduced {rel} {key}={man[key]!r}: {b} → {n}")
    total_now = sum(sum(v.values()) for v in counts.values())
    total_base = sum(sum(v.values()) for v in base_files.values())
    if added == 0:
        out(f"  ✓ No new locations (files {len(counts)} hits {total_now}; baseline {len(base_files)} files "
            f"/ {total_base} hits; reduction of {removed} locations/literals is an allowed direction)")
    else:
        out(f"  ✗ Added {added} locations (should use constant module, or add `{ALLOW_MARKER} <reason>` comment)")


 # ── Rule (c): SKILL.md frontmatter contract name ─────────────────────────────────
def _frontmatter_fields(path: Path, rel: str) -> tuple:
    lines = path.read_text(encoding="utf-8").splitlines()
    if not lines or lines[0].strip() != "---":
        raise CannotJudge(f"{rel}: first line is not frontmatter delimiter `---`")
    end = None
    for i in range(1, len(lines)):
        if lines[i].strip() == "---":
            end = i
            break
    if end is None:
        raise CannotJudge(f"{rel}: frontmatter not closed")
    name = tool = None
    name_line = tool_line = 0
    for i in range(1, end):
        m = re.match(r"^name:\s*(.+?)\s*$", lines[i])
        if m:
            name, name_line = m.group(1).strip().strip('"\''), i + 1
            continue
        m = re.match(r"^\s+toolset:\s*(.+?)\s*$", lines[i])
        if m:
            tool, tool_line = m.group(1).strip().strip('"\''), i + 1
    return name, name_line, tool, tool_line


def check_skill_frontmatter(man: dict) -> None:
    out(f"[contract] (c) SKILL.md frontmatter contract name (1 single source of truth + {len(SKILL_MATERIALIZED)} in-package staged copies)")
    want_name = man["agent_skill_name"]
    want_tool = man["agent_toolset_name"]
    ok = 0
    src = REPO / SKILL_SOURCE
    if not src.is_file():
        viol("c", f"{SKILL_SOURCE}: single source of truth SKILL.md missing")
        out(f"  ✗ {SKILL_SOURCE}: missing")
    else:
        targets = [(SKILL_SOURCE, want_name, False)] + [(r, n, True) for r, n in SKILL_MATERIALIZED]
        for rel, expected_name, materialized in targets:
            path = REPO / rel
            if not path.is_file():
                if materialized:
                    # In-package generated artifact missing = that package has not staged its own copy (run its own prepack)
                    raise CannotJudge(
                        f"{rel}: in-package generated artifact does not exist, frontmatter cannot be judged (run that package's prepack first: "
                        f"node tssdk/packages/agent-aimail/scripts/stage-resources.mjs --dest <pkg>; gate calls this check after staging)")
                raise CannotJudge(f"{rel}: does not exist")
            name, nline, tool, tline = _frontmatter_fields(path, rel)
            bad = []
            if name != expected_name:
                bad.append(f"{rel}:{nline} name: {name!r} != {expected_name!r}")
            if tool != want_tool:
                bad.append(f"{rel}:{tline} toolset: {tool!r} != {want_tool!r}")
            if bad:
                for b in bad:
                    viol("c", b)
                    out(f"  ✗ {b}")
            else:
                ok += 1
                out(f"  ✓ {rel}: name={name!r} toolset={tool!r}")
    if ok == len(SKILL_MATERIALIZED) + 1:
        out(f"  ✓ {ok}/{ok} frontmatter == manifest (host looks up by `/{want_name}` ⇒ this is the broken link defense line)")


# ── main ───────────────────────────────────────────────────────────────────
def check_playbook_values(man: dict) -> None:
    """Rule (d): the adapter playbooks quote every contract value verbatim.

    This is rule (c) of the retired check-docs-consistency.py, kept alive on a document that
    still exists: the playbooks are the sole maintenance document of the SDK adapter layer, and a
    value that drifts by one character there sends adapter authors to the wrong path. Symbol-existence
    and en/zh heading checks are not repeated — the playbooks document host-side API names
    (isDirectory(), platform_toolsets, …) that are not SDK symbols by design.
    """
    out("[contract] (d) playbooks quote the contract values verbatim")
    values = [(k, man[k]) for k in REQUIRED_KEYS if isinstance(man.get(k), str)]
    for rel in _DOCS_PLAYBOOK:
        path = REPO / rel
        if not path.is_file():
            continue  # optional pair; the other side still proves the values
        try:
            text = path.read_text(encoding="utf-8")
        except OSError as e:
            raise CannotJudge(f"{rel} unreadable ({e.__class__.__name__}: {e})") from e
        missing = [f"{k}={v!r}" for k, v in values if v not in text]
        if missing:
            viol("d", f"{rel} does not quote {', '.join(missing)} verbatim "
                      f"(contract values may not be paraphrased in the adapter documentation)")
    if not any((REPO / rel).is_file() for rel in _DOCS_PLAYBOOK):
        raise CannotJudge("neither adapter playbook exists (docs/agent-adapter-playbook{,_zh}.md)")


def main(argv: list) -> int:
    global REPO
    ap = argparse.ArgumentParser(description="AIMail agent side contract single source of truth gate")
    ap.add_argument("--repo", default="", help="Repo root (default derived from this file's location)")
    ap.add_argument("--update-baseline", action="store_true",
                    help="Rewrite literal ratchet baseline (only run after intentional changes)")
    ap.add_argument("--show-baseline-diff", action="store_true",
                    help="Print count reduction details")
    args = ap.parse_args(argv)

    REPO = Path(args.repo).expanduser().resolve() if args.repo \
        else Path(__file__).resolve().parents[3]

    try:
        man, man_path = load_constants()
    except CannotJudge as e:
        out(f"[contract] CANNOT JUDGE (rc=2): {e}")
        return 2
    out(f"[contract] naming surface source: {man_path} (TS mirror must equal it)")
    out(f"[contract] Contract keys {len(REQUIRED_KEYS)}: " +
        ", ".join(f"{k}={man[k]!r}" for k in REQUIRED_KEYS))

    # Run all three rules (one rule being unable to judge does not affect the verdict output of the remaining rules)
    cannot: list = []
    update = bool(args.update_baseline)
    show_diff = bool(args.show_baseline_diff)
    rules = (
        lambda: check_constants(man),
        lambda: check_literals(man, update, show_diff),
        lambda: check_skill_frontmatter(man),
        lambda: check_playbook_values(man),
    )
    for fn in rules:
        try:
            fn()
        except CannotJudge as e:
            cannot.append(str(e))
            out(f"[contract] CANNOT JUDGE: {e}")

    if _GAPS:
        out("[contract] GAP (uncovered, registered, not a pass item):")
        for rule, msg in _GAPS:
            out(f"  · ({rule}) {msg}")
    if _VIOLATIONS:
        out(f"[contract] FAIL — {len(_VIOLATIONS)} violations"
            + (f"; plus {len(cannot)} items unable to be judged" if cannot else "") + ":")
        for rule, msg in _VIOLATIONS:
            out(f"  ✗ ({rule}) {msg}")
        for c in cannot:
            out(f"  ? Unable to judge: {c}")
        return 1
    if cannot:
        out(f"[contract] CANNOT JUDGE (rc=2) — {len(cannot)} items cannot be judged:")
        for c in cannot:
            out(f"  ? {c}")
        return 2
    if args.update_baseline:
        out("[contract] PASS (baseline rewritten)")
        return 0
    out("[contract] PASS — TS mirror == python source, no new literal locations, frontmatter contract name correct")
    return 0


REPO = Path(__file__).resolve().parents[3]

if __name__ == "__main__":
    try:
        sys.exit(main(sys.argv[1:]))
    except CannotJudge as _e:  # Fallback: any "unable to judge" must not be disguised as success
        print(f"[contract] CANNOT JUDGE (rc=2): {_e}")
        sys.exit(2)
    except Exception as _e:  # noqa: BLE001 — unexpected exceptions are also "cannot judge", never return 0
        import traceback
        traceback.print_exc()
        print(f"[contract] CANNOT JUDGE (rc=2): unexpected exception {_e.__class__.__name__}: {_e}")
        sys.exit(2)
