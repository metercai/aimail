#!/usr/bin/env bash
# Ledger helpers — the ONE source of L2/L3 product judgement.
#
# Owner rule (2026-11-29): the verdict comes from the product's own audit log. There is no
# database fallback and no stderr fallback anywhere: a 2 s poll of `pending_deliveries` produced a
# measured false PASS (it read 0 inside the ~7 ms window between "email committed" and "pending row
# inserted"), and a host may swallow or reword its stderr. If the log does not say it, it did not
# happen — and the case says so instead of hedging with a second source.
#
# Two shapes must both work: tssdk writes `{"ts":"…","event":"ack"}` (no spaces) while pysdk uses
# json.dumps defaults, `{"ts": "…", "event": "ack"}`. Hard-coding one spacing silently saw an empty
# ledger on the other SDK (four hermes/deerflow runs, 2026-11-29), so every match goes through the
# `[[:space:]]*` helpers below.
set -uo pipefail

_ledger_re() { printf '"event"[[:space:]]*:[[:space:]]*"%s"' "$1"; }

# The native file wins: `agentmail.log` is what the SDK writes (pre-addr). Callers still name
# `audit.log` in places, and that name is a fixture copy of the same stream — resolving here keeps one
# implementation of the choice instead of N call sites drifting.
_native_ledger() {
  local want="$1" sibling
  case "$want" in
    */audit.log)
      sibling="$(dirname "$want")/agentmail.log"
      [ -s "$sibling" ] && { printf '%s' "$sibling"; return 0; }
      ;;
  esac
  printf '%s' "$want"
}

ledger_has() {  # ledger_has <ledger> <event>
  local f; f="$(_native_ledger "$1")"
  [ -s "$f" ] && grep -qaE "$(_ledger_re "$2")" "$f"
}

ledger_count() {  # ledger_count <ledger> <event>
  local f; f="$(_native_ledger "$1")"
  if [ -s "$f" ]; then grep -acE "$(_ledger_re "$2")" "$f"; else echo 0; fi
}

ledger_last() {  # ledger_last <ledger> <event>  (one line, truncated for a result row)
  local f; f="$(_native_ledger "$1")"
  [ -s "$f" ] && grep -aE "$(_ledger_re "$2")" "$f" | tail -1 | cut -c1-160
}

# "The mail entered the host's inbound chain" — one product signal, two spellings:
#   tssdk  `event: inbound`      (preprocess on the pull path)
#   pysdk  `dir: inbound`        (shared preprocess — hermes) OR `event: dispatch, status: delivered`
#          (deerflow's plugin takes the pull path without the shared preprocess; its delivery record
#          is the dispatch line, keyed by delivery id). Using only the first form marked a delivered
#          and acked deerflow RED, so both forms are accepted — still 100% product log, no DB.
ledger_has_delivered() {
  [ -s "$1" ] || return 1
  grep -qaE '("event"|"dir")[[:space:]]*:[[:space:]]*"inbound"' "$1" && return 0
  grep -qaE '"event"[[:space:]]*:[[:space:]]*"dispatch".*"status"[[:space:]]*:[[:space:]]*"delivered"' "$1"
}

ledger_delivered_last() {
  [ -s "$1" ] || return 1
  grep -aE '("event"|"dir")[[:space:]]*:[[:space:]]*"inbound"' "$1" | tail -1 | cut -c1-160 && return 0  grep -aE '"event"[[:space:]]*:[[:space:]]*"dispatch"' "$1" | tail -1 | cut -c1-160
}

# ── one watcher per host ──────────────────────────────────────────────────────────────────────
# The ledger lives inside the host container, so somebody has to bring it out. Doing that only at
# collection time is too late for the adapter (which waits for the ack) and for the cases (which run
# before the container is collected) — measured 2026-11-29 on the py hosts: empty audit.log, and the
# old fallbacks hid it. So one background tail feeds $out/audit.log while the journey runs, and the
# final flatten appends the rest. Lines are deduplicated on the way in (the tail re-reads the whole
# file each tick), which also keeps `ledger_count` honest.
ledger_watch_start() {  # ledger_watch_start <container> <out> <find-root>...
  local c="$1" out="$2"; shift 2
  local roots="$*"
  [ -f "$out/.ledger-watch" ] && return 0
  : > "$out/.ledger-watch"
  ( seen=0; misses=0
    while :; do
      [ -f "$out/.ledger-stop" ] && break
      if docker inspect "$c" >/dev/null 2>&1; then
        seen=1; misses=0
      else
        # `docker run ... &` registers the name a moment after this helper is called (measured
        # 2026-11-29: the watcher declared "gone" at t=0 and the whole stage waited out its ack
        # window in vain). Give the name 30 s to appear, then trust "gone" only after it was seen.
        misses=$((misses+1))
        if [ "$seen" = 1 ] || [ "$misses" -gt 30 ]; then
          echo "watch: container $c is gone — stop (seen=$seen misses=$misses)" >>"$out/ledger-watch.log"
          break
        fi
        sleep 1; continue
      fi
      # stderr is kept: a wrong ledger root or a permission problem must be visible, not silent.
      if docker exec "$c" bash -lc "find $roots -name agentmail.log -exec cat {} +" \
           >"$out/.ledger-tick" 2>>"$out/ledger-watch.log"; then
        if [ -s "$out/.ledger-tick" ]; then
          { cat "$out/audit.log" 2>/dev/null; cat "$out/.ledger-tick"; } \
            | awk '!seen[$0]++' > "$out/audit.log.d" 2>/dev/null && mv "$out/audit.log.d" "$out/audit.log"
        fi
      fi
      sleep 2
    done ) >/dev/null 2>&1 &
  echo $! > "$out/.ledger-watch.pid"
}

ledger_watch_stop() {  # ledger_watch_stop <out> — stop feeding before the final flatten
  local out="$1"
  : > "$out/.ledger-stop"
  [ -f "$out/.ledger-watch.pid" ] && kill "$(cat "$out/.ledger-watch.pid")" 2>/dev/null
  sleep 1
  return 0
}

ledger_flatten_final() {  # ledger_flatten_final <container> <out> <find-root>...
  local c="$1" out="$2"; shift 2
  local roots="$*"
  [ -n "$c" ] && [ -n "$roots" ] || return 0
  { cat "$out/audit.log" 2>/dev/null
    docker exec "$c" bash -lc "find $roots -name agentmail.log -exec cat {} +" 2>/dev/null
  } | awk '!seen[$0]++' > "$out/audit.log.new" 2>/dev/null || return 0
  [ -s "$out/audit.log.new" ] && mv "$out/audit.log.new" "$out/audit.log"
  # The second native file: the AgentSystemId's own log (`<home>/logs/aimail-<asid>.log`). It is a
  # different stream — refusals, slot competition — and the checks read it by name, so it must be
  # exported while it can still be read (a post-run copy misses the in-flight verdict).
  local home_of
  for home_of in ${L2_AIMAIL_HOMES:-/root/.aimail /app/.aimail /opt/data/.aimail /opt/l2home/.aimail}; do
    docker exec "$c" bash -lc "ls $home_of/logs/aimail-*.log 2>/dev/null | while read f; do cat \"\$f\"; done" \
      2>/dev/null | awk '!seen[$0]++' >> "$out/aimail-system.log" || true
  done
  return 0
}

# Wait for the ack event in the flattened ledger. Records the outcome (not the verdict) in
# inject.log so a failure can be read afterwards: `ledger_ack=1 wait_s=N` / `ledger_ack=0 wait_s=N`.
l2_wait_ack() {  # l2_wait_ack <out> [seconds] [baseline-count]
  # A baseline makes the wait count-based: a probe sent after N acks must produce the (N+1)-th. Without
  # it, any earlier ack in the same ledger satisfies the wait — measured 2026-11-29 on the hermes
  # profile-move probe, which reported "acked" while nothing had been delivered at all.
  local out="$1" n="${2:-120}" base="${3:-}" _i=0
  while [ "$_i" -lt "$n" ]; do
    if [ -n "$base" ]; then
      [ "$(ledger_count "$out/audit.log" ack)" -gt "$base" ] 2>/dev/null && {
        echo "ledger_ack=1 wait_s=$_i acks_before=$base" >>"$out/inject.log"; return 0; }
    elif ledger_has "$out/audit.log" ack; then
      echo "ledger_ack=1 wait_s=$_i" >>"$out/inject.log"
      return 0
    fi
    sleep 1; _i=$((_i+1))
  done
  echo "ledger_ack=0 wait_s=$n${base:+ acks_before=$base}" >>"$out/inject.log"
  return 1
}

ledger_dedupe() {  # ledger_dedupe <out> — collapse the watcher's re-reads into one line each
  local out="$1"
  [ -s "$out/audit.log" ] || return 0
  awk '!seen[$0]++' "$out/audit.log" > "$out/audit.log.d" 2>/dev/null && mv "$out/audit.log.d" "$out/audit.log"
  return 0
}

#: The ack that belongs to *this* delivery: an `event: ack` line that appears AFTER the last
#: `inbound` line, and whose count (when the line carries one) is non-zero.
#:
#: Why this exists: `ledger_has <audit> ack` passes on ANY ack line, including one written by an
#: earlier mail or by the arming handshake. That is a false-green class — the probe can sit
#: unacked while the cell reports "queued then acked". It also cannot tell "acked 1 of 3" from
#: "acked 3 of 3", which is exactly the `acked=0` case the s6 window exposes.
ledger_ack_for_subject() {  # ledger_ack_for_subject <audit.log> <subj> → prints the qualifying ack
  # Bind the ack to THE MAIL, not to "the last delivery marker". With several stages sharing one
  # journey the last marker belongs to a later stage (measured 2026-12-01: s3 demanded an ack for an
  # s6 probe and went red on a correct product). The probe carries a unique subject, and both SDKs
  # write it on the inbound line, so that is the binding.
  [ -s "$1" ] || return 1
  [ -n "${2:-}" ] || return 1
  # Two ways to find the probe's own line, because the two SDKs record delivery differently:
  #   * the marker carries the probe subject (tssdk `inbound`, pysdk `dir: inbound`);
  #   * deerflow records `event: dispatch, status: delivered` with NO subject — there the FIRST
  #     delivery marker in a fresh journey is the probe (measured 2026-12-01: requiring the subject
  #     made deerflow red while its own ack, acked:1, was sitting right after that marker).
  awk -v subj="$2" '
    { line[NR] = $0 }
    ($0 ~ /("event"|"dir")[[:space:]]*:[[:space:]]*"inbound"/ ||
     ($0 ~ /"event"[[:space:]]*:[[:space:]]*"dispatch"/ && $0 ~ /"status"[[:space:]]*:[[:space:]]*"delivered"/)) {
      if (!first_ref) first_ref = NR
      if (index($0, subj)) subj_ref = NR
    }
    END {
      ref = subj_ref ? subj_ref : first_ref
      if (!ref) exit 1
      for (i = ref; i <= NR; i++) {
        if (line[i] ~ /"event"[[:space:]]*:[[:space:]]*"ack"/) { print line[i]; exit 0 }
      }
      exit 1
    }
  ' "$1" | {
    read -r candidate || exit 1
    count="$(printf '%s' "$candidate" | grep -oE '"acked"[[:space:]]*:[[:space:]]*[0-9]+' | head -1 | grep -oE '[0-9]+$')"
    if [ -n "${count:-}" ] && [ "$count" -eq 0 ] 2>/dev/null; then
      exit 1
    fi
    printf '%s\n' "$candidate"
  }
}
