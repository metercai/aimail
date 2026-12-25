#!/usr/bin/env bash
# One command that produces the release decision for the SSE-V2 contract work.
#
# It is deliberately NOT a pass/fail wrapper: it runs every host × stage, prints the matrix, and keeps the
# N/A / EXEMPTED markers separate from green, because the owner ruled that host-identity limitations are
# recorded, not silently turned into passes (see docs/qa/RELEASE-CRITERIA.md R2/R4).
#
# Usage:  bash tests/L2/hosts/run-release-gate.sh [--only dsh,hermes] [--quick] [--serial]
#
# Execution model (2026-12-01): ONE gateway, every host concurrently — the same shape as production
# and the way run-matrix.sh already worked. The gate used to call the matrix once per host×stage set
# (13 sequential runs, 13 gateways, ~40 s of SDK build + gateway boot each). Now it makes ONE call and
# gives each host its own stage list, because the obligations differ per host (pi has no allocatable
# session; s8 has evidence on three hosts). --serial keeps the old path for bisecting a flaky host.
set -uo pipefail
V2="$(cd "$(dirname "$0")" && pwd)"
cd "$V2/../../.." || exit 1
ROOT="$(pwd)"
set -a; [ -f /home/ubuntu/.hermes/profiles/verifier/.env ] && . /home/ubuntu/.hermes/profiles/verifier/.env; set +a
export LLM_API_KEY="${LLM_API_KEY:-$XIAOMI_API_KEY}"
OUT="${OUT:-/tmp/l2-release-gate}"; mkdir -p "$OUT"
ONLY=""; QUICK=0; SERIAL=0
while [ $# -gt 0 ]; do
  case "$1" in
    --only) ONLY="$2"; shift 2 ;;
    --quick) QUICK=1; shift ;;
    --serial) SERIAL=1; shift ;;
    *) echo "unknown arg $1"; exit 2 ;;
  esac
done

i=0
row() {  # row <sdk> <host> <stages> <label>
  local sdk="$1" host="$2" stages="$3" label="$4" hp sp
  case ",${ONLY}," in *,*) [ -n "$ONLY" ] && { case ",$ONLY," in *",$host,"*) ;; *) return 0 ;; esac; } ;; esac
  i=$((i+1)); hp=$((18440 + i*2)); sp=$((12940 + i*2))
  local log="$OUT/$sdk-$host-$label.log"
  echo "── $sdk / $host  [$label]  stages=[$stages]  ports $hp/$sp"
  GW_HTTP_PORT=$hp GW_SMTP_PORT=$sp timeout 3000 \
    bash "$V2/run-matrix.sh" --sdk "$sdk" --host "$host" --stages "$stages" >"$log" 2>&1
  local rc=$?
  printf '   rc=%s  %s\n' "$rc" "$(grep -aoE 'PASS=[0-9]+ RED=[0-9]+ GAP=[0-9]+' "$log" | tail -1)"
}

# ── the matrix itself: one gateway, all hosts at once ───────────────────────────────────────────
# Stage lists per host, in obligation terms:
#   s1 s2 s3 s4 neg   every host (activation, arming, delivery, address model, name negatives)
#   s6                every host (C8; the allocation half is N/A on S-class hosts, decided in the case)
#   s7                hosts that can prove a redirect (C17; pi's obligation is vacuous, hermes/deerflow
#                     derive the session from the root)
#   s8                hosts with an anchor-isolation hook (C16)
_ALL_HOSTS="dsh pi openclaw hermes deerflow"
if [ "$QUICK" = 1 ]; then
  _STAGE_MAP="dsh:s1 s2 s3 s4 neg;pi:s1 s2 s3 s4 neg;openclaw:s1 s2 s3 s4 neg;hermes:s1 s2 s3 s4 neg;deerflow:s1 s2 s3 s4 neg"
else
  # s6/s7/s8 are gone (owner ruling 2026-12-04): the session mapping is defined by the SDK decision
  # model plus the host's own callbacks, so a check that counts host-internal sessions re-judges a
  # rule the contract no longer states. S1-S4, S9 and neg stay: they are the product surface.
  # M3 s10/s11/s12 join the full map (Q9: all five hosts); quick stays s1–s4+neg.
  # s11 activates a second address under the same Host and therefore grows the client membership
  # set. Run it last, after the mail/ack stages, so those stages sign the membership state they loaded.
  _STAGE_MAP="dsh:s1 s2 s3 s4 neg s9 s10 s12 s11;pi:s1 s2 s3 s4 neg s9 s10 s12 s11;openclaw:s1 s2 s3 s4 neg s9 s10 s12 s11;hermes:s1 s2 s3 s4 neg s9 s10 s12 s11;deerflow:s1 s2 s3 s4 neg s9 s10 s12 s11"
fi

_hosts_for_run() {
  local h out=""
  for h in $_ALL_HOSTS; do
    case ",${ONLY}," in *,*) [ -n "$ONLY" ] && { case ",$ONLY," in *",$h,"*) ;; *) continue ;; esac; } ;; esac
    out="$out $h"
  done
  printf '%s' "${out# }"
}

if [ "$SERIAL" = 0 ]; then
  _RUN_HOSTS="$(_hosts_for_run)"
  if [ -z "$_RUN_HOSTS" ]; then
    echo "no host selected (--only '$ONLY' matched none of: $_ALL_HOSTS)"; exit 2
  fi
  echo "════ L2 matrix — one gateway, hosts: $_RUN_HOSTS (concurrency: ${L2_CONCURRENCY:-3})"
  : > "$OUT/matrix.log"
  # The matrix and the C15 lease use DISJOINT gateways/ports (18440/12940 vs 18590/12590), and the
  # lease rows carry the `[gw]` prefix into the same aggregate, so both can run at once without
  # dropping or weakening a single case.
  (
    GW_HTTP_PORT="${GW_HTTP_PORT:-18440}" GW_SMTP_PORT="${GW_SMTP_PORT:-12940}" \
      bash "$V2/run-matrix.sh" --sdk all --host "$_RUN_HOSTS" --stages-by-host "$_STAGE_MAP" \
      2>&1 | tee -a "$OUT/matrix.log"
    echo "${PIPESTATUS[0]}" > "$OUT/matrix.rc"
  ) &
  _matrix_pid=$!
else
  echo "════ L2 matrix — SERIAL mode (legacy path, one gateway per row)"
  i=0
  row() {  # row <sdk> <host> <stages> <label>
    local sdk="$1" host="$2" stages="$3" label="$4" hp sp
    case ",${ONLY}," in *,*) [ -n "$ONLY" ] && { case ",$ONLY," in *",$host,"*) ;; *) return 0 ;; esac; } ;; esac
    i=$((i+1)); hp=$((18440 + i*2)); sp=$((12940 + i*2))
    local log="$OUT/$sdk-$host-$label.log"
    echo "── $sdk / $host  [$label]  stages=[$stages]  ports $hp/$sp"
    GW_HTTP_PORT=$hp GW_SMTP_PORT=$sp timeout 3000 \
      bash "$V2/run-matrix.sh" --sdk "$sdk" --host "$host" --stages "$stages" >"$log" 2>&1
    local rc=$?
    printf '   rc=%s  %s\n' "$rc" "$(grep -aoE 'PASS=[0-9]+ RED=[0-9]+ GAP=[0-9]+' "$log" | tail -1)"
  }
  echo "════ L2 (s1-s4 + neg)"
  row ts dsh      "s1 s2 s3 s4 neg" l2
  row ts pi       "s1 s2 s3 s4 neg" l2
  row ts openclaw "s1 s2 s3 s4 neg" l2
  row py hermes   "s1 s2 s3 s4 neg" l2
  row py deerflow "s1 s2 s3 s4 neg" l2
  if [ "$QUICK" = 0 ]; then
    echo
    echo "════ C8 (s6)"
    row ts dsh      "s1 s6" c8
    row ts openclaw "s1 s6" c8
    row py hermes   "s1 s6" c8
    row py deerflow "s1 s6" c8
    row ts pi       "s1 s6" c8
    echo
    echo "════ C17 (s7)"
    row ts dsh      "s1 s6 s7" c17
    row py hermes   "s1 s6 s7" c17
    row py deerflow "s1 s6 s7" c17
    echo
    echo "════ C16 (s8)"
    row ts dsh      "s1 s8" c16
    row ts openclaw "s1 s8" c16
    row py deerflow "s1 s8" c16
  fi
fi

# ── C15 lease (附 C.1): the clauses a host journey cannot judge ─────────────────────────────────
# The journey's s9 can only prove C1.1 from the outside (the host is the holder, and the harness
# cannot present its client id). C1.4/C1.5/C1.7 are about the holder's own behaviour, so they need
# a slot we hold ourselves — a throwaway gateway plus one address, ~40 s in quick mode, ~5 min with
# the TTL probe. Rows are prefixed `[gw]` and land in the same aggregate, so a RED here is a RED in
# the verdict table and in the triage list; nothing here can turn a red into a note.
lease_gate() {
  local args=""
  [ "$QUICK" = 1 ] && args="--skip-ttl"
  # Both the matrix gateway and this throwaway lease gateway start an M3 chain-owner + dnsmasq.
  # They run concurrently, so they need distinct fixture ports as well as distinct HTTP/SMTP ports.
  local lease_chain_port=$(( ${M3_CHAIN_PORT:-18081} + 101 ))
  local lease_dns_port=$(( ${M3_DNS_PORT:-15353} + 101 ))
  # Lease and matrix gateways have separate chain-owner/keyvaults, so they must not share
  # the same did:web ServiceID: each prepare rewrites did.json for its own generated keys.
  local lease_service_id="${M3_LEASE_SERVICE_ID:-${M3_SERVICE_ID:-did:web:raw.githubusercontent.com:metercai:chain-sdk:l2-did-fixture-v8}-lease}"
  local lease_did_branch="${M3_LEASE_DID_DOC_GITHUB_BRANCH:-${M3_DID_DOC_GITHUB_BRANCH:-l2-did-fixture-v8}-lease}"
  OUT="$OUT/lease" GW_HTTP_PORT="${LEASE_HTTP_PORT:-18590}" GW_SMTP_PORT="${LEASE_SMTP_PORT:-12590}" \
    M3_CHAIN_PORT="$lease_chain_port" M3_DNS_PORT="$lease_dns_port" \
    M3_SERVICE_ID="$lease_service_id" M3_DID_DOC_GITHUB_BRANCH="$lease_did_branch" \
    bash "$V2/lease-conformance.sh" $args 2>&1 | tee "$OUT/gw-lease.log" \
    | sed -E 's/^/[gw] /' | tee -a "$OUT/matrix.log"
}
lease_gate &
_lease_pid=$!
wait "$_matrix_pid" || true
wait "$_lease_pid" || true
rc=$(cat "$OUT/matrix.rc" 2>/dev/null || echo 1)
echo "   matrix rc=$rc (full log: $OUT/matrix.log)"
echo "════ verdict table (green here is what R2/R4 read)"
if [ "$SERIAL" = 0 ]; then
  # Concurrent mode has no per-row logs: the rows live in the aggregate, one line per assertion with
  # a `[host]` prefix. Count them per host so the table reads the same as in serial mode.
  _hosts="$(grep -aoE '^\[[a-z]+\] ' "$OUT/matrix.log" 2>/dev/null | tr -d '[] ' | sort -u | tr '\n' ' ')"
  # TOTAL is summed from the rows this table just printed, hosts AND [gw]. It used to be the matrix's
  # own summary line, which only counts host rows — that printed `TOTAL RED=0` directly above four
  # [gw] RED rows, i.e. exactly the shape of a laundered red.
  _TP=0; _TR=0; _TG=0; _TN=0; _TK=0
  for h in $_hosts; do
    _p=$(grep -acE "^\[$h\] PASS" "$OUT/matrix.log" 2>/dev/null || true)
    _r=$(grep -acE "^\[$h\] RED" "$OUT/matrix.log" 2>/dev/null || true)
    _g=$(grep -acE "^\[$h\] GAP" "$OUT/matrix.log" 2>/dev/null || true)
    _n=$(grep -acE "^\[$h\] N/A" "$OUT/matrix.log" 2>/dev/null || true)
    _k=$(grep -acE "^\[$h\] RISK-ACCEPTED" "$OUT/matrix.log" 2>/dev/null || true)
    printf '%-32s PASS=%-3s RED=%-3s GAP=%-3s N/A=%-3s RISK-ACCEPTED=%s\n' \
      "$h" "${_p:-0}" "${_r:-0}" "${_g:-0}" "${_n:-0}" "${_k:-0}"
    _TP=$((_TP + ${_p:-0})); _TR=$((_TR + ${_r:-0})); _TG=$((_TG + ${_g:-0}))
    _TN=$((_TN + ${_n:-0})); _TK=$((_TK + ${_k:-0}))
  done
  printf '%-32s PASS=%-3s RED=%-3s GAP=%-3s N/A=%-3s RISK-ACCEPTED=%s\n' \
    "TOTAL (hosts + gateway)" "$_TP" "$_TR" "$_TG" "$_TN" "$_TK"
else
  for f in "$OUT"/*.log; do
    [ -f "$f" ] || continue
    printf '%-32s %s\n' "$(basename "$f" .log)" \
      "$(grep -aoE 'PASS=[0-9]+ RED=[0-9]+ GAP=[0-9]+' "$f" | tail -1)"
  done
fi
echo
echo "════ every RED/GAP (grouped, for triage)"
if [ "$SERIAL" = 0 ]; then
  grep -ahE "^\[[a-z]+\] (RED|GAP)" "$OUT/matrix.log" 2>/dev/null \
    | sed -E 's/^\[[a-z]+\][[:space:]]+//' | sed 's/[[:space:]]\+/ /g' | sort | uniq -c | sort -rn | head -30
else
  grep -ahE "^RED|^GAP" "$OUT"/*.log 2>/dev/null | sed 's/^[[:space:]]*//' | sort | uniq -c | sort -rn | head -30
fi
echo
cat <<'NOTE'
Reminder of what this table does NOT decide:
  * pi / C8, pi / C17, openclaw / C8 are host-session-identity items: N/A or EXEMPTED only with the owner's
    written signature recorded in GATE.md. Green here never overrides that.
  * C17 (dsh/hermes/deerflow) is defect P0-1 and stays RED until the SDK routes around a vanished session.
NOTE
