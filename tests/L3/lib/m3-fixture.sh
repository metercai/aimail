#!/usr/bin/env bash
# M3 L3 fixture: real chain-owner + gateway chain anchor + portable DNS TXT.
#
# The published gateway cannot activate an M3 address without a chain anchor.  This
# starts the released chain-owner (Genesis ChainOwner + gateway Issuer for l3.local,
# seeded EmailBinding/DomainControl/KeyEncryption, attestation signer), creates the
# gateway's chain KeyVault and managed ServiceDID identity with chain-sdk's mini_cli,
# serves the DomainControl TXT value from a tiny Python responder, and records the exact trust
# root.  It runs in every L3 session; the binaries are built by the workflow from the released
# chain-owner v0.5.1 / chain-sdk v0.5.1 tags.
#
# Needs: GW_HOME, GW_HTTP_PORT, AIMAIL_REPO and the L3 result helpers (say/ok/gap).
set -uo pipefail

L3_M3_DOMAIN="${L3_M3_DOMAIN:-l3.local}"
L3_CHAIN_PORT="${L3_CHAIN_PORT:-}"
L3_DNS_PORT="${L3_DNS_PORT:-}"
L3_M3_ROOT_CONTROLLER="${L3_M3_ROOT_CONTROLLER:-5GrwvaEF5zXb26Fz9rcQpDWS57CtERHpNehXCPcNoHGKutQY}"
L3_M3_SERVICE_ID="${L3_M3_SERVICE_ID:-service:l3}"
L3_SINK_PORT="${L3_SINK_PORT:-12528}"

_l3_m3_ext() {
  case "$(uname -s 2>/dev/null)" in MINGW*|MSYS*|CYGWIN*|Windows*) printf '.exe' ;; esac
}
_l3_m3_native() {  # path for a native child (Rust/Python), not for bash internals
  if command -v cygpath >/dev/null 2>&1; then cygpath -w "$1"; else printf '%s' "$1"; fi
}
_l3_m3_mixed() {  # forward-slash native path for TOML/SQLite values
  if command -v cygpath >/dev/null 2>&1; then cygpath -m "$1"; else printf '%s' "$1"; fi
}

_l3_m3_cleanup_pidfile() {
  local role="$1" pidfile="$GW_HOME/m3-$1.pid" pid
  [ -f "$pidfile" ] || return 0
  pid="$(cat "$pidfile" 2>/dev/null || true)"
  [ -n "$pid" ] && kill "$pid" 2>/dev/null || true
  rm -f "$pidfile"
}

# Stop the chain-owner and DNS responder this session started.  A reused session must not
# kill the owner's processes, hence the explicit ownership flag.
l3_m3_down() {
  [ "${L3_M3_OWNER:-0}" = "1" ] || return 0
  _l3_m3_cleanup_pidfile dns
  _l3_m3_cleanup_pidfile chain-owner
}

# Start chain-owner and generate the gateway chain keys.  Sets and exports:
#   L3_M3_CHAIN_ENDPOINT, L3_M3_ATTESTATION_TRUST_ROOT, L3_M3_KEYS_DIR,
#   L3_M3_OPERATOR_KEY, L3_M3_PARTICIPANT_KEY, L3_M3_PASSWORD_FILE.
l3_m3_prepare() {
  : "${GW_HTTP_PORT:?GW_HTTP_PORT is required for the M3 fixture ports}"
  L3_CHAIN_PORT="${L3_CHAIN_PORT:-$((GW_HTTP_PORT + 1))}"
  L3_DNS_PORT="${L3_DNS_PORT:-$((GW_HTTP_PORT + 2))}"
  local ext; ext="$(_l3_m3_ext)"
  local root; root="$(cd "$AIMAIL_REPO/.." && pwd)"
  local chain="${L3_CHAIN_OWNER_BIN:-$root/chain-owner/target/debug/centralized-state-service$ext}"
  local keygen="${L3_KEYGEN_BIN:-$root/chain-sdk/target/debug/examples/mini_cli$ext}"
  [ -f "$chain" ] || gap "M3 chain-owner binary missing: $chain (build chain-owner v0.5.1 or set L3_CHAIN_OWNER_BIN)"
  [ -f "$keygen" ] || gap "M3 chain-sdk mini_cli missing: $keygen (build chain-sdk v0.5.1 example mini_cli or set L3_KEYGEN_BIN)"
  command -v python3 >/dev/null 2>&1 || gap "python3 is required for the M3 TXT fixture"
  [ -n "$L3_M3_DOMAIN" ] || gap "L3_M3_DOMAIN is empty"

  local cw="$GW_HOME/chain-owner"
  local keys="$GW_HOME/chain-keys"
  local vc="$GW_HOME/gateway-vc"
  local pw="$GW_HOME/chain-keys.password"
  local keygen_cfg="$GW_HOME/chain-keygen.toml"
  local chain_cfg="$GW_HOME/chain-owner.toml"
  rm -rf "$cw" "$keys" "$vc" "$pw" "$keygen_cfg" "$chain_cfg" \
         "$GW_HOME/service.self-identity.json" "$GW_HOME/issuer.self-identity.json" \
         "$GW_HOME/m3-chain-owner.log" "$GW_HOME/m3-dns.log" \
         "$GW_HOME/m3-chain-owner.pid" "$GW_HOME/m3-dns.pid"
  mkdir -p "$cw" "$keys" "$vc"
  local cw_mixed keys_mixed pw_mixed vc_mixed cw_native keygen_native chain_native
  cw_mixed="$(_l3_m3_mixed "$cw")"; keys_mixed="$(_l3_m3_mixed "$keys")"
  pw_mixed="$(_l3_m3_mixed "$pw")"; vc_mixed="$(_l3_m3_mixed "$vc")"
  cw_native="$(_l3_m3_native "$cw")"; keygen_native="$(_l3_m3_native "$keygen_cfg")"
  chain_native="$(_l3_m3_native "$chain_cfg")"

  # chain-sdk's mini_cli generates the chain keys and the managed ServiceDID identity for
  # the stable ServiceID into the FileKeystore and prints their KeyIds.  The placeholder
  # ids are only config carriers; generation is by key type and service id.
  cat >"$keygen_cfg" <<TOML
[chain_sdk]
mode = "mock"
role = "issuer"
participant_id = 1

[chain_sdk.key_vault]
scheme = "file-keystore"
path = '$keys_mixed'
password_env = "L3_CHAIN_KEYSTORE_PASSWORD"
password_file = '$pw_mixed'
allow_auto_generate_password = true

[chain_sdk.key_vault.keys]
operator = "chain-account/placeholder"
participant_did = "participant-did/placeholder"

[chain_sdk.participant]
controller_did = "did:web:gw.example.com"

[chain_sdk.did]
vc_storage_path = '$vc_mixed'
TOML
  CHAIN_SDK_CONFIG_FILE="$keygen_native" "$keygen" init-keys "$L3_M3_SERVICE_ID" \
    >"$GW_HOME/chain-keygen.out" 2>"$GW_HOME/chain-keygen.err" \
    || gap "M3 chain-sdk mini_cli init-keys failed: $(tail -1 "$GW_HOME/chain-keygen.err" 2>/dev/null)"
  local op pd svc op_ss58
  op="$(sed -n 's/^operator = "\(.*\)"/\1/p' "$GW_HOME/chain-keygen.out")"
  pd="$(sed -n 's/^participant_did = "\(.*\)"/\1/p' "$GW_HOME/chain-keygen.out")"
  svc="$(sed -n 's/^service_did = "\(.*\)"/\1/p' "$GW_HOME/chain-keygen.out")"
  op_ss58="${op#chain-account/}"
  [ -n "$op" ] && [ -n "$pd" ] && [ -n "$svc" ] && [ -n "$op_ss58" ] \
    || gap "M3 chain-sdk mini_cli did not print operator/participant_did/service_did KeyIds"
  L3_M3_ROOT_CONTROLLER="$op_ss58"

  # M3 fixture key: controlled, ephemeral per-run seed.  It is a test signer, not a product key.
  L3_ATTESTATION_SEED="${L3_ATTESTATION_SEED:-1111111111111111111111111111111111111111111111111111111111111111}"
  L3_CHAIN_ADMIN_TOKEN="${L3_CHAIN_ADMIN_TOKEN:-l3-m3-admin-$$}"
  export L3_ATTESTATION_SEED L3_CHAIN_ADMIN_TOKEN
  cat >"$chain_cfg" <<TOML
[service]
listen = "127.0.0.1:$L3_CHAIN_PORT"
root_controller = "$L3_M3_ROOT_CONTROLLER"
admin_token_env = "L3_CHAIN_ADMIN_TOKEN"
max_body_bytes = 65536

[storage]
backend = "sqlite"
url = "sqlite://:memory:"
busy_timeout_ms = 5000

[audit]
enabled = true
hash_chain = true
log_failures = true
max_query_limit = 1000

[snapshot]
include_audit = true
path = '$cw_mixed/snapshots'

[genesis]
root_controller = "$L3_M3_ROOT_CONTROLLER"
mode = "if-empty"

[[genesis.participants]]
participant_id = 0
controller_did = "did:web:gw.example.com"
operator = "$op_ss58"
chain_role = "ChainOwner"
business_types = ["ChainOwner", "EmailGateway"]
authorized_domains = ["$L3_M3_DOMAIN"]

[[genesis.anchor_types]]
kind = "EmailBinding"
[[genesis.anchor_types]]
kind = "DomainControl"
[[genesis.anchor_types]]
kind = "KeyEncryption"

[policy]
allow_all_issuers = true
allowed_vc_types = []

[attestation]
seed_env = "L3_ATTESTATION_SEED"
TOML
  mkdir -p "$cw/snapshots"
  "$chain" --config "$chain_native" >"$GW_HOME/m3-chain-owner.log" 2>&1 &
  echo $! >"$GW_HOME/m3-chain-owner.pid"
  local health=""
  for _ in $(seq 1 100); do
    if health="$(curl -fsS --max-time 2 "http://127.0.0.1:$L3_CHAIN_PORT/health" 2>/dev/null)"; then break; fi
    kill -0 "$(cat "$GW_HOME/m3-chain-owner.pid" 2>/dev/null)" 2>/dev/null || break
    sleep 0.25
  done
  [ -n "$health" ] || gap "M3 chain-owner did not become healthy (see $GW_HOME/m3-chain-owner.log)"
  printf '%s' "$health" >"$GW_HOME/m3-chain-owner-health.json"
  local trust
  trust="$(printf '%s' "$health" | python3 -c 'import json,sys; print(json.load(sys.stdin).get("attestation_signer") or "")' 2>/dev/null)"
  [ -n "$trust" ] || gap "M3 chain-owner /health has no attestation_signer"

  L3_M3_CHAIN_ENDPOINT="http://127.0.0.1:$L3_CHAIN_PORT"
  CHAIN_SDK_CONFIG_FILE="$keygen_native" "$keygen" bootstrap-service \
    "$L3_M3_CHAIN_ENDPOINT" "$L3_M3_SERVICE_ID" "did:web:gw.example.com" "$op" \
    >"$GW_HOME/chain-bootstrap.out" 2>"$GW_HOME/chain-bootstrap.err" \
    || gap "M3 service registry bootstrap failed: $(tail -1 "$GW_HOME/chain-bootstrap.err" 2>/dev/null)"
  L3_M3_ATTESTATION_TRUST_ROOT="$trust"
  L3_M3_KEYS_DIR="$keys"
  L3_M3_OPERATOR_KEY="$op"
  L3_M3_PARTICIPANT_KEY="$pd"
  L3_M3_PASSWORD_FILE="$pw"
  L3_M3_SERVICE_DID_KEY="$svc"
  export L3_M3_CHAIN_ENDPOINT L3_M3_ATTESTATION_TRUST_ROOT L3_M3_KEYS_DIR \
    L3_M3_OPERATOR_KEY L3_M3_PARTICIPANT_KEY L3_M3_PASSWORD_FILE \
    L3_M3_SERVICE_ID L3_M3_SERVICE_DID_KEY \
    L3_M3_DOMAIN L3_CHAIN_PORT L3_DNS_PORT L3_SINK_PORT
  # Host SDKs pin the chain-owner attestation signer (H-03); this run's trust root is the same
  # value the gateway verifies with, so host processes inherit it unless a test clears it.
  export AIMAIL_ATTESTATION_TRUST_ROOT="$L3_M3_ATTESTATION_TRUST_ROOT"
  return 0
}

# Ensure the management domain exists (idempotent) and serve its exact TXT value.  Called
# after the gateway is healthy; activation is the only consumer and runs later.
l3_m3_domain_ready() {
  local txt
  txt="$(python3 "$AIMAIL_REPO/tests/L3/lib/domain_control.py" \
    --gateway "$GW_URL" --admin-key "$ADMIN_KEY" --system-id "$SYSTEM_ID" \
    --domain "$L3_M3_DOMAIN")" \
    || gap "M3 domain-control fixture could not create/read $L3_M3_DOMAIN"
  [ -n "$txt" ] || gap "M3 domain-control status for $L3_M3_DOMAIN returned no TXT value"
  printf '%s' "$txt" >"$GW_HOME/domain-control.txt"
  python3 "$AIMAIL_REPO/tests/L3/lib/txt_dns.py" --port "$L3_DNS_PORT" \
    --name "_email-verification.$L3_M3_DOMAIN" --value "$txt" \
    >"$GW_HOME/m3-dns.log" 2>&1 &
  echo $! >"$GW_HOME/m3-dns.pid"
  sleep 0.3
  kill -0 "$(cat "$GW_HOME/m3-dns.pid" 2>/dev/null)" 2>/dev/null \
    || gap "M3 TXT DNS responder did not stay up (see $GW_HOME/m3-dns.log)"
  L3_TXT_VALUE="$txt"
  export L3_TXT_VALUE
  return 0
}
