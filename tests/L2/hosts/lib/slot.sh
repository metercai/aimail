#!/usr/bin/env bash
# lib/slot.sh — C15's shared check: second client 409 + the first client keeps delivering.
#
# Where this has to run: INSIDE the host journey. The ledger watcher and the container are both gone by
# the time the stage loop judges, so a probe taken afterwards could confirm the 409 but never the
# second half ("第一个不受影响"). Each adapter calls slot_check() from its own journey; the case
# (cases/s9_single_slot.sh) only judges the JSON this writes.
#
# Why the probe is harness-side rather than in-container: the slot is keyed by (AgentSystemId, Gateway)
# in the gateway, and the binding already carries the credentials plus the AgentSystemId header value.
# Running it here means the same probe works for ts and py hosts — one implementation, no per-SDK twin.
set -uo pipefail

slot_check() {  # slot_check <out> <addr> <smtp_port>
  local out="$1" addr="$2" port="$3"
  local client="s9-$$-$RANDOM-$RANDOM"

  # Measurement mode (2026-12-01): instead of the single probe, run the three observations 附 C needs
  # (fan-out, ack ownership, reconnect replay) with several readers attached to this same live slot.
  if [ "${SLOT_EXPERIMENT:-0}" = "1" ]; then
    python3 "$(dirname "${BASH_SOURCE[0]}")/slot_experiment.py" \
      --binding "$out/binding.json" --smtp "$port" >"$out/s9_experiment.json" 2>"$out/s9_experiment.err"
    return 0
  fi
  local acked_before acked_after=0

  # The host is client #1 (its stream/pull is armed at this point). We are client #2.
  python3 "${V2:-$(dirname "${BASH_SOURCE[0]}")/..}/lib/slot_probe.py" \
    --binding "$out/binding.json" --client "$client" >"$out/s9_second.json" 2>&1

  # Baseline: how many acks does the ledger already hold? The probe's own stream attempt may be
  # refused, so any ack after this point is the host still doing its job.
  acked_before="$(grep -acE '"event"[[:space:]]*:[[:space:]]*"ack"' "$out/audit.log" 2>/dev/null || true)"
  acked_before="${acked_before:-0}"

  # The injection must be accepted before it can prove anything: a sender outside the whitelist is
  # refused by the SMTP server (measured on pi 2026-12-01: 550 Sender not whitelisted) and the missing
  # ack then looks exactly like "the refusal broke the holder". Whitelist first, and record the
  # answer either way so the case can tell a fixture refusal from a product verdict.
  python3 "${V2:-$(dirname "${BASH_SOURCE[0]}")/..}/lib/gw.py" wl --gateway "${GW_URL:-}" \
    --key "${GW_ADMIN:-}" --identity "${GW_SID:-}" --system "${GW_SID:-}" --addr "$addr" \
    --sender ext-sender@example.com >"$out/s9_whitelist.log" 2>&1 || true

  # One mail, injected after the refused attempt: if the holder was disturbed, this is what gets lost.
  python3 - "$addr" "$port" "$out/s9_inject.log" <<'PY' >/dev/null 2>&1 || true
import smtplib, sys
from email.message import EmailMessage
addr, port, log = sys.argv[1], int(sys.argv[2]), sys.argv[3]
m = EmailMessage()
m["From"] = "ext-sender@example.com"
m["To"] = addr
m["Subject"] = "S9 slot probe"
m["Message-ID"] = "<s9-slot@example.com>"
m.set_content("single-slot probe <s9-slot@example.com>")
try:
    s = smtplib.SMTP("127.0.0.1", port, timeout=20)
    s.send_message(m)
    s.quit()
    open(log, "a").write("s9_sent <%s> port=%s\n" % (addr, port))
except Exception as e:
    open(log, "a").write("s9_send_failed %s\n" % e)
PY

  # Bounded wait for one more ack (the watcher feeds audit.log while the journey runs).
  local i=0
  while [ "$i" -lt 180 ]; do
    acked_after="$(grep -acE '"event"[[:space:]]*:[[:space:]]*"ack"' "$out/audit.log" 2>/dev/null || true)"
    acked_after="${acked_after:-0}"
    [ "$acked_after" -gt "$acked_before" ] 2>/dev/null && break
    i=$((i + 1))
    sleep 1
  done

  python3 - "$out" "$acked_before" "$acked_after" "${HOST_PULL_SCOPE:-continuous}" <<'PY' >/dev/null 2>&1 || true
import json, os, sys
out, before, after = sys.argv[1], int(sys.argv[2] or 0), int(sys.argv[3] or 0)
pull_scope = sys.argv[4] if len(sys.argv) > 4 else "continuous"
try:
    second = json.load(open(os.path.join(out, "s9_second.json"), encoding="utf-8"))
except Exception:
    second = {"status": None, "error": "s9_second.json missing"}
first_still_ok = 1 if after > before else 0
try:
    inject = open(os.path.join(out, "s9_inject.log"), encoding="utf-8").read().strip()
except Exception:
    inject = ""
json.dump({"second": second, "first_still_ok": first_still_ok,
           "acks_before": before, "acks_after": after,
           # Why the injection outcome matters: `first_still_ok=0` is only a product verdict when the
           # mail actually reached the mailbox. A refused send (whitelist) is a fixture failure.
           "inject_log": inject[-200:],
           # A turn-scoped host holds the slot only inside a turn, so "the holder kept delivering"
           # cannot be observed from here at all. Recording the property lets the case say GAP
           # (not proven) instead of RED (product defect) — they are not the same claim.
           "pull_scope": pull_scope},
          open(os.path.join(out, "s9_slot.json"), "w", encoding="utf-8"), indent=2)
PY
  return 0
}
