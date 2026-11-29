#!/usr/bin/env bash
# S3 — delivery. Troubleshooting ladder (owner rule): internal-host sender first,
# then whitelist, then the inbound ledger (emails), then the pull queue
# (pending_deliveries). SSE-V2 does not change the inbound flow; it only changes the
# final push/pull transport, so an empty ledger means inbound never completed.
set -uo pipefail
CASE="S3 delivery"
out="$1"

# The probe is sent by the host adapter asynchronously; on openclaw it can land AFTER the
# journey returns (measured 2026-11-23: inject.log with `emails=0` appeared post-hoc while
# the case had already reported GAP). Wait for the evidence, then judge — do not GAP early.
for _ in $(seq 1 90); do
  [ -f "$out/inject.log" ] && grep -qa "emails=" "$out/inject.log" && break
  sleep 2
done
[ -f "$out/inject.log" ] || { gap "no injection evidence after 180s — journey never reached the mail stage"; return 0; }
grep -qa "emails=" "$out/inject.log" || { gap "injection started but the ledger probe never finished (see $out/inject.log)"; return 0; }

if grep -qa "whitelist failed" "$out/inject.log"; then
  red "whitelist entry missing: $(grep -a 'whitelist failed' "$out/inject.log" | head -1)"
else
  pass "sender whitelisted before inbound"
fi

emails="$(sed -n 's/.*emails=\([0-9]*\).*/\1/p' "$out/inject.log" | tail -1)"
if [ -z "$emails" ]; then
  gap "inbound ledger not captured"
elif [ "$emails" -ge 1 ]; then
  pass "inbound stored (emails=$emails) — the inbound flow completed"
else
  red "inbound never stored (emails=0) — the inbound flow did not complete (not a pull/SSE issue)"
  return 0
fi

# A host whose adapter flattens the ledger when its container finishes (py hosts) writes audit.log
# AFTER the journey returns: wait for the PRODUCT log (bounded), never for the database.
for _ in $(seq 1 90); do
  ledger_has "$out/audit.log" ack && break
  sleep 1
done

# Judged ONLY from the SDK ledger (`event=ack`, docs/qa/LOG-AUDIT-2026-11-29.md): the adapter
# flattens every agentmail.log into $out/audit.log. There is deliberately no pending-table
# fallback — that check produced a measured FALSE PASS (2026-11-29: the table read 0 inside the
# ~7 ms window between "email committed" and "pending row inserted", so an address that never
# pulled was reported as acked; the row was still `pending` afterwards). A diagnostic count is
# still recorded in inject.log as `pending_rows_now=`, never as a verdict.
if ledger_has "$out/audit.log" ack; then
  pass "queued then acked (SDK ledger: $(ledger_last "$out/audit.log" ack))"
elif ledger_has "$out/audit.log" stream; then
  # The pull client armed (ledger stream event) and the mail was stored, yet nothing was acked:
  # that is the product failing to deliver, not a fixture gap.
  red "pull armed but no ack event in the SDK ledger — the delivery never completed ($(ledger_last "$out/audit.log" stream))"
elif grep -qa "arming_seen=0" "$out/inject.log"; then
  # No ledger event and no arming evidence: the fixture never saw the host's pull client attach,
  # so a missing ack cannot be blamed on the product. GAP with the reason, never green.
  gap "probe stored but not acked, and no arming evidence (arming_seen=0 / no ledger stream event) — fixture never attached the pull client"
elif grep -qa "^observed " "$out/inject.log"; then
  # Arming was observed and the mail was stored, yet the ledger has no ack: product-shaped RED.
  red "armed but not acked: $(grep -a '^observed' "$out/inject.log" | head -1) $(grep -a 'pending_rows_now=' "$out/inject.log" | head -1)"
else
  # No observed line at all => the probe never finished: fixture GAP, not product.
  gap "delivery probe never finished (see $out/inject.log) — not a product verdict"
fi
