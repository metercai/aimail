#!/usr/bin/env bash
# M3 s12 gateway-config matrix: the same signed plain mail under
#   did.mode            = transparent | verified | trusted
#   did.recipient_binding = off | signal | strict
#
# The normal L2 full run uses the fixture defaults (verified / off). This runner starts one controlled
# gateway per mode combination against the SAME real M3 fixture (chain-owner + DomainControl TXT) and
# records the configured values in each host's run.json. It is intentionally not part of
# run-release-gate.sh: the release gate runs the default configuration, and a mode sweep is a
# separate evidence run with its own directory.
#
# Usage:
#   bash tests/L2/hosts/run-m3-s12-matrix.sh [--host dsh] [--modes "transparent verified trusted"]
#        [--bindings "off signal strict"] [--stages "s1 s2 s12"] [--out DIR]
set -uo pipefail
V2="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ROOT="$(cd "$V2/../../.." && pwd)"

HOST="dsh"; MODES="transparent verified trusted"; BINDINGS="off signal strict"
STAGES="s1 s2 s12"; OUT="${M3_MATRIX_OUT:-/tmp/l2-m3-matrix}"
while [ $# -gt 0 ]; do
  case "$1" in
    --host) HOST="$2"; shift 2 ;;
    --modes) MODES="$2"; shift 2 ;;
    --bindings) BINDINGS="$2"; shift 2 ;;
    --stages) STAGES="$2"; shift 2 ;;
    --out) OUT="$2"; shift 2 ;;
    *) echo "unknown arg $1"; exit 2 ;;
  esac
done
mkdir -p "$OUT"
echo "════ M3 s12 matrix — host=$HOST modes=[$MODES] bindings=[$BINDINGS] stages=[$STAGES]"
i=0
: > "$OUT/matrix.log"
for mode in $MODES; do
  for binding in $BINDINGS; do
    i=$((i+1))
    http=$((18600 + i*4)); smtp=$((12600 + i*4))
    ev="$OUT/ev-$mode-$binding"
    log="$OUT/$mode-$binding.log"
    rm -rf "$ev"
    echo "── mode=$mode recipient_binding=$binding (http=$http smtp=$smtp)"
    M3_DID_MODE="$mode" M3_RECIPIENT_BINDING="$binding" \
      GW_HTTP_PORT="$http" GW_SMTP_PORT="$smtp" EV_ROOT="$ev" \
      bash "$V2/run-matrix.sh" --host "$HOST" --sdk all --stages "$STAGES" >"$log" 2>&1
    rc=$?
    line="$(grep -aoE 'PASS=[0-9]+ RED=[0-9]+ GAP=[0-9]+' "$log" | tail -1)"
    echo "   rc=$rc  $line"
    {
      echo "===== mode=$mode recipient_binding=$binding rc=$rc $line"
      grep -aE '^\[' "$log" | tail -80
    } >> "$OUT/matrix.log"
  done
done
echo
echo "── matrix summary (host=$HOST)"
grep -a '^=====' "$OUT/matrix.log"
echo "full log: $OUT/matrix.log"
