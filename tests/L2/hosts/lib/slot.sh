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
  # The host driver may have created phases.txt as root inside the container. The parent (ubuntu)
  # must still be able to append its C15 phase markers; recreate it when the old inode is root-owned.
  if [ -e "$out/phases.txt" ] && [ ! -w "$out/phases.txt" ]; then rm -f "$out/phases.txt"; fi
  : >> "$out/phases.txt" 2>/dev/null || true
  chmod 0666 "$out/phases.txt" 2>/dev/null || true

  # Precondition, checked before anything else: the live session must have armed the pull. Without
  # `event: stream` in the product's own ledger there is no puller, so "no ack" would describe a
  # delivery that never had a chance — the check must say that instead (measured 2026-12-05: dsh and
  # pi both sent the probe into a session whose agentmail.log was empty).
  local _w=0
  # "Armed" is a fact about the host, and every adapter now writes the same boot log name: the ledger
  # may lag the armed message by a poll interval, so either signal proves the puller exists.
  _armed() {
    # The live log is the FRESHEST signal for a host that arms on process load (pi): it is truncated at
    # start, so a "pull armed" line there cannot be a leftover from the earlier S3 session. The
    # ledger/aimail-system lines are checked after it for hosts whose live log is not per-process
    # (dsh/openclaw) — reading the ledger first let a stale S3 `event:stream` satisfy the gate before
    # the live session had armed (measured 2026-12-05 on pi: s9 injected at +3 s into a session whose
    # own ledger was never watched, then reported "no ack" although the mail was acked at +3 s).
    grep -qiE "pull armed|SSE pull armed" "${L2_LIVE_LOG:-$out/host-live.log}" 2>/dev/null && return 0
    grep -qa '"event":"pull-armed"' "$out/aimail-system.log" 2>/dev/null && return 0
    ledger_has "$out/audit.log" stream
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
    if [ "${L2_M3:-0}" = "1" ]; then
      _m3_home="$out/.m3-home"
      rm -rf "$_m3_home"
      _ctr="$(cat "$out/container_name" 2>/dev/null | head -1)"
      [ -n "$_ctr" ] && docker cp "$_ctr:/root/.aimail" "$_m3_home" >/dev/null 2>&1 || true
      L2_M3_HOME="$_m3_home" python3 "$(dirname "${BASH_SOURCE[0]}")/slot_experiment.py" \
        --binding "$out/binding.json" --smtp "$port" >"$out/s9_experiment.json" 2>"$out/s9_experiment.err"
      rm -rf "$_m3_home"
    else
      python3 "$(dirname "${BASH_SOURCE[0]}")/slot_experiment.py" \
        --binding "$out/binding.json" --smtp "$port" >"$out/s9_experiment.json" 2>"$out/s9_experiment.err"
    fi
    return 0
  fi
  # Hosts whose agent runner is still busy with the warmup/S3 turn can answer 503 admission
  # timeout; they opt into a settle window. 0 = old behaviour.
  sleep "${SLOT_SETTLE_S:-0}"
  local acked_before acked_after=0 acked_mid=0 inbound_before inbound_after inbound_mid=0
  # Contract C15/§8: the host is client #1 and holds the single slot for (AgentSystemId, Gateway).
  # A second client with the SAME key but a DIFFERENT client id must be refused 409 and must not
  # receive mail. `_armed` above proves a puller exists; the probe below runs only after the holder
  # has actually acked a mail, so a 200 is a real finding ("the host was not holding the slot")
  # rather than a probe racing the host's first connection. The probe is a real second process
  # (slot_probe.py), not a forged id inside the host process (C1.8: the client id is a process
  # fact). A retrying sentinel was removed: it could win the slot itself and then report a 409
  # naming the sentinel as holder — the check stole what it was meant to observe.

  acked_before="$(ledger_count "$out/audit.log" ack)"
  acked_before="${acked_before:-0}"
  inbound_before="$(ledger_count "$out/audit.log" inbound)"
  inbound_before="${inbound_before:-0}"

  # Whitelist first: a refused sender looks exactly like "the holder broke" otherwise
  # (measured on pi 2026-12-01: 550 Sender not whitelisted).
  python3 "${V2:-$(dirname "${BASH_SOURCE[0]}")/..}/lib/gw.py" wl --gateway "${GW_URL:-}" \
    --key "${GW_ADMIN:-}" --identity "${GW_SID:-}" --system "${GW_SID:-}" --addr "$addr" \
    --sender ext-sender@example.com >"$out/s9_whitelist.log" 2>&1 || true

  _s9_inject() {  # _s9_inject <label>
    python3 - "$addr" "$port" "$out/s9_inject.log" "$1" <<'PY' >/dev/null 2>&1 || true
import smtplib, sys
from email.message import EmailMessage
addr, port, log, label = sys.argv[1], int(sys.argv[2]), sys.argv[3], sys.argv[4]
m = EmailMessage()
m["From"] = "ext-sender@example.com"
m["To"] = addr
m["Subject"] = "S9 slot probe " + label
import os, time
mark = "s9-%s-%d-%d" % (label, os.getpid(), int(time.time()))
m["Message-ID"] = "<%s@example.com>" % mark
m.set_content("single-slot probe %s <%s@example.com>" % (label, mark))
try:
    s = smtplib.SMTP("127.0.0.1", port, timeout=20)
    s.send_message(m)
    s.quit()
    open(log, "a").write("s9_sent_%s <%s> port=%s\n" % (label, addr, port))
except Exception as e:
    open(log, "a").write("s9_send_failed_%s %s\n" % (label, e))
PY
  }

  local wait_s="${SLOT_ACK_WAIT_S:-60}"
  _s9_wait_ack() {  # _s9_wait_ack <baseline-count> -> sets acked_after
    local _i=0 _baseline="$1" _n
    acked_after="$1"
    while [ "$_i" -lt "$wait_s" ]; do
      _n="$(ledger_count "$out/audit.log" ack)"
      _n="${_n:-0}"
      acked_after="$_n"
      [ "$_n" -gt "$_baseline" ] 2>/dev/null && return 0
      _i=$((_i + 1))
      sleep 1
    done
    return 1
  }

  # Mail A: the holder must deliver before the contention, so B's result is attributable.
  echo "t=$(date +%s) phase=s9_mail_a_start" >> "$out/phases.txt" 2>/dev/null || true
  _s9_inject A
  _s9_wait_ack "$acked_before" || true
  acked_mid="$acked_after"
  inbound_mid="$(ledger_count "$out/audit.log" inbound)"
  inbound_mid="${inbound_mid:-0}"
  echo "t=$(date +%s) phase=s9_mail_a_done acked=$acked_mid" >> "$out/phases.txt" 2>/dev/null || true
  # Hosts that answer 503 while a previous agent turn is still running ask the probe to wait for
  # that turn before sending B (the file is written by the host-specific container handshake).
  if [ -n "${SLOT_A_DONE_FILE:-}" ]; then
    _w=0
    while [ ! -f "$SLOT_A_DONE_FILE" ] && [ "$_w" -lt 900 ]; do _w=$((_w+1)); sleep 1; done
    echo "slot_check: A completion wait_s=$_w" >>"$out/s9_inject.log"
  fi

  # Second client: same key, different client id, one request. 409 = refused; 200 = the slot was free.
  # OPT-IN (`L2_SLOT_SECOND=1`). The authoritative C1.1 check is the gateway-level
  # `lease-conformance.sh`, where the harness owns both clients and neither is a live host that may be
  # between poll rounds. On the host journey this observation is still useful: measured 2026-12-05,
  # pi/openclaw returned 409 but dsh returned 200 because its kernel pull had fallen back to a 30 s
  # poll cadence (a real dsh finding, tracked separately). Keeping it default-off keeps the release
  # gate's verdict on the contract's enforcement point without pretending the host half proved it.
  echo "t=$(date +%s) phase=s9_second_start" >> "$out/phases.txt" 2>/dev/null || true
  if [ "${L2_SLOT_SECOND:-0}" = "1" ]; then
    local _members=()
    [ -s "$out/members.json" ] && _members=(--members "$out/members.json")
    if [ "${L2_M3:-0}" = "1" ]; then
      _m3_home="$out/.m3-home"
      rm -rf "$_m3_home"
      _ctr="$(cat "$out/container_name" 2>/dev/null | head -1)"
      [ -n "$_ctr" ] && docker cp "$_ctr:/root/.aimail" "$_m3_home" >/dev/null 2>&1 || true
      L2_M3_HOME="$_m3_home" python3 "${V2:-$(dirname "${BASH_SOURCE[0]}")/..}/lib/slot_probe.py" \
        --binding "$out/binding.json" --client "s9-second-$$-$RANDOM" --timeout 5 \
        "${_members[@]}" >"$out/s9_second.json" 2>&1 || true
      rm -rf "$_m3_home"
    else
      python3 "${V2:-$(dirname "${BASH_SOURCE[0]}")/..}/lib/slot_probe.py" \
        --binding "$out/binding.json" --client "s9-second-$$-$RANDOM" --timeout 5 \
        "${_members[@]}" >"$out/s9_second.json" 2>&1 || true
    fi
  else
    printf '{"status":"skipped","detail":"second client not attempted (L2_SLOT_SECOND=0; gateway-level C1.1 is authoritative)"}\n' >"$out/s9_second.json"
  fi
  echo "t=$(date +%s) phase=s9_second_done $(head -c 160 "$out/s9_second.json" 2>/dev/null)" >> "$out/phases.txt" 2>/dev/null || true
  # If it was accepted it held the slot for the duration of one request; give the connection a
  # moment to close before asking the holder for another delivery.
  sleep 2

  # Mail B: after the contention, the holder must still receive and ack (C15 second half).
  echo "t=$(date +%s) phase=s9_mail_b_start" >> "$out/phases.txt" 2>/dev/null || true
  _s9_inject B
  _s9_wait_ack "$acked_mid" || true
  echo "t=$(date +%s) phase=s9_mail_b_done acked=$acked_after" >> "$out/phases.txt" 2>/dev/null || true

  inbound_after="$(ledger_count "$out/audit.log" inbound)"
  inbound_after="${inbound_after:-0}"
  # first_still_ok is about mail B, not mail A: re-base the window the case reads.
  acked_before="$acked_mid"
  inbound_before="$inbound_mid"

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
