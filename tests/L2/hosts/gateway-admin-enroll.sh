#!/usr/bin/env bash
# Live L2 check: platform-admin Gateway Host enrollment through the Gateway endpoint.
#
# This mode deliberately does not pre-enroll the Gateway Host or register the
# ServiceDID/IssuerDID SIBs. The Gateway initializes its own Host on startup and
# the platform-admin endpoint performs the chain-owner Service HostBinding +
# initial HostIdentityAnchor enrollment.
#
# Required: M3_ROOT (with chain-owner and chain-sdk mini_cli builds), GW_BIN
# (current Gateway build), and a running Linux Host hardware provider.
set -uo pipefail

V2_LIB="$(cd "$(dirname "${BASH_SOURCE[0]}")/lib" && pwd)"
# shellcheck source=/dev/null
. "$V2_LIB/gw.sh"

export L2_M3=1
export M3_GATEWAY_ENROLL_MODE=admin
work="$(mktemp -d "${TMPDIR:-/tmp}/aimail-l2-admin-enroll.XXXXXX")" || exit 1

cleanup() { gw_down >/dev/null 2>&1 || true; rm -rf "$work"; }
trap cleanup EXIT

gw_up "$work" "${GW_HTTP_PORT:-19080}" "${GW_SMTP_PORT:-13080}" || {
  echo "GAP: Gateway admin-enrollment fixture failed to start" >&2
  tail -40 "$work/gateway.log" >&2 2>/dev/null || true
  exit 2
}

python3 - "$GW_URL" "$GW_ADMIN" "$GW_SID" "$M3_SERVICE_ID" "$V2_LIB" "$work" <<'PY'
import json
import os
import sys

gateway, key, identity, service_id, lib, work = sys.argv[1:]
sys.path.insert(0, lib)
import gw

status, body = gw.call(
    gateway,
    "POST",
    "/api/v1/admin/host-identity/anchor",
    {},
    key=key,
    identity=identity,
)
print(f"gateway_admin_enroll status={status}")
if status != 201:
    print(json.dumps(body, ensure_ascii=False)[:1000], file=sys.stderr)
    raise SystemExit("FAIL: admin Host enrollment did not return 201")

binding = body.get("host_binding") or {}
claims = binding.get("claims") or {}
if claims.get("subject_kind") != "service" or claims.get("subject_id") != service_id:
    raise SystemExit(
        f"FAIL: Service HostBinding subject mismatch: {claims.get('subject_kind')}/{claims.get('subject_id')}"
    )
if body.get("registration", {}).get("anchor_id") is None:
    raise SystemExit("FAIL: HostIdentityAnchor registration missing")
if body.get("host_identity_anchor", {}).get("claim", {}).get("host_key_binding", {}).get("host_id") != body.get(
    "host_binding", {}
).get("claims", {}).get("host_id"):
    raise SystemExit("FAIL: HostIdentityAnchor does not bind the enrolled Host")
print("PASS: Gateway platform-admin Host enrollment")
print(
    "service_host_binding_subject="
    f"{claims.get('subject_kind')}:{claims.get('subject_id')} host={claims.get('host_id')}"
)
print(f"host_identity_anchor={body['registration']['anchor_id']}")
PY
rc=$?
if [ "$rc" != 0 ]; then
  exit 1
fi

# Post-admin SIB bootstrap: the chain-owner process Host signs the ServiceIdentityBindings for the
# Gateway's IssuerDID/ServiceDID. The root authority proof is supplied by the platform admin.
if [ -n "${M3_KEYGEN_BIN:-}" ]; then
  CHAIN_SDK_CONFIG_FILE="$work/chain-keygen.toml" "$M3_KEYGEN_BIN" register-service-dids-remote \
    "$M3_CHAIN_ENDPOINT" "$M3_SERVICE_ID" "$M3_CHAIN_CONTROLLER_DID" \
    "$M3_CHAIN_OPERATOR_KEY" "$M3_CHAIN_ADMIN_TOKEN" \
    >>"$work/chain-bootstrap.out" 2>>"$work/chain-bootstrap.err" \
    || {
      echo "FAIL: chain-owner SIB bootstrap failed: $(tail -1 "$work/chain-bootstrap.err")" >&2
      exit 1
    }
  echo "PASS: Gateway ServiceDID/IssuerDID SIBs registered after admin enrollment"
fi

if [ ! -f "$work/gateway-host/.aimail-host/host-state.json" ]; then
  echo "FAIL: Gateway Host did not initialize in its own home" >&2
  exit 1
fi
echo "PASS: Gateway Host initialized and enrolled through the admin endpoint"
