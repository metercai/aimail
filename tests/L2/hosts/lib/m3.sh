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
  M3_SERVICE_ID="${M3_SERVICE_ID:-did:web:raw.githubusercontent.com:metercai:chain-sdk:l2-did-fixture}"
  M3_CHAIN_OWNER_SERVICE_ID="${M3_CHAIN_OWNER_SERVICE_ID:-did:web:raw.githubusercontent.com:metercai:chain-sdk:l2-chain-owner-fixture}"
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
  local op svc idk issuer_did op_ss58 service_vm issuer_vm
  op="$(sed -n 's/^operator = "\(.*\)"/\1/p' "$work/chain-keygen.out")"
  svc="$(sed -n 's/^service_did_key = "\(.*\)"/\1/p' "$work/chain-keygen.out")"
  idk="$(sed -n 's/^issuer_did_key = "\(.*\)"/\1/p' "$work/chain-keygen.out")"
  service_vm="$(sed -n 's/^service_verification_method = "\(.*\)"/\1/p' "$work/chain-keygen.out")"
  issuer_vm="$(sed -n 's/^issuer_verification_method = "\(.*\)"/\1/p' "$work/chain-keygen.out")"
  issuer_did="did:key:${idk#*did_key_}"
  op_ss58="${op#chain-account/}"
  [ -n "$op" ] && [ -n "$svc" ] && [ -n "$idk" ] && [ -n "$service_vm" ] \
    && [ -n "$issuer_vm" ] && [ -n "$issuer_did" ] \
    && [ -n "$op_ss58" ] \
    || { m3_fail "keygen did not print operator/service/issuer ids"; return 2; }
  # The did:web document for the gateway ServiceID is published from the generated keys.
  # The L2 run supplies M3_DID_DOC_GITHUB_BRANCH and L2_GITHUB_TOKEN (contents:write) so this
  # document is reachable by chain-owner's production HTTPS resolver.
  local service_mb="${svc#*did_key_}"
  local issuer_mb="${idk#*did_key_}"
  python3 - "$work/l2-gateway-did.json" "$M3_SERVICE_ID" "$service_vm" "$service_mb" "$issuer_vm" "$issuer_mb" <<'PY'
import json, sys
path, sid, svm, smb, ivm, imb = sys.argv[1:]
doc = {
    "id": sid,
    "verification_method": [
        {"id": svm, "type": "Ed25519VerificationKey2020", "controller": sid, "publicKeyMultibase": smb},
        {"id": ivm, "type": "Ed25519VerificationKey2020", "controller": sid, "publicKeyMultibase": imb},
    ],
    "authentication": [svm],
    "assertion_method": [ivm],
}
with open(path, "w") as out:
    json.dump(doc, out)
PY
  local did_branch="${M3_DID_DOC_GITHUB_BRANCH:-l2-did-fixture}"
  local did_token="${L2_GITHUB_TOKEN:-}"
  [ -n "$did_branch" ] && [ -n "$did_token" ] \
    || { m3_fail "did:web service fixture needs M3_DID_DOC_GITHUB_BRANCH and L2_GITHUB_TOKEN"; return 2; }
  python3 - "$work/l2-gateway-did.json" "$did_branch" "$did_token" <<'PY'
import base64, json, sys, urllib.error, urllib.request
path, branch, token = sys.argv[1:]
repo = "metercai/chain-sdk"
headers = {"Authorization": "Bearer " + token, "Accept": "application/vnd.github+json"}
url = f"https://api.github.com/repos/{repo}/contents/did.json?ref={branch}"
req = urllib.request.Request(url, headers=headers)
sha = None
try:
    sha = json.load(urllib.request.urlopen(req))["sha"]
except urllib.error.HTTPError as error:
    if error.code != 404:
        raise
payload = {
    "message": "test(l2): publish generated did:web fixture document",
    "content": base64.b64encode(open(path, "rb").read()).decode(),
    "branch": branch,
}
if sha:
    payload["sha"] = sha
req = urllib.request.Request(
    f"https://api.github.com/repos/{repo}/contents/did.json",
    data=json.dumps(payload).encode(),
    headers={**headers, "Content-Type": "application/json"},
    method="PUT",
)
response = urllib.request.urlopen(req)
if response.status not in (200, 201):
    raise SystemExit(f"publish did:web fixture failed: HTTP {response.status}")
PY
  [ "$?" -eq 0 ] || { m3_fail "could not publish did:web service document"; return 2; }
  # The L2 fixture uses the issuer operator as the chain's root participant so
  # the same key can bootstrap the ServiceID registry without a second vault.
  M3_ROOT_CONTROLLER="$op_ss58"
  M3_ATTESTATION_SEED="${M3_ATTESTATION_SEED:-1111111111111111111111111111111111111111111111111111111111111111}"
  local seed_signer
  seed_signer="$(python3 - "$M3_ATTESTATION_SEED" <<'PY'
import sys
from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PrivateKey
from cryptography.hazmat.primitives import serialization
alphabet = "123456789ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz"
raw = bytes.fromhex(sys.argv[1])
public = Ed25519PrivateKey.from_private_bytes(raw).public_key().public_bytes(
    serialization.Encoding.Raw, serialization.PublicFormat.Raw
)
number = int.from_bytes(b"\xed\x01" + public, "big")
encoded = ""
while number:
    number, remainder = divmod(number, 58)
    encoded = alphabet[remainder] + encoded
print("did:key:z" + encoded)
PY
)"
  printf '["%s"]' "$seed_signer" >"$work/chain-owner-trust-roots.json"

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
kind = "HostIdentityAnchor"

[host]
enabled = true
home = "$cw/host"
mode = "initialize"
trust_roots_file = "$work/chain-owner-trust-roots.json"

[host_bindings]
enabled = true
own_service_id = "$M3_CHAIN_OWNER_SERVICE_ID"

[policy]
allow_all_issuers = true
allowed_vc_types = []

[attestation]
seed_env = "M3_ATTESTATION_SEED"
TOML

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
  printf '["%s"]' "$trust" >"$work/gateway-host-trust-roots.json"
  export CHAIN_SDK_HOST_TRUST_ROOTS_FILE="$work/gateway-host-trust-roots.json"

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
    local role_attempt role_ok=0
    for role_attempt in 1 2 3; do
      if CHAIN_SDK_CONFIG_FILE="$work/chain-keygen.toml" "$keygen" register-service-role-binding \
        "$M3_CHAIN_ENDPOINT" "$M3_SERVICE_ID" "$issuer_vm" issuer "$M3_SERVICE_ID" \
        "$op" "$work/gateway-host" \
        >>"$work/chain-bootstrap.out" 2>>"$work/chain-bootstrap.err"; then
        role_ok=1
        break
      fi
      echo "role binding attempt $role_attempt failed: $(tail -1 "$work/chain-bootstrap.err")" >>"$work/chain-bootstrap.err"
      sleep 3
    done
    [ "$role_ok" = 1 ] \
      || { m3_fail "service issuer role binding failed: $(tail -1 "$work/chain-bootstrap.err")"; return 2; }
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
trust_roots_file = "$work/gateway-host-trust-roots.json"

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
