#!/usr/bin/env bash
# S4 — second address in the same canonical workspace.
#
# H-09 (owner 2026-12-19): one workspace holds at most one active mailbox binding. The
# fixture's second address (S4_ADDR/S4_CODE) uses the first binding's workspace, so every
# host — single-address or multi-address — must refuse it with a typed failure envelope and
# leave the one-time code unconsumed. A multi-address host can still hold two addresses in
# different workspaces; that shape is not this fixture.
#
# Contract mapping:
#   * C1  — the second address is refused, no second binding is written, code not consumed.
#   * C18 — the refusal is a typed failure envelope; when it names a layer, that layer is read.
#   * M is not "has two bindings": §11.2 requires anchors + isolation + wake; the wake half is
#     exercised by `s6` (a reply must land back in its own session) and H-09 by the L0 guards.
set -uo pipefail
CASE="S4 multi-address"
out="$1"; host="${2:-}"
state="$(cat "$out/journey_state" 2>/dev/null || echo '')"

if [ -z "$state" ]; then
  gap "journey state missing (see $out/rc)"
  return 0
fi
maxb="$(sed -n 's/.*max_bindings=\([0-9]*\).*/\1/p' <<<"$state")"

# C1 is not merely "the first binding survived": the host must REFUSE the second address in a
# typed way (so the one-time code is demonstrably not consumed). A run where the second bind
# was never attempted cannot prove C1.
if [ "${maxb:-0}" -gt 1 ]; then
  red "second binding written in the same workspace on $host (max=$maxb) — H-09/C1 violated"
  return 0
fi

# Owner ruling 2026-12-01 (§4.7 of the audit): a refusal must be a FAILURE envelope. Reading
# `failed=wake` out of the whole log accepted a result that said `success: true` — the model would
# then tell the user "you are bound to two addresses" while no second binding existed. So the
# evidence is the envelope OBJECT for this attempt, not a word anywhere in the log.
_envelope="$(python3 - "$out" <<'PY4'
import glob, json, re, sys
out = sys.argv[1]
found = []
for path in sorted(glob.glob(out + "/**/*.log", recursive=True)):
    try:
        text = open(path, encoding="utf-8", errors="replace").read()
    except Exception:
        continue
    for chunk in re.findall(r"\{[^{}]{0,4000}\}", text):
        try:
            d = json.loads(chunk)
        except Exception:
            continue
        if not isinstance(d, dict):
            continue
        blob = json.dumps(d).lower()
        if (
            d.get("reason") in ("second-address", "workspace-in-use")
            or d.get("error_code") in (
                "SINGLE_ADDRESS_HOST",
                "WORKSPACE_IN_USE",
                "WORKSPACE_UNVERIFIABLE",
                "workspace_in_use",
                "workspace_unverifiable",
            )
            or d.get("code") in ("workspace_in_use", "workspace_unverifiable")
            or "single-address" in blob
            or "only supports one address" in blob
            or "one workspace holds one mailbox" in blob
            or "workspace already holds" in blob
            or "already holds active mailbox" in blob
        ):
            failed = d.get("failed")
            if isinstance(failed, list):
                failed = failed[0] if failed else None
            found.append({
                "success": d.get("success"),
                "failed": failed,
                "error": str(d.get("error") or d.get("hint") or "")[:80],
                "path": path.rsplit("/", 1)[-1],
            })
print(json.dumps(found))
PY4
)"
_verdict="$(python3 - "$_envelope" <<'PY5'
import json, sys
try:
    found = json.loads(sys.argv[1])
except Exception:
    print("none")
    raise SystemExit(0)
if not found:
    print("none")
elif any(f.get("success") is True for f in found):
    # A refusal reported as success: the strongest possible false signal for a model.
    print("reported-success")
elif all(f.get("success") is False for f in found):
    layers = [str(f.get("failed") or "") for f in found]
    print("typed-with-layer" if any(layers) else "typed-no-layer")
else:
    print("none")
PY5
)"
case "$_verdict" in
  typed-with-layer)
    pass "second address refused in the same workspace with a typed failure envelope naming the layer — code not consumed ($host)" ;;
  typed-no-layer)
    pass "second address refused in the same workspace with a typed failure envelope (C1/H-09); the C18 layer was not named in it ($host)" ;;
  reported-success)
    red "the second-address refusal was reported as SUCCESS — a model would tell the user the bind worked while no second binding exists (C1/C18 violated) ($host)" ;;
  none)
    if grep -qaiE "SINGLE_ADDRESS_HOST|WORKSPACE_IN_USE|workspace-in-use|second-address|one workspace holds one mailbox|only supports one address|already bound" "$out"/*.log 2>/dev/null; then
      # Prose only: a paraphrase proves the model mentioned a refusal, not that the SDK produced one.
      gap "second address appears refused in prose but no typed failure envelope was captured — C1/H-09 unproven, fixture cannot see the structured answer ($host)"
    else
      # Nothing at all: no typed envelope, no prose. The *violation* (a second binding written) is
      # already RED above; what is left is "we could not see the answer", which per the audit's rule
      # 3 is a fixture GAP, not a product verdict.
      gap "no evidence of the second-address answer (no typed envelope, no prose) — C1/H-09 unproven: the fixture either could not drive the second bind or could not capture its result ($host)"
    fi
    ;;
esac
return 0
