#!/usr/bin/env bash
# M3 L2 fixture support: real chain-owner, gateway chain anchor, and DNS TXT.
#
# Enabled only when L2_M3=1. The ordinary M2-only run does not source any of this.
#
# Required binaries (built from the current M3 checkout; L2 must not use a published gateway for
# this pre-release check):
#   M3_ROOT                    sibling checkout root (default: parent of the aimail repo)
#   M3_CHAIN_OWNER_BIN         chain-owner target/release/centralized-state-service
#   M3_KEYGEN_BIN              chain-sdk target/release/examples/mini_cli
# Optional: M3_CHAIN_PORT (18081), M3_DNS_PORT (15353), M3_DID_MODE (verified),
#           M3_ATTESTATION_SEED (fixed test seed), M3_ROOT_CONTROLLER.
set -uo pipefail

m3_fail() { echo "GAP: M3 fixture: $*" >&2; return 2; }

m3_prepare_gateway() {  # m3_prepare_gateway <gateway-workdir>
  local work="$1"
  local root="${M3_ROOT:-$(cd "$AIMAIL_ROOT/.." && pwd)}"
  M3_CHAIN_PORT="${M3_CHAIN_PORT:-18081}"
  M3_DNS_PORT="${M3_DNS_PORT:-15353}"
  M3_DID_MODE="${M3_DID_MODE:-verified}"
  M3_RECIPIENT_BINDING="${M3_RECIPIENT_BINDING:-off}"
  M3_ROOT_CONTROLLER="${M3_ROOT_CONTROLLER:-5GrwvaEF5zXb26Fz9rcQpDWS57CtERHpNehXCPcNoHGKutQY}"
  M3_GATEWAY_ENROLL_MODE="${M3_GATEWAY_ENROLL_MODE:-offline}"
  export M3_GATEWAY_ENROLL_MODE

  local chain="$root/chain-owner/target/release/centralized-state-service"
  local keygen="${M3_KEYGEN_BIN:-$root/chain-sdk/target/release/examples/mini_cli}"
  M3_SERVICE_ID="${M3_SERVICE_ID:-service:l2}"
  M3_CHAIN_OWNER_SERVICE_ID="${M3_CHAIN_OWNER_SERVICE_ID:-service:l2-chain-owner}"
  [ -x "$chain" ] || { m3_fail "missing chain-owner binary $chain (build current chain-owner)"; return 2; }
  [ -x "$keygen" ] || { m3_fail "missing chain-sdk keygen $keygen (cargo build --release --example mini_cli)"; return 2; }
  command -v dnsmasq >/dev/null 2>&1 || { m3_fail "dnsmasq not installed on L2 host"; return 2; }

  local cw="$work/chain-owner"
  M3_WORK="$work"; export M3_WORK
  mkdir -p "$cw/data" "$cw/host" "$work/chain-keys"
  rm -rf "$cw/data/chain.db" "$cw/data/chain.db-wal" "$cw/data/chain.db-shm"
  # The keygen config is only a carrier for FileKeystore generation; the placeholder key ids are
  # never used for signing.
  cat >"$work/chain-keygen.toml" <<TOML
[chain_sdk]
mode = "mock"
role = "issuer"
participant_id = 1

[chain_sdk.key_vault]
scheme = "file-keystore"
path = "$work/chain-keys"
password_env = "M3_CHAIN_KEYSTORE_PASSWORD"
password_file = "$work/chain-keys.password"
allow_auto_generate_password = true

[chain_sdk.key_vault.keys]
operator = "chain-account/placeholder"
participant_did = "participant-did/placeholder"

[chain_sdk.participant]
controller_did = "did:web:gw.example.com"

[chain_sdk.did]
vc_storage_path = "$work/gateway-vc"
TOML
  CHAIN_SDK_CONFIG_FILE="$work/chain-keygen.toml" "$keygen" init-keys "$M3_SERVICE_ID" \
    >"$work/chain-keygen.out" 2>"$work/chain-keygen.err" \
    || { m3_fail "chain-sdk keygen failed: $(tail -1 "$work/chain-keygen.err")"; return 2; }
  local op svc idk issuer_did op_ss58
  op="$(sed -n 's/^operator = "\(.*\)"/\1/p' "$work/chain-keygen.out")"
  svc="$(sed -n 's/^service_did = "\(.*\)"/\1/p' "$work/chain-keygen.out")"
  idk="$(sed -n 's/^issuer_did_key = "\(.*\)"/\1/p' "$work/chain-keygen.out")"
  issuer_did="$(sed -n 's/^issuer_did = "\(.*\)"/\1/p' "$work/chain-keygen.out")"
  op_ss58="${op#chain-account/}"
  [ -n "$op" ] && [ -n "$svc" ] && [ -n "$idk" ] && [ -n "$issuer_did" ] \
    && [ -n "$op_ss58" ] \
    || { m3_fail "keygen did not print operator/service/issuer ids"; return 2; }
  # The L2 fixture uses the issuer operator as the chain's root participant so
  # the same key can bootstrap the ServiceID registry without a second vault.
  M3_ROOT_CONTROLLER="$op_ss58"

  cat >"$work/chain-owner.toml" <<TOML
[service]
listen = "127.0.0.1:$M3_CHAIN_PORT"
root_controller = "$M3_ROOT_CONTROLLER"
admin_token_env = "M3_CHAIN_ADMIN_TOKEN"
max_body_bytes = 65536

[storage]
backend = "sqlite"
url = "sqlite://$cw/data/chain.db?mode=rwc"
busy_timeout_ms = 5000

[audit]
enabled = true
hash_chain = true
log_failures = true
max_query_limit = 1000

[snapshot]
include_audit = true
path = "$cw/snapshots"

[genesis]
root_controller = "$M3_ROOT_CONTROLLER"
mode = "if-empty"

[[genesis.participants]]
participant_id = 0
controller_did = "$issuer_did"
operator = "$op_ss58"
chain_role = "ChainOwner"
business_types = ["ChainOwner", "EmailGateway"]
authorized_domains = ["test.local"]

[[genesis.anchor_types]]
kind = "EmailBinding"
[[genesis.anchor_types]]
kind = "DomainControl"
[[genesis.anchor_types]]
kind = "KeyEncryption"
[[genesis.anchor_types]]
kind = "HostIdentityAnchor"

[host]
enabled = true
home = "$cw/host"
mode = "initialize"

[host_bindings]
enabled = true

[policy]
allow_all_issuers = true
allowed_vc_types = []

[attestation]
seed_env = "M3_ATTESTATION_SEED"
TOML

  M3_ATTESTATION_SEED="${M3_ATTESTATION_SEED:-1111111111111111111111111111111111111111111111111111111111111111}"
  M3_CHAIN_ADMIN_TOKEN="${M3_CHAIN_ADMIN_TOKEN:-l2-m3-admin-$$}"
  export M3_ATTESTATION_SEED M3_CHAIN_ADMIN_TOKEN
  nohup "$chain" --config "$work/chain-owner.toml" >"$work/chain-owner.log" 2>&1 &
  M3_CHAIN_PID=$!
  local health=""
  for _ in $(seq 1 80); do
    if health="$(curl -fsS --max-time 2 "http://127.0.0.1:$M3_CHAIN_PORT/health" 2>/dev/null)"; then break; fi
    kill -0 "$M3_CHAIN_PID" 2>/dev/null || break
    sleep 0.25
  done
  [ -n "$health" ] || { m3_fail "chain-owner did not become healthy (see $work/chain-owner.log)"; return 2; }
  printf '%s' "$health" >"$work/chain-owner-health.json"
  local trust
  trust="$(printf '%s' "$health" | python3 -c 'import json,sys; print(json.load(sys.stdin).get("attestation_signer") or "")')"
  [ -n "$trust" ] || { m3_fail "chain-owner /health has no attestation_signer"; return 2; }

  M3_CHAIN_ENDPOINT="http://127.0.0.1:$M3_CHAIN_PORT"
  mkdir -p "$work/gateway-host"
  cat >"$work/chain-gateway.toml" <<TOML
[chain_sdk]
mode = "centralized"
role = "issuer"
participant_id = 0
attestation_trust_root = "$trust"

[chain_sdk.key_vault]
scheme = "file-keystore"
path = "$work/chain-keys"
password_env = "M3_CHAIN_KEYSTORE_PASSWORD"
password_file = "$work/chain-keys.password"
allow_auto_generate_password = false

[chain_sdk.key_vault.keys]
operator = "$op"
participant_did = "$idk"

[chain_sdk.participant]
controller_did = "$issuer_did"

[chain_sdk.did]
vc_storage_path = "$work/gateway-vc"

[chain_sdk.centralized]
endpoint = "$M3_CHAIN_ENDPOINT"
TOML
  # The chain-owner's own Service HostBinding/HIA: its process Host becomes the platform Host
  # for the chain-owner ServiceID. The Service HostBinding authority is the chain-owner G8
  # attestation signer; the chain-owner root actor authorizes the service registration and the
  # Host's own acceptance. The chain-owner process initialized this Host home above.
  CHAIN_SDK_CONFIG_FILE="$work/chain-keygen.toml" "$keygen" register-service \
    "$M3_CHAIN_ENDPOINT" "$M3_CHAIN_OWNER_SERVICE_ID" "$op" chain_owner \
    >>"$work/chain-bootstrap.out" 2>>"$work/chain-bootstrap.err" \
    || { m3_fail "chain-owner service registry bootstrap failed: $(tail -1 "$work/chain-bootstrap.err")"; return 2; }
  CHAIN_SDK_CONFIG_FILE="$work/chain-gateway.toml" "$keygen" enroll-gateway-host \
    "$M3_CHAIN_OWNER_SERVICE_ID" "$cw/host" "$trust" \
    >>"$work/chain-bootstrap.out" 2>>"$work/chain-bootstrap.err" \
    || { m3_fail "chain-owner own Service Host enrollment failed: $(tail -1 "$work/chain-bootstrap.err")"; return 2; }
  CHAIN_SDK_CONFIG_FILE="$work/chain-keygen.toml" "$keygen" register-service \
    "$M3_CHAIN_ENDPOINT" "$M3_SERVICE_ID" "$op" \
    >>"$work/chain-bootstrap.out" 2>>"$work/chain-bootstrap.err" \
    || { m3_fail "service registry bootstrap failed: $(tail -1 "$work/chain-bootstrap.err")"; return 2; }
  if [ "$M3_GATEWAY_ENROLL_MODE" = "admin" ]; then
    # The Gateway's own platform-admin enrollment endpoint enrolls the Host after startup.
    :
  else
    CHAIN_SDK_CONFIG_FILE="$work/chain-gateway.toml" "$keygen" enroll-gateway-host \
      "$M3_SERVICE_ID" "$work/gateway-host" "$trust" \
      >>"$work/chain-bootstrap.out" 2>>"$work/chain-bootstrap.err" \
      || { m3_fail "Gateway Host enrollment failed: $(tail -1 "$work/chain-bootstrap.err")"; return 2; }
    CHAIN_SDK_CONFIG_FILE="$work/chain-keygen.toml" "$keygen" register-service-dids \
      "$M3_CHAIN_ENDPOINT" "$M3_SERVICE_ID" "$issuer_did" "$op" "$work/gateway-host" \
      >>"$work/chain-bootstrap.out" 2>>"$work/chain-bootstrap.err" \
      || { m3_fail "service DID registration failed: $(tail -1 "$work/chain-bootstrap.err")"; return 2; }
  fi
  M3_ATTESTATION_TRUST_ROOT="$trust"
  M3_CHAIN_KEY_VAULT="$work/chain-keys"
  M3_CHAIN_OPERATOR_KEY="$op"
  M3_CHAIN_ISSUER_KEY="$idk"
  M3_CHAIN_CONTROLLER_DID="$issuer_did"
  M3_CHAIN_PASSWORD_FILE="$work/chain-keys.password"
  M3_RELAY_DNS="dns_server = \"127.0.0.1:$M3_DNS_PORT\""
  M3_SERVICE_DID_KEY="$svc"
  export M3_CHAIN_PID M3_CHAIN_ENDPOINT M3_ATTESTATION_TRUST_ROOT M3_CHAIN_KEY_VAULT \
    M3_CHAIN_OPERATOR_KEY M3_CHAIN_ISSUER_KEY M3_CHAIN_CONTROLLER_DID M3_CHAIN_PASSWORD_FILE \
    M3_RELAY_DNS M3_SERVICE_ID M3_SERVICE_DID_KEY \
    M3_DNS_PORT M3_DID_MODE M3_RECIPIENT_BINDING
  # Host SDKs pin the chain-owner attestation signer (H-03); this run's trust root is the same
  # value the gateway verifies with, so every host process gets it explicitly (Docker needs -e).
  export AIMAIL_ATTESTATION_TRUST_ROOT="$M3_ATTESTATION_TRUST_ROOT"
  return 0
}

m3_gateway_extra_config() {  # append the [m3]/[did]/[chain_anchor] blocks to config.toml
  local work="$1"
  cat >>"$work/config.toml" <<TOML

[m3]
fresh_install = true

[did]
mode = "$M3_DID_MODE"
recipient_binding = "$M3_RECIPIENT_BINDING"

[host]
enabled = true
home = "$work/gateway-host"
mode = "$( [ "$M3_GATEWAY_ENROLL_MODE" = "admin" ] && printf initialize || printf open )"

[chain_anchor]
enabled = true
endpoint = "$M3_CHAIN_ENDPOINT"
participant_id = 0
controller_did = "$M3_CHAIN_CONTROLLER_DID"
key_vault_scheme = "file-keystore"
key_vault_path = "$M3_CHAIN_KEY_VAULT"
password_env = "M3_CHAIN_KEYSTORE_PASSWORD"
password_file = "$M3_CHAIN_PASSWORD_FILE"
allow_auto_generate_password = false
operator_key = "$M3_CHAIN_OPERATOR_KEY"
participant_did_key = "$M3_CHAIN_ISSUER_KEY"
service_id = "$M3_SERVICE_ID"
service_did_key = "$M3_SERVICE_DID_KEY"
vc_storage_path = "$work/gateway-vc"
attestation_trust_root = "$M3_ATTESTATION_TRUST_ROOT"
TOML
}

m3_dns_start() {  # m3_dns_start <gateway-workdir> <gateway-url>
  local work="$1" gw="$2"
  local status txt
  status="$(curl -fsS --max-time 5 "$gw/api/v1/domain-control/test.local/status" 2>/dev/null)" \
    || { m3_fail "gateway domain-control status unavailable for test.local"; return 2; }
  txt="$(printf '%s' "$status" | python3 -c 'import json,sys; d=json.load(sys.stdin); print(d.get("txt_value") or "")')"
  [ -n "$txt" ] || { m3_fail "gateway domain-control status has no txt_value"; return 2; }
  local ns="" line
  while read -r line; do
    case "$line" in nameserver*) ns="${line#nameserver }"; ns="${ns%% *}"; break ;; esac
  done </etc/resolv.conf
  {
    echo "port=$M3_DNS_PORT"
    echo "listen-address=127.0.0.1"
    echo "bind-interfaces"
    echo "no-hosts"
    echo "no-resolv"
    echo "log-queries"
    [ -n "$ns" ] && [ "$ns" != "127.0.0.1" ] && echo "server=$ns"
    echo "txt-record=_email-verification.test.local,$txt"
  } >"$work/dnsmasq.conf"
  [ -n "${M3_DNS_PID:-}" ] && kill "$M3_DNS_PID" 2>/dev/null || true
  sleep 0.2
  nohup dnsmasq --no-daemon --conf-file="$work/dnsmasq.conf" >"$work/dnsmasq.log" 2>&1 &
  M3_DNS_PID=$!
  export M3_DNS_PID
  sleep 0.3
  kill -0 "$M3_DNS_PID" 2>/dev/null || { m3_fail "dnsmasq did not stay up (see $work/dnsmasq.log)"; return 2; }
  M3_TXT_VALUE="$txt"
  export M3_TXT_VALUE
  return 0
}
