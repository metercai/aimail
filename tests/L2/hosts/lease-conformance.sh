#!/usr/bin/env bash
# lease-conformance.sh — C15 judged per 附 C.1, on a gateway this script provisions for itself.
#
# Why a separate entry point: the four clauses that decide C15 are about *the holder's own*
# behaviour (a fallback poll must not release the slot; two polls must not both win; a frozen
# holder must lose the slot within TTL). Inside a host journey the holder is the host, whose
# client id the harness cannot present — so `cases/s9_single_slot.sh` can only judge C1.1 from
# the outside. This script takes the slot itself and checks all four.
#
# It provisions its own address (apply → activate-address-code) so it never disturbs a run that
# is using a shared gateway, and it brings the gateway down afterwards.
#
# Usage: bash tests/L2/hosts/lease-conformance.sh [--out DIR] [--ttl SECONDS] [--keep]
#   GW_HTTP_PORT / GW_SMTP_PORT   ports for the throwaway gateway (default 18580/12580)
#   SLOT_LEASE_TTL_POLL_S / SLOT_LEASE_TTL_STREAM_S   the two 附 C.1 TTLs (default 120 / 600)
#
# Output: ledger-shaped lines on stdout — `C15 lease <clause> PASS|RED|GAP — <what was observed>`.
# Exit code is always 0 (unless the arguments are wrong): the caller reads the ledger lines, and a
# checker that exited non-zero on RED would be indistinguishable from a checker that crashed.
set -uo pipefail
V2="$(cd "$(dirname "$0")" && pwd)"
cd "$V2/../../.." || exit 2
ROOT="$(pwd)"
OUT="${OUT:-/tmp/l2-lease}"; TTL="${SLOT_LEASE_TTL_STREAM_S:-600}"; KEEP=0; EXTRA=""
while [ $# -gt 0 ]; do
  case "$1" in
    --out) OUT="$2"; shift 2 ;;
    --ttl-stream) TTL="$2"; shift 2 ;;
    --keep) KEEP=1; shift ;;
    --skip-ttl) EXTRA="$EXTRA --skip-ttl"; shift ;;   # quick mode: C1.7 recorded N/A, never green
    *) echo "unknown arg $1"; exit 2 ;;
  esac
done
. "$V2/lib/gw.sh"
mkdir -p "$OUT"

GW_HTTP_PORT="${GW_HTTP_PORT:-18580}"; GW_SMTP_PORT="${GW_SMTP_PORT:-12580}"

# The ABI 2 client always activates/authenticates with HostDID and a chain-owner anchor; the
# retired agent API-key scope is gone.  This lease fixture therefore needs the real M3 fixture
# and cannot be run against a M2-only gateway (the old API-key signing path no longer exists).
if [ "${L2_M3:-0}" != "1" ]; then
  echo "GAP C15 lease C1.1 — L2_M3=1 is required for the current Host/DID protocol"
  exit 0
fi

# M3 lease probes sign with the host's DID, not an API key. The standalone lease entrypoint can
# be invoked without run-matrix's site, so build/install the dev wheel into our own site.
if [ "${L2_M3:-0}" = "1" ] && [ -z "${M3_PYTHONPATH:-}" ]; then
  . "$V2/lib/pysdk.sh"
  if ! pysdk_build "$OUT/pysdk-build" >"$OUT/pysdk-build.log" 2>&1; then
    echo "GAP C15 lease C1.1 — M3 Python SDK build failed (see $OUT/pysdk-build.log)"
    exit 0
  fi
  M3_SITE="$OUT/m3-site"; mkdir -p "$M3_SITE"
  if ! python3 -m pip install --quiet --no-deps --target "$M3_SITE" "$SDK_FILE" >"$OUT/m3-site-install.log" 2>&1; then
    echo "GAP C15 lease C1.1 — cannot install M3 probe signer (see $OUT/m3-site-install.log)"
    exit 0
  fi
  export M3_PYTHONPATH="$M3_SITE"
fi

_cleanup() {
  if [ "$KEEP" = 1 ]; then echo "── keeping gateway workdir under $OUT" >&2; return; fi
  gw_down 2>/dev/null || true
}
trap _cleanup EXIT

echo "── starting a throwaway gateway on 127.0.0.1:$GW_HTTP_PORT (smtp $GW_SMTP_PORT)"
if ! gw_up "$OUT/gw" "$GW_HTTP_PORT" "$GW_SMTP_PORT" >"$OUT/gw-up.log" 2>&1; then
  echo "C15 lease C1.1 GAP — the fixture gateway did not start (see $OUT/gw-up.log)"
  exit 0
fi
# gw_up assigns GW_URL/GW_ADMIN/GW_SID in this shell; `set -u` makes the follow-up explicit.
GW_URL="${GW_URL:-http://127.0.0.1:$GW_HTTP_PORT}"

ADDR="l2lease-$RANDOM@example.com"
APPLY="$(python3 "$V2/lib/gw.py" apply --gateway "$GW_URL" --email "$ADDR" --name "L2 lease" \
        --agentname l2lease --domain test.local --spool "$OUT/gw/mail.spool" 2>&1)"
_pick() {  # _pick <json> <key...>  — empty string when nothing matches; never guesses
  printf '%s' "$1" | python3 -c '
import json, sys
try:
    d = json.load(sys.stdin)
except Exception:
    print(""); raise SystemExit(0)
for k in sys.argv[1:]:
    v = d.get(k)
    if v:
        print(v); break
else:
    print("")' "${@:2}" 2>/dev/null
}
CODE="$(_pick "$APPLY" activation_code code)"
APPLIED_ADDR="$(_pick "$APPLY" address email)"
[ -n "$APPLIED_ADDR" ] && ADDR="$APPLIED_ADDR"
if [ -z "$CODE" ]; then
  echo "C15 lease C1.1 GAP — the fixture gateway minted no activation code ($APPLY)"
  exit 0
fi

# Fixture setup, not a product claim: activate through the same self-service chain a host uses,
# so the checker presents an agent-scope key + HostDID + anchor exactly like a host's
# request. Without that, a 403 would be read as a slot verdict.
echo "── activating $ADDR"
BINDING="$OUT/binding.json"
mkdir -p "$OUT/agent-home" "$OUT/workspace"
if ! PYTHONPATH="${M3_PYTHONPATH}${PYTHONPATH:+:$PYTHONPATH}" \
    AIMAIL_AGENT_HOME="$OUT/agent-home" \
python3 "$V2/lib/host_init.py" "$OUT/agent-home" --if-missing \
    --trust-roots-file <(printf '["%s"]' "$M3_ATTESTATION_TRUST_ROOT") \
    >"$OUT/host-init.log" 2>&1; then
  echo "C15 lease C1.1 GAP — Host initialization failed (see $OUT/host-init.log)"
  exit 0
fi
if ! AIMAIL_HOME="$OUT/home" AIMAIL_AGENT_HOME="$OUT/agent-home" \
    L2_LEASE_WORKSPACE="$OUT/workspace" \
    python3 - "$GW_URL" "$CODE" "$ADDR" "$OUT/home" "$BINDING" >"$OUT/activate.log" 2>&1 <<'PY'
import json, os, sys
site = os.environ.get("M3_PYTHONPATH")
if site:
    sys.path.insert(0, site)
else:
    sys.path.insert(0, os.path.join(os.getcwd(), "pysdk", "aimail"))
from aimail.tools.aimail_tools import _GatewayClient
from aimail.com.host_identity import get_host_identity as _get_host_identity

gw, code, addr, home, dst = sys.argv[1:6]
ident = _get_host_identity()
res = _GatewayClient(gw, "").activate_address_code_persist(
    code, addr, agent_id="l2lease", profile_dir=home,
    host_did=ident["host_did"], host_id=ident["host_id"],
    workspace_path=os.environ["L2_LEASE_WORKSPACE"])
if not res.get("success"):
    print(json.dumps(res, ensure_ascii=False))
    raise SystemExit(1)
cfg = json.load(open(res["config_path"], encoding="utf-8"))
json.dump(cfg, open(dst, "w", encoding="utf-8"), indent=2)
print(json.dumps({"activated": addr, "config_path": res["config_path"]}, ensure_ascii=False))
PY
then
  echo "C15 lease C1.1 GAP — activation failed (see $OUT/activate.log)"
  exit 0
fi

# Accept mail from the fixture sender. Without this the gateway drops the injection and A2c would
# report "delivery lost" for a fixture reason — a GAP read as a product defect.
python3 "$V2/lib/gw.py" wl --gateway "$GW_URL" --key "${GW_ADMIN:-}" --identity "${GW_SID:-}" \
  --system "${GW_SID:-}" --addr "$ADDR" --sender ext-sender@example.com \
  >"$OUT/whitelist.log" 2>&1 || echo "── WARNING: whitelist entry failed (see $OUT/whitelist.log)" >&2

echo "── lease conformance: poll TTL ${SLOT_LEASE_TTL_POLL_S:-120}s, stream TTL ${TTL}s"
if ! AIMAIL_HOME="$OUT/home" AIMAIL_AGENT_HOME="$OUT/agent-home" python3 "$V2/lib/lease_conformance.py" --binding "$BINDING" --smtp "$((GW_SMTP_PORT + 1))" \
      --ttl-poll "${SLOT_LEASE_TTL_POLL_S:-120}" --ttl-stream "$TTL" --epsilon 30 \
      --out "$OUT/lease.json" $EXTRA >"$OUT/lease.log" 2>&1; then
  echo "GAP C15 lease C1.1 — the checker crashed (see $OUT/lease.log)"
  exit 0
fi
python3 - "$OUT/lease.json" <<'PY'
import json, sys
d = json.load(open(sys.argv[1], encoding="utf-8"))
order = {"RED": 0, "GAP": 1, "N/A": 2, "PASS": 3}    # worst first: a red must not scroll past
for c in sorted(d["checks"], key=lambda c: order.get(c["result"], 4)):
    print("%s C15 lease %s — %s" % (c["result"], c["clause"], c["detail"]))
print("C15 lease verdict: %s (poll TTL=%ss, stream TTL=%ss)" % (d["verdict"], d["ttl_poll"], d["ttl_stream"]))
PY
exit 0
exit 0
