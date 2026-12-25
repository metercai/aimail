#!/usr/bin/env bash
# M3 L2 stage helpers shared by the five host adapters.
#
# The adapter owns WHERE the host lives (container, home, SDK path) and keeps the host process alive;
# these functions run lib/m3_inside.py inside that container. Every fact comes from the real SDK
# and the host's own stores — no model turn, no mocks.
set -uo pipefail

M3_LIB="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"

m3_wanted() {  # m3_wanted <stage>
  case " ${STAGES:-} " in *" $1 "*) return 0 ;; *) return 1 ;; esac
}

# m3_whitelist_host <addr>: make the host able to send to itself (s10/s12) and to the external sink
# that s12's recipient_binding re-injection uses. Idempotent fixture setup; management HMAC only.
m3_whitelist_host() {
  local addr="$1" snd
  for snd in "$addr" "l2-s12-sink@example.com"; do
    python3 "$M3_LIB/gw.py" wl --gateway "$GW_URL" --key "$GW_ADMIN" \
      --identity "$GW_SID" --system "$GW_SID" --addr "$addr" --sender "$snd" \
      >> "${M3_WHITELIST_LOG:-/dev/null}" 2>&1 || true
  done
}

# m3_run_ts <container> <home> <dist> <email> <stages> <host-roots> <agent-home>
m3_run_ts() {
  local c="$1" home="$2" dist="$3" email="$4" stages="$5" roots="$6" agent_home="${7:?}"
  local smtp="${M3_SMTP_PORT_EFFECTIVE:-$((GW_SMTP + 1))}"
  docker exec -e "AIMAIL_AGENT_HOME=$agent_home" -e "M3_GW_ADMIN=${GW_ADMIN:-}" -e "M3_GW_SID=${GW_SID:-}" -e "M3_S12_EXTERNAL=${M3_S12_EXTERNAL:-0}" -e "M3_ATTESTATION_TRUST_ROOT=${M3_ATTESTATION_TRUST_ROOT:-}" "$c" bash -lc 'export AIMAIL_HOME="$1"; exec python3 /opt/v2lib/m3_inside.py --out /out --home "$1" --kind ts --dist "$2" --email "$3" --gateway "$4" --stages "$5" --host-roots "$6" --smtp-port "$7" --sink "l2-s12-sink@example.com"' \
    _ "$home" "$dist" "$email" "$GW_URL" "$stages" "$roots" "$smtp"
}

# m3_run_py <container> <home> <python> <email> <stages> <host-roots> <agent-home>
m3_run_py() {
  local c="$1" home="$2" py="$3" email="$4" stages="$5" roots="$6" agent_home="${7:?}"
  local smtp="${M3_SMTP_PORT_EFFECTIVE:-$((GW_SMTP + 1))}"
  docker exec -e "AIMAIL_AGENT_HOME=$agent_home" -e "M3_GW_ADMIN=${GW_ADMIN:-}" -e "M3_GW_SID=${GW_SID:-}" -e "M3_S12_EXTERNAL=${M3_S12_EXTERNAL:-0}" -e "M3_ATTESTATION_TRUST_ROOT=${M3_ATTESTATION_TRUST_ROOT:-}" "$c" bash -lc 'export AIMAIL_HOME="$1"; exec python3 /opt/v2lib/m3_inside.py --out /out --home "$1" --kind py --py "$2" --email "$3" --gateway "$4" --stages "$5" --host-roots "$6" --smtp-port "$7" --sink "l2-s12-sink@example.com"' \
    _ "$home" "$py" "$email" "$GW_URL" "$stages" "$roots" "$smtp"
}
