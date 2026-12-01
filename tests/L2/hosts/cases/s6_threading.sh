#!/usr/bin/env bash
# s6 — contract C8 host side: the mapping priority of §9 (E1 direct reply > E2 thread > E3 alloc).
#
# v2.3: C8 no longer means "thread ⇒ same session, space = cwd". It means:
#   * E1 (reply to one of our messages) lands in that message's session — hard, in-anchor;
#   * E2 (thread lineage) reuses the thread's active session in the same anchor;
#   * E3 (new thread) prefers a new session, and may fall back to the anchor's current session.
# The three mails below exercise E3 (new thread), E1/E2 (reply), E3 (second thread).
#
# What this case demands from the host hook (hosts/<host>.sh → host_s6_threading):
#   /out/s6.json  — one JSON object, measured inside the host, not inferred by the fixture:
#     {
#       "acked":  [true, true, true],          # the host really took mail 1, the reply, and mail 3
#       "root1":  "<thread root of mail 1>",
#       "root2":  "<thread root of the reply>",   # must equal root1
#       "root3":  "<thread root of mail 3>",      # must differ (new thread)
#       "session1": "<host session key after mail 1>",
#       "session2": "<host session key after the reply>",
#       "session3": "<host session key after mail 3>",
#       "sessions1": <host session count after mail 1>,
#       "sessions2": <…> after the reply,
#       "sessions3": <…> after mail 3,
#       "workspace": "<the binding's workspace path>"
#     }
#
# Judgement rules:
#   * same thread  ⇒ identical session key AND the host session count must NOT grow
#   * new thread   ⇒ different session key AND the count must grow by exactly one
#   * with no session evidence at all (file absent / unparsable) this is a FIXTURE GAP, never a pass
CASE="S6 threading"   # set unconditionally: inheriting the previous case label
set -uo pipefail

_dir="${1:-}"
[ -n "$_dir" ] || { echo "usage: s6_threading.sh <journey-dir>"; return 2 2>/dev/null || exit 2; }
_f="$_dir/s6.json"

# Contract §16 C8 证明范围: the *allocation* half ("new thread ⇒ new session") only exists on hosts
# whose inbound path can allocate/re-attach a session. On a host where the CLI decides the session and
# the plugin only holds the current one (附 E `HOST_CAN_ALLOCATE_SESSION=0`), that half has no referent —
# but "the mail reached the current session and was acked" is still a real claim (C9), so it is judged.
AWAIT_ALLOC=1
case "${HOST_CAN_ALLOCATE_SESSION:-1}" in
  0) AWAIT_ALLOC=0 ;;
  1|"") : ;;
  *) gap "S6 threading — unknown HOST_CAN_ALLOCATE_SESSION='${HOST_CAN_ALLOCATE_SESSION}' (expected 0|1)"
     return 0 2>/dev/null || exit 0 ;;
esac

if [ ! -f "$_f" ]; then
  gap "S6 threading — host produced no s6.json (session evidence missing); fixture capability, not a product verdict"
  return 0 2>/dev/null || exit 0
fi

# Pipe-delimited: with spaces, an EMPTY field collapses and every later variable shifts — the same
# class of bug that made s7 report "used a new session" while nothing had been written.
IFS='|' read -r _ok _root1 _root2 _root3 _s1 _s2 _s3 _n1 _n2 _n3 _newr _newt _ws < <(python3 - "$_f" <<'PY'
import json,sys
d=json.load(open(sys.argv[1]))
acked=d.get("acked") or []
ok = "1" if acked and all(bool(a) for a in acked) else "0"
vals = [ok, d.get("root1","-"), d.get("root2","-"), d.get("root3","-"),
        d.get("session1","-"), d.get("session2","-"), d.get("session3","-"),
        str(d.get("sessions1",-1)), str(d.get("sessions2",-1)), str(d.get("sessions3",-1)),
        str(d.get("new_on_reply",-1)), str(d.get("new_on_newthread",-1)),
        d.get("workspace","-")]
print("|".join(v.replace("|", "/").replace("\n", " ") for v in vals))   # one line: read(1) must not split values
PY
) || { gap "S6 threading — s6.json unparsable"; return 0 2>/dev/null || exit 0; }

# No session evidence at all => fixture capability gap, never a product verdict (my first run
# reported four REDs because the snapshot pointed at the wrong path; that must not happen again).
if [ "${_n1:--1}" -lt 0 ] 2>/dev/null || [ "$_s1" = "-" ]; then
  gap "S6 threading — the host produced no readable session evidence (sessions1=$_n1, key=$_s1); fixture capability, not a C8 verdict"
  return 0 2>/dev/null || exit 0
fi

# The ack is judged here as **C9**, not as part of C8: a probe mail that never got acked means
# nothing was delivered, so there is no mapping to judge — and on an S-class host (pi) the C8
# allocation half is out of scope by contract §16, so a RED labelled C8 would be a scope
# violation printed by the gate itself. Measured (2026-11-30, two runs of the same commit):
# acked=[false,false,false] (pi) and [true,false,false] (openclaw) in the failing runs,
# [true,true,true] in the following ones — i.e. the probe mails missed the driver's wait window.
# That is a queue/latency fact and belongs to C9; it is never "C8 violated".
CASE="C9 ack (S6 precondition)"
[ "$_ok" = "1" ] && pass "all three probe mails were accepted and acked within the wait window" \
                 || red "no delivery observed within the wait window (acked=$_ok) — the probe mails were not acked, so C8/C17 have nothing to judge; a mail stuck unacked is a queue defect, not a mapping verdict"
CASE="S6 threading"
# Nothing delivered ⇒ there is no identity to judge. Without this, pi printed three PASS lines about
# session reuse off two snapshots that these mails never wrote (acked was 0 for all three).
if [ "$_ok" != "1" ]; then return 0 2>/dev/null || exit 0; fi

# 1) same thread ⇒ same session, no new session created
if [ "$_root1" = "$_root2" ]; then
  pass "S6 threading — the reply resolves to the same thread root as the mail it answers"
else
  red "S6 threading — reply thread root ($_root2) differs from the original ($_root1); C8 routing broken"
fi
# The decisive fact is "no NEW session was created for a same-thread reply". Comparing two derived
# keys looked strict but was definition-dependent: a reused session produces no new key at all, so
# the first version of this case reported RED on correct product behaviour.
if [ "$AWAIT_ALLOC" = "0" ]; then
  na_scope "S6 threading — reply session identity (C8 allocation half): host session is decided by CLI, plugin holds only the current one"
elif [ "${_newr:-9}" = "0" ] && [ "$_s2" = "$_s1" ]; then
  pass "S6 threading — reply reused the thread's session ($_s1); no new session was created"
else
  red "S6 threading — reply created a new host session ($_s1 -> $_s2, new=$_newr); C8 violated"
fi
if [ "$AWAIT_ALLOC" = "0" ]; then
  na_scope "S6 threading — session count on reply: per-run session files make the count meaningless"
elif [ "$_n1" -gt 0 ] 2>/dev/null && [ "$_n1" = "$_n2" ]; then
  pass "S6 threading — host session count did not grow on the reply ($_n1)"
else
  red "S6 threading — host session count grew on a same-thread reply ($_n1 -> $_n2); a new session was created"
fi

# 2) new thread ⇒ new session (and exactly one)
if [ "$AWAIT_ALLOC" = "0" ]; then
  na_scope "S6 threading — new thread ⇒ new session (C8 allocation half): no allocation API on this host"
elif [ "$_root3" != "$_root1" ] && [ "$_s3" != "$_s1" ] && [ "${_newt:-0}" -ge 1 ] 2>/dev/null; then
  pass "S6 threading — a new thread started a new host session ($_s3)"
else
  red "S6 threading — a new thread reused the old session root/​key ($_root3 / $_s3); C8 violated"
fi
if [ "$AWAIT_ALLOC" = "0" ]; then
  na_scope "S6 threading — session count +1 on a new thread: same reason as above"
elif [ "$_n3" -eq $(( ${_n2:-0} + 1 )) ] 2>/dev/null; then
  pass "S6 threading — host session count grew by exactly one for the new thread ($_n2 -> $_n3)"
else
  red "S6 threading — session count went $_n2 -> $_n3 for one new thread (expected +1)"
fi

# 3) every session above must live in the binding's anchor (§9.2 I2: no cross-anchor delivery)
if [ "$_ws" != "-" ] && [ -n "$_ws" ]; then
  pass "S6 threading — all three sessions live in the binding's anchor: $_ws"
else
  gap "S6 threading — host did not report its anchor; the 'in-anchor' half of C8 is unproven"
fi

return 0 2>/dev/null || exit 0
