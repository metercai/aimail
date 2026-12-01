#!/usr/bin/env bash
# m01 — C9: a delivery that is never acked must go RED, not "queued then acked".
#
# The mutant suppresses the ack call in the pysdk pull loop (the mail is still delivered; only the
# acknowledgement disappears). C9's whole point is that an unacked delivery is a stuck queue, so s3
# must say "no ack for it followed". If this mutant stays green, s3's ack assertion is decorative.
set -uo pipefail
REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")/../../.." && pwd)"
TARGET="python/aimail/aimail_tools.py"
OUT="${MUTANT_OUT:-/tmp/l2-mutants/m01}"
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
old = "ack = self.pull_ack([i for i in deliveries if i is not None])"
new = "ack = self.pull_ack([])  # MUTANT m01: the accepted deliveries are never acknowledged"
assert old in t, "m01: the ack call moved; update this mutant"
p.write_text(t.replace(old, new, 1))
PY

rm -rf "$OUT/gate" && OUT="$OUT/gate" bash "$REPO/tests/L2/hosts/run-release-gate.sh" --only hermes >"$OUT/run.log" 2>&1 || true

log="$OUT/gate/py-hermes-l2.log"
if [ ! -f "$log" ]; then
  echo "   ✗ no l2 log produced (see $OUT/run.log)"; exit 2
fi
if grep -qaE "RED .*S3 delivery.*no ack for it followed" "$log"; then
  grep -aE "S3 delivery" "$log" | sed 's/^/   /'
  exit 0
fi
echo "   ✗ expected RED not found; S3 lines were:"
grep -aE "S3 delivery" "$log" | sed 's/^/   /' || true
exit 1
