#!/usr/bin/env bash
# @level L0
# @scenario any
# Release gate L0 — full test sweep before ANY publish (local + CI).
# Run from repo root (or anywhere; script locates the root itself).
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$ROOT"

echo "═══ [L0] python lint + unit tests ═══"
# SDK resource single true source (2026-09-25): true source=repo root resources/ (git tracked, only editable place).
# The copy bundled with each adapter package is a generated artifact **staged by each package's own prepack** (already gitignored) —— npm
# tarball can only pack files within the package directory, so staging is part of each package's packaging process, no repo-level unified script.
# pysdk side does not need a copy: in repo checkout, SDK reads repo root resources/ directly (_resources_release.resources_root).
# The gate here stages the copy for each of the 3 packages, so that contract rule ③ can read it (in a clean clone, the generated artifact does not exist).
bash tests/L0/stage-resources.sh
# Contract single true source gate (2026-09-27): agent internal contract surface (skill/toolset registration names, binding file names,
# Single source of truth for (pointer filename, inbound path) =
# pysdk/aimail_contract.py; guarded by ① two constant modules (pysdk/aimail_contract.py +
# tssdk/.../mail-core/src/contract.ts) item-by-item == checklist ② 5 SKILL.md frontmatter
# name:/toolset: == checklist ③ literal location ratchet baseline (only decrease allowed, no increase) three rules. Rust side
# (gateway/bridge) not covered in this batch, registered as GAP in script output (script item (a)).
# ⚠ Must be placed after each package resource staging —— Rule ③ needs to read 3 in-package SKILL.md (generated artifacts).
_css_rc=0
# The contract gate judges the in-package SKILL.md frontmatter, which is a *generated*
# artifact (tssdk prepack stages repo-root resources/ into the package; gitignored).
# A fresh checkout therefore has no such file — stage it first, exactly as prepack does,
# otherwise the gate can only answer CANNOT JUDGE (rc=2) and L0 fails closed on a clean tree.
_st_rc=0
node tssdk/packages/agent-aimail/scripts/stage-resources.mjs \
  --dest tssdk/packages/agent-aimail/resources >/dev/null 2>&1 || _st_rc=$?
if [ "$_st_rc" -ne 0 ]; then
  echo "[L0] FAIL: stage-resources rc=$_st_rc (in-package SKILL.md cannot be produced; contract gate would be blind)"
  exit 1
fi
python3 tests/L0/contract/check-contract-single-source.py || _css_rc=$?
if [ "$_css_rc" -ne 0 ]; then
  echo "[L0] FAIL: contract single-source check rc=$_css_rc (1=drift/violation, 2=cannot-judge; fail-closed)"
  exit 1
fi
echo "[L0] contract single-source: consts == manifest; frontmatter 5/5; literal ratchet clean"

# License-policy gate (audit M-05): repo-wide Apache-2.0. Checks LICENSE text, pyproject /
# Rust / npm license metadata, per-package LICENSE copies and docs that still claim GPL.
_lic_rc=0
python3 tests/L0/contract/check-license.py || _lic_rc=$?
if [ "$_lic_rc" -ne 0 ]; then
  echo "[L0] FAIL: license metadata policy rc=$_lic_rc (1=violation, 2=cannot-judge; fail-closed)"
  exit 1
fi

# Secret-scanning gate (audit M-03): no committed key/DB/log files and no high-signal secrets in
# the current tree. History purging (filter-repo) is a separate coordinated operation.
_sec_rc=0
python3 tests/L0/contract/check-no-secrets.py || _sec_rc=$?
if [ "$_sec_rc" -ne 0 ]; then
  echo "[L0] FAIL: secret scan rc=$_sec_rc (1=secret found, 2=cannot-judge; fail-closed)"
  exit 1
fi
# No-local-endpoint gate (2026-11-25): the naming contract carries NAMES only. The v1 hermes webhook
# pair left with its adapter, then the loopback listener keys left when SSE-V2 stopped binding local
# ports. This gate fails if an endpoint key/constant comes back, if a listener symbol or inbound
# route literal reappears, or if the retired v1 adapter directory returns.
_lps_rc=0
python3 tests/L0/contract/check-legacy-push-scope.py || _lps_rc=$?
if [ "$_lps_rc" -ne 0 ]; then
  echo "[L0] FAIL: legacy-push scope rc=$_lps_rc (1=regressed, 2=cannot-judge; fail-closed)"
  exit 1
fi

# Shared Rust kernel (M1): the kernel crates are part of the SDK, so they are part of L0.
# Fail-closed: once rust/ exists, a missing toolchain is a GAP that fails the gate, never a skip —
# a green gate that never compiled the kernel would be the worst possible answer.
if [ -f rust/Cargo.toml ]; then
  if ! command -v cargo >/dev/null 2>&1; then
    echo "[L0] FAIL: rust/ exists but cargo is not installed (fail-closed; see rust/rust-toolchain.toml)"
    exit 1
  fi
  echo "═══ [L0] rust kernel: fmt + clippy + tests ═══"
  # PyO3 extension modules on macOS resolve Python C-API symbols at load time; without the
  # dynamic-lookup link flag, `cargo test` (the pyo3 unit tests) and `cargo build -p aimail-py`
  # fail at link time even though the extension itself is valid. Linux does not need it.
  RUST_LINK_FLAGS=""
  if [ "$(uname -s 2>/dev/null || true)" = "Darwin" ]; then
    RUST_LINK_FLAGS="-C link-arg=-undefined -C link-arg=dynamic_lookup"
  fi
  ( cd rust && cargo fmt --all --check ) || { echo "[L0] FAIL: cargo fmt --check"; exit 1; }
  ( cd rust && cargo clippy --all-targets -- -D warnings ) || { echo "[L0] FAIL: cargo clippy"; exit 1; }
  ( cd rust && RUSTFLAGS="${RUSTFLAGS:+$RUSTFLAGS }$RUST_LINK_FLAGS" cargo test ) || { echo "[L0] FAIL: cargo test"; exit 1; }
  # Generated shims (M1.3): the py/ts mirrors of aimail-contract must equal what the Rust
  # constants produce. `--check` never writes, so a stale shim fails the commit instead of
  # being silently repaired under the reviewer's feet.
  ( cd rust && cargo xtask gen --check ) || { echo "[L0] FAIL: cargo xtask gen --check (regenerate with `cd rust && cargo xtask gen`)"; exit 1; }
  # Conformance vectors (M1.4): every registered vector file must have an executor and pass.
  # A vector nobody runs is worse than no vector, so the runner refuses unknown files.
  ( cd rust && cargo xtask vectors --check ) || { echo "[L0] FAIL: cargo xtask vectors"; exit 1; }
  # The M1 freeze (M1.10): the seven surfaces in migration §6 must still hold, and the
  # dual-track carrier switches must stay deleted (count 0). Breaking a frozen surface is a
  # deliberate edit to the freeze record and an `abi minor`, never a quiet refactor.
  ( cd rust && cargo xtask freeze ) || { echo "[L0] FAIL: cargo xtask freeze (a frozen surface moved — see docs/aimail-m1-freeze.md)"; exit 1; }
  echo "[L0] rust kernel: fmt/clippy/test green; generated shims match aimail-contract"
  # Binding byte-invariance (R3-d / S1): the kernel may rewrite a user's binding file (pause,
  # provenance backfill, re-activation). If a rewrite changes a byte, every diff drifts and every
  # L2 evidence line that quotes file content stops matching. The check double-writes the same
  # document with the shipped Python and with aimail-store::binding, then compares path, bytes,
  # 0600/0700 permissions and a read→write round trip.
  PYTHONPATH="$PWD/pysdk${PYTHONPATH:+:$PYTHONPATH}" python3 rust/crates/aimail-store/scripts/compare-binding-bytes.py >/dev/null \
    || { echo "[L0] FAIL: binding byte-equivalence (the kernel would rewrite user files differently; see rust/crates/aimail-store/scripts/compare-binding-bytes.py)"; exit 1; }
  echo "[L0] binding bytes: kernel == SDK (path, bytes, 0600/0700, read→write round trip)"
  # Core smoke (S6 / R4-c): the native extension must load *the way the wheel would*. Deliberately not
  # `maturin develop` — that is minutes per run; importlib over the cdylib is a second and answers the
  # questions L0 asks: does it import, is the ABI pair what Python expects, does a vector-pinned call
  # still return the pinned value.
  ( cd rust && RUSTFLAGS="${RUSTFLAGS:+$RUSTFLAGS }$RUST_LINK_FLAGS" cargo build -q -p aimail-py ) || { echo "[L0] FAIL: cargo build -p aimail-py (core smoke cannot run without the extension)"; exit 1; }
  python3 tests/L0/pysdk/core-smoke.py || { echo "[L0] FAIL: core smoke (the native extension is not loadable/consistent — see tests/L0/pysdk/core-smoke.py)"; exit 1; }
  # Node addon smoke (S6c): the same questions for the napi side. The platform sub-packages are §10 D-1
  # and land with the packaging matrix (S8); what L0 can answer today is "the addon registers, the ABI
  # pair matches, the vectors still reproduce, and the pull handle is drivable".
  if command -v node >/dev/null 2>&1; then
    ( cd rust && cargo build -q -p aimail-node ) || { echo "[L0] FAIL: cargo build -p aimail-node (node smoke cannot run without the addon)"; exit 1; }
    node tests/L0/node/core-smoke.mjs || { echo "[L0] FAIL: node smoke (the addon is not loadable/consistent — see tests/L0/node/core-smoke.mjs)"; exit 1; }
  else
    echo "[L0] node smoke: SKIPPED (node not installed) — the addon build is CI's job, see §3"
  fi
fi
# Core-boundary ratchet (M1.3): the adapter layer must shrink while the kernel absorbs it.
# §8.2 forbidden symbols (own HTTP/SSE client, own signing, own routing) and §8.3 size caps are
# recorded in core-boundary-baseline.json and may only go down. Regressions are red; decreases
# are printed so the baseline gets lowered when a sink lands.
_cb_rc=0
python3 tests/L0/contract/check-core-boundary.py . || _cb_rc=$?
if [ "$_cb_rc" -ne 0 ]; then
  echo "[L0] FAIL: core-boundary ratchet rc=$_cb_rc (1=adapter regressed, 2=cannot-judge; fail-closed)"
  exit 1
fi

# M1 carrier gates (R1, docs/aimail-m1-remediation.md §6/§7). Two judgements, both ratchets:
#   symbols (D1/G-I2)  — the SDKs must not own an HTTP client, an SSE frame parser, an HMAC signer
#                        or an FTS index; aimail-transport/auth/store do (a second copy is a second
#                        contract, and the first M1 drifted exactly here).
#   legacy  (D2/G-CARRIER) — the old implementations still in the SDKs, per R5 layer; each number
#                        must reach 0 as that layer is absorbed, and `--update` refuses an increase
#                        (locking in a regression is how the first M1 was signed off early).
_cc_rc=0
python3 tests/L0/contract/check-carrier.py --check || _cc_rc=$?
if [ "$_cc_rc" -ne 0 ]; then
  echo "[L0] FAIL: carrier ratchet rc=$_cc_rc (1=regression, 2=cannot-judge; fail-closed)"
  exit 1
fi
echo "[L0] carrier: no new contract implementation in the SDKs (D1/D2 ratchets hold)"

# Zero-bridge symbol ratchet (2026-09-28 SDK de-bridging, owner ruling): Environment (bridge/routing) is self-held by CLI ——
# SDK only does best-effort "inbound live/down" notification (`aimail address -a <addr> --inbound-live`).
# Static negative assertions four (hit = 0): ① AST identifiers in pysdk/**/*.py ② tssdk/packages/*/src + test
# (excluding ratchet's own symbol table startup-hook.test.ts) code after stripping comments ③ Contract source of truth must not contain bridge keys
# ④**Citation side**(2026-09-28 supplement): .py/.ts/.sh/.md in pysdk/ tssdk/ cli/ tests/ **∪ no extension
# executable/shebang scripts** (2026-09-28 second supplement: extension whitelist previously skipped the entire no-suffix main entry cli/aimail
# —— its dead reference `from aimail_base import ensure_bridge_routes_for_system` slipped through another round,
# Gate L1 101 PASS/12 FAIL all failed due to that ImportError) where, retired
# symbols must not be referenced by import/alias/member access/definition/parameter/dynamic call name —— Root cause: ①② only guard SDK's own
# files, "importing a deleted symbol elsewhere" slipped through (measured cli/setup_system.py + cli/repair.py three places
# dead references ⇒ Gate L1 45 red all failed due to same ImportError), and pyflakes **does not report** "importing
# non-existent name from module". Comments/docstrings do not count as references; explicit `retired:` explanation lines are printed in a separate section.
# Adding a bridge symbol/rolling back a routing call/referencing retired symbol elsewhere ⇒ this step red (fail-closed, rc=2 cannot-judge also red).
_zb_rc=0
python3 tests/L0/contract/check-zero-bridge.py . || _zb_rc=$?
if [ "$_zb_rc" -ne 0 ]; then
  echo "[L0] FAIL: zero-bridge ratchet rc=$_zb_rc (1=bridge symbol hit, 2=cannot-judge; fail-closed)"
  exit 1
fi
echo "[L0] zero-bridge: SDK/reference side zero bridge symbols"
# File ownership gate (owner layered ruling A, 2026-09-28; integration same as [zero-bridge]):
#   System-level environment file (aimail_gateway.json) only written by **CLI**; per-agent binding file
#   (contract key binding_file, no literal written to avoid hitting literal ratchet) only written by **SDK**; reverse only read allowed.
#   CLI modifying binding content must go through pysdk's semantic thin functions (update_binding / backfill_binding /
#   rename_binding → internally via save_agent_config, atomic tmp+rename+0600 invariant),
#   no longer self-holding write calls.
# Four judgment evidence items (a)(b)(c)(d) see tests/L0/contract/check-file-ownership.py module docstring;
# Baseline tests/L0/contract/file-ownership-baseline.json currently **empty** ⇒ any new out-of-bounds write
# immediately red (rc=1); inline escape hatch file-ownership-allowed:<reason> lines are **printed in a separate section** by script
# (visible not silent); cannot-judge (baseline missing/path unreadable) rc=2 ⇒ fail-closed also red.
_fo_rc=0
python3 tests/L0/contract/check-file-ownership.py . || _fo_rc=$?
if [ "$_fo_rc" -ne 0 ]; then
  echo "[L0] FAIL: file-ownership rc=$_fo_rc (1=out-of-bounds write, 2=cannot-judge; fail-closed)"
  exit 1
fi
echo "[L0] file-ownership: CLI ↛ binding file / SDK ↛ system env (baseline empty)"
# Documentation↔implementation (2026-09-27, user ruling "capabilities promised in docs must be
# backed by implementation") now lives in check-contract-single-source.py rule (d): the adapter
# playbooks must quote every manifest value verbatim. The old separate gate checked the bootstrap
# doc (docs/agent-self-setup.md) symbol by symbol; that doc was retired on 2026-11-28 with the
# CLI-era flow it described, so the gate went with its only subject.
# pnpm warm-set single source (dsh host image offline plugin install): the dsh host image
# preheats the pnpm store from docker/pnpm-warm.json and runs offline (PNPM_CONFIG_OFFLINE),
# so the manifest must stay equal to the plugin's runtime deps — drift breaks the offline
# `dsh plugin add` at QA time, not at build time.
_wd_rc=0
python3 tests/env/check-warm-deps.py || _wd_rc=$?
if [ "$_wd_rc" -ne 0 ]; then
  echo "[L0] FAIL: pnpm warm-deps rc=$_wd_rc (1=drift, 2=cannot-judge; fail-closed)"
  exit 1
fi
# Platform boundary gate: CLI code must not contain platform literal branches (adding platform/multi-agent registration only changes
# platform-boundary (CLI contains no platform literals) migrated to the CLI domain gate (closed repo: aimail-advanced/tests/cli-domain/run-cli-gates.sh)
# Core runtime modules: strict (no unused/undefined). Deploy-time patch
# v2 runtime modules: strict (no unused/undefined). The whole v1 push/CLI surface (hermes adapter,
# install.py, sdk_ops.py, deer-flow adapter, hosts registry) was retired on 2026-11-25.
python3 -m pyflakes pysdk/aimail/com/aimail_base.py pysdk/aimail/tools/aimail_board.py pysdk/aimail/tools/aimail_tools.py \
  pysdk/aimail/tools/aimail_mcp_server.py pysdk/aimail/tools/aimail_agent.py pysdk/aimail/com/aimail_contract.py \
  pysdk/aimail/com/_ffi.py \
  pysdk/aimail/com/*.py pysdk/aimail/hosts/hermes_plugin/*.py pysdk/aimail/hosts/deerflow_plugin/*.py 2>/dev/null \
  || { echo "[L0] FAIL: pyflakes (core)"; exit 1; }
for f in $(find pysdk/aimail -name '*.py' -not -path '*__pycache__*'); do
  python3 -m py_compile "$f" || { echo "[L0] FAIL: py_compile $f"; exit 1; }
done

# ── pytest scope: every suite under tests/L0/pysdk/ is blocking ───────────────────────────
# Until 2026-11-28 there were two tiers: `tests/L0/pysdk/legacy-suites.txt` listed 23 "pysdk/CLI
# topic" suites that were printed as SKIP_LEGACY and never counted. With the CLI and the
# bridge deleted, that split stopped describing anything: all 23 import modules that still
# ship (aimail_base/tools/mcp_server/contract/agent/board) and all of them pass — measured
# here with `pytest tests/L0/pysdk` = 435 passed. Two tiers only made the verdict harder to read,
# so the list and the SKIP_LEGACY machinery are gone: a red suite is a red gate.
echo "[L0] pytest scope: all $(ls tests/L0/pysdk/test_*.py | wc -l) suite(s) blocking"
# `tail -2` used to hide WHICH test failed (a CI-only failure cost a full log dig);
# keep the traceback short but name the failing tests.
# Parallel when pytest-xdist is available: 435 tests went 43s -> ~15s on 8 workers, three runs
# clean. The suites bind ephemeral ports (`:0`), so workers do not fight over a fixed port; a
# machine without xdist falls back to the serial run instead of failing. Distribute by file:
# test_wheel_layout builds one session-scoped wheel and runs cargo clean/build; two workers in
# that file would race on target/maturin and produce a false red on a cold CI target.
_par=""
# Disabled: xdist scheduling made the Python hot-add thread test fail in CI.
_par=""
[ -n "$_par" ] || echo "[L0] pytest-xdist not installed — running serially (slower, same verdict)"
PYTHONPATH="$PWD/pysdk${PYTHONPATH:+:$PYTHONPATH}" python3 -m pytest tests/L0/pysdk/ -q --tb=line $_par 2>&1 | tail -25
_pytest_rc=${PIPESTATUS[0]}
[ "$_pytest_rc" -eq 0 ] || { echo "[L0] FAIL: pytest rc=$_pytest_rc"; exit 1; }

echo "═══ [L0] tssdk: build (pnpm build) + orphan guard + vitest ═══"
# The TS integration suites exercise the kernel's async bind/send paths. Build the release
# addon (the artifact users get) for the dist copy; the debug addon's timing exposed a Linux-only
# "no local DID identity" flake in the full sendmail/tools-activate suites (measured 2026-12-15,
# release addon green). The Rust debug addon is still built above for core-smoke.
( cd rust && cargo build -q --locked --release -p aimail-node ) \
  || { echo "[L0] FAIL: cargo build --release -p aimail-node (TS integration needs the release addon)"; exit 1; }
cd tssdk
# Single entry: root package.json build script encapsulates 5 packages tsc (avoiding three checklists maintained separately —— audit P2)
pnpm build
# Orphan artifact guard (audit 2026-09-21): *.js in lib/dist must have a corresponding src/*.ts.
# Counterexample: mail-core's install.ts has been deleted, but the stale lib/install.js is still referenced by package.json's
# files glob packed into the release bundle (14.5KB dead code + .d.ts inconsistent with src).
orphans=0
for pkg in packages/*/; do
  for d in lib dist; do
    [ -d "$pkg$d" ] || continue
    for f in "$pkg$d"/*.js; do
      [ -f "$f" ] || continue
      base=$(basename "$f" .js)
      find "$pkg/src" -name "$base.ts" -print -quit | grep -q . \
        || { echo "  ✗ orphan artifact (no src/$base.ts): $f"; orphans=$((orphans+1)); }
    done
  done
done
[ "$orphans" -eq 0 ] || { echo "[L0] FAIL: $orphans orphan artifact(s) in lib/dist"; exit 1; }
echo "[L0] orphan-artifact guard: all lib/dist artifacts have corresponding src"

# generated code (tool-spec.ts) must never be tracked — the canonical source is
# rust/crates/aimail-contract/tool-spec.json (M1.9; the Python copy in pysdk/aimail/ is
# generated from it by `cargo xtask gen`), and the package copy is produced at
# build/prepack time exactly like the staged resources/. A tracked copy would drift.
tracked_gen=$(git ls-files "tssdk/packages/agent-aimail/src/generated" | wc -l)
[ "$tracked_gen" -eq 0 ] || {
    echo "  ✗ generated artifact is tracked ($tracked_gen file(s)) — canonical is rust/crates/aimail-contract/tool-spec.json"
    exit 1
}
echo "[L0] generated-artifact guard: src/generated is untracked (canonical = aimail-contract/tool-spec.json)"
# The TypeScript suites mutate process-wide state (AIMAIL_HOME/HOME/cwd) and call the native
# kernel; a shared worker lets one file's cleanup change the next file's identity binding
# (CI-only flakes in sendmail/tools-activate, 2026-12-15). Run each test file in its own
# process. Still all 61 files; this is isolation, not a reduced gate.
node packages/agent-aimail/scripts/gen-tool-spec.mjs >/dev/null 2>&1
ts_fail=0; ts_files=0
for f in $(find test packages -type f -name '*.test.ts' | sort); do
  ts_files=$((ts_files + 1))
  if ! ./node_modules/.bin/vitest run "$f" --reporter=dot >/tmp/aimail-vitest-$$.log 2>&1; then
    ts_fail=$((ts_fail + 1))
    echo "  ✗ tssdk test file failed: $f"
    tail -80 /tmp/aimail-vitest-$$.log
  fi
done
[ "$ts_fail" -eq 0 ] || { echo "[L0] FAIL: $ts_fail tssdk test file(s) failed"; exit 1; }
echo "[L0] tssdk: $ts_files test file(s) isolated one-per-process — PASS"

echo "═══ [L0] PASS — all gates green ═══"
