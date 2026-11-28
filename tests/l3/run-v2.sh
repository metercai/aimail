#!/usr/bin/env bash
# @level L3
# @scenario 1
# L3 V2 gate wrapper.
#
# Owner doctrine (2026-11-23):
#   L3 = published SDK, installed BY THE AGENT during the journey; closed-loop
#        regression only (code → prompt → install → activate → bind → welcome →
#        identity card + signature).
#   A host is accepted when its journey exists (tests/l3/journey-<host>.sh): dsh, pi,
#   openclaw, hermes, deerflow. The default matrix below is the CI set — every platform ×
#   dsh and pi, the hosts that bootstrap the published SDK on their own. openclaw is an L2
#   host on this machine's platform, hermes is reached through its own gateway session, and
#   deerflow has no execution ability (owner: N/A); ask for those cells by name instead of
#   expecting them in the default run.
#
#   run-v2.sh [--cell platform/agent]
#
# Per-cell evidence is written next to the L3 logs (gateway pin + versions).
set -uo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ROOT="$(cd "$HERE/../.." && pwd)"
PINS="$ROOT/tests/agent-env/pins.env"

PLATFORMS="${PLATFORMS:-linux-amd64 linux-arm64 macos-arm64 windows-amd64}"
# the local wrapper knows where the checkout is; CI passes AIMAIL_REPO explicitly
AIMAIL_REPO="${AIMAIL_REPO:-$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)}"
export AIMAIL_REPO
CELL=""
while [ $# -gt 0 ]; do
  case "$1" in
    --cell) CELL="$2"; shift 2 ;;
    *) echo "unknown arg: $1"; exit 2 ;;
  esac
done

pin() { grep -E "^$1=" "$PINS" | head -1 | cut -d= -f2-; }
NPM_VER="$(npm view agent-aimail version 2>/dev/null || echo unknown)"
GW_VER="$(pin GATEWAY_VERSION)"
echo "── L3 V2 gate  published SDK=$NPM_VER  gateway=$GW_VER  dsh=$(pin DSH_VERSION)  pi=$(pin PI_VERSION)"

PASS=0; FAIL=0
run_cell() {
  local plat="$1" agent="$2"
  echo
  echo "== cell $plat/$agent (v2)"
  local log="/tmp/l3-${plat}-${agent}.log"
  if L3_PLATFORM="$plat" L3_AGENT="$agent" bash "$HERE/run-l3.sh" >"$log" 2>&1; then
    echo "PASS $plat/$agent"
    PASS=$((PASS+1))
  else
    echo "FAIL $plat/$agent (see $log)"
    FAIL=$((FAIL+1))
  fi
}

if [ -n "$CELL" ]; then
  p="${CELL%%/*}"; a="${CELL##*/}"
  case "$a" in
    dsh|pi|openclaw|hermes|deerflow)
      [ -f "$HERE/journey-$a.sh" ] || { echo "no L3 journey for $a (tests/l3/journey-$a.sh) — not running a substitute"; exit 2; }
      run_cell "$p" "$a" ;;
    *) echo "unknown agent $a"; exit 2 ;;
  esac
else
  # The L3 matrix = every platform × the hosts that can self-bootstrap the published
  # SDK (dsh, pi). CI (.github/workflows/l3-matrix.yml) runs exactly this set.
  for p in $PLATFORMS; do run_cell "$p" dsh; done
  for p in $PLATFORMS; do run_cell "$p" pi; done
fi

echo
echo "──────────────────────────────────────────────────────────"
printf 'L3 V2 gate: PASS=%d FAIL=%d (published sdk=%s, gateway=%s)\n' "$PASS" "$FAIL" "$NPM_VER" "$GW_VER"
if [ "$FAIL" -gt 0 ]; then
  echo "VERDICT: FAIL"; exit 1
fi
# A matrix that ran nothing is NOT a pass: this exact shape (PASS=0 FAIL=0 -> PASS) hid a
# skipped pi cell on 2026-11-23 and would let a filtered dispatch look green.
if [ "$PASS" -eq 0 ]; then
  echo "VERDICT: FAIL — no cell actually ran (PASS=0); a skip is not a pass"; exit 1
fi
echo "VERDICT: PASS"; exit 0
