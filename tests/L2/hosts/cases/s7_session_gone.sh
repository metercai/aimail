#!/usr/bin/env bash
# s7 — contract C17 host side: the session-gone downgrade (§9.3).
#
# Rule: when E1/E2 resolve to a session that no longer exists (deleted by the user / archived), the
# host MUST NOT leave the mail pending forever. It re-attaches the thread pointer to a NEW session in
# the same anchor, delivers, acks, and records the downgrade as `session-gone`.
#
# Evidence file (host hook `host_s7_session_gone`, optional):
#   /out/s7_gone.json = { "acked": true, "deleted": "<key>", "used": "<key>",
#                         "reason": "…session-gone…", "root_ok": true }
#   * acked    — the reply was accepted after the downgrade (not left pending)
#   * deleted  — the session key that was removed
#   * used     — the session key the reply actually landed in
#   * reason   — the recorded reason; MUST name session-gone so ops can see the redirect
#   * root_ok  — the thread root survived the re-attach (E2 lineage preserved)
#
# A host without the hook reports GAP: the obligation is tracked in GATE.md and never silently green.
set -uo pipefail

_dir="${1:-}"
[ -n "$_dir" ] || { echo "usage: s7_session_gone.sh <journey-dir>"; return 2 2>/dev/null || exit 2; }
_f="$_dir/s7_gone.json"
CASE="S7 session-gone"   # never inherit the previous label

# Contract §16 C17 scopes the *proof* to hosts that can tell whether a session still exists
# (附 E `投递确认: probe`). An `admission-only` host's dispatch surface only says "accepted", so it
# can never report "the target was gone": C17 is N/A there, not a failure. The host adapter declares
# its capability; anything unknown is a fixture GAP (never a silent pass).
# Split the obligation in two, because only one half depends on the host's capability:
#
#   host-INDEPENDENT (judged on every host, always): the reply was acked; the downgrade is
#     recorded as `session-gone`; the thread root survived. All three come from the SDK ledger /
#     thread record, which every SDK writes regardless of host.
#   host-DEPENDENT (scoped): *which* session took the mail (`used`). That needs a probe.
#
# It used to be all-or-nothing: an `unconfirmed` host with a signed risk acceptance skipped the
# whole stage, including the three facts that do not need the host at all. That is how a measured
# "acked and possibly dropped" hides an unacked queue (2026-11-30 audit).
case "${HOST_DELIVERY_CONFIRMATION:-probe}" in
  no-session-model) _identity=na ;;
  probe|"")         _identity=judge ;;
  unconfirmed)
    if [ -n "${HOST_RISK_ACCEPTED:-}" ]; then _identity=risk; else _identity=judge; fi ;;
  *)
    gap "S7 session-gone — unknown HOST_DELIVERY_CONFIRMATION='${HOST_DELIVERY_CONFIRMATION}' (expected probe|unconfirmed|no-session-model)"
    return 0 2>/dev/null || exit 0
    ;;
esac

if [ ! -f "$_f" ]; then
  gap "S7 session-gone — no s7_gone.json: host hook 'host_s7_session_gone' not implemented, C17 unproven"
  return 0 2>/dev/null || exit 0
fi

# Pipe-delimited on purpose: a space-separated line collapses EMPTY fields, so `used: ""` silently
# shifted into the next variable and the "used a new session" check compared the wrong pair. That is
# exactly the parsing pitfall GATE.md warns about; here it was hiding a dropped mail.
IFS='|' read -r _gok _gdel _guse _greason _groot < <(python3 - "$_f" <<'PYJ'
import json,sys
d=json.load(open(sys.argv[1]))
def obs(key, truthy):
    # A field the fixture did not observe must be null. `null` ⇒ GAP (we did not look);
    # false ⇒ RED (we looked and it was wrong). Fabricating a default is how a non-observation
    # becomes a verdict — audit D7.
    if d.get(key) is None:
        return "-"
    return "1" if truthy(d.get(key)) else "0"
vals=["1" if d.get("acked") else "0", d.get("deleted") or "-", d.get("used") or "-",
      "-" if d.get("reason") is None else d.get("reason"),
      obs("root_ok", bool)]
print("|".join(str(v).replace("|", "/").replace("\n", " ") for v in vals))
PYJ
) || { gap "S7 session-gone — s7_gone.json unparsable"; return 0 2>/dev/null || exit 0; }

[ "$_gok" = "1" ] && pass "S7 session-gone — reply was acked (not left pending)" \
                   || red "S7 session-gone — reply was NOT accepted after the downgrade; C17 wants a redirect, not an endless pending"
case "$_greason" in
  -) gap "S7 session-gone — the product recorded no dispatch reason (null); C17's 'recorded as session-gone' is unproven here" ;;
  session-gone) pass "S7 session-gone — the downgrade is recorded as 'session-gone'" ;;
  thread-session|new-session)
    # A delivery that did NOT redirect, honestly recorded. On a host whose session id is derived
    # from the root there is nothing to redirect, so the record obligation is out of scope
    # (contract §16 C17 适用范围); on a host that can redirect this is a red — it should have
    # recorded `session-gone` and did not.
    if [ "${HOST_SESSION_MODEL:-allocatable}" = "deterministic-thread" ]; then
      na_scope "S7 session-gone — 'record the downgrade as session-gone': no redirect exists on this host (session id derives from the root); it recorded '$_greason' honestly"
    else
      red "S7 session-gone — the product recorded '$_greason' after the session was deleted; C17 wants the downgrade named session-gone so ops can see it"
    fi
    ;;
  *) red "S7 session-gone — downgrade reason '$_greason' does not name session-gone; the redirect is unobservable to ops" ;;
esac
if [ "$_groot" = "-" ]; then
  gap "S7 session-gone — thread-root comparison was not performed by this fixture (root_ok=null); E2 lineage unproven (audit D7: it used to alias the identity check)"
elif [ "$_groot" = "1" ]; then
  pass "S7 session-gone — the thread root survived the re-attach"
else
  red "S7 session-gone — thread root changed on re-attach; E2 lineage lost"
fi

# An EMPTY `used` must not pass: the first version of this check compared "" against the deleted key,
# found them different, and reported "used a new session" while nothing had been written at all — a
# false green on the one assertion that detects message loss.
#
# This is the host-DEPENDENT half: it needs to know which session took the mail.
if [ "$_identity" = "na" ]; then
  na_scope "S7 session-gone — which session took the reply (contract §16 C17 allocation half): host has no allocatable session model"
elif [ "$_identity" = "risk" ]; then
  risk_accepted "S7 session-gone — signed: ${HOST_RISK_ACCEPTED}; the session that took the reply is not observable on this host (measured used='${_guse}'); the acked/reason/root assertions above ARE judged"
elif [ "${HOST_SESSION_MODEL:-allocatable}" = "deterministic-thread" ]; then
  # This host derives the session/thread id FROM the thread root (deerflow: sha of
  # system+address+root; hermes: agent:<id>:aimail:dm:<hash>). Deleting the thread and re-attaching
  # therefore recreates the SAME id — "a different id" is not an observable here, and asserting it
  # would fail by construction. What is observable: the mail was written somewhere (non-empty used)
  # and the id is the root's id, i.e. lineage preserved.
  if [ -n "$_guse" ] && [ "$_guse" != "-" ]; then
    pass "S7 session-gone — reply re-attached to the root-derived id ($_guse), lineage preserved by construction"
  else
    red "S7 session-gone — no thread received the reply (used=''); the mail was acked and dropped"
  fi
elif [ -n "$_guse" ] && [ "$_guse" != "-" ] && [ "$_guse" != "$_gdel" ]; then
  pass "S7 session-gone — delivery used a new session ($_gdel -> $_guse)"
elif [ -z "$_guse" ] || [ "$_guse" = "-" ]; then
  red "S7 session-gone — no session received the reply (used=''); the mail was acked and dropped"
else
  red "S7 session-gone — delivery reused the deleted session key ($_guse); C17 redirect not performed"
fi

return 0 2>/dev/null || exit 0
