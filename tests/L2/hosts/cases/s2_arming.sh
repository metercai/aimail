#!/usr/bin/env bash
# S2 — arming: after the host restarts with a V2 binding, the aggregate pull must arm.
#
# ONE source of truth (owner rule 2026-11-29): the SDK ledger's `event=stream`. No stderr fallback —
# a host may swallow or reword its own log lines, and mixing the two sources made the same cell flip
# green/red between runs. If the ledger has no stream event, the pull did not arm.
set -uo pipefail
CASE="S2 arming"
out="$1"
audit="$out/agentmail.log"
[ -f "$audit" ] || audit="$out/audit.log"   # transitional: the fixture copy, until every host exports the native name
addr="${2:-}"

# The adapter feeds audit.log while the journey runs; wait (bounded) for the product to say something.
for _ in $(seq 1 120); do
  ledger_has "$audit" stream && break
  sleep 1
done

if ledger_has "$audit" stream; then
  pass "pull armed (SDK ledger: $(ledger_count "$audit" stream) stream event(s))"
  return 0
fi

# No ledger at all ⇒ the fixture never got a ledger out of the host (install/run failure): that is a
# GAP, not a product verdict. A ledger that exists but never says `stream` IS the product's answer.
if [ ! -s "$audit" ]; then
  gap "no SDK ledger captured for this host — the fixture produced no product log (see $out/ledger-watch.log)"
else
  red "the pull never armed: no stream event in the SDK ledger${addr:+ (addr=$addr)} — last line: $(tail -1 "$audit" | cut -c1-140)"
fi
