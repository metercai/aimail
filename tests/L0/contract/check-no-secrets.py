#!/usr/bin/env python3
"""Secret-scanning gate for the CURRENT tree (audit M-03).

Scope: files that are tracked or would be committed (`git ls-files --cached --others
--exclude-standard`). It intentionally does NOT scan git history: the historical
commit of the L2 evidence keys still exists and must be removed with git filter-repo
as a separate, coordinated operation with credential rotation.

Two judgments:
  1. No committed credential/database/log file types (*.key, *.admin_key, *.db*,
     *.sqlite*, *.log).
  2. No high-signal secret value in text files (PEM private keys, cloud/CI tokens,
     or a high-entropy value assigned to api_key/admin_key/secret/token fields).

Exit codes: 0 pass, 1 violation, 2 cannot-judge (fail-closed).
"""
from __future__ import annotations

import re
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]

FORBIDDEN_EXT = re.compile(r"\.(key|admin_key|db|db-wal|db-shm|db-journal|sqlite|sqlite3|log)$", re.I)
ALLOW_PLACEHOLDER = re.compile(
    r"redacted|placeholder|example|dummy|fake|not-a-real|sample|changeme|your[_-]|xxxx|0{16,}",
    re.I,
)
PATTERNS: dict[str, re.Pattern[str]] = {
    "pem-private-key": re.compile(r"-----BEGIN (?:RSA |EC |OPENSSH |DSA |PGP )?PRIVATE KEY-----"),
    "aws-access-key": re.compile(r"\bAKIA[0-9A-Z]{16}\b"),
    "github-token": re.compile(r"\bgh[pousr]_[A-Za-z0-9]{30,}\b"),
    "slack-token": re.compile(r"\bxox[baprs]-[A-Za-z0-9-]{10,}\b"),
    "secret-assignment": re.compile(
        r"""(?i)["']?(api[_-]?key|admin[_-]?key|webhook[_-]?secret|secret[_-]?key|"""
        r"""password|access[_-]?token|auth[_-]?token)["']?\s*[:=]\s*["']?([A-Za-z0-9+/_\-]{20,})["']?"""
    ),
}


def candidates() -> list[str]:
    r = subprocess.run(
        ["git", "-C", str(ROOT), "ls-files", "-z", "--cached", "--others", "--exclude-standard"],
        capture_output=True, text=True, check=False,
    )
    if r.returncode != 0:
        raise RuntimeError(r.stderr.strip() or "git ls-files failed")
    return [x for x in r.stdout.split("\0") if x]


def main() -> int:
    try:
        files = candidates()
    except Exception as exc:  # noqa: BLE001 - fail-closed
        print(f"[secrets] CANNOT JUDGE: {exc}")
        return 2

    findings: list[str] = []
    for rel in files:
        p = ROOT / rel
        if not p.is_file():
            continue
        if FORBIDDEN_EXT.search(p.name):
            findings.append(f"{rel}: forbidden credential/database/log file type")
            continue
        try:
            raw = p.read_bytes()
        except OSError as exc:
            findings.append(f"{rel}: unreadable ({exc})")
            continue
        if b"\0" in raw[:4096]:
            continue  # binary; extension check above is the gate for binaries
        try:
            text = raw.decode("utf-8")
        except UnicodeDecodeError:
            continue
        for name, rx in PATTERNS.items():
            for m in rx.finditer(text):
                if name == "secret-assignment" and ALLOW_PLACEHOLDER.search(m.group(2)):
                    continue
                line = text.count("\n", 0, m.start()) + 1
                findings.append(f"{rel}:{line}: {name}")

    if findings:
        print(f"[secrets] FAIL: {len(findings)} secret/credential finding(s) in the working tree:")
        for f in findings[:50]:
            print(f"  - {f}")
        if len(findings) > 50:
            print(f"  ... and {len(findings) - 50} more")
        print("[secrets] Rotate the exposed credential, remove the file (git rm), and purge it "
              "from history with git filter-repo before pushing.")
        return 1
    print(f"[secrets] PASS: {len(files)} candidate files, no credential files or high-signal secrets")
    return 0


if __name__ == "__main__":
    sys.exit(main())
