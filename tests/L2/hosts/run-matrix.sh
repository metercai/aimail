#!/usr/bin/env bash
# L2 matrix runner — dev-build SDK pre-installed into pinned host images, against the PUBLISHED
# gateway binary (pins.env).
#
#   run-matrix.sh [--host dsh|pi|openclaw|hermes|deerflow|all] [--stages "s1 s2 s3"] [--sdk ts|py|all]
#                 [--stages-by-host "dsh:s1 s2 s3 s6 s7;pi:s1 s2 s3 s6"]   # one gateway, mixed stages
#
# Structure (owner ruling 2026-11-29): ONE dev build + ONE gateway for the whole run, and every host
# runs CONCURRENTLY. Building the SDK and booting the gateway per host cost ~40 s × 5 for identical
# work; hosts are isolated by address, container name and $WORK/<host>, so there is nothing left to
# serialise. Each host writes its own evidence directory and its own results.txt, and the parent
# aggregates — a shared counter would race between subshells.
#
# Judgement comes from the product log only (lib/ledger.sh): no database poll and no stderr fallback.
set -uo pipefail
V2="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
AIMAIL_ROOT="$(cd "$V2/../.." && pwd)"
# shellcheck source=lib/assert.sh
. "$V2/lib/assert.sh"
. "$V2/lib/evidence.sh"
. "$V2/lib/ledger.sh"
. "$V2/lib/slot.sh"
. "$V2/lib/gw.sh"
. "$V2/lib/m3_stages.sh"

HOSTS="all"; STAGES="${STAGES:-s1 s2 s3}"; SDK_KIND="${SDK_KIND:-ts}"
# Per-host stage selection. One gateway must serve every host at once, but the obligations differ
# (pi has no allocatable session, s8 only has evidence on three hosts), so a single global --stages
# cannot express the matrix without either over-running stages or splitting into several gateways.
# Syntax: --stages-by-host "dsh:s1 s2 s3 s6 s7 s8;pi:s1 s2 s3 s6"
declare -A STAGES_HOST=()
while [ $# -gt 0 ]; do
  case "$1" in
    --host) HOSTS="$2"; shift 2 ;;
    --stages) STAGES="$2"; shift 2 ;;
    --stages-by-host)
      IFS=';' read -r -a _specs <<<"$2"
      for _spec in "${_specs[@]}"; do
        _h="${_spec%%:*}"
        _st="${_spec#*:}"
        _h="$(printf '%s' "$_h" | tr -d '[:space:]')"
        [ -n "$_h" ] && STAGES_HOST["$_h"]="$(printf '%s' "$_st" | sed -E 's/^[[:space:]]+//; s/[[:space:]]+$//')"
      done
      shift 2 ;;
    --sdk) SDK_KIND="$2"; shift 2 ;;
    *) echo "unknown arg $1"; exit 2 ;;
  esac
done
case "$SDK_KIND" in
  ts) [ "$HOSTS" = all ] && HOSTS="dsh pi openclaw" ;;
  py) [ "$HOSTS" = all ] && HOSTS="hermes deerflow" ;;
  all) [ "$HOSTS" = all ] && HOSTS="dsh pi openclaw hermes deerflow" ;;
  *) echo "unknown --sdk $SDK_KIND (ts|py|all)"; exit 2 ;;
esac
TS_HOSTS="dsh pi openclaw"; PY_HOSTS="hermes deerflow"
need_ts=0; need_py=0
for h in $HOSTS; do
  case " $TS_HOSTS " in *" $h "*) need_ts=1 ;; esac
  case " $PY_HOSTS " in *" $h "*) need_py=1 ;; esac
done
# M3 needs the Python kernel for the DID-signed slot/lease probes (even in a TS-only host run).
[ "${L2_M3:-0}" = "1" ] && need_py=1
: "${LLM_API_KEY:?LLM_API_KEY (XIAOMI_API_KEY) must be exported for real-host L2}"
WORK="$(mktemp -d -t aimail-l2-XXXXXX)"
export GW_HTTP_PORT="${GW_HTTP_PORT:-18080}" GW_SMTP_PORT="${GW_SMTP_PORT:-12525}"
: "${L2_HOST_FINGERPRINT:=aimail-l2-test-machine}"
export L2_HOST_FINGERPRINT

# ── dev build: ONCE for the run (both SDK kinds when both are in scope) ────────────────────────
if [ "$need_py" = 1 ]; then
  . "$V2/lib/pysdk.sh"
  pysdk_build "$WORK" || exit 2
  echo "── L2 dev SDK $SDK_VER  ($(basename "$SDK_FILE"))  [pysdk]"
fi
TS_SDK_DIR="$WORK/ts-sdk"
if [ "$need_ts" = 1 ]; then
  mkdir -p "$TS_SDK_DIR"
  rm -f "$TS_SDK_DIR"/*.tgz
  echo "── building dev SDK (pnpm build + pack)"
  # Never swallow the reason: a frozen-lockfile mismatch or a tsc error must be readable in the log,
  # otherwise the only output is "GAP: dev SDK build failed" (hit 2026-11-23).
  _sdk_build_log="$WORK/sdk-build.log"
  ( cd "$AIMAIL_ROOT/tssdk" && pnpm install --frozen-lockfile && pnpm build ) >"$_sdk_build_log" 2>&1 \
    || { echo "GAP: dev SDK build failed — tail of pnpm install/build ($_sdk_build_log):"; tail -12 "$_sdk_build_log" | sed 's/^/    /'; exit 2; }
  ( cd "$AIMAIL_ROOT/tssdk/packages/agent-aimail" && npm pack --pack-destination "$TS_SDK_DIR" >/dev/null 2>&1 ) \
    || { echo "GAP: npm pack failed for agent-aimail"; exit 2; }
fi
if [ "$need_ts" = 1 ]; then
  TS_SDK_VER="$(cd "$AIMAIL_ROOT/tssdk/packages/agent-aimail" && node -p "require('./package.json').version")"
  echo "── L2 dev SDK $TS_SDK_VER  ($(ls "$TS_SDK_DIR" | head -1))  [tssdk]"
fi
PY_SDK_DIR="${SDK_TARBALL_DIR:-}"; PY_SDK_FILE="${SDK_FILE:-}"; PY_SDK_VER="${SDK_VER:-}"
if [ "${L2_M3:-0}" = "1" ]; then
  [ -n "$PY_SDK_FILE" ] || { echo "GAP: M3 L2 needs the Python SDK wheel for DID probe signing"; exit 2; }
  M3_SITE="$WORK/m3-site"; mkdir -p "$M3_SITE"
  python3 -m pip install --quiet --no-deps --target "$M3_SITE" "$PY_SDK_FILE" >"$WORK/m3-site-install.log" 2>&1     || { echo "GAP: cannot install the M3 Python SDK for DID probes"; tail -8 "$WORK/m3-site-install.log" | sed 's/^/    /'; exit 2; }
  export M3_PYTHONPATH="$M3_SITE"
  echo "── M3 DID probe signer: $M3_PYTHONPATH"
fi

# ── the kernel addon: inside the package, or the ts hosts measure air ───────────────────────────
# `scripts/build-native.mjs` copies the cdylib into `dist/native/aimail_node.<triple>.node` at build
# time, so the packed tarball ships the binary for THIS platform and every Node host on it installs
# the same file. A tarball without it produces hosts that cannot arm the pull (measured 2026-12-03:
# "the aimail kernel addon is not available", then every delivery/ack case measured air), so the run
# refuses to start instead of reporting that as host failures.
if [ "$need_ts" = 1 ]; then
  _tgz="$(ls "$TS_SDK_DIR"/*.tgz 2>/dev/null | head -1)"
  # `grep -q` would exit early and SIGPIPE the tar; under `set -o pipefail` that reads as "no
  # addon" — the exact false GAP this check exists to prevent. Count instead.
  _native_entries="$(tar tzf "$_tgz" 2>/dev/null | grep -cE '/native/aimail_node\..*\.node$' || true)"
  if [ -z "$_tgz" ] || [ "${_native_entries:-0}" -lt 1 ]; then
    echo "GAP: the packed tarball carries no addon (dist/native/aimail_node.<triple>.node)."
    echo "     Run \`pnpm build\` in tssdk/packages/agent-aimail (it calls scripts/build-native.mjs),"
    echo "     and make sure a cdylib exists (cargo build -p aimail-node). A Node host without the"
    echo "     addon cannot arm the pull, and every delivery/ack case would be measuring air."
    exit 2
  fi
  echo "── kernel addon in the package: $(tar tzf "$_tgz" | grep -E '/native/aimail_node\..*\.node$' | head -1)"
fi

# ── gateway: ONCE for the run (every host talks to 127.0.0.1:$GW_HTTP_PORT) ─────────────────────
if [ -n "${GW_BIN:-}" ]; then
  GATEWAY_VERSION="${M3_GATEWAY_LABEL:-local-m3-${M3_GATEWAY_SHA:-uncommitted}}"
else
  GATEWAY_VERSION="$(_gw_pin GATEWAY_VERSION)"
fi
echo "── gateway $GATEWAY_VERSION ($(gw_platform))${GW_BIN:+ (local/pre-release build)}"
gw_up "$WORK/gw" "$GW_HTTP_PORT" "$GW_SMTP_PORT" || exit 2
trap 'gw_down' EXIT
echo "   gateway=$GW_URL system=$GW_SID"
export GW_URL GW_ADMIN GW_SID GW_WORK

EV_ROOT="${EV_ROOT:-$AIMAIL_ROOT/tests/evidence/l2}"; export EV_ROOT

# ── one host, in its own subshell ───────────────────────────────────────────────────────────────
run_host() {  # run_host <host>
  local h="$1" out addr code token apply_out attempt
  # Host capability vars must not leak between hosts: adapters are SOURCED, and a value set by pi
  # (single-address) was silently used to judge openclaw (multi-address) — a false C1 RED on
  # 2026-11-27. Each host runs in its own subshell now, but reset the trio anyway: the subshell
  # inherits the parent's environment.
  unset HOST_ADDRESS_MODEL HOST_CAN_ALLOCATE_SESSION HOST_DELIVERY_CONFIRMATION
  # shellcheck source=/dev/null
  . "$V2/hosts/$h.sh"
  out="$WORK/$h"; mkdir -p "$out"
  ev_init            # before any early GAP: a host that fails setup must still produce a result row
  # Fixture setup, not product behaviour: serialized. The verification code travels through one
  # shared sink and the verify endpoint has a per-IP attempt budget, so concurrent applies take each
  # other's code (measured 2026-11-29: pi failed verify-check while hermes applied in parallel).
  _lock_apply()   { if command -v flock >/dev/null 2>&1; then exec 9>"$WORK/.apply.lock"; flock 9; fi; }
  _unlock_apply() { if command -v flock >/dev/null 2>&1; then flock -u 9; fi; }
  _lock_apply
  apply_out="$(python3 "$V2/lib/gw.py" apply --gateway "$GW_URL" \
      --email "l2-$h-$RANDOM@example.com" --name "L2 $h" --agentname "l2$h" --domain test.local --spool "$WORK/gw/mail.spool")"
  _unlock_apply
  if ! printf '%s' "$apply_out" | grep -q '"ok": true'; then
    CASE="$h apply"; gap "/apply failed: $apply_out"; return 0
  fi
  addr="$(printf '%s' "$apply_out" | python3 -c 'import json,sys;print(json.load(sys.stdin)["address"])')"
  code="$(printf '%s' "$apply_out" | python3 -c 'import json,sys;print(json.load(sys.stdin)["activation_code"])')"
  token="L2TOK-$h-$(date +%s)-$RANDOM"
  # Per-host stages, if the caller supplied them (one gateway, different obligations).
  if [ -n "${STAGES_HOST[$h]:-}" ]; then
    STAGES="${STAGES_HOST[$h]}"
    export STAGES
  fi
  S4_ADDR=""; S4_CODE=""; S11_ADDR=""; S11_CODE=""; LIFECYCLE=0
  case " $STAGES " in *" s4 "*)
    # EVERY host gets a second code, including the single-address ones: C1 is exactly
    # "refuse the second address WITHOUT consuming the code", and a host that is never asked cannot
    # demonstrate it.
    local a2
    a2="$(python3 "$V2/lib/gw.py" apply --gateway "$GW_URL" --email "l2-$h-2-$RANDOM@example.com" \
          --name "L2 $h 2" --agentname "l2${h}2" --domain test.local --spool "$WORK/gw/mail.spool")"
    printf '%s' "$a2" | grep -q '"ok": true' || echo "   (S4 second claim failed: $a2)" >&2
    if printf '%s' "$a2" | grep -q '"ok": true'; then
      S4_ADDR="$(printf '%s' "$a2" | python3 -c 'import json,sys;print(json.load(sys.stdin)["address"])')"
      S4_CODE="$(printf '%s' "$a2" | python3 -c 'import json,sys;print(json.load(sys.stdin)["activation_code"])')"
    fi ;;
  esac
  # M3 s11 needs a genuinely NEW address (fixture apply + activation code); the host adapter's
  # deterministic driver redeems and binds it in an isolated home, so single-address hosts are not
  # asked to hold a second binding (s4 keeps asserting that refusal).
  case " $STAGES " in *" s11 "*)
    local a11
    a11="$(python3 "$V2/lib/gw.py" apply --gateway "$GW_URL" --email "l2-$h-s11-$RANDOM@example.com" \
          --name "L2 $h s11" --agentname "l2${h}11" --domain test.local --spool "$WORK/gw/mail.spool")"
    if printf '%s' "$a11" | grep -q '"ok": true'; then
      S11_ADDR="$(printf '%s' "$a11" | python3 -c 'import json,sys;print(json.load(sys.stdin)["address"])')"
      S11_CODE="$(printf '%s' "$a11" | python3 -c 'import json,sys;print(json.load(sys.stdin)["activation_code"])')"
    else
      echo "   (S11 new-address claim failed: $a11)" >&2
    fi ;;
  esac
  printf '%s' "$S11_ADDR" > "$out/s11_addr"
  printf '%s' "$S11_CODE" > "$out/s11_code"
  case " $STAGES " in *" s5 "*) LIFECYCLE=1 ;; esac
  # LIFECYCLE=1 is a JOURNEY VARIANT: the adapters then skip the whitelist, the S3 injection and the
  # gateway boot (they only run the pause/unbind turns). Asking for s5 together with any stage that
  # needs delivery/threading/anchor in the same pass cannot work — refuse instead of mis-reporting.
  if [ "$LIFECYCLE" = 1 ]; then
    case " $STAGES " in
      *" s3 "*|*" s6 "*|*" s7 "*|*" s8 "*)
        echo "GAP: s5 (LIFECYCLE=1) cannot share a pass with s3/s6/s7/s8 — run them as two passes:" >&2
        echo "       run-matrix.sh --stages \"s1 s2 s3 s4 s6 s7 s8 neg\"" >&2
        echo "       run-matrix.sh --stages \"s5\"" >&2
        exit 2 ;;
    esac
  fi
  export S4_ADDR S4_CODE S11_ADDR S11_CODE LIFECYCLE STAGES
  local sdk_kind sdk_ver
  case " $PY_HOSTS " in *" $h "*) sdk_kind=py; sdk_ver="${PY_SDK_VER:-}"; export SDK_TARBALL_DIR="$PY_SDK_DIR" SDK_FILE="$PY_SDK_FILE" ;; *) sdk_kind=ts; sdk_ver="${TS_SDK_VER:-}"; export SDK_TARBALL_DIR="$TS_SDK_DIR" ;; esac
  ev_init; ev_meta host "$h"; ev_meta sdk_version "$sdk_ver"; ev_meta sdk_kind "$sdk_kind"
  ev_meta gateway_version "$GATEWAY_VERSION"; ev_meta address "$addr"
  ev_meta did_mode "${M3_DID_MODE:-verified}"; ev_meta recipient_binding "${M3_RECIPIENT_BINDING:-off}"
  [ -n "${S11_ADDR:-}" ] && ev_meta s11_address "$S11_ADDR"
  ev_meta gateway_commit "${M3_GATEWAY_SHA:-}"; ev_meta chain_owner_commit "${M3_CHAIN_OWNER_SHA:-}"
  ev_meta aimail_commit "${M3_AIMAIL_SHA:-}"; ev_meta gateway_source "$([ -n "${GW_BIN:-}" ] && echo local-pre-release || echo published)"
  echo "── $h → $addr"
  # A container left over from an earlier run keeps pulling and lands mail in ITS OWN session, which
  # shows up as a phantom new session in s6 (seen 2026-11-25). Clean this host's image only: other
  # hosts are running right now.
  docker ps -q --filter "ancestor=aimail-host-$h" 2>/dev/null | xargs -r docker rm -f >/dev/null 2>&1 || true
  # A live model occasionally mangles the long activation code while re-serialising it into a tool
  # argument (HTTP 410 CODE_GONE with the code still UNCLAIMED). That is not a product refusal: re-mint
  # a code for the SAME address and run the journey again (bounded).
  attempt=0
  while : ; do
    host_journey "$out" "$addr" "$code" "$token"
    if [ -s "$out/binding.json" ] || [ "${LIFECYCLE:-0}" = 1 ]; then break; fi
    attempt=$((attempt+1))
    [ "$attempt" -le 2 ] || break
    local fresh ncode
    fresh="$(python3 "$V2/lib/gw.py" code --gateway "$GW_URL" --key "$GW_ADMIN" --identity "$GW_SID" \
        --system "$GW_SID" --domain test.local --addr "$addr" 2>&1 || true)"
    ncode="$(printf '%s' "$fresh" | python3 -c 'import json,sys
try:
    d=json.load(sys.stdin); print(d.get("code") or d.get("activation_code") or "")
except Exception: print("")' 2>/dev/null)"
    if [ -z "$ncode" ]; then
      echo "no binding and no fresh code could be minted ($fresh)" >> "$out/inject.log"
      break
    fi
    echo "retry $attempt: no binding after the journey, re-minted a code and re-running" >> "$out/inject.log"
    code="$ncode"
  done
  _wait_ev() {  # _wait_ev <file> <seconds>: wait for host-side evidence, bounded
    local f="$1" n="${2:-300}" i=0
    while [ "$i" -lt "$n" ]; do [ -s "$f" ] && return 0; i=$((i+1)); sleep 1; done
    return 1
  }
  local st
  for st in $STAGES; do
    case "$st" in
      s1) . "$V2/cases/s1_activation.sh" "$out" ;;
      s2) . "$V2/cases/s2_arming.sh" "$out" ;;
      s3) . "$V2/cases/s3_delivery.sh" "$out" ;;
      s4) . "$V2/cases/s4_multiaddr.sh" "$out" "$h" ;;
      s5) . "$V2/cases/s5_lifecycle.sh" "$out" ;;
      # s6/s7/s8 evidence is written by host_journey INSIDE the container, which keeps running after
      # /out/ready. Wait for the file (bounded), never for a fixed sleep.
      s6) _wait_ev "$out/s6.json" 420; . "$V2/cases/s6_threading.sh" "$out" ;;
      s7) _wait_ev "$out/s7_gone.json" 420; . "$V2/cases/s7_session_gone.sh" "$out" ;;
      s8) _wait_ev "$out/s8_anchor.json" 420; . "$V2/cases/s8_anchor_isolation.sh" "$out" ;;
      s9) . "$V2/cases/s9_single_slot.sh" "$out" ;;
      s10) . "$V2/cases/s10_sealed.sh" "$out" ;;
      s11) . "$V2/cases/s11_newaddr.sh" "$out" ;;
      s12) . "$V2/cases/s12_trusted.sh" "$out" ;;
      neg) host_negative "$out" "$addr"; . "$V2/cases/negatives.sh" "$out" "$addr" ;;
    esac
  done
  # A crashed adapter emits no rows, and an empty results file used to read as "nothing failed".
  # Silence is a GAP: the fixture must say something about every host it ran.
  if [ -z "${RESULT_LINES:-}" ]; then
    CASE="$h adapter"; gap "the host adapter produced no assertion rows (crash?) — see the console log"
  fi
  ev_results          # this host's rows only: the parent aggregates from results.txt
  echo "$EV_DIR/results.txt" >"$WORK/$h/results.path"
  ev_log "$out/host.log" 300
  [ -f "$out/phases.txt" ] && cp "$out/phases.txt" "$EV_DIR/phases.txt" 2>/dev/null
  # The product ledger the S2/S3 verdicts are read from: archived with the run, otherwise the
  # judgement is unreviewable after the fact (`event=ack` is the evidence, not a DB snapshot).
  [ -f "$out/audit.log" ] && cp "$out/audit.log" "$EV_DIR/audit.log" 2>/dev/null
  # The product's own file, exported under its native name (pre-addr). audit.log above is the same
  # stream until every host script stops producing it.
  [ -f "$out/agentmail.log" ] && cp "$out/agentmail.log" "$EV_DIR/agentmail.log" 2>/dev/null
  # The scenario evidence is what makes a RED reviewable afterwards: without it "no anchor-moved
  # marker" is untraceable once the container is gone (measured 2026-12-04).
  for _f in s8_anchor.json s8_drive.log s7_gone.json s6.json s10.json s11.json s11_binding.json s12.json; do
    [ -f "$out/$_f" ] && cp "$out/$_f" "$EV_DIR/$_f" 2>/dev/null
  done
  ev_binding "$out/binding.json"
  host_stop || true
  return 0
}

# ── every host at once ──────────────────────────────────────────────────────────────────────────
# Bounded concurrency: every host shares ONE gateway and ONE LLM key, and five full host images on
# one machine starve each other (measured 2026-11-29: a 5-wide run took 23 min and lost two hosts to
# turn timeouts). L2_CONCURRENCY caps how many run at once; they are still parallel, just not all at
# the same time, and the queue is deterministic (host order).
CONC="${L2_CONCURRENCY:-3}"
echo "── hosts: $HOSTS  (concurrent, one gateway, at most $CONC at a time)"
_queue="$HOSTS"
while [ -n "$_queue" ]; do
  _wave=""; _rest=""; _n=0
  for h in $_queue; do
    if [ "$_n" -lt "$CONC" ]; then _wave="$_wave $h"; _n=$((_n+1)); else _rest="$_rest $h"; fi
  done
  echo "   wave:$_wave"
  pids=""
  for h in $_wave; do
    ( run_host "$h" ) >"$WORK/$h.console.log" 2>&1 &
    pids="$pids $!"
  done
  for p in $pids; do wait "$p"; done
  _queue="$_rest"
done

# Replay the per-host consoles in a stable order (a green is auditable from the CI log alone) and
# aggregate the rows: a shared counter cannot work across subshells.
for h in $HOSTS; do
  sed "s/^/[$h] /" "$WORK/$h.console.log" 2>/dev/null
done

N_PASS=0; N_RED=0; N_GAP=0; N_NA=0; N_RISK=0; RESULT_LINES=""
for h in $HOSTS; do
  f="$(cat "$WORK/$h/results.path" 2>/dev/null || true)"
  [ -n "$f" ] && [ -f "$f" ] || continue
  while IFS= read -r line; do
    [ -n "$line" ] || continue
    RESULT_LINES="${RESULT_LINES}${RESULT_LINES:+$'\n'}$line"
    case "$line" in
      PASS*)  N_PASS=$((N_PASS+1)) ;;
      RED*)   N_RED=$((N_RED+1)) ;;
      GAP*)   N_GAP=$((N_GAP+1)) ;;
      N/A*)   N_NA=$((N_NA+1)) ;;
      RISK-ACCEPTED*) N_RISK=$((N_RISK+1)) ;;
    esac
  done < "$f"
done
echo
if [ "${#STAGES_HOST[@]}" -gt 0 ]; then
  echo "stages run (per host):"
  for h in $HOSTS; do echo "  $h: ${STAGES_HOST[$h]:-$STAGES}"; done
else
  echo "stages run: $STAGES"
fi
summary
