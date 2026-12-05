#!/usr/bin/env bash
# S4 — multi-address: multi-address hosts keep two bindings; single-address hosts refuse the second.
#
# Contract v2.3 mapping:
#   * C1  — the second address is refused before any gateway call (code not consumed).
#   * C18 — the refusal names the FIRST unmet layer of §11.2; for a host that cannot wake a
#           different session that layer is `wake` (the SDK emits `failed: "wake"`).
#   * M is not "has two bindings": §11.2 requires anchors + isolation + wake; the wake half is
#     exercised by `s6` (a reply must land back in its own session), so s4 alone never proves M.
set -uo pipefail
CASE="S4 multi-address"
out="$1"; host="${2:-}"
state="$(cat "$out/journey_state" 2>/dev/null || echo '')"

if [ -z "$state" ]; then
  gap "journey state missing (see $out/rc)"
  return 0
fi
maxb="$(sed -n 's/.*max_bindings=\([0-9]*\).*/\1/p' <<<"$state")"

# Host capability decides which branch applies. `HOST_ADDRESS_MODEL` is exported by the
# host adapter (pi/hermes = single, dsh/openclaw/deerflow = multi); the earlier hardcoded
# `host = pi` test mis-labelled any other single-address host as a multi-address one.
_model="${HOST_ADDRESS_MODEL:-}"
if [ -z "$_model" ]; then
  case "$host" in pi|hermes) _model=single ;; *) _model=multi ;; esac
fi
if [ "$_model" = "single" ]; then
  # C1 is not merely "one binding survived": the host must REFUSE the second address in a
  # typed way (so the one-time code is demonstrably not consumed). A run where the second
  # bind was never attempted cannot prove C1 — treat it as RED, because it would equally
  # hide a host that silently shadows the first address.
  if [ "${maxb:-0}" -gt 1 ]; then
    red "second binding written on $host (max=$maxb) — C1 violated"
  else
    # Owner ruling 2026-12-01 (§4.7 of the audit): a refusal must be a FAILURE envelope. Reading
    # `failed=wake` out of the whole log accepted a result that said `success: true` — the model would
    # then tell the user "you are bound to two addresses" while no second binding existed. So the
    # evidence is now the envelope OBJECT for this attempt, not a word anywhere in the log.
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
            d.get("reason") == "second-address"
            or d.get("error_code") == "SINGLE_ADDRESS_HOST"
            or "single-address" in blob
            or "only supports one address" in blob
        ):
            failed = d.get("failed")
            if isinstance(failed, list):
                failed = failed[0] if failed else None
            found.append({
                "success": d.get("success"),
                "failed": failed,
                "error": str(d.get("error") or "")[:80],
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
        pass "second address refused with a typed failure envelope naming the layer — code not consumed ($host)" ;;
      typed-no-layer)
        pass "second address refused with a typed failure envelope (C1); the C18 layer was not named in it ($host)" ;;
      reported-success)
        red "the second-address refusal was reported as SUCCESS — a model would tell the user the bind worked while no second binding exists (C1/C18 violated) ($host)" ;;
      none)
        if grep -qaiE "SINGLE_ADDRESS_HOST|second-address|only supports one address|already bound" "$out"/*.log 2>/dev/null; then
          # Prose only: a paraphrase proves the model mentioned a refusal, not that the SDK produced one.
          gap "second address appears refused in model-written prose but no typed failure envelope was captured — C1 unproven, fixture cannot see the structured answer ($host)"
        else
          # Nothing at all: no typed envelope, no prose. The *violation* (a second binding written) is
          # already RED above; what is left is "we could not see the answer", which per the audit's rule
          # 3 is a fixture GAP, not a product verdict. It used to be RED, which made a concurrency-induced
          # gap look like a C1 violation (measured 2026-12-01: pi's typed result appeared, then became
          # prose, then vanished across three identical runs).
          gap "no evidence of the second-address answer (no typed envelope, no prose) — C1 unproven: the fixture either could not drive the second bind or could not capture its result ($host)"
        fi
        ;;
    esac
  fi
  return 0
fi

if [ -z "${S4_ADDR:-}" ]; then
  gap "second-address stage not requested (S4_ADDR empty)"
elif [ "${maxb:-0}" -ge 2 ]; then
  pass "two bindings coexist (max=$maxb)"
else
  red "only $maxb binding(s) after the second activation"
fi

# one aggregate stream per (AgentSystemId, Gateway) covers all of its addresses,
# so the evidence is "from N binding(s)" with N>=2 (not N separate streams).
grep -qaE "from [2-9] binding|SSE reconcile: [2-9] gateway stream" "$out/host.log" 2>/dev/null \
  && pass "aggregate stream reconciled from 2+ bindings" \
  || gap "reconcile line for 2 bindings not in the log tail"
