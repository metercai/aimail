#!/usr/bin/env python3
"""compare-binding-bytes.py — the double-write check for binding files (R3-d, plan §11 risk 4).

What it proves
--------------
The kernel may rewrite a user's binding file (pause, provenance backfill, activation). If that
rewrite changes a single byte, then: `git`-style backups stop matching, the L2 evidence lines that
quote file content drift, and a diff between two machines shows noise forever. So the same binding
is produced twice — once by the shipped Python (`aimail_base.save_agent_config`) and once by
`aimail_store::binding` — and compared byte for byte, plus:

  * the file mode (0600) and the directory mode (0700),
  * the path suffix (`systems/<sid>/<address>/<binding file>`),
  * a **read-rewrite round trip**: hand the Python file to the Rust writer and require the bytes
    back unchanged (this is the interesting case: order must be preserved, not normalized).

Usage
-----
    python3 rust/crates/aimail-store/scripts/compare-binding-bytes.py [--keep]

Exit code 0 only when every comparison matches; 1 otherwise. `--keep` leaves the temp tree for a
human to inspect.
"""

from __future__ import annotations

import json
import os
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

REPO = Path(__file__).resolve().parents[4]
RUST = REPO / "rust"

# A binding as an activation writes it — plus three things that a naive typed struct would lose:
# a non-ASCII value (ensure_ascii=False), an unknown nested field (forward compatibility), and a
# field order that is not alphabetical.
BINDING = {
    "email": "Alice@Test.Local",
    "gateway_url": "https://gw.test/",
    "domain": "test.local",
    "system_id": "system-1",
    "agent_system_id": "z6MkixjiUruuFywp7WQ1trmMFbqisfRF8o4tHanqmcAfdpVg",
    "host_id": "host_0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
    "workspace_binding": "1ca93fb661cba2d5a7e8cccfc261e72411b641880e5b4cd90412966cc5cb3fe4",
    "mapping_version": 1,
    "api_key": "secret-value-not-a-real-key",
    "agent_id": "l2dsh",
    "persona": "rédacteur",  # non-ASCII: python writes it raw, so must the kernel
    "binding_source": "activate-address-code",
    "activated_at": "2026-12-02T10:00:00Z",
    "future_field": {"nested": [1, 2], "flag": True},
    "paused": False,
}


def fail(message: str) -> None:
    print(f"  ✗ {message}")
    raise SystemExit(1)


def mode_of(path: Path) -> int:
    return path.stat().st_mode & 0o777


def build_py_core() -> None:
    """Build aimail/_core into the pysdk checkout so `import aimail` resolves its native half.

    CI has no installed SDK, and this gate is exactly the one that compares the two *writers*,
    so the Python side has to come from this repo's sources. `maturin build` is used rather than
    `develop` because the runner has no virtualenv to install into; the built extension is copied
    out of the wheel into pysdk/aimail/.
    """
    import shutil, zipfile
    if shutil.which("maturin") is None:
        print("[binding-bytes] maturin not on PATH; using the installed aimail._core")
        return
    print("[binding-bytes] building the python core once (maturin build)")
    out = REPO / "dist"
    subprocess.run(
        ["maturin", "build", "--release", "-m", "rust/bindings/aimail-py/Cargo.toml", "-o", str(out)],
        cwd=REPO, check=True, capture_output=True, text=True,
    )
    whl = max(out.glob("agent_aimail-*.whl"), key=lambda q: q.stat().st_mtime)
    with zipfile.ZipFile(whl) as z:
        for name in z.namelist():
            if name.startswith("aimail/_core."):
                dest = REPO / "pysdk" / name
                dest.parent.mkdir(parents=True, exist_ok=True)
                dest.write_bytes(z.read(name))
                print(f"[binding-bytes] installed {name} -> {dest}")


def build_rust() -> None:
    print("[binding-bytes] building the rust example once")
    subprocess.run(
        ["cargo", "build", "-q", "-p", "aimail-store", "--example", "binding_write"],
        cwd=RUST,
        check=True,
    )


def rust_write(home: Path, system_id: str, address: str, arg: str) -> Path:
    out = subprocess.run(
        [
            "cargo", "run", "-q", "-p", "aimail-store", "--example", "binding_write", "--",
            str(home), system_id, address, arg,
        ],
        cwd=RUST,
        check=True,
        capture_output=True,
        text=True,
    )
    return Path(out.stdout.strip())


def main() -> int:
    keep = "--keep" in sys.argv[1:]
    root = Path(tempfile.mkdtemp(prefix="aimail-binding-bytes-"))
    py_home = root / "py-home"
    rs_home = root / "rs-home"
    py_home.mkdir()
    rs_home.mkdir()
    build_py_core()
    build_rust()

    print(f"[binding-bytes] work tree: {root}")

    # ── 1. the Python writer (the shipped one) ────────────────────────────────────────────────
    os.environ["AIMAIL_HOME"] = str(py_home)
    sys.path.insert(0, str(REPO / "pysdk"))
    from aimail.com import aimail_base  # noqa: PLC0415 — after AIMAIL_HOME is set

    py_path = aimail_base.save_agent_config("l2dsh", dict(BINDING), "system-1")
    py_bytes = py_path.read_bytes()
    print(f"  · python wrote {py_path.relative_to(py_home)} ({len(py_bytes)} B, {oct(mode_of(py_path))})")

    # ── 2. the same document through the kernel writer ────────────────────────────────────────
    source = root / "binding.json"
    source.write_text(json.dumps(BINDING, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")
    rs_path = rust_write(rs_home, "system-1", BINDING["email"], str(source))
    rs_bytes = rs_path.read_bytes()
    print(f"  · rust  wrote {rs_path.relative_to(rs_home)} ({len(rs_bytes)} B, {oct(mode_of(rs_path))})")

    if py_path.relative_to(py_home) != rs_path.relative_to(rs_home):
        fail(f"path differs: py {py_path.relative_to(py_home)} vs rust {rs_path.relative_to(rs_home)}")
    print("  ✓ path layout identical (systems/<sid>/<address>/<binding file>)")

    if py_bytes != rs_bytes:
        py_text = py_bytes.decode("utf-8")
        rs_text = rs_bytes.decode("utf-8")
        for index, (a, b) in enumerate(zip(py_text.splitlines(), rs_text.splitlines()), 1):
            if a != b:
                fail(f"byte mismatch at line {index}:\n      py:   {a!r}\n      rust: {b!r}")
        fail(f"length differs: py {len(py_bytes)} B vs rust {len(rs_bytes)} B")
    print(f"  ✓ bytes identical ({len(py_bytes)} B) — indent, key order, escapes, trailing newline")

    if mode_of(py_path) != mode_of(rs_path):
        fail(f"file mode differs: py {oct(mode_of(py_path))} vs rust {oct(mode_of(rs_path))}")
    py_dir_mode = mode_of(py_path.parent)
    rs_dir_mode = mode_of(rs_path.parent)
    if py_dir_mode != rs_dir_mode:
        fail(f"directory mode differs: py {oct(py_dir_mode)} vs rust {oct(rs_dir_mode)}")
    print(f"  ✓ permissions identical (file {oct(mode_of(rs_path))}, dir {oct(rs_dir_mode)})")

    # ── 3. read-rewrite round trip: a kernel rewrite must not touch the file ──────────────────
    rewritten = rust_write(rs_home, "system-1", BINDING["email"], "--rewrite")
    after = rewritten.read_bytes()
    if after != py_bytes:
        fail("a read-rewrite changed the bytes — an existing file would be reordered on upgrade")
    print("  ✓ read → write round trip is byte-stable (order preserved, nothing normalized)")

    if not keep:
        shutil.rmtree(root, ignore_errors=True)
    else:
        print(f"[binding-bytes] kept: {root}")
    print("[binding-bytes] PASS — the kernel writes exactly what the SDK writes")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
