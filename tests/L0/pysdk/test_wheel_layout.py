"""The published wheel is judged as an artifact, not as a config table.

This file replaces ``test_wheel_manifest.py``. That test parsed hatchling's
``force-include`` table to prove "every shipped module is really in the wheel" — it existed
because 38 hand-written rows could drift from the tree, and a missing row failed LATE, inside
a real host, as ``cannot import name 'outbound'``.

Since M1.1 the wheel is built by maturin from ``pysdk/aimail/``, so there is no table to
drift: the file set of the package directory *is* the file set of the wheel. That is a
stronger property than the one the old test checked, and it is judged here directly on the
built artifact, because "config says so" was never the thing that shipped.

Three assertions (design §9.2.1):

1. ``aimail/**`` in the wheel == ``pysdk/aimail/**`` in the tree (no more, no less);
2. ``aimail/_core.<abi>.so`` (or ``.pyd``) is present, ``import aimail._ffi`` works and
   ``abi_version()`` is readable — i.e. the native half really loads;
3. the wheel's platform tag is not ``any`` — a pure-Python wheel would install everywhere and
   then fail at the first call.

A gate that cannot build the wheel cannot judge it: missing ``maturin``/``cargo`` fails here
instead of skipping (see tests/L0/run.sh for the same rule).
"""

from __future__ import annotations

import os
import shutil
import subprocess
import sys
import zipfile
from pathlib import Path

# cargo lives under ~/.cargo/bin on the L0 runner; pytest's PATH may not include it.
_CARGO_BIN = os.path.expanduser("~/.cargo/bin")
if _CARGO_BIN not in os.environ.get("PATH", ""):
    os.environ["PATH"] = os.environ.get("PATH", "") + os.pathsep + _CARGO_BIN

import pytest

REPO = Path(__file__).resolve().parents[3]
PKG = REPO / "pysdk" / "aimail"
SKIP_SUFFIXES = (".pyc",)


def _tree_files() -> set[str]:
    """Every file the source package owns, as wheel-relative paths.

    ``pysdk/aimail/resources/`` is excluded on purpose: it is a *staged* copy of the repo-root
    ``resources/`` (maturin cannot rename a directory into the package the way hatchling's
    force-include could), so it is judged against its source instead of against the tree.
    """
    out: set[str] = set()
    staged = PKG / "resources"
    for path in PKG.rglob("*"):
        if not path.is_file():
            continue
        if "__pycache__" in path.parts:
            continue
        if path.suffix in SKIP_SUFFIXES:
            continue
        if staged in path.parents:
            continue
        out.add("aimail/" + path.relative_to(PKG).as_posix())
    assert out, "pysdk/aimail/ produced no files; the package directory is wrong"
    return out


def _resource_files() -> set[str]:
    """The resource payload the wheel must carry, taken from the repo-root true source."""
    out: set[str] = set()
    source = REPO / "resources"
    for path in source.rglob("*"):
        if path.is_file():
            out.add("aimail/resources/" + path.relative_to(source).as_posix())
    assert out, "repo-root resources/ produced no files"
    return out


@pytest.fixture(scope="session")
def wheel(tmp_path_factory: pytest.TempPathFactory) -> Path:
    """Build the wheel once per session with maturin."""
    out = tmp_path_factory.mktemp("wheel")
    missing = [tool for tool in ("maturin",) if shutil.which(tool) is None]
    if missing:
        pytest.fail(
            "maturin is not installed, so the shipped artifact cannot be judged "
            f"(missing: {', '.join(missing)}). Install it with `pip install 'maturin>=1.7,<2.0'`; "
            "a wheel that was never built must not be reported as passing."
        )
    if shutil.which("cargo") is None:
        pytest.fail(
            "cargo is missing, so the native module cannot be built. Install the toolchain "
            "pinned in rust/rust-toolchain.toml."
        )
    env = dict(os.environ)
    # `--compatibility off`: this fixture judges what the wheel *is* (layout, tag, the native
    # module inside, importability) — not the manylinux repair, which is judged where the
    # release wheel is actually produced (publish.yml's pypi-build on a cold target, plus
    # tests/L0/artifacts/l2-verify-wheel.sh). Keeping the audit here made the gate depend on
    # cache hygiene: when a restored `rust/target` carries cargo fingerprints but not the
    # cdylib, cargo says "Finished" and the audit fails reading a file that was never written —
    # a red on a correct wheel (observed in dry-run 46502639123).
    # A restored target cache can carry fingerprints without the cdylib; cargo then says
    # "Finished" and maturin fails opening target/maturin/lib_core.so. Force the crate rebuild.
    subprocess.run(
        ["cargo", "clean", "-p", "aimail-py"],
        cwd=REPO / "rust",
        capture_output=True,
        text=True,
        env=env,
        check=False,
    )
    # Maturin stages through target/maturin; a restored/cleaned target cache may not have the
    # directory and rename(2) then fails with ENOENT (seen on a cold GitHub runner). Create it.
    (REPO / "rust" / "target" / "maturin").mkdir(parents=True, exist_ok=True)
    # Clean, then build the cdylib explicitly: maturin only stages it, and on a cold/racy CI
    # target it can otherwise finish without target/debug/lib_core.so.
    subprocess.run(
        ["cargo", "build", "-p", "aimail-py"],
        cwd=REPO / "rust",
        capture_output=True,
        text=True,
        env=env,
        check=False,
    )
    # Maturin stages through target/maturin; cargo clean above may remove that directory and
    # rename(2) then fails with ENOENT (seen on a cold GitHub runner). Create it after clean/build.
    (REPO / "rust" / "target" / "maturin").mkdir(parents=True, exist_ok=True)
    proc = subprocess.run(
        [sys.executable, "-m", "maturin", "build", "--compatibility", "off", "--out", str(out)],
        cwd=REPO,
        capture_output=True,
        text=True,
        env=env,
        check=False,
    )
    assert proc.returncode == 0, f"maturin build failed:\n{proc.stdout}\n{proc.stderr}"
    wheels = sorted(out.glob("*.whl"))
    assert len(wheels) == 1, f"expected exactly one wheel, got {wheels}"
    return wheels[0]


def test_wheel_ships_exactly_the_package_tree(wheel: Path) -> None:
    """Assertion 1: no module is forgotten, no stray file is shipped."""
    with zipfile.ZipFile(wheel) as archive:
        names = {n for n in archive.namelist() if not n.endswith("/")}
    shipped = {n for n in names if n.startswith("aimail/")}
    native = {n for n in shipped if n.endswith((".so", ".pyd"))}
    expected = _tree_files() | _resource_files()

    missing = expected - shipped
    extra = shipped - expected - native
    assert not missing, (
        "the wheel is missing files that exist in pysdk/aimail/ "
        f"(a host would fail to import them): {sorted(missing)}"
    )
    assert not extra, f"the wheel ships files that are not in pysdk/aimail/: {sorted(extra)}"


def test_the_staged_copy_is_generated_not_committed() -> None:
    """The in-package resource copy must never be committed: repo-root resources/ is the source.

    maturin needs the copy on disk (it honours .gitignore, so an ignored copy never ships), and a
    tracked copy would be a second source of truth — exactly what test_resources_single_source
    forbids. This asserts the line is not crossed.
    """
    tracked = subprocess.run(
        ["git", "ls-files", "--", "pysdk/aimail/resources"],
        cwd=REPO,
        capture_output=True,
        text=True,
        check=False,
    )
    assert tracked.returncode == 0, tracked.stderr
    assert not tracked.stdout.strip(), (
        "pysdk/aimail/resources/ is committed; it is a staged copy of repo-root resources/ "
        f"and must stay generated: {tracked.stdout.split()[:5]}"
    )


def test_native_module_is_inside_and_importable(wheel: Path, tmp_path: Path) -> None:
    """Assertion 2: the extension exists and ``abi_version()`` is readable."""
    with zipfile.ZipFile(wheel) as archive:
        native = [n for n in archive.namelist() if n.startswith("aimail/_core.") and n.endswith((".so", ".pyd"))]
    assert native, (
        "the wheel carries no aimail/_core.<abi>.so — the package would install and then fail "
        "at the first kernel call"
    )

    target = tmp_path / "site"
    install = subprocess.run(
        [sys.executable, "-m", "pip", "install", "--quiet", "--no-index", "--target", str(target), str(wheel)],
        capture_output=True,
        text=True,
        check=False,
    )
    assert install.returncode == 0, f"pip install of the built wheel failed:\n{install.stderr}"

    probe = (
        "import aimail, aimail.com._ffi as ffi;"
        "v = ffi.abi_version();"
        "caps = ffi.capabilities();"
        "assert isinstance(v, tuple) and len(v) == 2, v;"
        "assert v[0] == ffi.EXPECTED_ABI_MAJOR, v;"
        "assert set(caps) == {'did-sign', 'did-verify', 'sealed-v1', 'did-http-auth'}, caps;"
        "assert all(caps.values()), caps;"
        "surf = ffi.contract_surface();"
        "assert surf['abi']['major'] == ffi.EXPECTED_ABI_MAJOR, surf;"
        "assert surf['capabilities'] == caps, surf;"
        "tpl = ffi.audit_templates();"
        "assert len(tpl) == 6, tpl;"
        "assert all(x.startswith('[aimail-') and '{' in x for x in tpl), tpl;"
        "print('ok', v, sorted(caps))"
    )
    env = dict(os.environ)
    env["PYTHONPATH"] = str(target)
    run = subprocess.run(
        [sys.executable, "-c", probe], capture_output=True, text=True, env=env, check=False
    )
    assert run.returncode == 0, (
        "the installed wheel cannot be imported or reports the wrong ABI:\n"
        f"{run.stdout}\n{run.stderr}"
    )
    assert "ok" in run.stdout


def test_platform_tag_is_not_any(wheel: Path) -> None:
    """Assertion 3: a `py3-none-any` wheel would install where the native module cannot run."""
    name = wheel.name
    assert "none-any" not in name, (
        f"{name} is a pure-Python wheel: it would install on any platform and fail at the first "
        "kernel call. The native module must be inside the package wheel."
    )
    assert "abi3" in name, f"{name} is not an abi3 wheel; one wheel per Python version would be needed"


def test_retired_v1_sources_stay_out_of_the_tree_and_the_wheel(wheel: Path) -> None:
    """The v1 host layer and its patchers must not come back (kept from the old manifest test)."""
    with zipfile.ZipFile(wheel) as archive:
        shipped = {n for n in archive.namelist() if n.startswith("aimail/")}
    assert not any(n.startswith(("aimail/hermes/",)) for n in shipped), (
        "retired v1 host sources are back in the wheel: "
        f"{sorted(n for n in shipped if n.startswith(('aimail/hermes/',)))}"
    )
    assert (PKG / "hosts" / "hermes_plugin" / "__init__.py").is_file()
    assert (PKG / "hosts" / "deerflow_plugin" / "__init__.py").is_file()
    assert "aimail/hosts/hermes_plugin/__init__.py" in shipped
    assert "aimail/hosts/deerflow_plugin/__init__.py" in shipped
