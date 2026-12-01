#!/usr/bin/env bash
# m02 — C17: remove the `session-gone` reason from dsh's dispatch record.
#
# The product still redirects (the session is recreated), it just stops *recording* it. C17 says the
# downgrade must be named `session-gone` so ops can see it; a redirect nobody recorded is
# indistinguishable from an ordinary delivery. The gate must go RED on the reason assertion — and
# only there: acked / root / identity must stay green, which is what makes the assertion specific
# rather than a blanket failure.
set -uo pipefail
REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")/../../.." && pwd)"
TARGET="tssdk/packages/agent-aimail/src/dsh/inbound.ts"
OUT="${MUTANT_OUT:-/tmp/l2-mutants/m02}"
mkdir -p "$OUT"
BACKUP="$(mktemp)"

cd "$REPO"
cp "$TARGET" "$BACKUP"
restore() { cp "$BACKUP" "$TARGET"; rm -f "$BACKUP"; }
trap restore EXIT

python3 - "$TARGET" <<'PY'
import pathlib, sys
p = pathlib.Path(sys.argv[1])
t = p.read_text()
old = "await logDispatch(out, note ? 'session-gone' : 'new-session', sessionId)"
new = "await logDispatch(out, 'new-session', sessionId)  // MUTANT m02: the downgrade is no longer recorded"
assert old in t, "m02: the dispatch call moved; update this mutant"
p.write_text(t.replace(old, new, 1))
PY

# The SDK has to rebuild for the container to see it.
( cd tssdk && pnpm build >"$OUT/build.log" 2>&1 ) || { echo "   ✗ pnpm build failed (see $OUT-build.log)"; exit 2; }

# This row runs l2 + c8 + c17 for dsh (~25 min); the gate has no per-stage switch, and adding one
# just for mutants would be a second code path to keep honest.
rm -rf "$OUT/gate" && OUT="$OUT/gate" bash "$REPO/tests/L2/hosts/run-release-gate.sh" --only dsh >"$OUT/run.log" 2>&1 || true

log="$OUT/gate/ts-dsh-c17.log"
if [ ! -f "$log" ]; then
  echo "   ✗ no c17 log produced (see $OUT-run.log)"; exit 2
fi
if grep -qaE "RED .*${MUTANT_CASE:-S7 session-gone}.*${MUTANT_NEEDLE:-wants the downgrade named session-gone}" "$log"; then
  grep -aE "S7 session-gone" "$log" | sed 's/^/   /'
  exit 0
fi
echo "   ✗ expected RED not found; S7 lines were:"
grep -aE "S7 session-gone" "$log" | sed 's/^/   /' || true
exit 1
