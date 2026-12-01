#!/usr/bin/env bash
# m04 — C8: a same-thread reply must land in the thread's session, not a fresh one.
#
# The mutant makes dsh skip the recorded session and always allocate a new one (the "reply forks the
# conversation" defect). s6 must go RED on the session-identity assertions — and the case must say so
# because it compared the two session keys, not because a count moved.
set -uo pipefail
REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")/../../.." && pwd)"
TARGET="tssdk/packages/agent-aimail/src/dsh/inbound.ts"
OUT="${MUTANT_OUT:-/tmp/l2-mutants/m04}"
mkdir -p "$OUT"
BACKUP="$(mktemp)"

cd "$REPO"
cp "$TARGET" "$BACKUP"
restore() { cp "$BACKUP" "$TARGET"; rm -f "$BACKUP"; }
trap restore EXIT

python3 - "$TARGET" <<'PY2'
import pathlib, sys
p = pathlib.Path(sys.argv[1])
t = p.read_text()
old = """  if (route.kind === 'direct' || route.kind === 'followup') {
    const delivered = await deliverTo(route.sessionId)
    if (delivered) return delivered"""
new = """  if (route.kind === 'direct' || route.kind === 'followup') {
    // MUTANT m04: the recorded session is ignored; every reply gets a fresh session.
    // `deliverTo` is still referenced (void) so the mutation stays type-valid — a build error is not
    // a product defect and would make this mutant prove nothing.
    void deliverTo
    const delivered: undefined = undefined
    if (delivered) return delivered"""
assert old in t, "m04: the routing block moved; update this mutant"
p.write_text(t.replace(old, new, 1))
PY2

( cd tssdk && pnpm build >"$OUT/build.log" 2>&1 ) || { echo "   ✗ pnpm build failed (see $OUT/build.log)"; exit 2; }

rm -rf "$OUT/gate" && OUT="$OUT/gate" bash "$REPO/tests/L2/hosts/run-release-gate.sh" --only dsh >"$OUT/run.log" 2>&1 || true

log="$OUT/gate/ts-dsh-c8.log"
if [ ! -f "$log" ]; then
  echo "   ✗ no c8 log produced (see $OUT/run.log)"; exit 2
fi
# C8 is judged in s6: the reply must not have created a new session.
if grep -qaE "RED .*S6 threading.*(new host session|session count grew)" "$log"; then
  grep -aE "S6 threading" "$log" | sed 's/^/   /'
  exit 0
fi
echo "   ✗ expected RED not found; S6 lines were:"
grep -aE "S6 threading" "$log" | sed 's/^/   /' || true
exit 1
