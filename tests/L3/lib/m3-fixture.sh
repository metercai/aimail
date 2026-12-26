#!/usr/bin/env bash
# M3 L3 fixture: real chain-owner + did:web ServiceID + HostBinding + portable DNS TXT.
#
# The published gateway cannot activate an M3 address without a chain anchor.  This
# starts the released chain-owner (Genesis ChainOwner + gateway Issuer for l3.local,
# seeded EmailBinding / DomainControl / HostIdentityAnchor types and attestation signer),
# loads the deterministic did:web ServiceID fixture from tests/L3/fixtures/gateway,
# registers the gateway ServiceID, enrolls the Gateway Host and its issuer-mail role
# binding with chain-sdk's mini_cli, serves the DomainControl TXT value from a tiny
# Python responder, and records the exact trust root.  It runs in every L3 session; the
# binaries are built by the workflow from the released chain-owner v0.8.0 / chain-sdk
# v0.8.0 tags.
#
# The v8 did:web resolver requires a public HTTPS host (localhost/private hosts are
# rejected), so the fixture document is committed under the aimail main raw-content
# path.  The matching test-only FileKeystore is committed beside it.
#
# Needs: GW_HOME, GW_HTTP_PORT, AIMAIL_REPO and the L3 result helpers (say/ok/gap).
set -uo pipefail

L3_M3_DOMAIN="${L3_M3_DOMAIN:-l3.local}"
L3_CHAIN_PORT="${L3_CHAIN_PORT:-}"
L3_DNS_PORT="${L3_DNS_PORT:-}"
L3_M3_SERVICE_ID="${L3_M3_SERVICE_ID:-did:web:raw.githubusercontent.com:metercai:aimail:main:tests:L3:fixtures:gateway}"
L3_M3_CHAIN_OWNER_SERVICE_ID="${L3_M3_CHAIN_OWNER_SERVICE_ID:-did:web:raw.githubusercontent.com:metercai:aimail:main:tests:L3:fixtures:chain-owner}"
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

_l3_m3_stop_chain_owner() {
  local pidfile="$GW_HOME/m3-chain-owner.pid" pid
  [ -f "$pidfile" ] || return 0
  pid="$(cat "$pidfile" 2>/dev/null || true)"
  if [ -n "$pid" ]; then
    kill "$pid" 2>/dev/null || true
    for _ in $(seq 1 40); do
      kill -0 "$pid" 2>/dev/null || break
      sleep 0.25
    done
    kill -0 "$pid" 2>/dev/null && kill -9 "$pid" 2>/dev/null || true
  fi
  rm -f "$pidfile"
  return 0
}

# Stop the chain-owner and DNS responder this session started.  A reused session must not
# kill the owner's processes, hence the explicit ownership flag.
l3_m3_down() {
  [ "${L3_M3_OWNER:-0}" = "1" ] || return 0
  _l3_m3_cleanup_pidfile dns
  _l3_m3_cleanup_pidfile chain-owner
}

# Start chain-owner and load the gateway ServiceID keys.  Sets and exports:
#   L3_M3_CHAIN_ENDPOINT, L3_M3_ATTESTATION_TRUST_ROOT, L3_M3_KEYS_DIR,
#   L3_M3_OPERATOR_KEY, L3_M3_PARTICIPANT_KEY, L3_M3_ISSUER_KEY,
#   L3_M3_ISSUER_DID, L3_M3_PASSWORD_FILE, L3_M3_SERVICE_DID_KEY,
#   L3_M3_GATEWAY_HOST_HOME, L3_M3_GATEWAY_HOST_TRUST_ROOTS.
l3_m3_prepare() {
  : "${GW_HTTP_PORT:?GW_HTTP_PORT is required for the M3 fixture ports}"
  L3_CHAIN_PORT="${L3_CHAIN_PORT:-$((GW_HTTP_PORT + 1))}"
  L3_DNS_PORT="${L3_DNS_PORT:-$((GW_HTTP_PORT + 2))}"
  local ext; ext="$(_l3_m3_ext)"
  local root; root="$(cd "$AIMAIL_REPO/.." && pwd)"
  local chain="${L3_CHAIN_OWNER_BIN:-$root/chain-owner/target/debug/centralized-state-service$ext}"
  local keygen="${L3_KEYGEN_BIN:-$root/chain-sdk/target/debug/examples/mini_cli$ext}"
  [ -f "$chain" ] || gap "M3 chain-owner binary missing: $chain (build chain-owner v0.8.0 or set L3_CHAIN_OWNER_BIN)"
  [ -f "$keygen" ] || gap "M3 chain-sdk mini_cli missing: $keygen (build chain-sdk v0.8.0 example mini_cli or set L3_KEYGEN_BIN)"
  command -v python3 >/dev/null 2>&1 || gap "python3 is required for the M3 TXT fixture"
  [ -n "$L3_M3_DOMAIN" ] || gap "L3_M3_DOMAIN is empty"
  local fixture="${L3_M3_DID_FIXTURE:-$AIMAIL_REPO/tests/L3/fixtures/gateway}"
  [ -d "$fixture/keys" ] || gap "M3 did:web fixture missing: $fixture/keys (set L3_M3_DID_FIXTURE to a complete fixture)"
  [ -f "$fixture/did.json" ] || gap "M3 did:web fixture has no did.json: $fixture"
  [ -f "$fixture/init-keys.out" ] || gap "M3 did:web fixture has no init-keys.out: $fixture"
  [ -f "$fixture/keys.password" ] || gap "M3 did:web fixture has no keys.password: $fixture"
  python3 - "$fixture/did.json" "$L3_M3_SERVICE_ID" <<'PY' || gap "M3 did:web fixture does not match L3_M3_SERVICE_ID=$L3_M3_SERVICE_ID"
import json, sys
try:
    doc = json.load(open(sys.argv[1]))
except Exception as exc:
    raise SystemExit(f"did.json: {exc}")
assert doc.get("id") == sys.argv[2], f"did.json id {doc.get('id')!r} != {sys.argv[2]!r}"
assert doc.get("authentication"), "did.json has no authentication relationship"
assert doc.get("assertion_method"), "did.json has no assertion_method relationship"
PY

  local cw="$GW_HOME/chain-owner"
  local keys="$GW_HOME/chain-keys"
  local vc="$GW_HOME/gateway-vc"
  local gw_host="$GW_HOME/gateway-host"
  local pw="$GW_HOME/chain-keys.password"
  local keygen_cfg="$GW_HOME/chain-keygen.toml"
  local gateway_cfg="$GW_HOME/chain-gateway.toml"
  local chain_cfg="$GW_HOME/chain-owner.toml"
  local chain_trust="$GW_HOME/chain-owner-trust-roots.json"
  local gateway_trust="$GW_HOME/gateway-host-trust-roots.json"
  local did_copy="$GW_HOME/gateway-did.json"
  rm -rf "$cw" "$keys" "$vc" "$gw_host" "$pw" "$keygen_cfg" "$gateway_cfg" "$chain_cfg" \
         "$chain_trust" "$gateway_trust" "$did_copy" \
         "$GW_HOME/chain-keygen.out" "$GW_HOME/chain-keygen.err" \
         "$GW_HOME/chain-bootstrap.out" "$GW_HOME/chain-bootstrap.err" \
         "$GW_HOME/m3-chain-owner.log" "$GW_HOME/m3-dns.log" \
         "$GW_HOME/m3-chain-owner.pid" "$GW_HOME/m3-dns.pid"
  mkdir -p "$cw" "$cw/host" "$vc" "$gw_host"
  cp -R "$fixture/keys" "$keys"
  cp "$fixture/keys.password" "$pw"
  chmod 600 "$pw" 2>/dev/null || true   # git checkout loses 0600; did-sdk enforces it
  cp "$fixture/did.json" "$did_copy"

  # The committed did:web fixture is a fixed, public, test-only identity: every run uses
  # the same ServiceID keys, so the raw.githubusercontent.com document stays deterministic.
  local initout="$fixture/init-keys.out"
  local op pd svc idk service_vm issuer_vm issuer_did op_ss58
  op="$(sed -n 's/^operator = "\(.*\)"/\1/p' "$initout")"
  pd="$(sed -n 's/^participant_did = "\(.*\)"/\1/p' "$initout")"
  svc="$(sed -n 's/^service_did_key = "\(.*\)"/\1/p' "$initout")"
  idk="$(sed -n 's/^issuer_did_key = "\(.*\)"/\1/p' "$initout")"
  service_vm="$(sed -n 's/^service_verification_method = "\(.*\)"/\1/p' "$initout")"
  op_ss58="${op#chain-account/}"
  issuer_did="did:key:${idk#*did_key_}"
  issuer_vm="$L3_M3_SERVICE_ID#issuer-mail"
  [ -n "$op" ] && [ -n "$pd" ] && [ -n "$svc" ] && [ -n "$idk" ] && [ -n "$op_ss58" ] \
    || gap "M3 did:web fixture init-keys.out lacks operator/participant/service/issuer KeyIds"
  [ "$service_vm" = "$L3_M3_SERVICE_ID#service" ] \
    || gap "M3 did:web fixture key ids belong to $service_vm, not $L3_M3_SERVICE_ID"
  L3_M3_ROOT_CONTROLLER="$op_ss58"
  L3_M3_CHAIN_ENDPOINT="http://127.0.0.1:$L3_CHAIN_PORT"

  local keys_mixed cw_mixed pw_mixed vc_mixed chain_trust_mixed gateway_trust_mixed
  local keygen_cfg_native gateway_cfg_native chain_native
  keys_mixed="$(_l3_m3_mixed "$keys")"; cw_mixed="$(_l3_m3_mixed "$cw")"
  pw_mixed="$(_l3_m3_mixed "$pw")"; vc_mixed="$(_l3_m3_mixed "$vc")"
  chain_trust_mixed="$(_l3_m3_mixed "$chain_trust")"
  gateway_trust_mixed="$(_l3_m3_mixed "$gateway_trust")"
  keygen_cfg_native="$(_l3_m3_native "$keygen_cfg")"
  gateway_cfg_native="$(_l3_m3_native "$gateway_cfg")"
  chain_native="$(_l3_m3_native "$chain_cfg")"

  # The keygen config is the operator signer for the ServiceID registry writes.  The
  # Gateway participant config (participant 0) is used by enroll-gateway-host.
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
allow_auto_generate_password = false

[chain_sdk.key_vault.keys]
operator = "$op"
participant_did = "$pd"

[chain_sdk.participant]
controller_did = "$issuer_did"

[chain_sdk.did]
vc_storage_path = '$vc_mixed'
TOML
  cat >"$gateway_cfg" <<TOML
[chain_sdk]
mode = "centralized"
role = "issuer"
participant_id = 0

[chain_sdk.key_vault]
scheme = "file-keystore"
path = '$keys_mixed'
password_env = "L3_CHAIN_KEYSTORE_PASSWORD"
password_file = '$pw_mixed'
allow_auto_generate_password = false

[chain_sdk.key_vault.keys]
operator = "$op"
participant_did = "$pd"

[chain_sdk.participant]
controller_did = "$issuer_did"

[chain_sdk.did]
vc_storage_path = '$vc_mixed'

[chain_sdk.centralized]
endpoint = "$L3_M3_CHAIN_ENDPOINT"
TOML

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
controller_did = "$issuer_did"
operator = "$op_ss58"
chain_role = "ChainOwner"
business_types = ["ChainOwner", "EmailGateway"]
authorized_domains = ["$L3_M3_DOMAIN"]

[[genesis.anchor_types]]
kind = "EmailBinding"
[[genesis.anchor_types]]
kind = "DomainControl"
[[genesis.anchor_types]]
kind = "HostIdentityAnchor"

[policy]
allow_all_issuers = true
allowed_vc_types = []

[attestation]
seed_env = "L3_ATTESTATION_SEED"
TOML
  mkdir -p "$cw/snapshots"

  # First boot only discovers /health.attestation_signer, which is the anchor proof /
  # HostBinding authority DID needed by both Hosts' initial trust-roots document.  The
  # Host + HostBinding sections come on the second boot (they cannot use a missing file).
  "$chain" --config "$chain_native" >"$GW_HOME/m3-chain-owner.log" 2>&1 &
  echo $! >"$GW_HOME/m3-chain-owner.pid"
  local health="" trust=""
  for _ in $(seq 1 100); do
    if health="$(curl -fsS --max-time 2 "http://127.0.0.1:$L3_CHAIN_PORT/health" 2>/dev/null)"; then break; fi
    kill -0 "$(cat "$GW_HOME/m3-chain-owner.pid" 2>/dev/null)" 2>/dev/null || break
    sleep 0.25
  done
  [ -n "$health" ] || gap "M3 chain-owner did not become healthy (see $GW_HOME/m3-chain-owner.log)"
  printf '%s' "$health" >"$GW_HOME/m3-chain-owner-bootstrap-health.json"
  trust="$(printf '%s' "$health" | python3 -c 'import json,sys; print(json.load(sys.stdin).get("attestation_signer") or "")' 2>/dev/null)"
  [ -n "$trust" ] || gap "M3 chain-owner /health has no attestation_signer"
  _l3_m3_stop_chain_owner
  printf '["%s"]' "$trust" >"$chain_trust"
  printf '["%s"]' "$trust" >"$gateway_trust"

  cat >>"$chain_cfg" <<TOML

[host]
enabled = true
home = '$cw_mixed/host'
mode = "initialize"
trust_roots_file = '$chain_trust_mixed'

[host_bindings]
enabled = true
own_service_id = "$L3_M3_CHAIN_OWNER_SERVICE_ID"
TOML

  "$chain" --config "$chain_native" >"$GW_HOME/m3-chain-owner.log" 2>&1 &
  echo $! >"$GW_HOME/m3-chain-owner.pid"
  health=""
  for _ in $(seq 1 100); do
    if health="$(curl -fsS --max-time 2 "http://127.0.0.1:$L3_CHAIN_PORT/health" 2>/dev/null)"; then break; fi
    kill -0 "$(cat "$GW_HOME/m3-chain-owner.pid" 2>/dev/null)" 2>/dev/null || break
    sleep 0.25
  done
  [ -n "$health" ] || gap "M3 chain-owner (Host + HostBindings) did not become healthy (see $GW_HOME/m3-chain-owner.log)"
  printf '%s' "$health" >"$GW_HOME/m3-chain-owner-health.json"
  local final_trust
  final_trust="$(printf '%s' "$health" | python3 -c 'import json,sys; print(json.load(sys.stdin).get("attestation_signer") or "")' 2>/dev/null)"
  [ "$final_trust" = "$trust" ] || gap "M3 chain-owner attestation_signer changed across the Host-binding boot"

  # mini_cli opens the gateway Host home to enroll its Service HostBinding and to sign
  # the ServiceIdentityBinding credential; both need the same trust-roots file.
  export CHAIN_SDK_HOST_TRUST_ROOTS_FILE="$gateway_trust"
  CHAIN_SDK_CONFIG_FILE="$keygen_cfg_native" "$keygen" register-service \
    "$L3_M3_CHAIN_ENDPOINT" "$L3_M3_SERVICE_ID" "$op" base_gateway \
    >"$GW_HOME/chain-bootstrap.out" 2>"$GW_HOME/chain-bootstrap.err" \
    || gap "M3 service registry bootstrap failed: $(tail -1 "$GW_HOME/chain-bootstrap.err" 2>/dev/null)"
  CHAIN_SDK_CONFIG_FILE="$gateway_cfg_native" "$keygen" enroll-gateway-host \
    "$L3_M3_SERVICE_ID" "$gw_host" "$trust" \
    >>"$GW_HOME/chain-bootstrap.out" 2>>"$GW_HOME/chain-bootstrap.err" \
    || gap "M3 Gateway Host enrollment failed: $(tail -1 "$GW_HOME/chain-bootstrap.err" 2>/dev/null)"
  local role_attempt role_ok=0
  for role_attempt in 1 2 3; do
    if CHAIN_SDK_CONFIG_FILE="$keygen_cfg_native" "$keygen" register-service-role-binding \
      "$L3_M3_CHAIN_ENDPOINT" "$L3_M3_SERVICE_ID" "$issuer_vm" issuer mail \
      "$op" "$gw_host" \
      >>"$GW_HOME/chain-bootstrap.out" 2>>"$GW_HOME/chain-bootstrap.err"; then
      role_ok=1
      break
    fi
    echo "role binding attempt $role_attempt failed: $(tail -1 "$GW_HOME/chain-bootstrap.err" 2>/dev/null)" \
      >>"$GW_HOME/chain-bootstrap.err"
    sleep 3
  done
  [ "$role_ok" = 1 ] \
    || gap "M3 service issuer role binding failed: $(tail -1 "$GW_HOME/chain-bootstrap.err" 2>/dev/null)"

  L3_M3_ATTESTATION_TRUST_ROOT="$trust"
  L3_M3_KEYS_DIR="$keys"
  L3_M3_OPERATOR_KEY="$op"
  L3_M3_PARTICIPANT_KEY="$pd"
  L3_M3_ISSUER_KEY="$idk"
  L3_M3_ISSUER_DID="$issuer_did"
  L3_M3_PASSWORD_FILE="$pw"
  L3_M3_SERVICE_DID_KEY="$svc"
  # The gateway's ServiceIdentity fixes the issuer method id to #issuer-mail (the keygen
  # fixture label is its own #issuer form, so the role binding uses the Gateway method).
  L3_M3_ISSUER_VERIFICATION_METHOD="$issuer_vm"
  L3_M3_GATEWAY_HOST_HOME="$gw_host"
  L3_M3_GATEWAY_HOST_TRUST_ROOTS="$gateway_trust"
  export L3_M3_CHAIN_ENDPOINT L3_M3_ATTESTATION_TRUST_ROOT L3_M3_KEYS_DIR \
    L3_M3_OPERATOR_KEY L3_M3_PARTICIPANT_KEY L3_M3_ISSUER_KEY L3_M3_ISSUER_DID \
    L3_M3_PASSWORD_FILE L3_M3_SERVICE_DID_KEY L3_M3_ISSUER_VERIFICATION_METHOD \
    L3_M3_GATEWAY_HOST_HOME L3_M3_GATEWAY_HOST_TRUST_ROOTS \
    L3_M3_SERVICE_ID L3_M3_CHAIN_OWNER_SERVICE_ID \
    L3_M3_DOMAIN L3_CHAIN_PORT L3_DNS_PORT L3_SINK_PORT
  # Host SDKs pin the chain-owner attestation signer (H-03); this run's trust root is the same
  # value the gateway verifies with, so host processes inherit it unless a test clears it.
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
