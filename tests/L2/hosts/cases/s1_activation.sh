#!/usr/bin/env bash
# S1 — activation artefacts (the journey already ran; this case only asserts).
set -uo pipefail
CASE="S1 activation"
out="$1"

# Attribution BEFORE verdict: a journey that died on the model endpoint (or timed out) never had a
# chance to bind. "no binding" then says nothing about the product — it is the fixture's environment.
# Measured 2026-12-01: with three hosts sharing one gateway, openclaw's turn got
# `URLError [Errno 111] Connection refused` and the gate reported it as a product red.
_env_failure=""
if [ -s "$out/rc" ]; then
  _env_failure="$(grep -aEim1 'turn error|Connection refused|ECONNREFUSED|URLError|timed out|timeout|rate.?limit|429' "$out/rc" || true)"
fi
# `rc` carries one specific later block's output (openclaw: the S9 hook probe), so it is empty when
# S1 is judged and the environment check below used to look at nothing. The turn log always exists.
if [ -z "$_env_failure" ] && [ -s "$out/turns.log" ]; then
  _env_failure="$(grep -aEim1 'turn error|Connection refused|ECONNREFUSED|URLError|timed out|rate.?limit|429' "$out/turns.log" || true)"
fi
if [ -n "$_env_failure" ]; then
  gap "journey failed before any binding could be written — environment/model endpoint: $(printf '%s' "$_env_failure" | cut -c1-160)"
  return 0
fi
if [ ! -f "$out/binding.json" ]; then
  red "no binding written and the journey reported no environment error (see $out/rc)"
  return 0
fi
pass "binding written"

python3 - "$out/binding.json" <<'PY' >"$out/binding.assert" 2>&1
import json, sys
d = json.load(open(sys.argv[1]))
sid = str(d.get("system_id", ""))
import os
m3 = os.environ.get("L2_M3") == "1"
checks = {
    "system_id_is_gateway": sid.startswith("system-") or sid.startswith("system_"),
    # Strict since 2026-11-23: the binding MUST carry the AgentSystemId the host derived
    # (agent-system-id.ts -> `asid_<32 hex>`). The earlier "or empty is fine" form let a
    # missing field read as PASS — the dev's own finding. Do not relax it back.
    "agent_system_id": str(d.get("agent_system_id", "")).startswith("asid_"),
    "workspace_path": bool(d.get("workspace_path") or d.get("workspace_id")),
    "no_webhook": not d.get("webhook_url"),
    # Contract §7.1: `email`/`domain` are MUST, so they are judged; `expires_at` is SHOULD, so it is
    # reported as NOTE (visible when the gateway/activation drops it) but never turns the stage red.
    "email": bool(d.get("email")),
    "domain": bool(d.get("domain")) and "@" in str(d.get("email", "")),
}
if m3:
    checks.update({
        "did_mail": str(d.get("did_mail", "")).startswith("did:key:"),
        "did_api": str(d.get("did_api", "")).startswith("did:key:"),
        "did_anchor_id": bool(d.get("did_anchor_id")),
        "no_agent_api_key": not d.get("api_key"),
    })
else:
    checks["has_key"] = bool(d.get("api_key"))
print(("NOTE expires_at " + ("present" if d.get("expires_at") else "absent (SHOULD, §7.1)")))
for k, v in checks.items():
    print(("OK " if v else "FAIL ") + k)
PY
while read -r st name extra; do
  case "$st" in
    OK)  pass "$name" ;;
    FAIL) red "$name" ;;
    # SHOULD-level observation: printed, never counted. Counting it as PASS inflated the green total
    # with a field nobody asserted (2026-11-30 audit).
    NOTE) note "$name $extra" ;;
    *) : ;;
  esac
done <"$out/binding.assert"

mode="$(cat "$out/mode" 2>/dev/null || echo '?')"
[ "$mode" = "600" ] && pass "binding mode 0600 (in-host)" || red "binding mode $mode (in-host)"

rows="$(cat "$out/mail_rows" 2>/dev/null || echo '')"
# A missing file is not "nothing to assert", and it is not a product verdict either — the composed
# profile is a dsh concept (`HOST_COMPOSED_PROFILE=1`). Hosts without it: obligation absent (N/A).
# dsh without the file: the fixture failed to read the tree (GAP). Neither may read as green.
if [ "${HOST_COMPOSED_PROFILE:-0}" != "1" ]; then
  na_scope "composed-profile tool-mail rows: this host has no composed profile (dsh-only concept)"
elif [ -z "$rows" ]; then
  gap "composed-profile tool-mail rows were never captured (no $out/mail_rows) — 'the plugin loaded' is unproven"
elif [ "$rows" -ge 1 ] 2>/dev/null; then
  pass "composed profile carries tool-mail (rows=$rows)"
else
  red "no tool-mail row in composed profile (rows=$rows) — the plugin did not load"
fi
