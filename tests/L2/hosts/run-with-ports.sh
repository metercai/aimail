#!/usr/bin/env bash
# run-with-ports.sh — run the L2 gate until the gateway actually comes up.
#
# The gateway binds twice on the same port (measured 2026-12-04: `HTTP bind failed on
# 127.0.0.1:42540: Address in use` while `ss` showed the port free), so a fixed port makes
# every run a coin toss: 41440/41540/41940/42040 started, 41640/42140/42540 did not.
# This wrapper owns the port choice, reclaims what a failed attempt left behind, and retries
# on the next pair instead of reporting the environment as a product verdict.
#
# Usage: bash tests/L2/hosts/run-with-ports.sh [--only H] [--attempts N]
set -uo pipefail
V2="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ONLY=""; ATTEMPTS=3
while [ $# -gt 0 ]; do
  case "$1" in
    --only) ONLY="$2"; shift 2 ;;
    --attempts) ATTEMPTS="$2"; shift 2 ;;
    *) echo "usage: run-with-ports.sh [--only H] [--attempts N]"; exit 2 ;;
  esac
done
PAIRS="${L2_PORT_PAIRS:-41440:33040 41540:33140 41940:33240 42040:33340 42740:33440}"

reclaim() {
  local pat='run-matrix\.sh|run-release-.*\.sh|smtp_sink\.py' p g
  for p in $(ps -eo pid,cmd --no-headers | grep -E "$pat" | grep -v grep | awk '{print $1}'); do
    kill -KILL "$p" 2>/dev/null
  done
  for p in $(pgrep -f 'aimail-gateway' 2>/dev/null); do kill -KILL "$p" 2>/dev/null; done
  for c in $(docker ps -aq 2>/dev/null); do docker rm -f "$c" >/dev/null 2>&1; done
  sleep 2
}

port_free() { ! (echo > "/dev/tcp/127.0.0.1/$1") 2>/dev/null; }

wait_gateway() {  # wait_gateway <port> <seconds>
  local i=0
  while [ "$i" -lt "$2" ]; do port_free "$1" || return 0; sleep 2; i=$((i+2)); done
  return 1
}

attempt=0
for pair in $PAIRS; do
  attempt=$((attempt+1))
  [ "$attempt" -le "$ATTEMPTS" ] || break
  hp="${pair%%:*}"; sp="${pair##*:}"
  reclaim
  if ! port_free "$hp" || ! port_free "$sp"; then
    echo "   attempt $attempt: ports $hp/$sp still held — next pair"; continue
  fi
  out="/tmp/l2-run-$hp"
  rm -rf "$out"
  mkdir -p "$out"; chmod -R a+rwX "$out" 2>/dev/null || true
  echo "── attempt $attempt  ports $hp/$sp  out $out"
  args=()
  [ -n "$ONLY" ] && args=(--only "$ONLY")
  GW_HTTP_PORT="$hp" GW_SMTP_PORT="$sp" OUT="$out" \
    bash "$V2/run-release-gate.sh" "${args[@]}" &
  runner=$!
  if ! wait_gateway "$hp" 180; then
    echo "   attempt $attempt: gateway never listened on $hp — retrying on the next pair"
    kill -KILL "$runner" 2>/dev/null
    reclaim
    continue
  fi
  echo "   attempt $attempt: gateway is up on $hp — waiting for the matrix"
  wait "$runner"
  rc=$?
  echo "   attempt $attempt: matrix rc=$rc  (out $out)"
  if grep -qa "gateway did not come up" "$out/console.log" 2>/dev/null; then
    echo "   attempt $attempt: the run itself reported a dead gateway — retrying"
    reclaim
    continue
  fi
  exit "$rc"
done
echo "FAIL: no port pair produced a live gateway after $ATTEMPTS attempt(s)"
exit 2
