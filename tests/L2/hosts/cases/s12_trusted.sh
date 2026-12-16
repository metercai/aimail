#!/usr/bin/env bash
# S12 — gateway DID mode / recipient_binding inbound result vs the SDK's own verdict.
#
# One same-content signed plain mail is sent in each configured gateway mode
# (transparent/verified/trusted; recipient_binding off/signal/strict). This stage judges the
# configured mode's result:
#   * transparent: no gateway DID-Auth-Results claim may be delivered; the SDK still selfchecks;
#   * verified:   gateway says address=verified, integrity=delegated; SDK selfcheck accepts;
#   * trusted:    gateway says integrity=pass, integrity-source=gateway; SDK selfcheck accepts;
#   * recipient_binding off/signal/strict: a signed mail whose SMTP envelope differs from its header
#     To∪Cc is accepted/recorded (signal: envelope=mismatch) or rejected 550 (strict). The gateway's
#     result must be the same fact the SDK receives.
# The mode is recorded in the JSON from the gateway's own /health; nothing here assumes a mode that
# was not the one the run configured.
set -uo pipefail
CASE="S12 trusted/binding verdict"
out="$1"
f="$out/s12.json"
if [ ! -f "$f" ]; then
  gap "s12 evidence missing — the host hook did not run (no s12.json)"
  return 0
fi
python3 - "$f" <<'PY' >"$out/s12.assert" 2>&1
import json, sys

try:
    d = json.load(open(sys.argv[1], encoding="utf-8"))
except Exception as e:
    print("GAP\ts12.json unreadable: %s" % e)
    raise SystemExit(0)
if d.get("error"):
    print("GAP\ts12 host hook error: %s" % d["error"])
    raise SystemExit(0)

health = d.get("gateway_health") or {}
mode = str(d.get("did_mode") or health.get("did_mode") or "").lower()
binding = str(d.get("recipient_binding") or health.get("recipient_binding") or "").lower()
if health.get("error"):
    print("GAP\tgateway health unavailable: %s" % str(health.get("error"))[:160])
else:
    print("OK\tgateway mode recorded from /health: did_mode=%s recipient_binding=%s" % (mode or "?", binding or "?"))

send = d.get("send") or {}
result = send.get("result") or {}
if result.get("success") is True:
    print("OK\tsigned plain mail accepted by send_mail")
else:
    if result:
        print("FAIL\tsigned plain mail was refused: %s" % str(result.get("error") or result)[:200])
    else:
        print("GAP\tsend driver produced no product result: %s" % str(send.get("stderr") or "")[:200])

p = d.get("probe") or {}
if not p:
    print("GAP\tthe host pipeline produced no probe for the base mail")
else:
    ack_before = d.get("ack_baseline")
    if isinstance(ack_before, int) and p.get("ack_count", 0) > ack_before:
        print("OK\tthe host pipeline acked the signed mail")
    else:
        print("FAIL\tthe host pipeline did not ack the signed mail (acks %s -> %s)" % (ack_before, p.get("ack_count")))
    # For a plain signed mail the SDK's inbound snapshot IS the payload handed to the host, so the
    # canary there proves the body survived the pipeline. (The host session store is also recorded
    # in the JSON, but its on-disk encoding is host-specific and not the verdict source here.)
    if p.get("snapshot_body_is_canary") or p.get("host_body_canary_found"):
        print("OK\tthe signed mail body (canary) reached the SDK inbound payload")
    else:
        print("FAIL\tthe signed mail body never reached the SDK inbound payload/host")

    raw = p.get("snapshot_gateway_results")
    results = raw if isinstance(raw, str) else ""
    tokens = {}
    for part in results.split(";"):
        if "=" in part:
            k, v = part.split("=", 1)
            tokens[k.strip()] = v.strip()
    claimed_integrity = tokens.get("integrity")
    claimed_address = tokens.get("address")
    claimed_result = tokens.get("result")

    if mode == "transparent":
        if not results:
            print("OK\ttransparent: gateway delivered no DID-Auth-Results claim (as required)")
        else:
            print("FAIL\ttransparent: gateway delivered DID-Auth-Results %r" % results[:200])
    elif mode == "verified":
        if claimed_integrity == "delegated" and claimed_address == "verified":
            print("OK\tverified: gateway claimed result=%s integrity=delegated address=verified" % claimed_result)
        else:
            print("FAIL\tverified: gateway result was %r, expected integrity=delegated address=verified" % results[:240])
    elif mode == "trusted":
        if claimed_integrity == "pass" and tokens.get("integrity-source") == "gateway":
            print("OK\ttrusted: gateway recomputed integrity=pass with integrity-source=gateway")
        else:
            print("FAIL\ttrusted: gateway result was %r, expected integrity=pass; integrity-source=gateway" % results[:240])
    else:
        print("GAP\tunknown gateway did_mode %r" % mode)

    status = p.get("sdk_gateway_status") or {}
    sdk_last = status.get("last_result")
    if sdk_last == "accept":
        print("OK\tSDK local selfcheck accepted the signed mail (last_result=accept)")
    elif sdk_last:
        print("FAIL\tSDK local selfcheck did not accept the signed mail (last_result=%r)" % sdk_last)
    else:
        print("FAIL\tthe SDK verifier never ran on the host inbound path (no did/gateway.json verdict)")
    # Consistency: the gateway's address claim must agree with the local address selfcheck.
    if mode in ("verified", "trusted") and results:
        gateway_verified = claimed_address == "verified"
        local_accept = sdk_last == "accept"
        if gateway_verified == local_accept:
            print("OK\tgateway address claim agrees with the SDK verdict (gateway_verified=%s local_accept=%s)" % (gateway_verified, local_accept))
        else:
            print("FAIL\tgateway address claim disagrees with the SDK verdict (gateway_verified=%s local_accept=%s)" % (gateway_verified, local_accept))
        # The SDK records the gateway's integrity claim; it must be the claim the gateway actually sent.
        recorded = status.get("last_integrity")
        if recorded == claimed_integrity:
            print("OK\tSDK recorded the gateway integrity claim (%s)" % claimed_integrity)
        else:
            print("FAIL\tSDK recorded integrity=%r but the gateway sent %r" % (recorded, claimed_integrity))
    if not p.get("sdk_rejected_copy"):
        print("OK\tno did/rejected copy for the untampered signed mail")
    else:
        print("FAIL\ta did/rejected copy exists for the untampered signed mail: %s" % p.get("sdk_rejected_path"))

rb = d.get("recipient_binding_check")
if binding and binding != "off":
    if not isinstance(rb, dict):
        print("GAP\trecipient_binding=%s but the mismatch re-injection produced no evidence" % binding)
    else:
        smtp = rb.get("smtp") or {}
        if binding == "strict":
            if smtp.get("code") == 550:
                print("OK\tstrict: envelope/header mismatch was rejected with SMTP 550")
            elif smtp.get("code"):
                print("FAIL\tstrict: envelope/header mismatch got SMTP %s, expected 550" % smtp.get("code"))
            else:
                print("GAP\tstrict: the re-injection never reached the gateway SMTP port (%s)" % str(smtp.get("reply"))[:160])
            if rb.get("gateway_log_envelope_mismatch"):
                print("OK\tstrict: gateway logged envelope_mismatch before rejecting")
            else:
                print("FAIL\tstrict: gateway did not log envelope_mismatch for the mismatched envelope")
        else:  # signal
            if smtp.get("code") == 250:
                print("OK\tsignal: envelope/header mismatch was accepted (SMTP 250)")
            else:
                print("FAIL\tsignal: envlope/header mismatch was not accepted (SMTP %r)" % smtp.get("code"))
            if rb.get("gateway_log_envelope_mismatch"):
                print("OK\tsignal: gateway detected envelope_mismatch")
            else:
                print("FAIL\tsignal: gateway did not detect/log envelope_mismatch")
            after = rb.get("gateway_snapshot_after")
            after_s = after if isinstance(after, str) else ""
            if "envelope=mismatch" in after_s:
                print("OK\tsignal: delivered DID-Auth-Results carries envelope=mismatch (SDK sees the same fact)")
            elif after_s:
                print("FAIL\tsignal: delivered DID-Auth-Results %r lacks envelope=mismatch — the gateway computed the mismatch but did not deliver it" % after_s[:240])
            else:
                print("FAIL\tsignal: the re-injected mail was not delivered (no snapshot with a gateway result)")
PY
while IFS=$'\t' read -r st msg; do
  case "$st" in
    OK) pass "$msg" ;;
    FAIL) red "$msg" ;;
    GAP) gap "$msg" ;;
  esac
done <"$out/s12.assert"
return 0
