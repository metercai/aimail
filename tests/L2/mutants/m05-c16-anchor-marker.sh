#!/usr/bin/env bash
# m05 — C16: an abandoned anchor's edge must be recorded (`anchor-moved`), not silently re-ranked.
#
# The mutant keeps the re-rank (the mail still lands in the current anchor) but stops labelling it, so
# ops cannot tell "this thread was new" from "this thread was dropped from a foreign anchor". s8 must
# go RED on the marker — and only there: the delivery itself stays green.
set -uo pipefail
REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")/../../.." && pwd)"
TARGET="tssdk/packages/agent-aimail/src/dsh/inbound.ts"
OUT="${MUTANT_OUT:-/tmp/l2-mutants/m05}"
mkdir -p "$OUT"
BACKUP="$(mktemp)"

cd "$REPO"
cp "$TARGET" "$BACKUP"
restore() { cp "$BACKUP" "$TARGET"; rm -f "$BACKUP"; }
trap restore EXIT

python3 - "$TARGET" <<'PY3'
import pathlib, sys
p = pathlib.Path(sys.argv[1])
t = p.read_text()
old = """        ...(route.anchorMoved
          ? {
              anchor: 'anchor-moved',
              anchorMovedEdge: route.anchorMoved.edge,
              anchorMovedFrom: route.anchorMoved.space,
            }
          : {}),"""
new = """        // MUTANT m05: the abandoned edge is no longer recorded.
        ...({} as Record<string, unknown>),"""
assert old in t, "m05: the anchorMoved block moved; update this mutant"
p.write_text(t.replace(old, new, 1))
PY3

( cd tssdk && pnpm build >"$OUT/build.log" 2>&1 ) || { echo "   ✗ pnpm build failed (see $OUT/build.log)"; exit 2; }

# No release-gate row schedules s8 today (found while writing this mutant), so drive the matrix
# directly with the C16 stages; the gate row is added separately. run-matrix needs the same LLM key
# the release gate sources, or it refuses to start (measured: "LLM_API_KEY must be exported").
mkdir -p "$OUT/gate"
set -a; [ -f /home/ubuntu/.hermes/profiles/verifier/.env ] && . /home/ubuntu/.hermes/profiles/verifier/.env; set +a
export LLM_API_KEY="${LLM_API_KEY:-${XIAOMI_API_KEY:-}}"
GW_HTTP_PORT=18470 GW_SMTP_PORT=12970 timeout 2400 \
  bash "$REPO/tests/L2/hosts/run-matrix.sh" --sdk ts --host dsh --stages "s1 s8" \
  >"$OUT/run.log" 2>&1 || true

log="$OUT/run.log"
if [ ! -f "$log" ]; then
  echo "   ✗ no run log produced (see $OUT/run.log)"; exit 2
fi
if grep -qaE "RED .*S8 anchor isolation.*anchor-moved" "$log"; then
  grep -aE "S8 anchor isolation" "$log" | sed 's/^/   /'
  exit 0
fi
echo "   ✗ expected RED not found; S8 lines were:"
grep -aE "S8 anchor isolation" "$log" | sed 's/^/   /' || true
exit 1
