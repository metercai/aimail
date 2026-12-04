#!/usr/bin/env bash
# turnlib.sh — the one turn wait every L2 host adapter uses (mounted at /opt/v2lib in host images).
#
# A turn ends on what it PRODUCED: the effect it was asked for, a completed tool call in its log
# (a refusal is one too), or TURN_ABSENCE seconds in which the log did not grow at all — a model
# that never dispatched cannot start to, so waiting for the ceiling only buys dead time.
# The ceiling is an upper bound, never a wait; every kill names its reason in /out/phases.txt.
#
# Contract: turnlib never changes what a case judges. It only stops waiting sooner.
#   ph <name> [detail]                          phase line (epoch + reason), appended to $PHASES
#   turn_run <log> <effect|-> -- <command...>    run one turn to its end; sets TURN_HOW/TURN_MS/TURN_OUT
#     effect: `answered` (a tool-result envelope is in the log), `-` (no effect predicate), or any
#             shell command evaluated in the caller's scope once a second.
#   TURN_EXTRA  optional command whose output joins the progress token (e.g. "did the host record a
#               tool call"). Anything it prints counts as progress, so a silent-but-dispatching turn
#               is not mistaken for a dead one.
TURN_CEILING="${TURN_CEILING:-240}"
TURN_ABSENCE="${TURN_ABSENCE:-120}"
PHASES="${PHASES:-/out/phases.txt}"

ph() { echo "t=$(date +%s) phase=$1 ${2:-}" >> "$PHASES"; }

_l2_prog() {  # progress token: bytes in the turn log, plus the caller's extra probe
  local n
  n="$(wc -c <"$1" 2>/dev/null || echo 0)"
  n="${n//[[:space:]]/}"
  if [ -n "${TURN_EXTRA:-}" ]; then n="$n:$(eval "$TURN_EXTRA" 2>/dev/null || echo x)"; fi
  echo "$n"
}

_l2_effect() {  # <effect> <log> — 0 once the turn's observable result exists
  case "$1" in
    answered) grep -qaE '"action"[[:space:]]*:' "$2" 2>/dev/null ;;
    -|"") return 1 ;;
    *) eval "$1" >/dev/null 2>&1 ;;
  esac
}

turn_run() {  # turn_run <log> <effect> -- <command...>
  local log="$1" effect="$2"; shift 2
  [ "${1:-}" = "--" ] && shift
  local ts i pid prev now last how=ceiling group=0
  ts="$(date +%s)"; i=0; last="$ts"; TURN_OUT=0
  # The hosts' CLIs answer and then keep running (openclaw) and ignore SIGTERM (measured: `pi -p`
  # alive 14 min past `timeout 420`), so the turn runs in its own session and `-k` supplies the kill.
  if command -v setsid >/dev/null 2>&1; then
    setsid timeout -k 10 "$TURN_CEILING" "$@" >>"$log" 2>&1 &
    group=1
  else
    timeout -k 10 "$TURN_CEILING" "$@" >>"$log" 2>&1 &
  fi
  pid=$!
  prev="$(_l2_prog "$log")"
  while [ "$i" -lt "$TURN_CEILING" ]; do
    if _l2_effect "$effect" "$log"; then how=effect; break; fi
    now="$(_l2_prog "$log")"
    if [ "$now" != "$prev" ]; then prev="$now"; last="$(date +%s)"; TURN_OUT=1; fi
    if [ $(( $(date +%s) - last )) -ge "$TURN_ABSENCE" ]; then how=dead; break; fi
    kill -0 "$pid" 2>/dev/null || { how=exit; break; }
    sleep 1; i=$((i+1))
  done
  TURN_HOW="$how"; TURN_MS=$(( ($(date +%s) - ts) * 1000 ))
  if [ "$group" = 1 ]; then
    kill -TERM -"$pid" 2>/dev/null || kill -TERM "$pid" 2>/dev/null
  else
    kill -TERM "$pid" 2>/dev/null
  fi
  sleep 1
  if [ "$group" = 1 ]; then
    kill -KILL -"$pid" 2>/dev/null || kill -KILL "$pid" 2>/dev/null
  else
    kill -KILL "$pid" 2>/dev/null
  fi
  wait "$pid" 2>/dev/null || true
  ph turn_end "ms=$TURN_MS how=$how"
  case "$how" in
    dead) echo "turn_no_dispatch=1 (no output for ${TURN_ABSENCE}s, killed at ${TURN_MS}ms)" >>"$log" ;;
    ceiling) echo "turn_timeout=1 (killed at the ${TURN_CEILING}s ceiling)" >>"$log" ;;
  esac
  return 0
}
