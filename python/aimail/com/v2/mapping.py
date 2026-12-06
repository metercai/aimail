"""Where an inbound delivery lands. The host owns sessions, so it supplies the attempts; this module
owns the ORDER, so every host decides the same way (mirror of `core/mapping.ts`, same vectors).

    direct reply -> original session; thread -> same session; fall back to new, then last.
A failure drives the fallback, so no separate liveness probe can disagree with the attempt.
"""
from typing import Callable, Dict, List, Optional


def decide_mapping(facts: dict, outbound: Callable[[str], str], hooks) -> dict:
    """facts: address/thread_root/parent_ids/recorded_session_id/recorded_anchor/current_anchor/
    abandoned_edge. hooks: use_session(id), can_create_session(), use_new_session(),
    use_last_session() — each attempt returns {"ok": bool, "session_id": str, "reason": str}."""
    attempts: List[str] = []
    moved = bool(facts.get("recorded_anchor")) and facts["recorded_anchor"] != facts.get("current_anchor", "")

    def done(session_id: str, reason: str) -> Dict[str, Optional[object]]:
        return {
            "ok": True,
            "session_id": session_id,
            "reason": reason,
            "abandoned_edge": facts.get("abandoned_edge", "") if reason == "anchor-moved" else "",
            "attempts": attempts,
        }

    def try_session(session_id: str, reason: str) -> Optional[dict]:
        a = hooks.use_session(session_id) or {}
        attempts.append("%s:%s:%s" % (reason, session_id, "ok" if a.get("ok") else (a.get("reason") or "failed")))
        return done(a.get("session_id") or session_id, reason) if a.get("ok") else None

    for parent in facts.get("parent_ids") or []:
        hit = outbound(parent)
        if hit:
            got = try_session(hit, "direct")
            if got:
                return got
            break
    if not moved and facts.get("recorded_session_id"):
        got = try_session(facts["recorded_session_id"], "followup")
        if got:
            return got
    elif moved:
        attempts.append(
            "anchor-moved:%s->%s:edge=%s"
            % (facts.get("recorded_anchor", ""), facts.get("current_anchor", ""), facts.get("abandoned_edge", ""))
        )
    if hooks.can_create_session():
        a = hooks.use_new_session() or {}
        attempts.append("new:%s" % ((a.get("session_id") or "") if a.get("ok") else (a.get("reason") or "failed")))
        if a.get("ok"):
            return done(a.get("session_id") or "", "anchor-moved" if moved else "new")
    else:
        attempts.append("new:unsupported")
    last = hooks.use_last_session() or {}
    attempts.append("last:%s" % ((last.get("session_id") or "") if last.get("ok") else (last.get("reason") or "failed")))
    if last.get("ok"):
        return done(last.get("session_id") or "", "last-fallback")
    return {"ok": False, "session_id": "", "reason": "no-session-reachable", "abandoned_edge": "", "attempts": attempts}
