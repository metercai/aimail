#!/usr/bin/env python3
"""check-core-boundary.py — the adapter layer must stay a translator (design §8.2/§8.3).

Why a gate and not a review rule: "the adapter got thick again" is invisible in a diff and
obvious in a line count; "the adapter grew its own HTTP client" is invisible in a review and
obvious to a grep. Both are recorded here as a **ratchet**: today's numbers are the ceiling,
every change may only lower them, and the M1.10 targets are enforced by `--targets`.

Two families of judgement:

  (a) forbidden symbols in adapter directories (§8.2)
  (b) size caps per directory group (§8.3)

Verdicts: 0 = clean (or only decreases), 1 = regression, 2 = cannot judge (fail-closed).

Usage:
    python3 tests/L0/contract/check-core-boundary.py [repo]
                                                   [--update-baseline]
                                                   [--targets]
                                                   [--show-diff]
"""

from __future__ import annotations

import json
import re
import sys
from pathlib import Path

BASELINE_REL = "tests/L0/contract/core-boundary-baseline.json"

# (a) Forbidden symbol families. Each rule = (name, regex, globs, why).
#     The regex is applied per line; a line carrying `boundary-allowed: <reason>` is counted
#     separately and printed, never silently dropped (same escape hatch as the literal ratchet).
RULES: list[tuple[str, re.Pattern[str], tuple[str, ...], str]] = [
    (
        "http-client",
        re.compile(r"\b(urllib|import requests|from requests|fetch\(|EventSource|node:https)"),
        ("python/aimail/*.py", "tssdk/packages/agent-aimail/src/**/*.ts"),
        "adapters must not build their own HTTP/SSE client (aimail-transport owns it)",
    ),
    (
        "signing",
        re.compile(r"\b(hmac\.|createHmac|sha256|Signer\b)"),
        ("python/aimail/*.py", "tssdk/packages/agent-aimail/src/**/*.ts"),
        "adapters must not compute contract signatures/hashes (aimail-protocol owns them)",
    ),
    (
        "routing",
        re.compile(r"\b(in_reply_to|references)\b\s*[:=]"),
        ("python/aimail/*.py", "tssdk/packages/agent-aimail/src/**/*.ts"),
        "routing priority is aimail-route's decision, not an adapter's",
    ),
]

# Directories whose size is capped (design §8.3). Globs are repo-relative.
GROUPS: list[tuple[str, tuple[str, ...], int]] = [
    ("py-core", ("python/aimail/*.py", "python/aimail/v2/**/*.py"), 1200),
    ("py-plugins", ("python/aimail/hermes_plugin/**/*.py", "python/aimail/deerflow_plugin/**/*.py"), 1000),
    ("ts-core", ("tssdk/packages/agent-aimail/src/core/**/*.ts",), 1000),
    ("ts-runtime", ("tssdk/packages/agent-aimail/src/runtime/**/*.ts",), 300),
    ("ts-hosts", (
        "tssdk/packages/agent-aimail/src/dsh/**/*.ts",
        "tssdk/packages/agent-aimail/src/openclaw/**/*.ts",
        "tssdk/packages/agent-aimail/src/pi/**/*.ts",
        "tssdk/packages/agent-aimail/src/desktop/**/*.ts",
    ), 700),
]

SKIP_PARTS = {"node_modules", "__pycache__", "dist", "lib", "generated", "target"}
ALLOW_MARKER = "boundary-allowed:"


class CannotJudge(Exception):
    pass


def out(msg: str) -> None:
    print(msg)


def files_for(repo: Path, globs: tuple[str, ...]) -> list[Path]:
    found: dict[Path, None] = {}
    for pattern in globs:
        for path in repo.glob(pattern):
            if not path.is_file():
                continue
            if any(part in SKIP_PARTS for part in path.relative_to(repo).parts[:-1]):
                continue
            if any(part in SKIP_PARTS for part in path.name.split(".")):
                continue
            if path.suffix not in {".py", ".ts"}:
                continue
            found[path] = None
    return sorted(found)


def scan(repo: Path) -> tuple[dict[str, dict[str, int]], dict[str, int], list[str]]:
    """Return (hits by rule→file, line counts by group, notes)."""
    hits: dict[str, dict[str, int]] = {name: {} for name, *_ in RULES}
    notes: list[str] = []
    for name, pattern, globs, _why in RULES:
        for path in files_for(repo, globs):
            rel = path.relative_to(repo).as_posix()
            n = 0
            for i, line in enumerate(path.read_text(encoding="utf-8", errors="replace").splitlines(), 1):
                if not pattern.search(line):
                    continue
                if ALLOW_MARKER in line:
                    notes.append(f"{rel}:{i} {name} allowed — {line.strip()[:90]}")
                    continue
                n += 1
            if n:
                hits[name][rel] = n
    sizes = {group: sum(len(p.read_text(encoding="utf-8", errors="replace").splitlines())
                        for p in files_for(repo, globs))
             for group, globs, _cap in GROUPS}
    return hits, sizes, notes


def load_baseline(repo: Path) -> dict:
    path = repo / BASELINE_REL
    if not path.is_file():
        raise CannotJudge(f"baseline missing: {BASELINE_REL} (run with --update-baseline)")
    try:
        return json.loads(path.read_text(encoding="utf-8"))
    except json.JSONDecodeError as error:
        raise CannotJudge(f"baseline unreadable: {error}") from error


def main(argv: list[str]) -> int:
    repo = Path(argv[1] if len(argv) > 1 and not argv[1].startswith("-") else ".").resolve()
    update = "--update-baseline" in argv
    targets = "--targets" in argv
    show_diff = "--show-diff" in argv

    if not (repo / "python").is_dir() or not (repo / "tssdk").is_dir():
        print(f"[boundary] CANNOT JUDGE: {repo} is not an aimail checkout", file=sys.stderr)
        return 2
    try:
        hits, sizes, notes = scan(repo)
        if update:
            payload = {
                "_comment": (
                    "Core-boundary ratchet (design §8.2/§8.3). hits = forbidden-symbol count per "
                    "rule per file; sizes = source lines per directory group. Rule = only decrease: "
                    "a new hit or a larger size is a regression. Targets (M1.10) are in the design "
                    "doc and enforced with --targets. Regenerate deliberately: "
                    "python3 tests/L0/contract/check-core-boundary.py --update-baseline"
                ),
                "hits": hits,
                "sizes": sizes,
            }
            (repo / BASELINE_REL).write_text(json.dumps(payload, ensure_ascii=False, indent=1) + "\n",
                                            encoding="utf-8")
            print(f"[boundary] PASS (baseline rewritten) — {BASELINE_REL}")
            return 0
        baseline = load_baseline(repo)
    except CannotJudge as error:
        print(f"[boundary] CANNOT JUDGE: {error}", file=sys.stderr)
        return 2

    regressions = 0
    improvements = 0

    out("[boundary] (a) forbidden symbols in the adapter layer")
    for name, _pattern, _globs, why in RULES:
        base_files = baseline.get("hits", {}).get(name, {})
        now_files = hits[name]
        stale = False
        for path, count in sorted(now_files.items()):
            allowed = base_files.get(path, 0)
            if count > allowed:
                regressions += 1
                out(f"  ✗ {name}: {path} has {count} hit(s), baseline {allowed} — {why}")
            elif count < allowed:
                stale = True
        for path, allowed in sorted(base_files.items()):
            if path not in now_files:
                stale = True
        grew = any(count > base_files.get(p, 0) for p, count in now_files.items())
        if stale and not grew:
            improvements += 1
            out(f"  · {name}: lower than baseline (only-decrease; pass --update-baseline to lock in)")
        elif not grew:
            total = sum(now_files.values())
            out(f"  ✓ {name}: {total} hit(s) in {len(now_files)} file(s) (baseline)")

    out("[boundary] (b) adapter size (source lines per group)")
    for group, _globs, target in GROUPS:
        base = baseline.get("sizes", {}).get(group, 0)
        now = sizes.get(group, 0)
        if now > base:
            regressions += 1
            out(f"  ✗ {group}: {now} lines > baseline {base} (the kernel absorbs code, adapters shrink)")
        elif now < base:
            improvements += 1
            out(f"  · {group}: {now} lines < baseline {base} (only-decrease)")
        else:
            out(f"  ✓ {group}: {now} lines (baseline)")
        if targets and now > target:
            regressions += 1
            out(f"  ✗ {group}: {now} lines > M1.10 target {target}")

    if show_diff:
        for note in notes:
            out(f"  · {note}")

    if notes:
        out(f"[boundary] {len(notes)} allowed mention(s) marked `{ALLOW_MARKER}` (counted, never silent)")
        if not show_diff:
            out("  (pass --show-diff to print them)")

    if regressions:
        out(f"[boundary] FAIL: {regressions} regression(s) — the adapter layer grew, the kernel did not absorb it")
        return 1
    if improvements:
        out(f"[boundary] PASS — {improvements} group(s) below baseline; lower the baseline when you land the shrink")
    else:
        out("[boundary] PASS — adapter layer holds the line")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
