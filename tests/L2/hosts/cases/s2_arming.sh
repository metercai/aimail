#!/usr/bin/env bash
# S2 — arming: after the host restarts with a V2 binding, the aggregate pull must arm.
#
# Judged from the SDK ledger (`event=stream`, docs/qa/LOG-AUDIT-2026-11-29.md): the adapter
# flattens every agentmail.log into $out/audit.log, so "armed for THIS address" is a product fact
# rather than a stderr phrase a host may swallow. The stderr form (`SSE reconcile: N`) is kept as a
# SECONDARY source and says so when it is the one that decided.
set -uo pipefail
CASE="S2 arming"
out="$1"
log="$out/host.log"
audit="$out/audit.log"
addr="${2:-}"

if [ -s "$audit" ] && grep -qa '"event":"stream"' "$audit"; then
  n=$(grep -ac '"event":"stream"' "$audit")
  pass "pull armed (SDK ledger: $n stream event(s))"
  # The ordering property is still worth having when the host log carries it: an arming line that
  # precedes the last "no agent-scope binding" complaint means the pull was armed before the binding
  # existed (i.e. the address would never pull). Judged only when that log exists.
  if [ -f "$log" ] && grep -qa "no agent-scope binding" "$log"; then
    if awk '/no agent-scope binding/{last=NR} /polling enabled|pull scope|SSE reconcile: [1-9]/{arm=NR} END{exit !(arm>last)}' "$log"; then
      pass "armed after the last missing-binding boot"
    else
      red "arming line precedes/absent after the last 'no agent-scope binding'"
    fi
  fi
  return 0
fi

[ -f "$log" ] || { gap "no host log and no ledger captured"; return 0; }

# Fallback: the pre-log evidence. Recorded as such — a run that needs it is a run whose SDK did not
# write the ledger event, which is itself worth seeing.
assert_grep "polling enabled|pull scope|SSE reconcile: [1-9]" "$log" "pull armed (stderr fallback — no ledger stream event)"
if awk '/no agent-scope binding/{last=NR} /polling enabled|pull scope|SSE reconcile: [1-9]/{arm=NR} END{exit !(arm>last)}' "$log"; then
  pass "armed after the last missing-binding boot (stderr fallback)"
else
  red "arming line precedes/absent after the last 'no agent-scope binding'${addr:+ (addr=$addr)}"
fi
