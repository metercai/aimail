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

IFS='|' read -r _second_status _second_body _still_ok < <(python3 - "$_f" <<'PYJ'
import json, sys
d = json.load(open(sys.argv[1]))
second = d.get("second") or {}
def one(v):
    return "-" if v is None else str(v).replace("|", "/").replace("\n", " ")[:120]
print("|".join([
    one(second.get("status")),
    one(second.get("body") or second.get("error") or ""),
    one(d.get("first_still_ok")),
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
    red "second client was ACCEPTED on the same slot (200) — two pullers on one AgentSystemId would split the stream and lose mail (C15 violated)"
    ;;
  *)
    red "second client got HTTP $_second_status instead of 409 — the single-slot lock did not engage ($_second_body)"
    ;;
esac

case "$_still_ok" in
  1) pass "the first client kept receiving and acking a mail after the refused attempt (C15: 第一个不受影响)" ;;
  0)
    # Only a real refusal makes "the holder stopped delivering" a product verdict. If the probe never
    # reached the gateway, nothing was refused and this half says nothing (audit rule 3).
    if [ "$_second_status" = "409" ]; then
      red "the first client stopped delivering after a second client was refused the slot — the refusal broke the holder (C15 violated)"
    else
      gap "S9 single slot — the first client did not ack after the attempt, but no refusal was observed either (probe status ${_second_status}); unattributable"
    fi
    ;;
  *) gap "S9 single slot — the probe did not record whether the first client still worked, C15 后半条 unproven" ;;
esac

return 0 2>/dev/null || exit 0
