#!/usr/bin/env bash
# s8 — contract C16 (anchor isolation) on a MULTIPLEXED host.
#
# The obligation (§9.2 I2 / §9.3): no delivery may cross anchors. When the session recorded for this
# mail/thread belongs to ANOTHER anchor, E1/E2 must be abandoned, the mail re-ranked INSIDE the
# current anchor, and the abandonment recorded (`anchor-moved`, with the abandoned edge and the
# foreign anchor) — a silent re-rank is indistinguishable from "there never was a direct reply".
#
# hermes expresses an anchor by the PROFILE (one profile = one address = one SSE, and one gateway
# multiplexes every profile). So the scenario has two steps, judged in this order:
#   ① MULTIPLEX — two profiles, each owning a different address, one gateway: both must be delivered.
#      Without this the move cannot be observed at all (nothing could ever arrive).
#   ② THE MOVE — the address unbinds from profile A and binds in profile B: the gateway must carry
#      its stream to B, the mail must be acked there, and `anchor-moved` must be recorded.
# Both steps are driven ONLY with the product's own commands (profile create / hermes -p … / bind).
set -uo pipefail

_dir="${1:-}"
[ -n "$_dir" ] || { echo "usage: s8_anchor_isolation.sh <journey-dir>"; return 2 2>/dev/null || exit 2; }
_f="$_dir/s8_anchor.json"
CASE="S8 anchor isolation"

# C16 needs a SECOND ANCHOR. A host declares that dimension with HOST_ANCHOR_EDGES (hermes: `profile`);
# without it and without session allocation there is nothing to cross (pi: session identity is the
# CLI's, one anchor only).
if [ "${HOST_CAN_ALLOCATE_SESSION:-1}" = "0" ] && [ -z "${HOST_ANCHOR_EDGES:-}" ]; then
  na_scope "S8 anchor isolation — no second anchor: the host does not allocate sessions and has no other anchor dimension (contract §11 创建/§16 C16 证明范围)"
  return 0 2>/dev/null || exit 0
fi

if [ ! -f "$_f" ]; then
  gap "S8 anchor isolation — no s8_anchor.json: host hook 'host_s8_anchor_isolation' not implemented, C16 unproven"
  return 0 2>/dev/null || exit 0
fi

# Pipe-delimited: a space-separated line collapses EMPTY fields and then the "used" comparison
# silently compares the wrong pair (s7 hit exactly this).
IFS='|' read -r _mode _created _bound2 _ma _mb _mult _rw _ok _moved _edge _from _err < <(python3 - "$_f" <<'PYJ'
import json, sys
d = json.load(open(sys.argv[1]))
# Two shapes, one obligation: the shared driver (dsh/openclaw/deerflow) rewrites a thread pointer and
# reports acked/moved/edge/from/rewritten; a multiplexed host (hermes) first proves the multiplex path
# and then the move. `multiplex_ok` is the discriminator.
mode = "multiplex" if "multiplex_ok" in d else "driver"
vals = [mode,
        "1" if d.get("profile_created") else "0",
        "1" if d.get("profile_bound") else "0",
        "1" if d.get("multiplex_a_delivered") else "0",
        "1" if d.get("multiplex_b_delivered") else "0",
        "1" if d.get("multiplex_ok") else "0",
        str(d.get("rewritten", 0)),
        "1" if d.get("acked") else "0",
        "1" if d.get("moved") else "0",
        d.get("edge") or "-",
        d.get("moved_from") or "-",
        (d.get("error") or "-")]
print("|".join(str(v).replace("|", "/").replace("\n", " ") for v in vals))
PYJ
) || { gap "S8 anchor isolation — s8_anchor.json unparsable"; return 0 2>/dev/null || exit 0; }

# ── driver shape: the shared s8_drive.py already produced the evidence (dsh / openclaw / deerflow) ──
if [ "$_mode" = "driver" ]; then
  # rewritten counts the thread pointers the fixture pointed at a foreign anchor: 0 ⇒ the scenario was
  # never set up (GAP), never a pass.
  if [ "$_rw" = "0" ] || [ "$_rw" = "None" ]; then
    gap "S8 anchor isolation — no thread pointer was pointed at a foreign anchor (${_err}); the scenario was never set up, C16 unproven"
    return 0 2>/dev/null || exit 0
  fi
  [ "$_ok" = "1" ] && pass "S8 anchor isolation — the reply was acked after re-ranking (not left pending)" \
    || red "S8 anchor isolation — the reply was NOT accepted; C16 wants a re-rank, not an endless pending ($_err)"
  if [ "$_moved" = "1" ]; then
    pass "S8 anchor isolation — the abandonment is recorded as 'anchor-moved' (edge=${_edge}, from=${_from})"
  else
    red "S8 anchor isolation — no 'anchor-moved' marker on the dispatch line: a silent re-rank is unobservable to ops"
  fi
  [ "$_edge" = "thread" ] \
    && pass "S8 anchor isolation — the marker names which edge was abandoned (thread)" \
    || red "S8 anchor isolation — marker does not name the abandoned edge (edge='${_edge:-}')"
  if [ "$_from" != "-" ] && [ -n "$_from" ]; then
    pass "S8 anchor isolation — the marker names the foreign anchor (from=${_from})"
  else
    red "S8 anchor isolation — the marker does not name the foreign anchor"
  fi
  return 0 2>/dev/null || exit 0
fi

# ── multiplex shape (one gateway, several profiles): prove the multiplex path, then the move ────────
# ① The fixture must have driven the product's own commands; if it could not, that is a GAP.
if [ "$_created" = "0" ] || [ "$_bound2" = "0" ]; then
  gap "S8 anchor isolation — the fixture could not create/bind the second profile (${_err}): C16 not exercised"
  return 0 2>/dev/null || exit 0
fi

# ② One gateway ⇒ every profile's address must be delivered. This is the multiplex path itself.
if [ "$_mult" = "0" ]; then
  if [ "$_ma" = "0" ] && [ "$_mb" = "0" ]; then
    red "S8 anchor isolation — one gateway delivered for NEITHER profile (no inbound for either address): the multiplexed inbound path is broken"
  elif [ "$_ma" = "1" ]; then
    red "S8 anchor isolation — one gateway delivered for profile A but NOT for profile B with its own binding: multiplex does not reach the second profile"
  else
    red "S8 anchor isolation — one gateway delivered for profile B but NOT for profile A: multiplex lost the default profile"
  fi
  return 0 2>/dev/null || exit 0
fi
pass "S8 anchor isolation — one gateway multiplexes both profiles (each delivered mail for its own address)"

# ③ The move itself: only judged when the fixture re-bound the address in profile B.
if [ "$_rw" = "0" ]; then
  gap "S8 anchor isolation — the address was not re-bound in the second profile (${_err}); the move was never set up"
  return 0 2>/dev/null || exit 0
fi

if [ "$_ok" != "1" ]; then
  red "S8 anchor isolation — the reply was never delivered after the address moved to the other profile: the stream did not follow the move (C16 wants a re-rank in the new anchor, not a permanent pending)"
  return 0 2>/dev/null || exit 0
fi
pass "S8 anchor isolation — the reply was delivered in the profile the address now lives in"

if [ "$_moved" = "1" ]; then
  pass "S8 anchor isolation — the abandonment is recorded as 'anchor-moved' (edge=${_edge}, from=${_from})"
else
  red "S8 anchor isolation — no 'anchor-moved' marker in the product log: a silent re-rank is unobservable to ops"
fi

if [ "$_edge" = "thread" ]; then
  pass "S8 anchor isolation — the marker names which edge was abandoned (thread)"
else
  red "S8 anchor isolation — the marker does not name the abandoned edge (edge='${_edge:-}')"
fi

if [ "$_from" != "-" ] && [ -n "$_from" ]; then
  pass "S8 anchor isolation — the marker names the foreign anchor (from=${_from})"
else
  red "S8 anchor isolation — the marker does not name the foreign anchor"
fi
