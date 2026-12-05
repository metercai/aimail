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

  # Precondition, checked before anything else: the live session must have armed the pull. Without
  # `event: stream` in the product's own ledger there is no puller, so "no ack" would describe a
  # delivery that never had a chance — the check must say that instead (measured 2026-12-05: dsh and
  # pi both sent the probe into a session whose agentmail.log was empty).
  local _w=0
  # "Armed" is a fact about the host, and every adapter now writes the same boot log name: the ledger
  # may lag the armed message by a poll interval, so either signal proves the puller exists.
  _armed() {
    ledger_has "$out/agentmail.log" stream && return 0
    # One name for every host: adapters point L2_LIVE_LOG at their own live log (default
    # $out/host-live.log), so the check reads a stable interface instead of guessing per host.
    grep -qa '"event":"pull-armed"' "$out/aimail-system.log" 2>/dev/null \
      || grep -qiE "pull armed|SSE pull armed" "${L2_LIVE_LOG:-$out/host-live.log}" 2>/dev/null
  }
  while [ "$_w" -lt 30 ]; do _armed && break; sleep 1; _w=$((_w + 1)); done
  if ! _armed; then
    echo "slot_check: the live session never armed the pull (no event:stream, no 'pull armed' in host-live.log)" >>"$out/s9_inject.log"
    printf '{"armed": false, "armed_by": "none"}\n' >"$out/s9_slot.json"
    return 0
  fi

  # Measurement mode (2026-12-01): instead of the single probe, run the three observations 附 C needs
  # (fan-out, ack ownership, reconnect replay) with several readers attached to this same live slot.
  if [ "${SLOT_EXPERIMENT:-0}" = "1" ]; then
    python3 "$(dirname "${BASH_SOURCE[0]}")/slot_experiment.py" \
      --binding "$out/binding.json" --smtp "$port" >"$out/s9_experiment.json" 2>"$out/s9_experiment.err"
    return 0
  fi
  local acked_before acked_after=0

  # ── Kick: a turn-scoped host holds the slot only while a turn is running ──────────────────
  # Without this, s9 on dsh/pi measures an EMPTY slot: the probe walks in with 200, so neither
  # "the second client is refused" nor "the first is unaffected" is exercised — a test that reports
  # something it never tested (audited 2026-12-01). The adapter supplies `slot_kick`; this file only
  # decides when to call it and how to prove it worked.
  local kick_pid="" _sentinel=""
  # SLOT_NO_KICK=1 runs the check WITHOUT the kick: that is how the two explanations for an empty slot
  # get separated (the host really is turn-scoped vs. the gateway let a poll hold nothing), and it is
  # how the kick itself gets judged.
  if [ "${SLOT_NO_KICK:-0}" != "1" ] && declare -F slot_kick >/dev/null 2>&1; then
    ( slot_kick "$out" >"$out/s9_kick.log" 2>&1 ) &
    kick_pid=$!
    # Bounded wait for evidence that SOMEONE holds the slot now: the sentinel is a throwaway client
    # id, so a 409 proves the holder exists without consuming the verdict probe.
    local i=0
    while [ "$i" -lt 60 ]; do
      i=$((i + 1))
      python3 "${V2:-$(dirname "${BASH_SOURCE[0]}")/..}/lib/slot_probe.py" \
        --binding "$out/binding.json" --client "s9-sentinel-$$-$i" \
        >"$out/s9_sentinel.json" 2>&1
      _sentinel="$(grep -o '"status": *[0-9]*' "$out/s9_sentinel.json" 2>/dev/null | head -1)"
      case "$_sentinel" in *409*) break ;; esac
      sleep 2
    done
  fi

  # The host is client #1 (its stream/pull is armed at this point). Client #2 must be a REAL second
  # process: the client id is a process fact (C1.8, locked by the kernel's OnceLock), so a fixture that
  # invents an id proves nothing about slot contention — it just opens another stream and gets 200
  # (measured 2026-12-05: second=200 with heartbeats while the holder was reported gone).
  # Client #2 must be a REAL second process (its own client id, kernel OnceLock §C1.8). Each adapter
  # supplies `slot_second_turn` — one turn/one process of its own — and the outcome is read from the
  # kernel's own record, never from a fixture-invented id.
  # OFF by default: a second process on the same home takes the slot over and the first host then
  # legitimately stops receiving — that is the fixture stealing deliveries, not a product defect.
  # Enable with L2_SLOT_SECOND=1 when the slot question itself is being studied.
  if [ "${L2_SLOT_SECOND:-0}" != "1" ]; then
    printf '{"status":"skipped","detail":"second client not attempted (L2_SLOT_SECOND=0)"}\n' >"$out/s9_second.json"
  elif declare -F slot_second_turn >/dev/null 2>&1; then
    local _log="$out/aimail-system.log" _b _a
    _b="$(grep -ac 'slot-occupied' "$_log" 2>/dev/null | head -1)"; _b="${_b:-0}"
    echo "t=$(date +%s) phase=s9_second_start" >> "$out/phases.txt"
    slot_second_turn "$out"
    echo "t=$(date +%s) phase=s9_second_done" >> "$out/phases.txt"
    if [ ! -f "$_log" ]; then
      printf '{"status":"unknown","detail":"no aimail-system.log exported"}\n' >"$out/s9_second.json"
    else
      _a="$(grep -ac 'slot-occupied' "$_log" 2>/dev/null | head -1)"; _a="${_a:-0}"
      if [ "${_a:-0}" -gt "${_b:-0}" ]; then
        printf '{"status": 409, "detail": "the second process was refused the slot"}\n' >"$out/s9_second.json"
      else
        printf '{"status": 200, "detail": "opened a stream; no slot-occupied recorded"}\n' >"$out/s9_second.json"
      fi
    fi
  else
    printf '{"status":"unavailable","detail":"no slot_second_turn hook on this host"}\n' >"$out/s9_second.json"
  fi

  # Baseline: how many acks does the ledger already hold? The probe's own stream attempt may be
  # refused, so any ack after this point is the host still doing its job.
  acked_before="$(grep -acE '"event"[[:space:]]*:[[:space:]]*"ack"' "$out/agentmail.log" 2>/dev/null || true)"
  acked_before="${acked_before:-0}"
  # Whether the host even SAW the mail is a separate fact from whether it acked it: "no ack" caused by
  # "never arrived" is a fixture/transport problem, not "the refusal broke the holder" (measured on
  # openclaw 2026-12-02: audit stops before the injection).
  inbound_before="$(grep -acE '"event"[[:space:]]*:[[:space:]]*"inbound"' "$out/agentmail.log" 2>/dev/null || true)"
  inbound_before="${inbound_before:-0}"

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
import os, time
mark = "s9-%d-%d" % (os.getpid(), int(time.time()))
m["Message-ID"] = "<%s@example.com>" % mark
m.set_content("single-slot probe <%s@example.com>" % mark)
try:
    s = smtplib.SMTP("127.0.0.1", port, timeout=20)
    s.send_message(m)
    s.quit()
    open(log, "a").write("s9_sent <%s> port=%s\n" % (addr, port))
except Exception as e:
    open(log, "a").write("s9_send_failed %s\n" % e)
PY

  # ── Drain: the injected mail needs a puller, and a turn-scoped host pulls at turn START ───
  # The kick above is already mid-turn when this mail lands, so on these hosts nothing would pick it
  # up: measured on dsh (2026-12-01) the injection succeeded and the ack never came, which then read
  # as "the refusal broke the holder". A second turn, started AFTER the injection, is what actually
  # exercises the second half; it runs in the background so this wait can watch the ledger.
  local drain_pid=""
  # Turn-scoped hosts need this whether or not a kick was necessary: the kick (if any) is already
  # mid-turn when the mail lands, and dsh/pi pull at turn start, so nothing would pick it up.
  if [ "${SLOT_NO_KICK:-0}" != "1" ] && [ "${HOST_PULL_SCOPE:-continuous}" = "turn" ] \
     && declare -F slot_kick_drain >/dev/null 2>&1; then
    ( slot_kick_drain "$out" >"$out/s9_kick2.log" 2>&1 ) &
    drain_pid=$!
  fi

  # Bounded wait for one more ack (the watcher feeds audit.log while the journey runs).
  # 300 s was the old ceiling and it is what a failing S9 actually cost (measured 2026-12-05: 302 s of
  # a 435 s run). The window only needs to prove the holder kept delivering, so it is short by default
  # and recorded, not silently slept away.
  local i=0 wait_s="${SLOT_ACK_WAIT_S:-60}"
  echo "t=$(date +%s) phase=slot_ack_wait_start" >> "$out/phases.txt"
  while [ "$i" -lt "$wait_s" ]; do
    acked_after="$(grep -acE '"event"[[:space:]]*:[[:space:]]*"ack"' "$out/agentmail.log" 2>/dev/null || true)"
    acked_after="${acked_after:-0}"
    [ "$acked_after" -gt "$acked_before" ] 2>/dev/null && break
    i=$((i + 1))
    sleep 1
  done
  echo "t=$(date +%s) phase=slot_ack_wait_done ms=$((i * 1000))" >> "$out/phases.txt"

  # The kick is a *witness*, not a client: it must not outlive the check (a lingering turn would keep
  # the slot held and make the next stage's probe 409 for the wrong reason).
  if [ -n "$drain_pid" ]; then
    kill "$drain_pid" 2>/dev/null || true
    wait "$drain_pid" 2>/dev/null || true
  fi
  if [ -n "$kick_pid" ]; then
    kill "$kick_pid" 2>/dev/null || true
    wait "$kick_pid" 2>/dev/null || true
  fi

  inbound_after="$(grep -acE '"event"[[:space:]]*:[[:space:]]*"inbound"' "$out/agentmail.log" 2>/dev/null || true)"
  inbound_after="${inbound_after:-0}"

  python3 - "$out" "$acked_before" "$acked_after" "${HOST_PULL_SCOPE:-continuous}" "$inbound_before" "$inbound_after" <<'PY' >/dev/null 2>&1 || true
import json, os, sys
out, before, after = sys.argv[1], int(sys.argv[2] or 0), int(sys.argv[3] or 0)
pull_scope = sys.argv[4] if len(sys.argv) > 4 else "continuous"
inbound_before = int(sys.argv[5] or 0) if len(sys.argv) > 5 else 0
inbound_after = int(sys.argv[6] or 0) if len(sys.argv) > 6 else 0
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
           "pull_scope": pull_scope,
           "inbound_before": inbound_before, "inbound_after": inbound_after},
          open(os.path.join(out, "s9_slot.json"), "w", encoding="utf-8"), indent=2)
PY
  return 0
}
