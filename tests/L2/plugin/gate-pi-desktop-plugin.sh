#!/usr/bin/env bash
# L2 pre-release gate for the PI-Desktop plugin (aimail.desktop).
#
# The .piplug artifact is what a user installs, so the gate judges the ARTIFACT, not the source:
#   build → smoke (real bundle, H-07 scheme-A broker path) → pack (store-only zip) → re-read the archive
#
# H-07 scheme A: the old JS pending/ack loop is gone. The bundle starts the kernel
# BrokerPullService, which moves one poll request through `pi.net.fetch` and keeps
# verification/routing/ack in the kernel. The smoke proves the 401 fatal path and
# the absence of session I/O; kernel/native tests prove delivery and ack order.
#
# Usage: bash tests/L2/plugin/gate-pi-desktop-plugin.sh [--skip-install]
set -uo pipefail

REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")/../../.." && pwd)"  # tests/L2/plugin -> repo root
TSSDK="$REPO/tssdk"
PLUGIN="$TSSDK/packages/aimail-desktop-plugin"
OUT="${PIPLUG_OUT:-$REPO/dist-piplug}"
SKIP_INSTALL=0
[ "${1:-}" = "--skip-install" ] && SKIP_INSTALL=1
# The artifact carries the native addon for the platform it is built on, so say which one it is.
PLATFORM="${PIPLUG_PLATFORM:-$(node -e '
const p = process.platform, a = process.arch
const m = {
  linux: { x64: "linux-x64", arm64: "linux-arm64" },
  darwin: { x64: "darwin-x64", arm64: "darwin-arm64" },
  win32: { x64: "win32-x64" },
}
process.stdout.write((m[p] && m[p][a]) || `${p}-${a}`)
')}"
echo "PI-Desktop artifact platform: $PLATFORM"

step() { printf '\n── %s\n' "$1"; }
ok()   { printf '  ✓ %s\n' "$1"; }
bad()  { printf '  ✗ %s\n' "$1"; FAILED=$((FAILED+1)); }
FAILED=0

step "1/6 install (workspace link for the new plugin package)"
if [ "$SKIP_INSTALL" = "0" ]; then
  # A failed `--offline` attempt followed by a normal install left a half-written node_modules on CI
  # and produced type errors that do not exist in a clean environment (same node/pnpm/lockfile in a
  # container: clean). Install ONCE, from the lockfile, and judge strictly on its exit code.
  (
    cd "$TSSDK" || exit 1
    CI=1 pnpm install --frozen-lockfile
  ) >/tmp/gate-piplug-install.log 2>&1
  if [ $? -eq 0 ]; then ok "pnpm install --frozen-lockfile"; else bad "pnpm install failed (see /tmp/gate-piplug-install.log)"; fi
else
  ok "install skipped on request"
fi

step "2/6 type check (agent-aimail build + plugin noEmit)"
# Two traps paid for in CI:
#   1. `npx tsc` can resolve a DIFFERENT TypeScript than the workspace's (this repo's lockfile carries
#      both 6.0.3 and 7.0.2). The batch type-checks under 7.0.2 and fails under 6.0.3 with TS18046 —
#      so the gate must use the workspace compiler, and say which version it used.
#   2. `tsc -b` without --force is a no-op when a tsbuildinfo exists: my first local run was "clean"
#      only because the build info was stale. The gate always rebuilds.
TSC_BIN="$TSSDK/node_modules/typescript/bin/tsc"
if [ ! -f "$TSC_BIN" ]; then
  bad "workspace TypeScript missing at $TSC_BIN (install step did not run?)"
else
  TSVER="$(node "$TSC_BIN" --version 2>/dev/null | tail -1)"
  # the package's own build is `node scripts/gen-tool-spec.mjs && tsc -b`; running bare tsc would
  # judge a file set the product never builds
  # The surface under test calls `kernel()` (threadRoot / httpRequest), so the gate must build the
  # native addon exactly like the package's own `build` script does — gen-tool-spec + build-native +
  # tsc -b. Without build-native the addon is absent and the surface tests fail with "the aimail
  # kernel addon is not available"; a green run then would only prove the tests were skipped.
  ( cd "$TSSDK/packages/agent-aimail" && node scripts/gen-tool-spec.mjs && node scripts/build-native.mjs \
      >/tmp/gate-piplug-gen.log 2>&1 ) \
    || bad "codegen/native build failed (see /tmp/gate-piplug-gen.log)"
  ( cd "$TSSDK" && node "$TSC_BIN" -b packages/agent-aimail --force >/tmp/gate-piplug-tsc.log 2>&1 )
  if [ $? -eq 0 ]; then ok "tsc -b packages/agent-aimail --force clean ($TSVER)"; else bad "tsc -b failed ($TSVER):"; tail -6 /tmp/gate-piplug-tsc.log; fi
  ( cd "$PLUGIN" && node "$TSC_BIN" -p tsconfig.json --noEmit >/tmp/gate-piplug-tsc2.log 2>&1 )
  if [ $? -eq 0 ]; then ok "plugin tsc --noEmit clean ($TSVER)"; else bad "plugin tsc failed ($TSVER):"; tail -6 /tmp/gate-piplug-tsc2.log; fi
fi

step "3/6 unit tests for this surface (desktop/* + injected fetch)"
( cd "$TSSDK" && node "$TSSDK/node_modules/vitest/vitest.mjs" run packages/agent-aimail/test/desktop \
    packages/agent-aimail/test/core/gateway-injected-fetch.test.ts >/tmp/gate-piplug-vitest.log 2>&1 )
if [ $? -eq 0 ]; then
  ok "$(grep -aE 'Tests +[0-9]+ passed' /tmp/gate-piplug-vitest.log | tail -1 | sed 's/^ *//')"
else
  bad "surface tests failed:"; grep -aE "✗|failed" /tmp/gate-piplug-vitest.log | tail -5
fi

step "4/6 build the bundle"
( cd "$PLUGIN" && node scripts/build.mjs >/tmp/gate-piplug-build.log 2>&1 )
if [ $? -eq 0 ]; then
  ok "$(tail -1 /tmp/gate-piplug-build.log)"
  if [ -f "$PLUGIN/dist/native/aimail_node.node" ] && node -e "require(process.argv[1])" "$PLUGIN/dist/native/aimail_node.node" >/dev/null 2>&1; then
    ok "bundled native addon present and loadable ($PLATFORM)"
  else
    bad "bundled native addon is missing or not loadable"
  fi
else
  bad "build failed:"
  tail -5 /tmp/gate-piplug-build.log
fi

step "5/6 smoke: real bundle, kernel broker poll (401 stop, no session write, no ack)"
( cd "$PLUGIN" && node scripts/smoke.mjs >/tmp/gate-piplug-smoke.log 2>&1 )
SMOKE_RC=$?
if [ $SMOKE_RC -eq 0 ] \
   && grep -q "kernel broker poll; 401 stops without session I/O or ack" /tmp/gate-piplug-smoke.log; then
  ok "smoke ok — kernel broker poll, 401 stop, no session I/O, no ack"
else
  bad "smoke missing an expected scenario (rc=$SMOKE_RC):"
  tail -6 /tmp/gate-piplug-smoke.log
fi

step "6/6 pack .piplug (store-only) and re-read the archive"
rm -rf "$OUT"
python3 "$REPO/tests/L2/plugin/pack-piplug.py" --dist "$PLUGIN/dist" --out "$OUT" \
  --plug-package "$PLUGIN/package.json" \
  --sdk-package "$TSSDK/packages/agent-aimail/package.json" \
  --platform "$PLATFORM" \
  --dirty-paths "tssdk/packages/aimail-desktop-plugin/src,tssdk/packages/aimail-desktop-plugin/scripts,tssdk/packages/aimail-desktop-plugin/manifest.json,tssdk/packages/aimail-desktop-plugin/package.json,tssdk/packages/aimail-desktop-plugin/LICENSE,tssdk/packages/aimail-desktop-plugin/NOTICE,tssdk/packages/agent-aimail/src,tssdk/packages/agent-aimail/scripts,tssdk/packages/agent-aimail/package.json,rust" \
  >/tmp/gate-piplug-pack.log 2>&1
if [ $? -eq 0 ]; then
  ok "$(head -1 /tmp/gate-piplug-pack.log | sed 's/^PACK OK //')"
  sed -n '2,3p' /tmp/gate-piplug-pack.log | sed 's/^/    /'
  if python3 - "$OUT"/*.piplug <<'PY'
import sys, zipfile
with zipfile.ZipFile(sys.argv[1]) as z:
    names = set(z.namelist())
if not {"LICENSE", "NOTICE"} <= names:
    sys.exit(1)
PY
  then
    ok "artifact carries LICENSE and NOTICE"
  else
    bad "artifact is missing LICENSE or NOTICE"
  fi
  # the stamp is what makes "which SDK is inside this artifact" answerable without git archaeology
  STAMP_LINE="$(grep '^  stamp:' /tmp/gate-piplug-pack.log | sed 's/^  stamp: //')"
  # Use node from the package dir: Git Bash's /d/... path breaks when interpolated into Python source.
  SDK_VER="$(cd "$TSSDK/packages/agent-aimail" && node -p "require('./package.json').version")"
  if [ -n "$STAMP_LINE" ] \
     && printf '%s' "$STAMP_LINE" | grep -q "\"sdkVersion\": \"$SDK_VER\"" \
     && printf '%s' "$STAMP_LINE" | grep -q "\"platform\": \"$PLATFORM\""; then
    ok "stamped sdkVersion=$SDK_VER platform=$PLATFORM"
  else
    bad "artifact stamp missing or does not match agent-aimail $SDK_VER / platform $PLATFORM (stamp: ${STAMP_LINE:-none})"
  fi
else
  bad "pack failed:"; cat /tmp/gate-piplug-pack.log
fi

echo
if [ "$FAILED" -eq 0 ]; then
  echo "GATE PASS — pi-desktop plugin artifact ready in $OUT"
  ls -l "$OUT" 2>/dev/null | sed 's/^/  /'
  exit 0
else
  echo "GATE FAIL — $FAILED step(s) failed"
  exit 1
fi
