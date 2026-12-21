#!/usr/bin/env bash
# verify-wheel.sh — build the aimail wheel and smoke-test it in a clean venv
# (three layouts: repo pysdk/aimail/ is exercised implicitly by the build; pip
# site-packages is the target here; bundle layout is covered by
# `cli/runtime_bundle.py check` at deploy time).
#
# Exit 0 = release-ready. Run before every publish:
#   bash tests/L0/artifacts/l2-verify-wheel.sh
# Overrides: AIMAIL_REPO (default: repo root, auto-detected), OUT_DIR
set -euo pipefail

REPO="${AIMAIL_REPO:-$(cd "$(dirname "$0")/../../.." && pwd)}"
OUT_DIR="${OUT_DIR:-$(mktemp -d /tmp/aimail-wheel.XXXXXX)}"
VENV_DIR="$(mktemp -d /tmp/aimail-venv.XXXXXX)"
PY="${PYTHON:-python3}"

cd "$REPO"
# owner 2026-10-07 (R5): package with no content change and already released ⇒ this gate SKIP (**loudly marked**, no silent false green).
# The "has it changed" verdict is decided by the tag comparison below, not by a helper script
# (deleted 2026-11-28: it keyed off ts-agent-aimail-v* tags that the single-package era stopped creating).
_pv=$(python3 -c "import re;print(re.search(r'(?m)^version = \"(.*)\"', open('pyproject.toml').read()).group(1))")
if git tag -l "pysdk-v$_pv" | grep -q . && git diff --quiet "pysdk-v$_pv" -- pysdk pyproject.toml; then
  echo "== verify-wheel: SKIP (pysdk no content changes, released pysdk-v$_pv —— no duplicate regression done)"; exit 0
fi
echo "== 1/5 build wheel → $OUT_DIR"
rm -rf "$OUT_DIR"
"$PY" -m build --wheel --outdir "$OUT_DIR" . >/dev/null 2>&1 || {
  echo "build failed (need: python3 -m pip install build)"; exit 1; }
# PEP 427:wheel filename uses normalized name(agent-aimail → agent_aimail,hyphen→underscore)
WHL=$(ls "$OUT_DIR"/agent_aimail-*.whl | head -1)
echo "   wheel: $WHL"

echo "== 2/5 clean venv install"
"$PY" -m venv "$VENV_DIR"
"$VENV_DIR/bin/pip" install -q "$WHL"

echo "== 3/5 import surface (all pip-layout modules)"
"$VENV_DIR/bin/python" - "$WHL" <<'PY'
import importlib, os, sys
import aimail

# The import surface the wheel must provide. Kept explicit (not derived from the tree) so a
# module that silently stops shipping is a red here; `gateway_api` left with the v1 push
# surface and `tool_spec`/`_ffi` joined with the M1 carrier (2026-11-30, found by a dry-run:
# the verifier still listed the retired module and failed on a wheel that was correct).
modules = [
    "aimail.com.aimail_base", "aimail.tools.aimail_tools", "aimail.tools.aimail_board",
    "aimail.tools.aimail_mcp_server", "aimail.tools.aimail_agent", "aimail.com.aimail_contract",
    "aimail.com.tool_spec", "aimail.com._ffi", "aimail.com._contract_generated",
    "aimail.com._resources_release", "aimail.com._aimail_bootstrap",
    "aimail.com.binding", "aimail.com.workspace_binding", "aimail.com.thread",
    "aimail.com.events", "aimail.com.agent_system_id",
    "aimail.hosts.hermes_plugin", "aimail.hosts.deerflow_plugin",
]
for m in modules:
    importlib.import_module(m)

# 0.3.0 breaking surface: the patch-era modules are NOT shipped any more. This used to be part of the
# list above, which made every 0.3.x release die at "import surface" (measured 2026-11-24, pypi-build
# run 45353491562: ModuleNotFoundError: aimail.hermes.patch_webhook). Asserting ABSENCE keeps the gate
# honest in the other direction too — a retired module coming back fails here.
removed_in_030 = [
    "aimail.hermes.patch_webhook", "aimail.hermes.patch_profiles",
    "aimail.hermes.ensure_config", "aimail.hermes.register_profiles",
    "aimail.hermes.toolsets",
    # v1 hermes adapter itself — retired 2026-11-25 (v2 = hermes_agent.plugins entry point).
    "aimail.hermes.aimail_hermes",
    # v1 push/CLI surface — retired 2026-11-25 ("keep only SSE-V2" ruling).
    "aimail.install", "aimail.sdk_ops", "aimail.hosts.registry",
    "aimail.deer-flow.aimail_inbound", "aimail.deer-flow.aimail_deerflow",
    "aimail.deer-flow.manage",
]
for m in removed_in_030:
    try:
        importlib.import_module(m)
    except ModuleNotFoundError:
        continue
    raise SystemExit(f"::error::{m} is back in the wheel — 0.3.0 removed the patch surface on purpose")
# path helpers resolve to real files inside the wheel
for d in (aimail.skills_dir(), aimail.board_role_prompt_dir()):
    assert os.path.isdir(d), f"missing dir: {d}"
assert os.path.isfile(aimail.mcp_server_path())
# The v1 deer-flow install scripts are gone with the adapter; the v2 extension needs no scripts.
import importlib.resources as _ir
assert not (_ir.files("aimail") / "deer-flow").is_dir(), "v1 deer-flow dir is back in the wheel"
print(f"   OK: {len(modules)} v2 modules + resource paths (aimail {aimail.__version__})")
PY

echo "== 4/5 retired entry points are absent"
"$VENV_DIR/bin/python" -c "import importlib; [importlib.import_module(m) for m in ('aimail.install','aimail.sdk_ops')]" \
    2>/dev/null && { echo "   retired CLI entries are still importable"; exit 1; } || true
echo "   OK: aimail.install / aimail.sdk_ops absent"

echo "== 5/5 version metadata"
EXPECT_VER="$("$PY" -c "import tomllib; print(tomllib.load(open('pyproject.toml','rb'))['project']['version'])")"
"$VENV_DIR/bin/python" - "$EXPECT_VER" <<'PY'
import sys
from importlib.metadata import version
assert version("agent-aimail") == sys.argv[1], f"{version('agent-aimail')} != {sys.argv[1]}"
print(f"   OK: installed version {version('agent-aimail')} matches pyproject")
PY

echo "== license/notice text (audit M-05: wheel and sdist carry Apache-2.0 LICENSE + did-sdk NOTICE)"
"$PY" - "$WHL" "$REPO" <<'PY'
import pathlib, sys, tarfile, zipfile

whl, repo = pathlib.Path(sys.argv[1]), pathlib.Path(sys.argv[2])
APACHE = ("Apache License", "Version 2.0")
NOTICE = ("did-sdk", "https://github.com/metercai/did-sdk", "Apache License", "Version 2.0")

with zipfile.ZipFile(whl) as z:
    lic = [n for n in z.namelist()
           if n.endswith("/LICENSE") or "/licenses/" in n and n.endswith("/LICENSE")]
    assert lic, f"wheel {whl.name} carries no LICENSE in its dist-info"
    text = z.read(lic[0]).decode("utf-8", "replace")
    assert all(t in text for t in APACHE), f"wheel LICENSE is not Apache-2.0: {lic[0]}"
    notice = [n for n in z.namelist()
              if n.endswith("/NOTICE") or "/licenses/" in n and n.endswith("/NOTICE")]
    assert notice, f"wheel {whl.name} carries no NOTICE in its dist-info"
    text = z.read(notice[0]).decode("utf-8", "replace")
    assert all(t in text for t in NOTICE), f"wheel NOTICE lacks the did-sdk attribution: {notice[0]}"
    print(f"   OK: wheel LICENSE at {lic[0]}, NOTICE at {notice[0]}")

sdists = sorted((repo / "dist").glob("agent_aimail-*.tar.gz"))
if not sdists:
    print("   (no sdist in dist/ for this local run — sdist check skipped; publish.yml builds it on linux-x64)")
else:
    sdist = sdists[-1]
    with tarfile.open(sdist, "r:gz") as t:
        names = t.getnames()
        top = names[0].split("/", 1)[0] if names else ""
        lic = f"{top}/LICENSE"
        assert lic in names, f"sdist {sdist.name} has no {lic}"
        text = t.extractfile(lic).read().decode("utf-8", "replace")
        assert all(x in text for x in APACHE), f"sdist LICENSE is not Apache-2.0: {lic}"
        notice = f"{top}/NOTICE"
        assert notice in names, f"sdist {sdist.name} has no {notice}"
        text = t.extractfile(notice).read().decode("utf-8", "replace")
        assert all(x in text for x in NOTICE), f"sdist NOTICE lacks the did-sdk attribution: {notice}"
        assert any(n.endswith("/pysdk/aimail/resources") or "/aimail/resources/skills/" in n for n in names), \
            f"sdist {sdist.name} does not carry the staged Python resources (audit H-11)"
        print(f"   OK: sdist LICENSE at {lic}, NOTICE at {notice} and staged resources present")
PY

rm -rf "$VENV_DIR"
echo "== verify-wheel: PASS (wheel at $WHL)"
echo "   publish with: twine upload $WHL"
