#!/usr/bin/env bash
# SMTP sink — ONE per runner when the L3 matrix runs several hosts at once.
#
# The sink is the test double for the manager's mailbox: the gateway relays every external-domain
# message (approvals for manager@…) into it. With a session-owned sink every agent shares one spool,
# which is safe ONLY because each journey reads it by filtering its own address
# (`spool_wait <email>` in dsh-com/journey-*), never by position and never by truncating it.
set -uo pipefail

l3_sink_start() {  # l3_sink_start <port> <spool> <log>
  local port="$1" spool="$2" log="$3"
  python3 "$AIMAIL_REPO/tests/env/lib/smtp_sink.py" --port "$port" --spool "$spool" >"$log" 2>&1 &
  echo $!
}

# Called by a journey: reuse the session sink when there is one, otherwise start its own.
# Sets SINK_PID ("" when shared) and returns non-zero when a freshly started sink died at once.
l3_sink_ensure() {  # uses SINK_PORT SPOOL GW_HOME AIMAIL_REPO
  if [ -n "${L3_GW_SHARED:-}" ]; then
    SINK_PID=""
    [ -f "$SPOOL" ] || : >"$SPOOL" 2>/dev/null || true
    return 0
  fi
  SINK_PID="$(l3_sink_start "$SINK_PORT" "$SPOOL" "$GW_HOME/sink.log")"
  sleep 1
  kill -0 "$SINK_PID" 2>/dev/null
}
