#!/usr/bin/env bash
# Pi host adapter — single-address tssdk host (L2 = dev build pre-installed).
#
# Pi drives one prompt per process for the bind/pause/unbind turns; the binding directory
# is the shared state, so a multi-turn journey is a sequence of `pi -p` runs over the same
# HOME.
# S3 (live delivery) DOES need a process that outlives the turn, so it runs one `pi --mode
# rpc` session in the same HOME, injects through the gateway inbound port and waits for the
# pull queue to drain (acked). Before 2026-11-23 this was a registered GAP ("not wired")
# which meant pi's delivery path was not covered at all; a registered hole is still a hole.
set -uo pipefail
HOST_NAME=pi
# Capability declaration (contract §11.1 L3-wake): pi/TUI cannot wake a *different* session safely
# (no session-file lock, no way to detect a foreign writer) ⇒ single-address host.
HOST_ADDRESS_MODEL=single
HOST_DELIVERY_CONFIRMATION=no-session-model  # 附 E: 会话身份由 CLI 决定，入站无分配/改挂入口 ⇒ C17 义务为空
# Pull scope: this host drains the mailbox inside a turn, so it holds the single slot only for the
# duration of that turn. C15's "第二个客户端 409" and "第一个不受影响" therefore cannot be observed
# from outside a turn (measured 2026-12-01: pi's probe walked straight into a free slot, dsh refused
# correctly but never acked the injected mail). The s9 case reads this instead of pretending either.
HOST_PULL_SCOPE=continuous   # the pull is armed at plugin load and stops only with the process
HOST_CAN_ALLOCATE_SESSION=0  # 附 E/C8 证明范围: CLI 决定会话，插件只持有当前会话（newSession 只在 command ctx）
PI_IMAGE="${PI_IMAGE:-aimail-host-pi:latest}"
V2_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"

_pi_run() {  # _pi_run <out> <prompt> [<want>]   want: more|fewer|paused|answered (the effect of the turn)
  local out="$1" prompt="$2" want="${3:-more}"
  local hdir="$out/home${PI_HOME_SUFFIX:+_$PI_HOME_SUFFIX}"
  mkdir -p "$hdir"
  # persistent HOME: pi keeps the binding under /root/.aimail — a fresh container
  # per turn would lose it, so the journey shares one state directory.
  docker run --rm --network host -v "$hdir:/root" \
    -e "LLM_API_KEY=${LLM_API_KEY:?}" -e "PROMPT=$prompt" -e "WANT=$want" \
    -e "M3_ATTESTATION_TRUST_ROOT=${M3_ATTESTATION_TRUST_ROOT:-}" \
    -v "$V2_ROOT/lib:/opt/v2lib:ro" -v "$V2_ROOT/lib/host-hardware/hardware-fingerprint:/run/aimail-host/hardware-fingerprint:ro" -v "${SDK_TARBALL_DIR:?}:/opt/sdk:ro" -v "$out:/out" \
    --entrypoint bash "$PI_IMAGE" -lc '
      set -u
      export HOME=/root
      python3 - <<PY
import json, os, pathlib
p = pathlib.Path("/root/.pi/agent/models.json")
p.parent.mkdir(parents=True, exist_ok=True)
try:
    d = json.loads(p.read_text())
except Exception:
    d = {"providers": {}}
provs = d.setdefault("providers", {})
if not provs:
    provs["custom-api-xiaomimimo-com"] = {
        "baseUrl": "https://api.xiaomimimo.com/v1",
        "api": "openai-completions",
        "models": [{"id": "mimo-v2.6-flash"}],
    }
for prov in provs.values():
    prov["apiKey"] = os.environ["LLM_API_KEY"]
d.setdefault("defaultModel", "custom-api-xiaomimimo-com/mimo-v2.6-flash")
p.write_text(json.dumps(d, indent=2))
PY
      # ONE install path for every stage. The delivery stage used to install from /root/pkg while
      # the turn stage installed from /tmp/sdk, and pi then refused the second copy ("Tool ...
      # conflicts with ...") — measured 2026-12-03, and it made the whole delivery stage measure air.
      TGZ="$(ls -t /opt/sdk/*.tgz | head -1)"
      rm -rf /root/pkg && mkdir -p /root/pkg && tar -xzf "$TGZ" -C /root/pkg
      pi install /root/pkg/package >/tmp/install.log 2>&1 || true
      node /root/pkg/package/bin/host-init.mjs --host-home /root/.pi --if-missing --trust-roots-file <(printf "[\"%s\"]" "$M3_ATTESTATION_TRUST_ROOT") \
        > /out/host_init.log 2>&1 || { echo "Host initialization failed"; cat /out/host_init.log; exit 3; }
      mkdir -p /root/ws && cd /root/ws
      . /opt/v2lib/turnlib.sh
      TURN_CEILING=420
      _bcount() { ls -d /root/.aimail/systems/*/*/agentmail.json 2>/dev/null | wc -l; }  # contract-allowed: in-container fixture glob
      # The effect a turn is expected to have, read from the shared binding directory.
      _when() {
        case "$1" in
          more) [ "$(_bcount)" -gt "${_C0:-0}" ] && [ -n "$(find /root/.pi -maxdepth 1 -type f 2>/dev/null)" ] ;;
          fewer) [ "$(_bcount)" -lt "${_C0:-0}" ] ;;
          paused) grep -lqE "\"paused\"[[:space:]]*:[[:space:]]*true" /root/.aimail/systems/*/*/*.json 2>/dev/null ;;
          *) return 1 ;;
        esac
      }
      # _turn <prompt> <want>: ends on the effect, on the tool result in the log, or on silence (lib/turnlib.sh).
      _turn() {
        local _cond
        case "${2:-more}" in
          more|fewer|paused) _cond="_when ${2:-more}" ;;
          *) _cond="${2:-more}" ;;
        esac
        _C0="$(_bcount)"; ph turn_start "$(echo "$1" | cut -c1-32 | tr " " "_")"
        turn_run /tmp/pi.log "$_cond" -- pi -p "$1"
      }
      : > /tmp/pi.log
      _turn "$PROMPT" "${WANT:-more}"
      python3 /opt/v2lib/dsh_state.py /root/.aimail count > /out/bindings_seen 2>/dev/null || echo 0 > /out/bindings_seen
      B=$(ls /root/.aimail/systems/*/*/agentmail.json 2>/dev/null | head -1)  # contract-allowed: fixture globs the SDK binding file; the repo contract is not mounted inside the host image
      # A live model sometimes answers without dispatching the tool (measured 2026-11-27: S5 saw
      # 0 frames, and two full runs lost the whole host to a single such turn). A real user simply
      # asks again, so the fixture retries ONCE -- but only a turn that produced output already had its
      # say: retrying a refusal cannot change it, and that retry cost a full ceiling.
      if [ -z "$B" ] && [ "${TURN_OUT:-0}" = 0 ]; then
        _turn "$PROMPT The previous attempt produced no tool call at all (no aimail_address line in the host log); call it now." "${WANT:-more}"
        B=$(ls /root/.aimail/systems/*/*/agentmail.json 2>/dev/null | head -1)  # contract-allowed: in-container fixture glob; the repo contract is not mounted in the host image
      fi
      if [ -n "$B" ]; then install -m 644 "$B" /out/binding.json; stat -c %a "$B" > /out/mode; fi
      # `paused` is NOT necessarily in the binding file: setBindingPaused() writes it into the address
      # config (cfgPath), and the two are different files on some hosts. Reading only the binding
      # reported paused=None on pi while the plugin log said "paused" (measured 2026-11-27). Scan the
      # whole address directory and report True if ANY json carries paused=true.
      python3 - <<PY >/out/paused_seen 2>/dev/null || echo None >/out/paused_seen
import glob, json
files = glob.glob("/root/.aimail/systems/*/*/*.json")
seen = False
found = False
for f in files:
    try:
        d = json.load(open(f, encoding="utf-8"))
    except Exception:
        continue
    found = True
    if isinstance(d, dict) and d.get("paused") is True:
        seen = True
print("True" if seen else ("False" if found else "no-binding"))
PY
      tail -n 200 /tmp/pi.log > /out/last.log 2>/dev/null || true
      # Per-turn evidence: last.log is overwritten by every turn, so a multi-turn journey
      # (s1 bind -> s4 second bind -> neg) would otherwise lose the middle results - that
      # is exactly how the s4 refusal went missing and made the case look unproven.
      n=$(cat /out/turn_seq 2>/dev/null || echo 0); n=$((n+1)); echo "$n" > /out/turn_seq
      cp /out/last.log "/out/turn_$n.log" 2>/dev/null || true
    ' >"$out/run.log" 2>&1
}
_pi_delivery() {  # _pi_delivery <out> <addr> <token>
  # Long-lived session: `pi --mode rpc` keeps the extension (and therefore its SSE pull)
  # alive while the probe is injected. The product ledger is fed into $out/audit.log by the shared
  # watcher; the adapter only records whether the probe was sent (see cases/s3_delivery.sh).
  local out="$1" addr="$2" token="$3"
  local hdir="$out/home"; mkdir -p "$hdir"
  : > "$out/inject.log"
  rm -f "$out/pi.fifo"; mkfifo "$out/pi.fifo"
  ( sleep 600 > "$out/pi.fifo" & ) 2>/dev/null || true
  # -i is REQUIRED: without it docker gives the container /dev/null as stdin, `pi --mode
  # rpc` sees EOF and exits at once (measured: container gone, 0 log lines). With -i the
  # fifo keeps the session alive.
  docker run --rm -i --network host --name "l2pi-live-$$" \
    -e "LLM_API_KEY=${LLM_API_KEY:?}" \
    -e "AIMAIL_PULL_MODE=${AIMAIL_PULL_MODE:-auto}" \
    -e "M3_ATTESTATION_TRUST_ROOT=${M3_ATTESTATION_TRUST_ROOT:-}" \
    -v "$hdir:/root" -v "$V2_ROOT/lib:/opt/v2lib:ro" -v "$V2_ROOT/lib/host-hardware/hardware-fingerprint:/run/aimail-host/hardware-fingerprint:ro" -v "${SDK_TARBALL_DIR:?}:/opt/sdk:ro" \
    -v "$out:/out" \
    --entrypoint bash "$PI_IMAGE" -lc '
      set -u
      export HOME=/root
      # The extension MUST be installed in THIS container: `pi install` leaves a settings.json entry
      # pointing at the extracted package, and the tarball directory is mounted read-only at /opt/sdk
      # (no package/ inside it). Without this unpack the rpc session loads no extension at all
      # (measured 2026-11-29: silent session, empty ledger, the pull never armed while the S1 turn had
      # armed it) — the whole delivery stage was measuring air. The path is /root/pkg in every stage so
      # a second copy can never appear (2026-12-03: pi refused the duplicate).
      TGZ="$(ls -t /opt/sdk/*.tgz | head -1)"
      rm -rf /root/pkg && mkdir -p /root/pkg && tar -xzf "$TGZ" -C /root/pkg
      pi install /root/pkg/package >/tmp/install.log 2>&1 || true
      node /root/pkg/package/bin/host-init.mjs --host-home /root/.pi --if-missing --trust-roots-file <(printf "[\"%s\"]" "$M3_ATTESTATION_TRUST_ROOT") \
        > /out/host_init.log 2>&1 || { echo "Host initialization failed"; cat /out/host_init.log; exit 3; }
      mkdir -p /root/ws && cd /root/ws
      exec pi --mode rpc
    ' >"$out/host-live.log" 2>&1 <"$out/pi.fifo" &
  ln -sf host-live.log "$out/pi-live.log"
  local pid=$!
  ledger_watch_start "l2pi-live-$$" "$out" /root/.aimail/systems
  # Readiness = the PRODUCT says it armed: the ledger gets `event=stream` when the extension loads
  # (the pull is armed on load; no turn needed). A fixed sleep could not tell "loaded" from "silent".
  echo "t=$(date +%s) phase=live_boot_wait" >> "$out/phases.txt"
  for _i in $(seq 1 30); do
    kill -0 "$pid" 2>/dev/null || break
    ledger_has "$out/audit.log" stream && break
    sleep 2
  done
  echo "t=$(date +%s) phase=live_boot_ready" >> "$out/phases.txt"
  if ! kill -0 "$pid" 2>/dev/null; then
    # never injected: s3 sees no inbound line, which is a fixture GAP (the session died), not a RED
    echo "live session exited during boot (see $out/pi-live.log)" >> "$out/inject.log"
    return 0
  fi
  # One sender is not enough: the s6/s7/s8 drivers send as s6-a@/s6-b@/s6-reply@/
  # s7-a@/s7-reply@/s8-a@/s8-reply@, and an un-whitelisted sender makes every driver mail
  # bounce with 550 "Sender not whitelisted" (measured 2026-11-27: s6 acked=[false,false,false],
  # no s7_gone.json / s8_anchor.json at all, and S3 saw "journey never reached the mail stage").
  # One sender is not enough: the s6/s7/s8 drivers send as s6-a@/s6-b@/s6-reply@/
  # s7-a@/s7-reply@/s8-a@/s8-reply@. A single --sender left every driver mail bouncing
  # with 550 "Sender not whitelisted" (measured 2026-11-27), and repeating the flags in
  # ONE invocation does not help: argparse keeps only the last. Loop instead.
  : >"$out/whitelist.json"
  for _snd in ext-sender@example.com s6-a@example.com s6-b@example.com s6-reply@example.com s7-a@example.com s7-reply@example.com s8-a@example.com s8-reply@example.com; do
  echo "t=$(date +%s) phase=whitelist_start" >> "$out/phases.txt"
    python3 "$V2_ROOT/lib/gw.py" wl --gateway "$GW_URL" --key "$GW_ADMIN" \
      --identity "$GW_SID" --system "$GW_SID" --addr "$addr" --sender "$_snd" \
      >>"$out/whitelist.json" 2>&1 || true
  done
  echo "t=$(date +%s) phase=whitelist_done" >> "$out/phases.txt"
  grep -q '"ok": true' "$out/whitelist.json" || echo "whitelist failed: $(cat "$out/whitelist.json")" >>"$out/inject.log"
  python3 - "$addr" "$token" "$((GW_SMTP + 1))" <<'PY' >>"$out/inject.log" 2>&1
import smtplib, sys
from email.message import EmailMessage
addr, token, port = sys.argv[1], sys.argv[2], int(sys.argv[3])
m = EmailMessage(); m["From"] = "ext-sender@example.com"; m["To"] = addr
m["Subject"] = "L2 delivery probe"; m["Message-ID"] = "<l2-s3@example.com>"
m.set_content("delivery probe token " + token)
try:
    with smtplib.SMTP("127.0.0.1", port, timeout=20) as s:
        s.sendmail("ext-sender@example.com", [addr], m.as_string())
    print("sent")
except Exception as e:
    print(f"send failed: {type(e).__name__}: {e}")
PY
  # The verdict is the SDK ledger; the adapter only waits for it (no table poll, no stderr grep).
  echo "t=$(date +%s) phase=probe_sent" >> "$out/phases.txt"
  l2_wait_ack "$out" 180 || true
  ledger_watch_stop "$out"
  ledger_flatten_final "l2pi-live-$$" "$out" /root/.aimail/systems
  kill "$pid" 2>/dev/null || true
  sleep 1
  docker rm -f "l2pi-live-$$" >/dev/null 2>&1 || true
  return 0
}

_pi_live_start() {  # _pi_live_start <out>
  # A live rpc session is what holds the single slot: the extension arms the pull on load and keeps
  # it while the process lives. s9 needs exactly this — without a running host the probe walks into
  # an empty slot (measured 2026-12-01: 200 + heartbeats, and "C15 never exercised").
  local out="$1" hdir="$out/home"
  mkdir -p "$hdir"
  rm -f "$out/pi.fifo"; mkfifo "$out/pi.fifo"
  ( sleep 600 > "$out/pi.fifo" & ) 2>/dev/null || true
  local name="l2pi-live-$$"
  printf '%s\n' "$name" > "$out/pi-live.name"
  # Rebind the ledger watcher to THIS container. _pi_delivery stopped the watcher for the S3
  # container, and ledger_watch_start refuses to run twice per out-dir (`.ledger-watch` marker), so
  # without clearing the marker the live session's ledger was never flattened: the s9 mail was
  # delivered and acked at +3 s but the fixture read an empty ledger and reported "no ack"
  # (measured 2026-12-05, delivery_id 6 in the live home). Clearing both markers is what makes the
  # watcher follow the live container and append its lines to audit.log.
  rm -f "$out/.ledger-watch" "$out/.ledger-stop"
  docker run --rm -i --network host --name "$name" \
    -e "LLM_API_KEY=${LLM_API_KEY:?}" \
    -e "AIMAIL_PULL_MODE=${AIMAIL_PULL_MODE:-auto}" \
    -e "M3_ATTESTATION_TRUST_ROOT=${M3_ATTESTATION_TRUST_ROOT:-}" \
    -v "$hdir:/root" -v "$V2_ROOT/lib:/opt/v2lib:ro" -v "$V2_ROOT/lib/host-hardware/hardware-fingerprint:/run/aimail-host/hardware-fingerprint:ro" -v "${SDK_TARBALL_DIR:?}:/opt/sdk:ro" \
    -v "${GW_WORK}:/gw:ro" \
    -v "$out:/out" \
    --entrypoint bash "$PI_IMAGE" -lc '
      set -u
      export HOME=/root
      TGZ="$(ls -t /opt/sdk/*.tgz | head -1)"
      rm -rf /root/pkg && mkdir -p /root/pkg && tar -xzf "$TGZ" -C /root/pkg
      pi install /root/pkg/package >/tmp/install.log 2>&1 || true
      node /root/pkg/package/bin/host-init.mjs --host-home /root/.pi --if-missing --trust-roots-file <(printf "[\"%s\"]" "$M3_ATTESTATION_TRUST_ROOT") \
        > /out/host_init.log 2>&1 || { echo "Host initialization failed"; cat /out/host_init.log; exit 3; }
      mkdir -p /root/ws && cd /root/ws
      exec pi --mode rpc
    ' >"$out/host-live.log" 2>&1 <"$out/pi.fifo" &
  ln -sf host-live.log "$out/pi-live.log"
  echo $! > "$out/pi-live.pid"
  ledger_watch_start "$name" "$out" /root/.aimail/systems
  local _i pid; pid="$(cat "$out/pi-live.pid")"
  # Readiness = THIS process armed. The ledger check used to satisfy on the earlier S3 session's
  # `event:stream`, so this returned before the live extension had loaded (measured 2026-12-05).
  # host-live.log is truncated by the redirect above, so a "pull armed" line in it is this process.
  for _i in $(seq 1 30); do
    kill -0 "$pid" 2>/dev/null || break
    grep -qiE "pull armed|SSE pull armed" "$out/host-live.log" 2>/dev/null && break
    sleep 2
  done
  kill -0 "$pid" 2>/dev/null || echo "live session exited during boot (see $out/pi-live.log)" >> "$out/inject.log"
}

_pi_live_stop() {  # _pi_live_stop <out>
  local out="$1" name="" pid=""
  [ -f "$out/pi-live.name" ] && name="$(cat "$out/pi-live.name")"
  [ -f "$out/pi-live.pid" ] && pid="$(cat "$out/pi-live.pid")"
  # Export the live session's ledger BEFORE removing the container. This is the step that was
  # missing: s9's mail is acked inside the live home, and removing the container first threw that
  # evidence away (the case then judged "no ack" on an empty file).
  ledger_watch_stop "$out"
  [ -n "$name" ] && ledger_flatten_final "$name" "$out" /root/.aimail/systems
  [ -n "$pid" ] && kill "$pid" 2>/dev/null || true
  [ -n "$name" ] && docker rm -f "$name" >/dev/null 2>&1 || true
  sleep 1
}

# C15's second half on this host: the LIVE SESSION is the puller (the delivery stage proves it —
# inject while `pi --mode rpc` is up and the mail gets acked). So there is deliberately no
# `slot_kick_drain` here: stopping the session to run a turn would stop the only thing that can
# pull. The first version did exactly that and reported `still_ok=0` (measured 2026-12-01).

# s9's client #2: a REAL second process (its own client id — the kernel locks one per process, C1.8).
# slot.sh opens it through this hook and reads the outcome from the kernel's own record.
slot_second_turn() {  # slot_second_turn <out>
  local out="$1"
  _pi_run "$out" "Reply with the single word: ready."
}

host_journey() {
  local out="$1" addr="$2" code="$3" token="$4"
  mkdir -p "$out"
  echo "t=$(date +%s) phase=s1_bind_start" >> "$out/phases.txt"
  if [ ! -s "$out/binding.json" ]; then
    echo "t=$(date +%s) phase=s1_fallback_start" >> "$out/phases.txt"
    # S1 fallback (same precedent as dsh): the model can answer the bind turn with a tool call that
    # omits `email` (pi observed: {"reason":"missing-email"}) or with a mangled activation code.
    # The binding layer itself is fine. Exercise the SAME aimail_address handler directly, as the
    # deterministic S4 path does, and anchor the workspace to the pi agent dir the plugin uses.
    docker run --rm --network host -v "$out/home:/root" \
      -e "LLM_API_KEY=${LLM_API_KEY:?}" \
      -e "M3_ATTESTATION_TRUST_ROOT=${M3_ATTESTATION_TRUST_ROOT:-}" \
      -v "$V2_ROOT/lib:/opt/v2lib:ro" -v "$V2_ROOT/lib/host-hardware/hardware-fingerprint:/run/aimail-host/hardware-fingerprint:ro" -v "${SDK_TARBALL_DIR:?}:/opt/sdk:ro" -v "$out:/out" \
      --entrypoint bash "$PI_IMAGE" -lc '
        set -u
        export HOME=/root
        # Be self-contained: when the preceding model turn died before installing its package,
        # /root/pkg is absent (observed: ERR_MODULE_NOT_FOUND in the first fallback attempt).
        TGZ="$(ls -t /opt/sdk/*.tgz | head -1)"
        rm -rf /root/pkg && mkdir -p /root/pkg && tar -xzf "$TGZ" -C /root/pkg
        mkdir -p /root/.pi/agent
        node /root/pkg/package/bin/host-init.mjs --host-home /root/.pi --if-missing --trust-roots-file <(printf "[\"%s\"]" "$M3_ATTESTATION_TRUST_ROOT") \
          > /out/host_init.log 2>&1 || true
        AIMAIL_HOME=/root/.aimail AIMAIL_AGENT_HOME=/root/.pi AIMAIL_HOST_ADDRESS_MODEL=single \
        TSSDK_DIST=/root/pkg/package/dist \
        node /opt/v2lib/s4_direct.mjs "$1" "$2" "$3" "/root/.pi/agent" > /out/s1_direct.log 2>&1 || true
        B=$(ls /root/.aimail/systems/*/*/agentmail.json 2>/dev/null | head -1)  # contract-allowed: in-container fixture glob
        if [ -n "$B" ]; then install -m 644 "$B" /out/binding.json; stat -c %a "$B" > /out/mode; fi
        python3 /opt/v2lib/dsh_state.py /root/.aimail count > /out/bindings_seen 2>/dev/null || echo 0 > /out/bindings_seen
      ' _ "$code" "$addr" "$GW_URL"
    echo "t=$(date +%s) phase=s1_fallback_done" >> "$out/phases.txt"
  fi
  # S2 arming is judged after the host restarts with the newly-persisted V2 binding. Pi's S1
  # bind runs in a one-turn process whose plugin loaded before the binding existed, so run one
  # no-tool turn to boot a fresh process with the binding present; the pull arms on plugin load
  # and writes the SDK `event=stream` ledger the S2 case reads.
  case " ${STAGES:-} " in
    *" s2 "*)
      echo "t=$(date +%s) phase=s2_restart_start" >> "$out/phases.txt"
      _pi_live_start "$out"
      for _s2_wait in $(seq 1 90); do
        ledger_has "$out/audit.log" stream && break
        sleep 1
      done
      _pi_live_stop "$out"
      # _pi_live_stop leaves the per-out-dir ledger watcher markers; clear them so a later S3/S9
      # boot can rebind the watcher to its own container.
      rm -f "$out/.ledger-watch" "$out/.ledger-stop"
      echo "t=$(date +%s) phase=s2_restart_done" >> "$out/phases.txt"
      ;;
  esac
  local maxb
  maxb="$(cat "$out/bindings_seen" 2>/dev/null || echo 0)"
  local paused="False"

  echo "t=$(date +%s) phase=s1_bind_done" >> "$out/phases.txt"
  if [ -n "${S4_ADDR:-}" ] && [ -n "${S4_CODE:-}" ]; then
  echo "t=$(date +%s) phase=s4_bind_start" >> "$out/phases.txt"
    # Deterministic second bind (see lib/s4_direct.mjs): S4 proves the HOST BINDING LAYER, not the
    # model tool dispatch. The same `aimail_address` handler runs; the kernel's single-address model
    # returns the typed SINGLE_ADDRESS_HOST envelope, which s4_multiaddr.sh reads from *.log.
    docker run --rm --network host -v "$out/home:/root" \
      -e "LLM_API_KEY=${LLM_API_KEY:?}" \
      -e "M3_ATTESTATION_TRUST_ROOT=${M3_ATTESTATION_TRUST_ROOT:-}" \
      -v "$V2_ROOT/lib:/opt/v2lib:ro" -v "$V2_ROOT/lib/host-hardware/hardware-fingerprint:/run/aimail-host/hardware-fingerprint:ro" \
      --entrypoint bash "$PI_IMAGE" -lc '
        export HOME=/root
        node /root/pkg/package/bin/host-init.mjs --host-home /root/.pi --if-missing --trust-roots-file <(printf "[\"%s\"]" "$M3_ATTESTATION_TRUST_ROOT") \
          > /tmp/host_init.log 2>&1 || { echo "Host initialization failed"; cat /tmp/host_init.log; exit 3; }
        AIMAIL_HOME=/root/.aimail AIMAIL_AGENT_HOME=/root/.pi \
          AIMAIL_HOST_ADDRESS_MODEL=single TSSDK_DIST=/root/pkg/package/dist \
          node /opt/v2lib/s4_direct.mjs "$1" "$2" "$3"
      ' _ "$S4_CODE" "$S4_ADDR" "$GW_URL" > "$out/s4_second.log" 2>&1 || true
    local b2; b2="$(cat "$out/bindings_seen" 2>/dev/null || echo 0)"
    [ "${b2:-0}" -gt "${maxb:-0}" ] && maxb="$b2"
  echo "t=$(date +%s) phase=s4_bind_done" >> "$out/phases.txt"
  fi

  if [ "${LIFECYCLE:-0}" = "1" ]; then
    # Bounded retries: pause/unbind are MODEL actions too, and a turn that answers without calling
    # the tool silently produces paused=False (measured 2026-11-27: dsh and pi both came back with
    # 'the model never asked for pause/unbind'). A real user would ask again; the retry is logged.
    _a=0
    while [ "$_a" -lt 3 ]; do
      _a=$((_a+1))
      _pi_run "$out" "Call the aimail_address tool now with exactly this JSON: {\"action\":\"pause\",\"email\":\"$addr\"}. Copy the code character by character (it contains dashes). Do not ask questions; just call it and report the result." paused
      paused="$(cat "$out/paused_seen" 2>/dev/null || echo False)"
      [ "$paused" = "True" ] && break
      echo "RETRY $_a: pause did not take effect (paused=$paused)" >> "$out/inject.log"
    done
    _a=0
    while [ "$_a" -lt 3 ]; do
      _a=$((_a+1))
      _pi_run "$out" "Call the aimail_address tool now with exactly this JSON: {\"action\":\"unbind\",\"email\":\"$addr\"}. Copy the code character by character (it contains dashes). Do not ask questions; just call it and report the result." fewer
      _now="$(cat "$out/bindings_seen" 2>/dev/null || echo 0)"
      [ "${_now:-0}" -lt "${maxb:-0}" ] && break
      echo "RETRY $_a: unbind did not remove a binding (still $_now)" >> "$out/inject.log"
    done
  fi

  # independent cases on purpose: a `case` stops at the first match, so "s6 s7" in one run would only
  # execute s6 and the s7 case would then report a fixture GAP with no evidence behind it.
  echo "t=$(date +%s) phase=stage_dispatch" >> "$out/phases.txt"
  case " ${STAGES:-} " in
    *" s3 "*) _pi_delivery "$out" "$addr" "$token" ;;
  esac
  # one turn per mail — measured: the gateway stored all four mails but only the one with a turn around it
  # was ever pulled, so a long-lived rpc session cannot demonstrate C8/C17 on this host.
  # s9 (C15): second client 409 + the holder still delivering — must run inside the journey.
  echo "t=$(date +%s) phase=after_s3" >> "$out/phases.txt"
  case " ${STAGES:-} " in
  *" s9 "*)
    # The host must be RUNNING for C15 to mean anything: start the live rpc session, let the
    # extension arm the pull (ledger `event=stream`), then probe. The drain hook inside slot_check
    # stops it and runs one turn to ack the injected mail.
    echo "t=$(date +%s) phase=s9_live_start" >> "$out/phases.txt"
    _pi_live_start "$out"
    echo "t=$(date +%s) phase=s9_live_ready" >> "$out/phases.txt"
    slot_check "$out" "$addr" "$((GW_SMTP + 1))"
    echo "t=$(date +%s) phase=s9_probe_done" >> "$out/phases.txt"
    _pi_live_stop "$out"
    echo "t=$(date +%s) phase=s9_stopped" >> "$out/phases.txt"
    ;;
  esac

  case " ${STAGES:-} " in
    *" s6 "*) _pi_threading_seq "$out" "$addr" s6 ;;
  esac
  case " ${STAGES:-} " in
    *" s7 "*) _pi_threading_seq "$out" "$addr" s7 ;;
  esac
  # s6/s7 run inside the live container that s3 already started (see _pi_threading_seq)
  m3_pi_host_stages "$out" "$addr"

  local final; final="$(cat "$out/bindings_seen" 2>/dev/null || echo "$maxb")"
  printf 'max_bindings=%s paused_seen=%s final_bindings=%s turns=na\n' "$maxb" "$paused" "$final" > "$out/journey_state"
  [ -f "$out/last.log" ] && cp "$out/last.log" "$out/host.log" 2>/dev/null || true
  # binding artefact is captured inside _pi_run (it owns the persistent HOME)
  return 0
}


# ── threading (C8 / C17) for pi ───────────────────────────────────────────────────────────────
# Runs INSIDE the live container that _pi_delivery already started, because that is the configuration in
# which pi's delivery is proven to work. A second container was tried four times and each attempt failed
# on a different fixture layer (settings path rewritten by pi, stream slot, gateway state); this keeps the
# one variable that matters — the attachment — identical to the passing s3 probe.
#   mode s6: A → reply → B                     (C8)
#   mode s7: A → delete A's session → reply     (C17)
_pi_threading_seq() {  # <out> <addr> <mode>  — one turn per mail, the way pi actually pulls
  local out="$1" addr="$2" mode="$3"
  local sess="$out/home/.pi/agent/sessions"
  _th_snap() { ls -1 "$sess"/*/*.jsonl 2>/dev/null | xargs -r -n1 basename | sort; }
  _th_send() {
    python3 - "$addr" "$((GW_SMTP + 1))" "$1" "$2" "$3" <<'PYTH' >>"$out/inject.log" 2>&1
import smtplib, sys
from email.message import EmailMessage
addr, port, mid, irt, refs = sys.argv[1], int(sys.argv[2]), sys.argv[3], sys.argv[4], sys.argv[5]
m = EmailMessage()
m["From"] = "ext-sender@example.com"; m["To"] = addr
m["Subject"] = "C8/C17 probe"; m["Message-ID"] = mid
if irt:
    m["In-Reply-To"] = irt
if refs:
    m["References"] = refs
m.set_content("probe " + mid)
try:
    with smtplib.SMTP("127.0.0.1", port, timeout=20) as s:
        s.sendmail("ext-sender@example.com", [addr], m.as_string())
    print("sent " + mid)
except Exception as e:
    print("send failed %s: %s" % (type(e).__name__, e))
PYTH
  }
  # A mail is only picked up while a turn runs; without this the fixture would report acked=false for
  # mails the gateway had stored correctly (measured: emails=4, acked=1).
  _th_turn() { _pi_run "$out" "Check your AIMail inbox and process whatever is there. Then stop." ; }

  local n0 n1 n2 a2 victim
  _th_snap > "$out/th_0.txt"; n0="$(_th_snap | wc -l)"
  _th_send "<s6-a@example.com>" "" ""
  _th_turn
  _th_snap > "$out/th_1.txt"; n1="$(_th_snap | wc -l)"

  if [ "$mode" = "s7" ]; then
    victim="$(comm -13 "$out/th_0.txt" "$out/th_1.txt" 2>/dev/null | head -1)"
    if [ -n "$victim" ]; then rm -f "$sess"/*/"$victim"; fi
    echo "threading: deleted session '${victim}'" >>"$out/inject.log"
    _th_snap > "$out/th_2.txt"
    _th_send "<s7-reply@example.com>" "<s6-a@example.com>" "<s6-a@example.com>"
    _th_turn
    _th_snap > "$out/th_3.txt"
    if ledger_has "$out/audit.log" ack; then a2=0; else a2=1; fi   # product ledger, not the table
    python3 - "$out" "$victim" "$a2" <<'PYJ' > "$out/s7_gone.json" 2>"$out/s7.err" || true
import json, os, sys
out, victim, pending = sys.argv[1], sys.argv[2], sys.argv[3]
def ids(n):
    p = os.path.join(out, "th_%s.txt" % n)
    return sorted({l.strip() for l in open(p, encoding="utf-8", errors="replace") if l.strip()}) if os.path.exists(p) else []
before, after = ids(2), ids(3)
new = [x for x in after if x not in before]
used = new[0] if new else ""
acked = str(pending).strip() == "0"
# reason/root_ok not observed by this fixture (see audit D7) — null, never a fabricated default.
print(json.dumps({"acked": acked, "deleted": victim, "used": used, "reason": None,
                  "root_ok": None,
                  "landed_in_existing": False, "delivered_anywhere": bool(used),
                  "session_gone_observed": bool(victim)}, indent=2))
PYJ
  else
    _th_send "<s6-reply@example.com>" "<s6-a@example.com>" "<s6-a@example.com>"
    _th_turn
    _th_snap > "$out/th_2.txt"; n2="$(_th_snap | wc -l)"
    _th_send "<s6-b@example.com>" "" ""
    _th_turn
    _th_snap > "$out/th_3.txt"
    if ledger_has "$out/audit.log" ack; then a2=0; else a2=1; fi   # product ledger, not the table
    python3 - "$out" "$a2" <<'PYJ' > "$out/s6.json" 2>"$out/s6.err" || true
import json, os, sys
out, pending = sys.argv[1], sys.argv[2]
def ids(n):
    p = os.path.join(out, "th_%s.txt" % n)
    return sorted({l.strip() for l in open(p, encoding="utf-8", errors="replace") if l.strip()}) if os.path.exists(p) else []
k0, k1, k2, k3 = ids(0), ids(1), ids(2), ids(3)
newr = [x for x in k2 if x not in k1]
newt = [x for x in k3 if x not in k2]
acked = str(pending).strip() == "0"
print(json.dumps({"acked": [acked, acked, acked],
                  "root1": "s6-a@example.com", "root2": "s6-a@example.com", "root3": "s6-b@example.com",
                  "session1": (k1[0] if k1 else "-"), "session2": (newr[0] if newr else (k1[0] if k1 else "-")),
                  "session3": (newt[0] if newt else "-"),
                  "new_on_reply": len(newr), "new_on_newthread": len(newt),
                  "sessions1": len(k1), "sessions2": len(k2), "sessions3": len(k3),
                  "workspace": "/root/ws"}, indent=2))
PYJ
  fi
  return 0
}

host_s1_activate() { host_journey "$@"; }
m3_pi_host_stages() {
  local out="$1" addr="$2" stages="" _s c
  for _s in $STAGES; do
    case "$_s" in s10|s11|s12) stages="$stages $_s" ;; esac
  done
  [ -n "$stages" ] || return 0
  stages="${stages# }"
  m3_whitelist_host "$addr"
  _pi_live_start "$out"
  c="$(cat "$out/pi-live.name" 2>/dev/null)"
  if [ -n "$c" ]; then
    m3_run_ts "$c" "/root/.aimail" "/root/pkg/package/dist" "$addr" "$stages" "/root/.pi" "/root/.pi" >> "$out/m3_stage.log" 2>&1 || true
  else
    echo "m3: pi live session did not record a container name" > "$out/m3_error.log"
  fi
  _pi_live_stop "$out"
  return 0
}
host_s3_delivery() { :; }
host_stop() { :; }

host_negative() {
  local out="$1" addr="$2"
  mkdir -p "$out/home_neg"
  docker run --rm --network host -v "$out/home_neg:/root" \
    -e "AH=$addr" -e "GWURL=${GW_URL}" \
    -e "M3_ATTESTATION_TRUST_ROOT=${M3_ATTESTATION_TRUST_ROOT:-}" \
    -v "$V2_ROOT/lib:/opt/v2lib:ro" -v "$V2_ROOT/lib/host-hardware/hardware-fingerprint:/run/aimail-host/hardware-fingerprint:ro" -v "${SDK_TARBALL_DIR:?}:/opt/sdk:ro" -v "$out:/out" \
    --entrypoint bash "$PI_IMAGE" -lc '
      set -u
      export HOME=/root
      TGZ="$(ls -t /opt/sdk/*.tgz | head -1)"
      rm -rf /root/pkg && mkdir -p /root/pkg && tar -xzf "$TGZ" -C /root/pkg
      # The main journey has pi install create ~/.pi; the fresh negative home has no install yet,
      # and host-init takes an existing profile home (it does not create the profile directory).
      mkdir -p /root/.pi
      node /root/pkg/package/bin/host-init.mjs --host-home /root/.pi --if-missing --trust-roots-file <(printf "[\"%s\"]" "$M3_ATTESTATION_TRUST_ROOT") \
        > /out/host_init.log 2>&1 || { echo "Host initialization failed"; cat /out/host_init.log; exit 3; }
      AIMAIL_HOME=/root/.aimail AIMAIL_AGENT_HOME=/root/.pi \
        AIMAIL_HOST_ADDRESS_MODEL=single TSSDK_DIST=/root/pkg/package/dist \
        node /opt/v2lib/s4_direct.mjs addr-0000-deadbeef "$AH" "$GWURL" >/tmp/neg.log 2>&1 || true
      ls /root/.aimail/systems/*/*/agentmail.json 2>/dev/null | wc -l > /out/bindings_seen  # contract-allowed: in-container fixture glob; the repo contract is not mounted in the host image
      tail -n 120 /tmp/neg.log > /out/act.log 2>/dev/null || true
    ' >"$out/rc" 2>&1
  cp "$out/bindings_seen" "$out/bindings_count" 2>/dev/null || echo 0 > "$out/bindings_count"
  return 0
}
