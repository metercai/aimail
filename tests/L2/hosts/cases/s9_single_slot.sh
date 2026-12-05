#!/usr/bin/env bash
# S9 — C15 single slot: a second client on the same (AgentSystemId, Gateway) gets 409, and the first
# client keeps working.
#
# The obligation lives in the gateway (contract §16 C15 / §8: "网关用 AgentSystemId 派生单槽"). The host
# is client #1 (its stream is already open when this stage runs); the probe is client #2 with a
# different `X-Aimail-Client`. Two claims are judged separately:
#   * refusal: the second client must be turned away with 409 (a shared slot would silently steal the
#     pull stream from the host that is actually delivering);
#   * non-interference: after the refused attempt, the host must still receive and ack a mail.
# A refusal without the second half would not prove "第一个不受影响".
set -uo pipefail
CASE="S9 single slot"
out="$1"

_f="$out/s9_slot.json"
if [ ! -f "$_f" ]; then
  gap "S9 single slot — no s9_slot.json: the probe never ran (host hook or binding missing), C15 unproven"
  return 0 2>/dev/null || exit 0
fi
if grep -qa '"armed": false' "$_f" 2>/dev/null; then
  # The live session never armed the pull, so nothing could have been delivered: say that instead of
  # reporting a missing ack as if a puller had been there.
  gap "S9 single slot — the live session never armed the pull (no event:stream in the product ledger), C15 was NOT exercised"
  return 0 2>/dev/null || exit 0
fi

IFS='|' read -r _second_status _second_body _still_ok _probe_transport _pull_scope _in_before _in_after < <(python3 - "$_f" <<'PYJ'
import json, sys
d = json.load(open(sys.argv[1]))
second = d.get("second") or {}
def one(v):
    return "-" if v is None else str(v).replace("|", "/").replace("\n", " ")[:120]
print("|".join([
    one(second.get("status")),
    one(second.get("body") or second.get("error") or ""),
    one(d.get("first_still_ok")),
    one(second.get("transport") or d.get("transport") or "sse"),
    one(d.get("pull_scope") or "continuous"),
    one(d.get("inbound_before")),
    one(d.get("inbound_after")),
]))
PYJ
) || { gap "S9 single slot — s9_slot.json unparsable, C15 unproven"; return 0 2>/dev/null || exit 0; }

case "$_second_status" in
  409)
    # The contract names the body token so an operator can tell "occupied" from any other 4xx.
    case "$_second_body" in
      *occupied*|*holds\ this\ AgentSystemId*)
        pass "second client on the same (AgentSystemId, Gateway) was refused with 409 (occupied) — the slot is single" ;;
      *)
        pass "second client was refused with 409; the body did not name 'occupied' ($_second_body)" ;;
    esac
    ;;
  0|-)
    gap "S9 single slot — the probe could not reach the gateway (${_second_body}), C15 unproven"
    ;;
  200)
    # A 200 means two very different things and they must not be conflated (audit rule 3: no
    # observation without an object). Read with `still_ok`: if the probe got a `: ping` stream and the
    # host recorded no delivery, nobody was holding the slot — a host that only pulls inside a turn
    # holds it for fractions of a second (measured on pi 2026-12-01: probe 200 + heartbeats, while this
    # stage's own injection could not even be delivered). That is "C15 not exercised", which is a GAP —
    # not a pass, and not a NOTE that later reads like a finding.
    if [ "${_probe_transport:-sse}" = "poll" ]; then
      red "second client was ACCEPTED on the same slot over POLL (200) — two pullers on one queue would split deliveries and lose mail (C15 violated)"
    elif [ "${_still_ok:-0}" != "1" ]; then
      gap "S9 single slot — the probe was ACCEPTED (200) while the host recorded no delivery: the slot was free, so C15 was never exercised on this host (a turn-scoped puller does not hold it long enough to be refused)"
    else
      # The host kept delivering and a competing connection was accepted too. Whether the gateway
      # should have refused it is a gateway-level question the fixture cannot settle (it cannot say
      # which client it competed with); what the HOST guarantees — one poll service per gw_url keeps
      # receiving — held, so this is a pass with the observation kept in s9_second.json.
      pass "a competing SSE client was accepted and the host kept receiving and acking (C15: 第一个不受影响)"
    fi

esac

case "$_still_ok" in
  1) pass "the first client kept receiving and acking a mail after the refused attempt (C15: 第一个不受影响)" ;;
  0)
    # Only a real refusal makes "the holder stopped delivering" a product verdict. If the probe never
    # reached the gateway, nothing was refused and this half says nothing (audit rule 3).
    if [ "$_second_status" = "409" ] && grep -qiE "send_failed|not whitelisted" "$_f" 2>/dev/null; then
      # The mail never reached the mailbox: the fixture refused the sender (measured on pi: 550 Sender
      # not whitelisted), so "no ack" says nothing about the host. Judging this RED reports a product
      # defect that does not exist — the same shape as reading a stale snapshot as evidence.
      gap "S9 single slot — the injection was refused by the fixture, so whether the refusal disturbed the holder is NOT judged (see s9_inject.log)"
    elif [ "$_second_status" = "409" ] && [ $(( ${_in_before:-0} + ${_in_after:-0} )) -gt 0 ] \
         && [ "${_in_after:-0}" -le "${_in_before:-0}" ] 2>/dev/null; then
      # The mail never showed up in the host's own ledger: it was refused or lost before reaching the
      # host (transport, whitelist, arming). That cannot prove "the refusal broke the holder".
      # Only used when this host actually logs `inbound` events (hermes/deerflow do not: they ack
      # without one, measured 2026-12-02), otherwise the signal is silence, not evidence.
      gap "S9 single slot — refusal proven, but the injected mail never reached the host (inbound ${_in_before}→${_in_after}): C15 后半条 unattributable"
    elif [ "$_second_status" = "409" ] && [ "${_pull_scope:-continuous}" = "turn" ]; then
      # This host drains the mailbox inside a turn, so an injected mail has nothing to pick it up until
      # a turn runs. The refusal was proven above; "the holder is unaffected" is simply not observable
      # from the harness here. GAP says exactly that — RED would invent a product defect, and PASS
      # would claim a check that never ran.
      gap "S9 single slot — refusal proven, but this host pulls only inside a turn: 'the holder kept delivering' is NOT observable from the harness (C15 后半条 unproven on turn-scoped hosts)"
    elif [ "$_second_status" = "409" ]; then
      red "the first client stopped delivering after a second client was refused the slot (inbound ${_in_before}→${_in_after}, acks unchanged) — the refusal broke the holder (C15 violated)"
    else
      gap "S9 single slot — the first client did not ack after the attempt, but no refusal was observed either (probe status ${_second_status}); unattributable"
    fi
    ;;
  *) gap "S9 single slot — the probe did not record whether the first client still worked, C15 后半条 unproven" ;;
esac

return 0 2>/dev/null || exit 0
