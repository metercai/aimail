#!/usr/bin/env bash
# L3 helper: sign the query-mail + whoami assertion with the host-installed M3 SDK.
# The caller chooses the host SDK kind:
#   node  sandbox: package root containing dist/com/native.js (signedHeadersJson)
#   py    sandbox: site-packages containing aimail/ (signed_headers_json)
# A missing SDK/keystore is exit 2 (GAP); a failed identity-card assertion is exit 1 (RED).
L3_DID_LIB_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"

l3_did_verify_identity() {  # <gateway> <binding> <manager> <node|py> <sdk-root> [poll-seconds]
  local gw="$1" binding="$2" manager="$3" kind="$4" sdkroot="$5" poll="${6:-0}" rc=0
  if [ -z "$sdkroot" ] || [ ! -d "$sdkroot" ]; then
    gap "installed SDK root unavailable for the DID identity check (${kind}: ${sdkroot:-<empty>})"
  fi
  PYTHONIOENCODING=utf-8 python3 "$L3_DID_LIB_DIR/verify_identity.py" \
    --gateway "$gw" --binding "$binding" --manager "$manager" \
    --signer-kind "$kind" --sdk-root "$sdkroot" --home "$AIMAIL_HOME" \
    --whoami-poll-seconds "$poll" || rc=$?
  case "$rc" in
    0) return 0 ;;
    2) gap "DID identity verification could not use the installed SDK/keystore (see GAP above)" ;;
    *) die "signature assertion failed (exit $rc)" ;;
  esac
}
