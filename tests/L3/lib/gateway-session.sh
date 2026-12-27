#!/usr/bin/env bash
# One published gateway for a whole L3 run (owner ruling 2026-11-29: one OS runner ⇒ ONE gateway and
# several hosts under test in parallel, each judged from its own logs). The boot code lives here and
# nowhere else: the single-cell path (run-l3.sh) and the concurrent path (run-l3-matrix.sh) both call
# these two entry points.
#
#   l3_gw_reuse            reuse the gateway of a shared session ($L3_GW_URL/ADMIN_KEY/SYS_KEY/SYSTEM_ID)
#   l3_gw_up               download the PINNED asset, verify its sha256, boot it, read the keys
#
# Needs from the caller: PLATFORM EXT ASSET PINS_HOST GW_HOME GW_HTTP_PORT GW_SMTP_PORT, and the
# result vocabulary helpers (say/ok/gap/die).
set -uo pipefail

# M3 fixture: real chain-owner + chain KeyVault + portable DomainControl TXT responder.
. "$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)/m3-fixture.sh"

# Reuse: the matrix already booted the gateway and exported the three secrets + the system id.
# Returns 1 when there is no shared session, so the caller can fall through to l3_gw_up.
l3_gw_reuse() {
  [ -n "${L3_GW_URL:-}" ] && [ -n "${L3_ADMIN_KEY:-}" ] && [ -n "${L3_SYS_KEY:-}" ] \
    && [ -n "${L3_SYSTEM_ID:-}" ] || return 1
  GW_URL="$L3_GW_URL"; ADMIN_KEY="$L3_ADMIN_KEY"; SYS_KEY="$L3_SYS_KEY"; SYSTEM_ID="$L3_SYSTEM_ID"
  # The journey contract exports GW_PID_L3; a reused gateway has no local pid (it belongs to the
  # session owner), so the variable must still exist (`set -u`).
  GW_PID=""
  GW_HTTP_PORT="${L3_GW_HTTP_PORT:-$GW_HTTP_PORT}"; GW_SMTP_PORT="${L3_GW_SMTP_PORT:-$GW_SMTP_PORT}"
  export L3_GW_SHARED=1   # the journeys must not restart a gateway they do not own
  L3_M3_OWNER=0; export L3_M3_OWNER  # only the session owner may stop the M3 fixture
  GW_HOME="${L3_GW_HOME:-$GW_HOME}"; mkdir -p "$GW_HOME" 2>/dev/null || true
  # The journeys verify the binary and read its version: point them at the SESSION's binary, not at a
  # per-cell path that this mode never populated (`GW_BIN` was derived from GW_HOME before the reuse).
  if [ -n "${L3_GW_BIN:-}" ]; then GW_BIN="$L3_GW_BIN"
  elif [ -x "$GW_HOME/aimail-gateway${EXT:-}" ]; then GW_BIN="$GW_HOME/aimail-gateway${EXT:-}"; fi
  ok "gateway: shared session ($GW_URL system_id=$SYSTEM_ID) — not booting a second one"
  return 0
}

l3_gw_up() {
GW_BIN="${GW_BIN:-$GW_HOME/aimail-gateway$EXT}"
echo "── gateway: fetching the PINNED asset ($PLATFORM)"
# Primary path for asset discovery = github.com releases/latest redirect (web endpoint, CDN distribution,
# not subject to api.github.com unauthenticated IP rate limit 60/h constraint). api.github.com is only a fallback:
# Under matrix concurrency, unauthenticated calls will hit rate limit (403, observed 2026-10-09 macos two cells),
# and rate limit responses must be distinguished from "asset missing" —— false positive ENV GAP would mask the real cause of death.
# Version pairing: L3 must judge the PINNED gateway, not whatever "latest" happens to be.
# tests/env/pins.env carries GATEWAY_VERSION + per-platform sha256; that pair is the
# release coordinate. "latest" stays only as a fallback when the pin file is missing.
GW_TAG=""
GW_WANT_SHA=""
if [ -f "$PINS_HOST" ]; then
  GW_TAG="$(grep -E '^GATEWAY_VERSION=' "$PINS_HOST" | head -1 | cut -d= -f2-)"
  _k="$(printf '%s' "$PLATFORM" | tr '-' '_')"
  GW_WANT_SHA="$(grep -E "^GATEWAY_SHA256_${_k}=" "$PINS_HOST" | head -1 | cut -d= -f2-)"
fi
if [ -n "$GW_TAG" ]; then
  say "gateway pinned by pins.env: $GW_TAG (${GW_WANT_SHA:0:12}…)"
else
  GW_TAG_URL="$(curl -sIL -o /dev/null -w '%{url_effective}' --connect-timeout 15 --max-time 30 \
    "https://github.com/metercai/aimail-gateway/releases/latest" 2>/dev/null)"
  case "$GW_TAG_URL" in *"/releases/tag/"*) GW_TAG="${GW_TAG_URL##*/releases/tag/}";; esac
  say "no gateway pin in $PINS_HOST — falling back to latest ($GW_TAG)"
fi
GW_DOWNLOADED=""
if [ -n "$GW_TAG" ]; then
  GW_URL_ASSET="https://github.com/metercai/aimail-gateway/releases/download/${GW_TAG}/aimail-gateway-$ASSET$EXT"
  say "fetching gateway: $GW_URL_ASSET (latest release $GW_TAG)"
  curl -fsSL --retry 2 --retry-delay 2 --connect-timeout 15 --max-time 300 "$GW_URL_ASSET" -o "$GW_BIN" \
    && GW_DOWNLOADED=1 \
    || say "  latest release has no asset for this platform/transient failure → fallback to releases API scan…"
fi
if [ -z "$GW_DOWNLOADED" ]; then
  GW_URL_ASSET=""
  GW_API_RESP=""
  for attempt in 1 2 3 4 5; do
    GW_API_RESP="$(curl -s --connect-timeout 15 --max-time 60 \
      "https://api.github.com/repos/metercai/aimail-gateway/releases?per_page=30")" || GW_API_RESP=""
    if [ -n "$GW_API_RESP" ] && grep -q '"message"' <<<"$GW_API_RESP"; then
      say "  releases API rate limit/error: $(head -c 120 <<<"$GW_API_RESP") — retry ${attempt}/5…"
      sleep $((attempt * 20))
      continue
    fi
    GW_URL_ASSET="$(grep -o '"browser_download_url": *"[^"]*"' <<<"$GW_API_RESP" \
      | sed 's/"browser_download_url": *"//; s/"$//' | grep -m1 "aimail-gateway-$ASSET$EXT\$")"
    break   # API normal (regardless of whether asset exists): retry is meaningless
  done
  [ -n "$GW_URL_ASSET" ] || gap "no aimail-gateway-$ASSET release asset (latest=$GW_TAG, API: $(head -c 100 <<<"$GW_API_RESP") — run the gateway release workflow first)"
  say "fetching gateway: $GW_URL_ASSET"
  curl -fsSL --retry 2 --retry-delay 2 --connect-timeout 15 --max-time 300 "$GW_URL_ASSET" -o "$GW_BIN" \
    || die "gateway download failed"
fi
chmod +x "$GW_BIN"
# ── pinned published gateway (owner rule 5: L2/L3 both test the PUBLISHED gateway) ──
# pins.env is the single source; when it names a version we use exactly that asset and
# verify its sha256 — "releases/latest" is only a fallback for an unpinned checkout.
# The pin file is the REPO's (this file lives in tests/L3/lib, so a BASH_SOURCE-relative path pointed at
# tests/L3/env/pins.env and silently degraded every run to "releases/latest" with no sha256 check).
PINS_FILE="${PINS_HOST:-$AIMAIL_REPO/tests/env/pins.env}"
PIN_TAG=""; PIN_SHA=""
if [ -f "$PINS_FILE" ]; then
  PIN_TAG="$(grep -E '^GATEWAY_VERSION=' "$PINS_FILE" | head -1 | cut -d= -f2-)"
  PIN_SHA="$(grep -E "^GATEWAY_SHA256_${PLATFORM//-/_}=" "$PINS_FILE" | head -1 | cut -d= -f2-)"
fi
if [ -n "$PIN_TAG" ]; then
  if [ "${GW_TAG:-}" != "$PIN_TAG" ]; then
    say "pinned gateway differs from latest (${GW_TAG:-none} → $PIN_TAG): re-fetching pinned asset"
    curl -fsSL --retry 3 --retry-delay 2 --connect-timeout 15 --max-time 300 \
      "https://github.com/metercai/aimail-gateway/releases/download/${PIN_TAG}/aimail-gateway-$ASSET$EXT" \
      -o "$GW_BIN" || die "pinned gateway download failed ($PIN_TAG/$PLATFORM)"
    chmod +x "$GW_BIN"
  fi
  if [ -n "$PIN_SHA" ]; then
    GOT_SHA="$(sha256sum "$GW_BIN" 2>/dev/null | cut -d' ' -f1 || shasum -a 256 "$GW_BIN" | cut -d' ' -f1)"
    [ "$GOT_SHA" = "$PIN_SHA" ] || die "gateway sha256 mismatch for $PIN_TAG/$PLATFORM ($GOT_SHA != $PIN_SHA)"
    say "gateway pinned ok: $PIN_TAG sha256=${PIN_SHA:0:12}…"
  fi
  # The evidence file is per-run: a session has its own dir, a single cell its own archive.
  echo "{\"gateway_tag\":\"$PIN_TAG\",\"gateway_sha256\":\"${PIN_SHA:-unknown}\",\"platform\":\"$PLATFORM\"}" \
    >"${LOG_ARCHIVE:-${GW_HOME:-.}}/gateway.json" 2>/dev/null || true
else
  warn "pins.env has no GATEWAY_VERSION — L3 is tracking releases/latest (not reproducible)"
fi


# Minimal config (local loopback, port auto-selected to avoid host processes —— see advanced agent-turn criteria)
GW_HTTP_PORT="${GW_HTTP_PORT:-18123}"; GW_SMTP_PORT="${GW_SMTP_PORT:-12526}"
# The activation prompt carries the gateway URL built from [http] hostname.  l3.local is the
# normal CI value (mapped through /etc/hosts); an IP/localhost override is useful on hosts where
# the runner cannot edit /etc/hosts.  The mail domain (L3_M3_DOMAIN) is independent.
L3_GATEWAY_HOSTNAME="${L3_GATEWAY_HOSTNAME:-l3.local}"
# M3: the published gateway needs a chain anchor and a fresh DomainControl TXT check.
L3_M3_OWNER=1; export L3_M3_OWNER
l3_m3_prepare || gap "M3 L3 fixture could not start chain-owner"
mkdir -p "$GW_HOME/gateway-vc"
L3_M3_KEYS_TOML="'$(_l3_m3_mixed "$L3_M3_KEYS_DIR")'"
L3_M3_PASSWORD_TOML="'$(_l3_m3_mixed "$L3_M3_PASSWORD_FILE")'"
L3_M3_VC_TOML="'$(_l3_m3_mixed "$GW_HOME/gateway-vc")'"
L3_M3_HOST_HOME_TOML="'$(_l3_m3_mixed "$L3_M3_GATEWAY_HOST_HOME")'"
L3_M3_HOST_TRUST_TOML="'$(_l3_m3_mixed "$L3_M3_GATEWAY_HOST_TRUST_ROOTS")'"
# Windows(git-bash): config is the **file content** read by the gateway(native PE), MSYS only translates argv
# does not translate strings inside files —— /d/a/... in Windows semantics = D:\d\a\... (relative to current drive root),
# Misalignment with the D:\a\... on the bash side ⇒ the gateway wrote to the path it understood, but bash cannot find the key.
 # cygpath -w converts to a Windows native path (C:\\a\\...) for writing into config: the backslashes from -w in TOML
# basic string are escape sequences (\U/\R = unicode 8-hex, round 3 empirical Invalid hex value),
# so [storage] path uses TOML literal string (single quotes, backslashes not escaped); Windows API accepts
# forward/backward double slashes. unix branch: no cygpath, original POSIX path goes into basic string, behavior unchanged.
case "$(uname -s)" in
  MINGW*) GW_DATA_PATH="$(cygpath -w "${GW_HOME}/data")"; GW_PATH_TOML="'${GW_DATA_PATH}'" ;;
  *)      GW_PATH_TOML="'${GW_HOME}/data'" ;;
esac
cat > "$GW_HOME/config.toml" <<EOF
[http]
bind = "127.0.0.1:${GW_HTTP_PORT}"
hostname = "${L3_GATEWAY_HOSTNAME}"
[smtp]
bind = "127.0.0.1:${GW_SMTP_PORT}"
hostname = "${L3_GATEWAY_HOSTNAME}"
[storage]
path = ${GW_PATH_TOML}
[logging]
level = "info"
[admin]
email = "admin@l3.local"
# L3 在单机 CI 上跑：agent inbound 是 127.0.0.1，属私有部署。
# 网关默认拒绝私网/回环 webhook 目标（SSRF 防护），这里必须显式放开，
# 否则 agent 注册会以 webhook_target_not_allowed 失败 → welcome 400。
[webhook]
allow_private_targets = true
# The session owns one sink and the M3 TXT responder.  The journeys must not restart this
# gateway; a single-cell journey may restart with the same relay config already present.
[relay]
smtp_server = "127.0.0.1:${L3_SINK_PORT}"
dns_server = "127.0.0.1:${L3_DNS_PORT}"
[retry]
poll_interval_secs = 1
initial_backoff_secs = 1
[m3]
fresh_install = true
[did]
mode = "verified"
[host]
enabled = true
home = ${L3_M3_HOST_HOME_TOML}
mode = "open"
trust_roots_file = ${L3_M3_HOST_TRUST_TOML}
[chain_anchor]
enabled = true
endpoint = "$L3_M3_CHAIN_ENDPOINT"
participant_id = 0
controller_did = "$L3_M3_ISSUER_DID"
key_vault_scheme = "file-keystore"
key_vault_path = ${L3_M3_KEYS_TOML}
password_env = "L3_CHAIN_KEYSTORE_PASSWORD"
password_file = ${L3_M3_PASSWORD_TOML}
allow_auto_generate_password = false
operator_key = "$L3_M3_OPERATOR_KEY"
service_id = "$L3_M3_SERVICE_ID"
vc_storage_path = ${L3_M3_VC_TOML}
EOF
# ── l3.local must RESOLVE on the runner ────────────────────────────────────────────────────────
# The activation prompt the gateway mails carries `gateway: http://l3.local:<port>` (built from
# [http] hostname, deliberately a real-looking domain), and the AGENT is the one that has to fetch
# that URL. On a CI runner nothing resolves l3.local, so the agent reported "the gateway is
# reachable at 127.0.0.1:18123 — only the l3.local hostname fails to resolve" and never bound
# (measured 2026-11-28, every dsh cell; the containers used by L2 get this from their fixtures).
# Map it to loopback the way a deployment would, platform by platform; if that is refused, say so
# loudly instead of letting the bind failure look like a product defect.
_ensure_l3_hosts() {
  local entry="127.0.0.1 ${L3_GATEWAY_HOSTNAME}" hosts_file=""
  case "$L3_GATEWAY_HOSTNAME" in
    127.0.0.1|localhost|::1) ok "$L3_GATEWAY_HOSTNAME is already reachable without a hosts entry"; return 0 ;;
  esac
  case "$(uname -s)" in
    MINGW*|MSYS*|CYGWIN*|Windows*) hosts_file="/c/Windows/System32/drivers/etc/hosts" ;;
    *)                             hosts_file="/etc/hosts" ;;
  esac
  if grep -qE "^[^#]*[[:space:]]${L3_GATEWAY_HOSTNAME//./\.}([[:space:]]|$)" "$hosts_file" 2>/dev/null; then
    ok "$L3_GATEWAY_HOSTNAME already maps to loopback ($hosts_file)"
    return 0
  fi
  if [ "$hosts_file" = "/etc/hosts" ]; then
    printf '%s\n' "$entry" | sudo -n tee -a "$hosts_file" >/dev/null 2>&1 || true
  else
    printf '%s\r\n' "$entry" >> "$hosts_file" 2>/dev/null || true
  fi
  if grep -qE "^[^#]*[[:space:]]${L3_GATEWAY_HOSTNAME//./\.}([[:space:]]|$)" "$hosts_file" 2>/dev/null; then
    ok "$L3_GATEWAY_HOSTNAME mapped to loopback for this run ($hosts_file)"
  else
    warn "could not map $L3_GATEWAY_HOSTNAME → 127.0.0.1 in $hosts_file (no privilege): the agent cannot fetch the gateway URL from the prompt"
  fi
}
_ensure_l3_hosts

say "starting gateway…"
# The binary's single-instance lock is per BINARY, not per workdir: a leftover instance from an
# L2 run (…/aimail-l2-*/gw/config.toml) blocks every later start with Config("Server is already
# running (PID …)") — measured 2026-11-23, killed two L3 cells. Clear any process running this
# binary, then start; retry once by PID if the lock is still held.
_clear_gw() {
  "$GW_BIN" stop >/dev/null 2>&1 || true
  for _p in $(pgrep -f "$GW_BIN" 2>/dev/null); do kill "$_p" 2>/dev/null || true; done
  sleep 1
}
_clear_gw
"$GW_BIN" --config "$GW_HOME/config.toml" --pid-file "$GW_HOME/gateway.pid" > "$GW_HOME/boot.log" 2>&1 &
GW_PID=$!
sleep 3
if grep -qa "Server is already running" "$GW_HOME/boot.log" 2>/dev/null; then
  _stale="$(sed -n 's/.*Server is already running (PID: \([0-9]*\)).*/\1/p' "$GW_HOME/boot.log" | head -1)"
  say "  stale gateway ${_stale:-?} held the binary lock — stopping it and retrying once"
  [ -n "$_stale" ] && kill "$_stale" >/dev/null 2>&1 || true
  sleep 2
  "$GW_BIN" --config "$GW_HOME/config.toml" --pid-file "$GW_HOME/gateway.pid" > "$GW_HOME/boot.log" 2>&1 &
  GW_PID=$!
fi
# Wait for system key to be persisted (setup_admin_key prints once + persists)
for i in $(seq 1 30); do
  if ls "$GW_HOME/data"/*.system.key >/dev/null 2>&1; then break; fi
  kill -0 "$GW_PID" 2>/dev/null || die "gateway exited early — boot log: $(tail -5 "$GW_HOME/boot.log")"
  sleep 1
done
SYS_KEY_FILE="$(ls "$GW_HOME/data"/*.system.key 2>/dev/null | head -1)"
[ -n "$SYS_KEY_FILE" ] || die "gateway did not provision system key — boot.log: $(tail -10 "$GW_HOME/boot.log" 2>/dev/null | tr '\n' ' ') | data dir: $(ls -la "$GW_HOME/data" 2>&1 | tr '\n' ' ') | config: $(cat "$GW_HOME/config.toml" | tr '\n' ' ')"
SYSTEM_ID="$(cat "$GW_HOME/data/system.id" 2>/dev/null | tr -d '[:space:]')"
SYS_KEY="$(tr -d '[:space:]' < "$SYS_KEY_FILE")"
ADMIN_KEY_FILE="$GW_HOME/data/aimail.db.admin_key"
[ -f "$ADMIN_KEY_FILE" ] || ADMIN_KEY_FILE="$(ls "$GW_HOME/data"/*.admin_key 2>/dev/null | head -1)"
ADMIN_KEY="$(tr -d '[:space:]' < "$ADMIN_KEY_FILE" 2>/dev/null)"
GW_URL="http://127.0.0.1:${GW_HTTP_PORT}"
# The ServiceID/Host bootstrap writes the keys before the HTTP listener is bound.
# Wait for the API itself (not just the key files) before creating the domain.
for i in $(seq 1 120); do
  if curl -fsS --max-time 2 "$GW_URL/health" >/dev/null 2>&1; then break; fi
  kill -0 "$GW_PID" 2>/dev/null || die "gateway exited before its HTTP API became ready — boot log: $(tail -5 "$GW_HOME/boot.log")"
  sleep 1
done
curl -fsS --max-time 2 "$GW_URL/health" >/dev/null 2>&1 \
  || die "gateway HTTP API did not become ready — boot log: $(tail -5 "$GW_HOME/boot.log" 2>/dev/null)"
# The SMTP listener is spawned on its own task; probe its greeting as well. A bind conflict
# otherwise only surfaces much later as the manager-approval SMTP send failing.
smtp_probe="$(python3 - "$GW_SMTP_PORT" <<'PY' 2>&1
import smtplib, sys, time
port = int(sys.argv[1])
last = ""
for _ in range(60):
    try:
        s = smtplib.SMTP("127.0.0.1", port, timeout=2, local_hostname="localhost")
        code, msg = s.ehlo()
        s.quit()
        print(f"{code} {msg.decode('utf-8', 'replace').splitlines()[0]}")
        raise SystemExit(0)
    except Exception as exc:
        last = repr(exc)
        time.sleep(0.5)
print(f"FAILED {last}")
PY
)" || true
case "$smtp_probe" in
  2*) ok "gateway SMTP greeting: $smtp_probe" ;;
  *) warn "gateway SMTP not answering on 127.0.0.1:$GW_SMTP_PORT: $smtp_probe — boot.log: $(tail -8 "$GW_HOME/boot.log" | tr '\n' ' ')" ;;
esac
ok "gateway up: $GW_URL (system_id=$SYSTEM_ID)"
say "  system key : ${SYS_KEY:0:8}… (agent-side, install -k)"
say "  admin  key : ${ADMIN_KEY:0:8}… (platform, welcome/approve)"
[ -n "$SYS_KEY" ] && [ -n "$ADMIN_KEY" ] || die "missing gateway key(s)"
# The gateway now has chain authority; create the session domain once and serve its exact TXT.
l3_m3_domain_ready || exit $?
L3_DOMAIN_READY=1; export L3_DOMAIN_READY
ok "M3 fixture ready: chain-owner=$L3_M3_CHAIN_ENDPOINT; TXT for $L3_M3_DOMAIN served on $L3_DNS_PORT"
}
