#!/usr/bin/env bash
# S11 — a genuinely new address is activated/bound and used with DID-only authentication.
#
# User decision (Q22/Q23): agent/user-side HMAC is retired; the management-plane API-key HMAC stays
# as independent management auth. So this stage asserts:
#   * the new address is different from the host's bound address and the activation/bind wrote DID
#     material (did_mail/key_agreement_public_key/did_anchor_id) with NO agent API key;
#   * a request from that new address authenticates with the DID headers and returns 200;
#   * a gateway-level direct check shows no agent API key row for the new address and the fresh
#     install's HMAC policy rejects agent-scope HMAC (management auth is untouched).
set -uo pipefail
CASE="S11 new-address DID auth"
out="$1"
f="$out/s11.json"
if [ ! -f "$f" ]; then
  gap "s11 evidence missing — the host hook did not run (no s11.json)"
  return 0
fi
python3 - "$f" "$out/binding.json" <<'PY' >"$out/s11.assert" 2>&1
import json, sys

try:
    d = json.load(open(sys.argv[1], encoding="utf-8"))
except Exception as e:
    print("GAP\ts11.json unreadable: %s" % e)
    raise SystemExit(0)
if d.get("error"):
    print("GAP\ts11 host hook error: %s" % d["error"])
    raise SystemExit(0)

new_addr = str(d.get("new_address") or "").strip().lower()
host_addr = ""
try:
    host_addr = str(json.load(open(sys.argv[2], encoding="utf-8")).get("email") or "").strip().lower()
except Exception:
    pass
if new_addr and host_addr and new_addr != host_addr:
    print("OK\ts11 uses a genuinely new address (%s != host %s)" % (new_addr, host_addr))
elif new_addr:
    print("FAIL\ts11 address is not demonstrably new (new=%r host=%r)" % (new_addr, host_addr))
else:
    print("GAP\tthe harness did not record a new s11 address")

bind = d.get("bind") or {}
bresult = bind.get("result") or {}
if bresult.get("success") is True or (bresult and bresult.get("reason") not in ("", None) and bresult.get("success") is not False):
    if bresult.get("success") is False:
        print("FAIL\tnew address activation/bind failed: %s" % str(bresult.get("error") or bresult.get("reason"))[:200])
    else:
        print("OK\tnew address activation/bind accepted by the gateway")
else:
    if bresult:
        print("FAIL\tnew address activation/bind did not succeed: %s" % str(bresult.get("error") or bresult)[:200])
    else:
        print("GAP\tthe bind driver produced no product result: %s" % str(bind.get("stderr") or "")[:200])

b = d.get("binding") or {}
if b.get("email", "").lower() == new_addr and new_addr:
    print("OK\tthe new address has a local binding")
else:
    print("FAIL\tthe new address has no local binding (binding email=%r)" % b.get("email"))

for field in ("did_mail", "key_agreement_public_key"):
    value = str(b.get(field) or "")
    valid = value.startswith("did:key:") if field == "did_mail" else bool(value)
    if valid:
        print("OK\tnew binding carries %s (%s)" % (field, value[:24] + "…"))
    else:
        print("FAIL\tnew binding has no %s (%r)" % (field, value))
if b.get("did_anchor_id"):
    print("OK\tnew binding carries did_anchor_id")
else:
    print("FAIL\tnew binding has no did_anchor_id")
if b.get("has_api_key"):
    print("FAIL\tnew binding carries an agent api_key — agent HMAC must be retired")
else:
    print("OK\tnew binding carries NO agent api_key")

did = (d.get("did_request") or {}).get("json") or {}
# TS: {ok,status,body,headers}; PY: {ok,result:{status,...},headers}
if "status" in did and "body" in did:
    status = did.get("status")
    body = did.get("body")
elif isinstance(did.get("result"), dict):
    status = did["result"].get("status")
    body = did["result"]
else:
    status = None
    body = {}
if status == 200:
    print("OK\tthe new address's DID-signed request returned HTTP 200")
elif status is not None:
    print("FAIL\tthe new address's DID-signed request returned HTTP %s" % status)
else:
    print("GAP\tthe direct DID request produced no HTTP result: %s" % str((d.get("did_request") or {}).get("stderr") or did)[:200])

if isinstance(body, dict) and str(body.get("email") or "").lower() == new_addr:
    print("OK\tthe gateway identified the DID request as the new address")
else:
    print("FAIL\tthe whoami answer did not identify the new address (email=%r)" % (body.get("email") if isinstance(body, dict) else None))
if isinstance(body, dict) and str(body.get("key_prefix") or "") == "did":
    print("OK\tthe request was authenticated by a DID (key_prefix=did)")
elif isinstance(body, dict):
    print("FAIL\tthe request was not DID-authenticated (key_prefix=%r)" % body.get("key_prefix"))

headers = did.get("headers") or {}
if str(headers.get("X-Aimail-Did") or headers.get("x-aimail-did") or "").startswith("did:key:"):
    print("OK\tthe request carried X-Aimail-Did")
else:
    print("FAIL\tthe request carried no X-Aimail-Did header")
if headers.get("X-Aimail-Signature") or headers.get("x-aimail-signature"):
    print("OK\tthe request carried X-Aimail-Signature")
else:
    print("FAIL\tthe request carried no X-Aimail-Signature header")
if not (headers.get("X-Api-Signature") or headers.get("x-api-signature")):
    print("OK\tthe request carried NO agent HMAC header (X-Api-Signature absent)")
else:
    print("FAIL\tthe request carried an agent HMAC header (X-Api-Signature)")

health = d.get("health") or {}
if health.get("hmac_policy") == "reject-agent":
    print("OK\tgateway health reports hmac_policy=reject-agent (agent HMAC retired; management HMAC separate)")
elif health.get("hmac_policy"):
    print("FAIL\tgateway health reports hmac_policy=%r, expected reject-agent" % health.get("hmac_policy"))
else:
    print("GAP\tgateway health was unavailable: %s" % str(health.get("error") or "")[:160])

db = d.get("gateway_db") or {}
if not db.get("available"):
    print("GAP\tgateway DB snapshot was not readable for the no-agent-key check")
elif db.get("api_key_row_count_for_address", 0) == 0:
    print("OK\tno agent API-key row exists for the new address (no agent HMAC material)")
else:
    print("FAIL\tgateway DB has an agent API-key row for the new address: %r" % db.get("api_key_rows_for_address"))
PY
while IFS=$'\t' read -r st msg; do
  case "$st" in
    OK) pass "$msg" ;;
    FAIL) red "$msg" ;;
    GAP) gap "$msg" ;;
  esac
done <"$out/s11.assert"
return 0
