#!/usr/bin/env bash
# S3 — delivery: one external mail must reach the host's session and be acked.
#
# ONE source of truth (owner rule 2026-11-29): the SDK ledger. `dir/event: inbound` proves the mail
# entered the host's inbound chain; `event=ack` proves the delivery was handed to the session (the
# SDK only acks what the host took). No pending-table poll, no stderr grep, no `emails=` count:
#   * the table read 0 inside the ~7 ms window between "email committed" and "pending row inserted",
#     which reported an address that never pulled as acked (measured 2026-11-29);
#   * the row count is the GATEWAY's state, not the host's behaviour.
set -uo pipefail
CASE="S3 delivery"
out="$1"
# The product's own file first: `agentmail.log` is what the SDK writes (pre-addr). `audit.log` was a
# fixture-made copy of it; kept as a fallback only until the host scripts export the native name.
audit="$out/agentmail.log"
[ -f "$audit" ] || audit="$out/audit.log"

# The probe is sent by the host adapter; wait for its own outcome line (fixture fact: did our SMTP
# hand-off work?). A failed hand-off is a fixture GAP, never a product verdict.
for _ in $(seq 1 150); do
  grep -qa "sent" "$out/inject.log" 2>/dev/null && break
  grep -qa "send failed" "$out/inject.log" 2>/dev/null && break
  sleep 2
done

if grep -qa "send failed" "$out/inject.log" 2>/dev/null; then
  gap "the probe never reached the gateway SMTP port: $(grep -a 'send failed' "$out/inject.log" | head -1)"
  return 0
fi
if ! grep -qa "sent" "$out/inject.log" 2>/dev/null; then
  gap "no injection evidence after 300s — the journey never reached the mail stage"
  return 0
fi

# Inbound: the mail entered the host's inbound chain (tssdk `event: inbound`, pysdk `dir: inbound`).
if ledger_has_delivered "$audit"; then
  pass "inbound stored (SDK ledger: $(ledger_delivered_last "$audit"))"
else
  red "the mail never entered the inbound chain (no inbound/dispatch line in the SDK ledger) — last line: $(tail -1 "$audit" 2>/dev/null | cut -c1-140)"
  return 0
fi

# Ack: the delivery was handed to the session. The adapter already waited; wait again (bounded) in
# case the case runs before the adapter's own window closes.
#
# The ack must belong to THIS mail: `ledger_has ack` matches any ack line ever written (an earlier
# mail's, the arming handshake's), which is a false-green class — the probe can stay unacked while
# the cell says "acked". `ledger_ack_after_inbound` requires the line to come after this delivery's
# inbound line and, when it carries a count, to say `acked >= 1`.
# Bound to THIS probe by its subject (both SDKs write `subj` on the inbound line): with several
# stages sharing one journey, "the last delivery marker" belongs to a later stage's mail.
_PROBE_SUBJ="L2 delivery probe"
_ack_line=""
for _ in $(seq 1 90); do
  _ack_line="$(ledger_ack_for_subject "$audit" "$_PROBE_SUBJ" 2>/dev/null)" && [ -n "$_ack_line" ] && break
  sleep 1
done

if [ -n "${_ack_line:-}" ]; then
  pass "queued then acked (SDK ledger: $(printf '%s' "$_ack_line" | cut -c1-160))"
else
  # Do not claim more than the evidence: "entered the inbound chain" is not "landed in a session".
  red "the probe ($_PROBE_SUBJ) entered the inbound chain but no ack for it followed (no ack after its own inbound line, or acked=0) — last line: $(tail -1 "$audit" 2>/dev/null | cut -c1-140)"
fi
