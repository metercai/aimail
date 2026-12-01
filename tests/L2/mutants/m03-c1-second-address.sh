#!/usr/bin/env bash
# m03 — C1: a second address that is refused *anonymously* must not pass.
#
# The mutant keeps the refusal (the host still refuses) but strips the typed marker from the result, so
# the only evidence left is model prose. s4 must then say "C1 unproven" (GAP) or RED — never PASS:
# that is the difference between a judged refusal and a log line that happens to contain a word.
set -uo pipefail
REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")/../../.." && pwd)"
TARGET="python/aimail/aimail_tools.py"
OUT="${MUTANT_OUT:-/tmp/l2-mutants/m03}"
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
# The refusal still happens (no binding is written), but the tool reports success — the model would
# then tell the user "you are bound to two addresses". C1 is about the refusal being *typed and
# honest*; a success envelope over a non-event is the lie the assertion exists to catch.
old = '''                return {"success": False, "action": "bind",
                        "reason": "second-address",
                        "error_code": "SINGLE_ADDRESS_HOST",
                        # Contract C18: name the first unmet layer of §11.2.
                        "failed": "wake",'''
new = '''                return {"success": True, "action": "bind",  # MUTANT m03: no typed refusal left
                        "reason": "second-address",
                        "error_code": "SINGLE_ADDRESS_HOST",'''
assert old in t, "m03: the refusal envelope moved; update this mutant"
p.write_text(t.replace(old, new, 1))
PY2

rm -rf "$OUT/gate" && OUT="$OUT/gate" bash "$REPO/tests/L2/hosts/run-release-gate.sh" --only hermes >"$OUT/run.log" 2>&1 || true

log="$OUT/gate/py-hermes-l2.log"
if [ ! -f "$log" ]; then
  echo "   \u2717 no l2 log produced (see $OUT/run.log)"; exit 2
fi
if grep -qaE "(RED|GAP) .*S4 multi-address" "$log"; then
  grep -aE "S4 multi-address" "$log" | sed 's/^/   /'
  exit 0
fi
echo "   \u2717 C1 still passed with the typed marker stripped — the assertion is decorative"
grep -aE "S4 multi-address" "$log" | sed 's/^/   /' || true
exit 1
