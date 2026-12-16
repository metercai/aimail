#!/usr/bin/env bash
# @level L3
# L3 matrix runner — ONE gateway, several hosts under test CONCURRENTLY on one runner.
#
#   run-l3-matrix.sh [--agents "dsh pi"] [--platform linux-amd64] [--http-port 18123] [--smtp-port 12526]
#
# Owner ruling (2026-11-29): a runner is one OS; booting a gateway (and re-downloading its binary) per
# host costs a minute of identical work per cell, and the hosts do not interact. So the runner boots
# the pinned gateway once, then starts each host's journey in parallel as its own `run-l3.sh` process
# with the shared session injected (L3_GW_URL/ADMIN_KEY/SYS_KEY/SYSTEM_ID). Each host keeps its own
# HOME, work dir, log archive and exit code; every verdict still comes from that host's own logs.
#
# The gateway is the ONE shared resource a host could corrupt, so it is pinned (pins.env version +
# sha256) and the hosts are isolated by address/HOME/port expectations only.
#
# Exit codes: 0 = every agent green · 1 = at least one red · 2 = environment/prerequisite missing.
set -uo pipefail
# Windows runners hand Python a cp1252 stdout, and every judge in this layer prints ✓/✗/⊘ — the
# console codec then raised UnicodeEncodeError INSIDE the judge, so the cell reported rc=1 with no
# verdict (measured 2026-11-29, windows-amd64/dsh: the only red cell of an otherwise 7/8 matrix).
# Set here rather than in the workflow: the scripts are the logic, the workflow only orchestrates.
export PYTHONIOENCODING=utf-8 PYTHONUTF8=1
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ROOT="$(cd "$HERE/../.." && pwd)"
AIMAIL_REPO="${AIMAIL_REPO:-$ROOT}"; export AIMAIL_REPO
PINS_HOST="${PINS_HOST:-$AIMAIL_REPO/tests/env/pins.env}"
SESSION="${L3_SESSION_DIR:-$(mktemp -d /tmp/l3-session-XXXXXX)}"
mkdir -p "$SESSION"

PLATFORM="${L3_PLATFORM:-$(case "$(uname -s)/$(uname -m)" in
  Linux/x86_64) echo linux-amd64 ;;
  Linux/aarch64|Linux/arm64) echo linux-arm64 ;;
  Darwin/arm64) echo macos-arm64 ;;
  MINGW*|MSYS*|CYGWIN*) echo windows-amd64 ;;
  *) echo linux-amd64 ;;
esac)}"
AGENTS="${L3_AGENTS:-dsh pi hermes openclaw}"
GW_HTTP_PORT="${GW_HTTP_PORT:-18123}"; GW_SMTP_PORT="${GW_SMTP_PORT:-12526}"
while [ $# -gt 0 ]; do
  case "$1" in
    --agents) AGENTS="$2"; shift 2 ;;
    --platform) PLATFORM="$2"; shift 2 ;;
    --http-port) GW_HTTP_PORT="$2"; shift 2 ;;
    --smtp-port) GW_SMTP_PORT="$2"; shift 2 ;;
    *) echo "unknown arg $1"; exit 2 ;;
  esac
done

say()  { printf '  %s\n' "$*"; }
ok()   { printf '  \033[32m✓\033[0m %s\n' "$*"; }
warn() { printf '  \033[33m⚠\033[0m %s\n' "$*"; }
# shellcheck disable=SC2329  # referenced from lib/gateway-session.sh
die()  { printf '\033[31m✗ %s\n' "$*"; exit 1; }
# shellcheck disable=SC2329
gap()  { printf '\033[35m⊘ ENV GAP: %s\n' "$*"; exit 2; }

case "$PLATFORM" in
  linux-amd64)   ASSET=linux-amd64;   EXT="" ;;
  linux-arm64)   ASSET=linux-arm64;   EXT="" ;;
  macos-arm64)   ASSET=macos-arm64;   EXT="" ;;
  windows-amd64) ASSET=windows-amd64; EXT=".exe" ;;
  *) die "unknown platform $PLATFORM" ;;
esac
GW_HOME="$SESSION/gw"; mkdir -p "$GW_HOME/data"
# shellcheck source=lib/gateway-session.sh
. "$HERE/lib/gateway-session.sh"
# The session owns the M3 chain-owner/TXT fixture; cleanup on any exit path.
trap 'l3_m3_down 2>/dev/null || true' EXIT

echo "════ L3 matrix: $PLATFORM · agents=[$AGENTS] · one gateway on 127.0.0.1:$GW_HTTP_PORT"
echo "   session: $SESSION"
# ONE sink for the whole session: the gateway relays every external-domain mail (approvals) into it,
# and each journey reads the spool by filtering its own address — never by truncating it.
SINK_PORT="${SINK_PORT:-12528}"; SPOOL="${SPOOL:-$SESSION/mail.spool}"
: >"$SPOOL"
# shellcheck source=lib/sink.sh
. "$HERE/lib/sink.sh"
export L3_SINK_PORT="$SINK_PORT"   # l3_gw_up writes [relay] from it BEFORE boot
export SPOOL
l3_sink_start "$SINK_PORT" "$SPOOL" "$SESSION/sink.log" >"$SESSION/sink.pid"
sleep 1
kill -0 "$(cat "$SESSION/sink.pid")" 2>/dev/null || die "session sink died: $(tail -5 "$SESSION/sink.log" 2>/dev/null)"
echo "   sink: 127.0.0.1:$SINK_PORT → $SPOOL"

echo "── [0/1] published gateway (shared by every agent)"
l3_gw_up || exit $?
export L3_GW_URL="$GW_URL" L3_ADMIN_KEY="$ADMIN_KEY" L3_SYS_KEY="$SYS_KEY" L3_SYSTEM_ID="$SYSTEM_ID" \
       L3_GW_HOME="$GW_HOME" L3_GW_BIN="$GW_BIN" L3_GW_HTTP_PORT="$GW_HTTP_PORT" L3_GW_SMTP_PORT="$GW_SMTP_PORT" \
       L3_GW_SHARED=1 SINK_PORT SPOOL \
       L3_DOMAIN_READY="${L3_DOMAIN_READY:-1}" L3_M3_DOMAIN="${L3_M3_DOMAIN:-l3.local}" \
       L3_TXT_VALUE="${L3_TXT_VALUE:-}"

# The hosts run at the same time; each keeps its own logs and exit code.
echo "── [1/1] hosts: $AGENTS (concurrent)"
pids=""
_idx=0
for a in $AGENTS; do
  (
    # Per-agent HOME: the host's own state (~/.dsh, ~/.pi). PATH is inherited; only HOME moves.
    _h="$SESSION/agent-$a/home"; _pfx="$SESSION/agent-$a/npm-global"
    mkdir -p "$_h" "$_pfx/bin"
    export HOME="$_h"
    # lives beside the node install (shared), so one host installing the published SDK globally made
    # the OTHER host's "nothing of ours is pre-installed" precondition red — measured 2026-11-30,
    # linux-amd64: `✗ tssdk present: agent-aimail@0.6.1` while pi passed, and the cell never got to
    # judge the product. A per-agent prefix is also how a non-root user installs globally anyway.
    export NPM_CONFIG_PREFIX="$_pfx"
    export PATH="$_pfx/bin:$PATH"

    export L3_PLATFORM="$PLATFORM" L3_AGENT="$a"
    # The applicant step is serialised across hosts (one runner = one public IP, and the gateway
    # rate-limits /email-verify per IP); the lock must live where every host can see it.
    export L3_SESSION_DIR="$SESSION"
    export L3_LOG_ARCHIVE="${L3_LOG_ARCHIVE:-$_h/l3-logs}/$a"
    # Hosts still run concurrently inside the one gateway, but their START is staggered: the
    # matrix's 16 agents (4 platforms x 4 hosts) hitting the provider in the same second produced
    # socket drops and ~892s turns, while the same pair passed when it had the endpoint to itself
    # (measured). A slow ramp keeps the real-user concurrency without the thundering herd.
    case "$_idx" in 0) _delay=0 ;; *) _delay=$((_idx * 60)) ;; esac
    [ "$_delay" -gt 0 ] && { echo "[hb] host $a starts in ${_delay}s (staggered)"; sleep "$_delay"; }
    bash "$HERE/run-l3.sh" >"$SESSION/$a.log" 2>&1
    echo "$?" >"$SESSION/$a.rc"
  ) &
  pids="$pids $!"
  _idx=$((_idx + 1))
done
# Heartbeat: the host journeys buffer their own output until they exit, so a cell that is
# killed from outside (exit 143 with an empty stdout log, measured) leaves no trace of where it
# was. One line per 30s names the live pids and how far each host log has grown.
(
  while :; do
    sleep 30
    _alive=""
    for p in $pids; do kill -0 "$p" 2>/dev/null && _alive="$_alive $p"; done
    [ -n "$_alive" ] || break
    _sz=""
    for a in $AGENTS; do
      _f="$SESSION/$a.log"
      [ -f "$_f" ] && _sz="$_sz $a=$(wc -c <"$_f" 2>/dev/null | tr -d ' ')B"
    done
    echo "[hb] $(date -u +%H:%M:%SZ) alive:$_alive${_sz}"
  done
) &
HB_PID=$!
# The step is SIGTERM'd from outside (exit 143, measured twice at ~16 min) before the copy
# below ever runs, so the journey log — the only trace of where a cell stopped — was lost.
# Copy on every exit path.
_copy_logs() {
  for _a in $AGENTS; do
    [ -f "$SESSION/$_a.log" ] && cp "$SESSION/$_a.log" "$L3_LOG_ARCHIVE/$_a.log" 2>/dev/null || true
  done
}
trap '_copy_logs; exit 143' TERM INT
# `wait` returns each child's status; with `set -e` a failing host aborted the whole script here
# (and the step then died with 143 instead of reporting PASS/FAIL). Collect the codes instead.
set +e
for p in $pids; do wait "$p"; done
set -e
kill "$HB_PID" 2>/dev/null || true
# keep the per-host journey logs in the artifact: they are the only trace of where a killed
# cell stopped (the session root copy missed them).
for a in $AGENTS; do
  [ -f "$SESSION/$a.log" ] && cp "$SESSION/$a.log" "$L3_LOG_ARCHIVE/$a.log" 2>/dev/null || true
done

FAILED=""; PASSED=""
for a in $AGENTS; do
  rc="$(cat "$SESSION/$a.rc" 2>/dev/null || echo 1)"
  if [ "$rc" = 0 ]; then
    PASSED="$PASSED $a"; printf 'PASS %s\n' "$a"
  else
    FAILED="$FAILED $a"; printf 'FAIL %s (rc=%s, log: %s/%s.log)\n' "$a" "$rc" "$SESSION" "$a"
  fi
done

# Stop the shared gateway through its own pid file (the binary's graceful path).
if [ -n "${GW_PID:-}" ]; then kill "$GW_PID" 2>/dev/null || true; fi
for f in "$GW_HOME"/*.pid; do
  [ -f "$f" ] || continue
  _pid="$(cat "$f" 2>/dev/null || true)"
  [ -n "$_pid" ] && kill "$_pid" 2>/dev/null || true
done
[ -f "$SESSION/sink.pid" ] && kill "$(cat "$SESSION/sink.pid")" 2>/dev/null || true

echo
for a in $AGENTS; do
  [ -n "$FAILED" ] || break
  case " $FAILED " in *" $a "*) echo "──── tail $a"; grep -E '✗|⊘|PASS|FAIL|✓' "$SESSION/$a.log" | tail -12 | sed 's/^/    /' ;; esac
done
echo "──────────────────────────────────────────────────────────"
echo "L3 matrix: PASS=[${PASSED# }] FAIL=[${FAILED# }]  session=$SESSION"
[ -z "$FAILED" ] && { echo "VERDICT: PASS"; exit 0; }
echo "VERDICT: FAIL"; exit 1
