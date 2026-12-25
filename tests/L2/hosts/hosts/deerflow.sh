#!/usr/bin/env bash
# DeerFlow host adapter (pysdk / SSE-V2). ONE container, driven in TWO phases.
#
#   host_journey <out> <addr> <code> <token>
#     phase 1 : install wheel into the host venv -> write the `plugins:` record ->
#               boot the gateway (auth disabled) -> activation/lifecycle turns via its API
#     host    : whitelist + inject the delivery probe  (gateway DOWN on purpose)
#     phase 2 : boot again so the extension installs and the stream drains the queue
#
# Host facts encoded here (measured on aimail-host-deerflow, 2026-11-23/24):
#   * the host runs from its own venv (``/app/backend/.venv``); system python has no
#     fastapi, so anything touching the host uses the venv interpreter.
#   * extensions are declared in ``config.yaml: plugins:`` with ``use: module:install``
#     (a plain dotted path — no packaging round-trip needed) and load in the gateway.
#   * ``DEER_FLOW_AUTH_DISABLED=1`` removes auth so a fixture can drive the run API.
#   * extension tool names are HASHED by the host, so prompts refer to the tool's intent
#     ("the AIMail mailbox bind tool"), never to a literal name.
set -uo pipefail
HOST_NAME=deerflow
HOST_ADDRESS_MODEL=multi           # contract §11.2: anchors + isolation + wake ⇒ M
HOST_DELIVERY_CONFIRMATION=probe      # 附 E: 投递后回读 run/thread（runtime.py），落地不可证即不 ack
HOST_SESSION_MODEL=deterministic-thread      # session id is derived from the thread root; a new id cannot occur
HOST_FRAME_EVIDENCE=0
DF_IMAGE="${DF_IMAGE:-aimail-host-deerflow:latest}"
V2_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
DF_API_PORT="${DF_API_PORT:-18001}"

# s9's client #2: a second REAL process in the SAME container (own client id, C1.8). The deerflow driver
# is how this host is spoken to, so a second driver run is a second process — same home, same binding.
slot_second_turn() {  # slot_second_turn <out>
  local out="$1" ap
  ap="$(cat "$out/api_port" 2>/dev/null | head -1)"
  if [ -z "$ap" ]; then printf 'no api_port recorded\n' >"$out/s9_second.log"; return 0; fi
  timeout 180 docker exec "l2df-$$" bash -lc \
    "python3 /opt/v2lib/deerflow_drive.py --url http://127.0.0.1:$ap turn --thread aimail-s9-second --text 'Reply with the single word: ready.' --wait 120 --tail 800" \
    >"$out/s9_second.log" 2>&1 || true
}

host_journey() {
  local out="$1" addr="$2" code="$3" token="$4"
  mkdir -p "$out"
  local whl name
  whl="$(basename "${SDK_FILE:?SDK_FILE unset — build the wheel first}")"
  name="l2df-$$"

  docker run -d --rm --network host --name "$name" \
    -e "DEERFLOW_HOME=/app" -e "AIMAIL_AGENT_HOME=/app" \
    -e "LLM_API_KEY=${LLM_API_KEY:?}" -e "AH=$addr" -e "AC=$code" -e "GWURL=${GW_URL}" \
    -e "M3_ATTESTATION_TRUST_ROOT=${M3_ATTESTATION_TRUST_ROOT:-}" \
    -e "AH2=${S4_ADDR:-}" -e "AC2=${S4_CODE:-}" -e "LIFECYCLE=${LIFECYCLE:-0}" \
    -e "DF_PORT=$DF_API_PORT" \
    -v "$V2_ROOT/lib:/opt/v2lib:ro" -v "$V2_ROOT/lib/host-hardware/hardware-fingerprint:/run/aimail-host/hardware-fingerprint:ro" -v "${SDK_TARBALL_DIR:?}:/opt/sdk:ro" \
    -v "${GW_WORK}:/gw:ro" -v "$out:/out" \
    --entrypoint bash "$DF_IMAGE" -lc 'sleep infinity' >/dev/null \
    || { echo "container did not start" >"$out/rc"; return 0; }

  # Tail the SDK ledger into $out/audit.log WHILE the journey runs. The only other extraction runs at
  # collection time (after the journey), which is too late for a case that judges the log: the cases
  # saw an empty file and fell back to the pending table / host stderr. Append-only — a duplicated
  # event is harmless for an event grep, and the final extraction rewrites the file.
  if [ ! -f "$out/.audit-watch" ]; then
    : > "$out/.audit-watch"
    ( _w=0; while [ "$_w" -lt 900 ] && docker inspect "$name" >/dev/null 2>&1; do
        docker exec "$name" bash -lc 'cat /app/.aimail/logs/aimail-*.log /root/.aimail/logs/aimail-*.log 2>/dev/null' 2>/dev/null | awk '!seen[$0]++' >> "$out/aimail-system.log" || true
        docker exec "$name" bash -lc 'find /app/.aimail /root/.aimail /opt/data/.aimail -name agentmail.log -exec cat {} +' 2>/dev/null | tee -a "$out/agentmail.log" > "$out/audit.log"
        sleep 3; _w=$((_w+3)); done ) >/dev/null 2>&1 &
  fi
  # ── phase 1: install + enable the extension + boot + activation turns ─────────────
  docker exec "$name" bash -lc '
    # deerflow reads models[].api_key from config.yaml and never reads $LLM_API_KEY, so the
    # container env alone leaves the image placeholder in place and EVERY turn dies with
    # 401 Invalid API Key (evidence: run 5208698a… → status=error, human message only).
    LLM_API_KEY="'$LLM_API_KEY'" bash /opt/agent-env/set-llm-key.sh deerflow || {
      echo "set-llm-key.sh deerflow failed — no credential for the model" > /out/boot_error
      echo 4 > /out/rc; exit 4; }
    if grep -qE "^[[:space:]]*-?[[:space:]]*api_key:[[:space:]]*(__LLM_API_KEY__)?[[:space:]]*$" /app/config.yaml; then
      echo "config.yaml still carries no real api_key — a turn would 401" > /out/boot_error
      echo 5 > /out/rc; exit 5
    fi
    set -u
    WHL="'"$whl"'"
    VPY=/app/backend/.venv/bin/python
    UV="$(command -v uv || ls -d /opt/hermes/tools/uv-*/uv 2>/dev/null | head -1)"
    # --sdk none = L3: skip ONLY the install; the host boots and installs the published
    # package itself when the activation mail tells it to.
    if [ "'"${SDK_KIND:-py}"'" = none ]; then
      echo "L3: SDK install skipped" >/tmp/pip.log
    elif [ -n "$UV" ]; then
      "$UV" pip install --python "$VPY" "/opt/sdk/$WHL" >/tmp/pip.log 2>&1 || true
    else
      "$VPY" -m pip install --no-input --no-cache-dir "/opt/sdk/$WHL" >/tmp/pip.log 2>&1 || true
    fi
    "$VPY" -c "import aimail.hosts.deerflow_plugin as d; print(d.PLUGIN_ID)" > /out/plugin_import 2>&1
    if [ "'"${SDK_KIND:-py}"'" = none ]; then
      echo "L3: Host provisioning is left to the published package flow" > /out/host_init.log
    else
      "$VPY" -m aimail.tools.aimail_agent host-init --host-home /app --if-missing --trust-roots-file <(printf "[\"%s\"]" "$M3_ATTESTATION_TRUST_ROOT") \
        > /out/host_init.log 2>&1 || { echo "Host initialization failed"; cat /out/host_init.log; exit 3; }
    fi

    # extension record: `use:` is a dotted module path the host imports itself
    "$VPY" - <<PYCFG
import yaml
p = "/app/config.yaml"
cfg = yaml.safe_load(open(p)) or {}
rows = [r for r in (cfg.get("plugins") or []) if not (isinstance(r, dict) and r.get("name") == "aimail")]
rows.append({"name": "aimail", "use": "aimail.hosts.deerflow_plugin:install",
             "enabled": True, "required": False, "config": {"inbound": True}})
cfg["plugins"] = rows
open(p, "w").write(yaml.safe_dump(cfg, sort_keys=False, allow_unicode=True))
print("plugins:", [r.get("name") for r in rows])
PYCFG

    _boot() {
      # Do NOT use pkill -f uvicorn here: this script command line contains that string
      # (the nohup line below), so pkill would kill the fixture itself and the run would
      # end silently right here.
      if [ -n "${_DF_PID:-}" ]; then kill "$_DF_PID" 2>/dev/null || true; sleep 2; fi
      # The extension submits runs through the host own HTTP API: point it at the port
      # uvicorn was told to bind (--port), not the image default 8001, or every delivery
      # fails with connection refused and is never acked (evidence: S3 max=1 final=1).
      # NOTE: this is inside a single-quoted docker -lc body; no apostrophes here.
      cd /app/backend
      export PYTHONPATH=. DEER_FLOW_AUTH_DISABLED=1 AIMAIL_HOME=/app/.aimail
      export AIMAIL_DEERFLOW_API="http://127.0.0.1:$DF_PORT"
      nohup ./.venv/bin/python -m uvicorn app.gateway.app:app --host 127.0.0.1 \
        --port "$DF_PORT" >/tmp/df.log 2>&1 &
      local i=0 ap
      while [ $i -lt 150 ]; do
        # The app ALSO logs its internal messaging-gateway port ("Starting API Gateway on
        # 0.0.0.0:8001"); the fixture needs the UVICORN port, which honours --port.
        ap="$(sed -n "s/.*Uvicorn running on http:\/\/[^:]*:\([0-9][0-9]*\).*/\1/p" /tmp/df.log | head -1)"
        if [ -n "$ap" ]; then
          echo "$ap" > /out/api_port
          python3 -c "import urllib.request,sys;urllib.request.urlopen(\"http://127.0.0.1:$ap/openapi.json\", timeout=2)" 2>/dev/null && return 0
        fi
        i=$((i+1)); sleep 2
      done
      return 1
    }
    if ! _boot; then
      # Keep the boot log inside the evidence dir: without it a failed readiness gate is
      # indistinguishable from "the turn produced nothing" (that ambiguity cost two runs).
      cp /tmp/df.log /out/df-phase1.log 2>/dev/null || true
      echo "gateway did not boot (see /out/df-phase1.log)" > /out/boot_error
      echo "gateway did not boot" > /out/rc
      exit 3
    fi

    AP="$(cat /out/api_port 2>/dev/null || echo "$DF_PORT")"
    bindings() { ls /app/.aimail/systems/*/*/agentmail.json 2>/dev/null; }  # contract-allowed: shell glob inside the host container; the canonical value is asserted by run-matrix via BINDING_FILE derived from pysdk/aimail/aimail_contract.py
    . /opt/v2lib/turnlib.sh
    TURN_CEILING=300
    _bcount() { bindings | wc -l; }
    # The effect a turn is expected to have: one more/fewer binding, or the address paused.
    _when() {
      case "$1" in
        more) [ "$(_bcount)" -gt "${_C0:-0}" ] ;;
        fewer) [ "$(_bcount)" -lt "${_C0:-0}" ] ;;
        paused) bindings | head -1 | xargs -r grep -lE "\"paused\"[[:space:]]*:[[:space:]]*true" 2>/dev/null | head -1 | grep -q . ;;
        *) return 1 ;;
      esac
    }
    # _turn <name> <thread> <text> [<want>]: the host turn ends on its effect or on 60 s of silence.
    _turn() {
      _C0="$(_bcount)"; ph turn_start "$1"
      turn_run "/out/turn_$1.log" "_when ${4:-more}" -- python3 /opt/v2lib/deerflow_drive.py \
        --url "http://127.0.0.1:$AP" turn --thread "$2" --text "$3" --wait 300 --tail 1500
    }

    echo s1_bind > /out/step
    _turn bind "aimail-bind-$$" "Use the AIMail mailbox tool whose purpose is to bind an AIMail address, with this JSON: {\"action\":\"bind\",\"code\":\"$AC\",\"email\":\"$AH\",\"gateway_url\":\"$GWURL\"}. Call it once, do not retry, then report the result verbatim."
    i=0; while [ $i -lt 45 ]; do bindings | head -1 | grep -q . && break; i=$((i+1)); sleep 2; done
    B="$(bindings | head -1)"
    echo "binding=${B:-none}" > /out/binding_path
    if [ -n "$B" ]; then
      stat -c %a "$B" > /out/mode 2>/dev/null || echo none > /out/mode
      install -m 644 "$B" /out/binding.json
      python3 - <<PY > /out/members.json 2>/dev/null || true
import glob, json
out = []
for root in ["/app/.aimail"]:
    for f in glob.glob(root + "/systems/*/*/agentmail.json"):  # contract-allowed: in-container fixture glob; the repo contract is not mounted in the host image
        try:
            d = json.load(open(f, encoding="utf-8"))
        except Exception:
            continue
        e = str(d.get("email") or "").strip().lower()
        w = str(d.get("workspace_path") or "")
        if e and w:
            out.append({"email": e, "workspace_path": w})
print(json.dumps(out))
PY

    else
      echo none > /out/mode
    fi
    bindings | wc -l > /out/bindings_count

    if [ -n "${AH2:-}" ] && [ -n "${AC2:-}" ]; then
      echo s4_bind2 > /out/step
      S4_MODEL=multi AIMAIL_HOME=/app/.aimail "$VPY" /opt/v2lib/s4_direct.py "$AC2" "$AH2" "$GWURL" > /out/s4_second.log 2>&1 || true
      sleep 5
      bindings | wc -l > /out/bindings_count_after2
      python3 - <<PY > /out/members.json 2>/dev/null || true
import glob, json
roots = ["/app/.aimail"]
print(json.dumps([
    {"email": d.get("email", "").lower(), "workspace_path": d.get("workspace_path", "")}
    for root in roots
    for f in glob.glob(root + "/systems/*/*/agentmail.json")  # contract-allowed: in-container fixture glob; the repo contract is not mounted in the host image
    for d in [json.load(open(f, encoding="utf-8"))]
    if d.get("email") and d.get("workspace_path")
]))
PY
    fi

    if [ "${LIFECYCLE:-0}" = "1" ]; then
      echo s5_pause > /out/step
      _turn pause "aimail-pause-$$" "Use the AIMail mailbox tool to pause the mailbox $AH. Call it once, then report the result verbatim." paused
      B="$(bindings | head -1)"
      if [ -n "$B" ]; then "$VPY" -c "import json,sys;print(json.load(open(sys.argv[1])).get(\"paused\"))" "$B" > /out/paused 2>/dev/null || echo None > /out/paused; else echo None > /out/paused; fi
      echo s5_unbind > /out/step
      _turn unbind "aimail-unbind-$$" "Use the AIMail mailbox tool to unbind the mailbox $AH. Call it once, then report the result verbatim." fewer
      sleep 5
      bindings | wc -l > /out/bindings_count_final
    fi
    [ -n "${_DF_PID:-}" ] && kill "$_DF_PID" 2>/dev/null || true
    # `$!` was not the listener (measured: port_free_after=60 ⇒ the port never freed, phase 2 died
    # with EADDRINUSE and the app ended up with no channel manager ⇒ no SSE stream ⇒ s6 mails never
    # delivered). Kill by PORT, which is unambiguous, then wait for release.
    # Wait for the port to be released: a fixed `sleep 2` raced here and phase 2 then died with
    # "address already in use", leaving the app with no channel manager and thus no SSE stream —
    # measured 2026-11-24 (s6 run 1: only one [pull] delivery, then "SSE reconcile: 0").
    i=0
    while [ $i -lt 60 ]; do
      ./.venv/bin/python -c "import socket,sys; s=socket.socket(); s.settimeout(0.3); sys.exit(0 if s.connect_ex(('127.0.0.1', $DF_PORT))!=0 else 1)" 2>/dev/null && break
      i=$((i+1)); sleep 0.5
    done
    echo port_free_after=$i > /out/port_wait
    echo phase1_done > /out/phase1
  ' >"$out/phase1.log" 2>&1 || true

  # ── host: whitelist + inject while the gateway is DOWN ────────────────────────────
  if [ "$(cat "$out/binding_path" 2>/dev/null || echo 'binding=none')" != "binding=none" ] \
     && [ "${LIFECYCLE:-0}" != "1" ]; then
    # One sender is not enough: the s6/s7/s8 drivers send as s6-a@/s6-b@/s6-reply@/
    # s7-a@/s7-reply@/s8-a@/s8-reply@. A single --sender left every driver mail bouncing
    # with 550 "Sender not whitelisted" (measured 2026-11-27), and repeating the flags in
    # ONE invocation does not help: argparse keeps only the last. Loop instead.
    : >"$out/whitelist.json"
    for _snd in ext-sender@example.com s6-a@example.com s6-b@example.com s6-reply@example.com s7-a@example.com s7-reply@example.com s8-a@example.com s8-reply@example.com; do
      python3 "$V2_ROOT/lib/gw.py" wl --gateway "$GW_URL" --key "$GW_ADMIN" \
        --identity "$GW_SID" --system "$GW_SID" --addr "$addr" --sender "$_snd" \
        >>"$out/whitelist.json" 2>&1 || true
    done
    grep -q '"ok": true' "$out/whitelist.json" || echo "whitelist failed: $(cat "$out/whitelist.json")" >>"$out/inject.log"
    python3 - "$addr" "$token" "$((GW_SMTP + 1))" <<'PYINJ' >>"$out/inject.log" 2>&1
import smtplib, sys
from email.message import EmailMessage
addr, token, port = sys.argv[1], sys.argv[2], int(sys.argv[3])
m = EmailMessage(); m["From"] = "ext-sender@example.com"; m["To"] = addr
m["Subject"] = "L2 delivery probe"; m["Message-ID"] = "<l2-deerflow-s3@example.com>"
m.set_content("delivery probe token " + token)
s = smtplib.SMTP("127.0.0.1", port, timeout=20); s.send_message(m); s.quit(); print("sent_before_boot")
PYINJ
  fi

  # ── ledger feed: the drain signal is the SDK ledger (event=ack), never the pending table ────────
  # The table has no window guarantee (a row is visible ~7 ms after the email commits, and a run that
  # reads it in between reports "acked" for a host that never pulled). The watcher is started BEFORE
  # the second boot because the ack happens the instant the extension loads.
  ledger_watch_start "$name" "$out" /app/.aimail/systems /app/.aimail
  _ackwatch_pid=""

  # Kill the phase-1 listener by PROCESS NAME from outside the container: `$!` inside the exec body
  # was not the listener (port_free_after=60 proved the port never freed, so phase 2 hit EADDRINUSE
  # and the app lost its channel manager ⇒ no SSE stream ⇒ s6 mails were never delivered).
  # Done here, not inside, because the in-body script is single-quoted and any quoting trick there
  # terminates the docker exec string.
  docker exec "$name" pkill -f "uvicorn app.gateway.app" >/dev/null 2>&1 || true
  sleep 2

  # ── phase 2: boot again — the extension installs and its stream drains the queue ──
  docker exec "$name" bash -lc '
    set -u
    cd /app/backend
    # Same self-API port as phase 1 (see the note there).
    export PYTHONPATH=. DEER_FLOW_AUTH_DISABLED=1 AIMAIL_HOME=/app/.aimail
    export AIMAIL_DEERFLOW_API="http://127.0.0.1:'"$DF_API_PORT"'"
    nohup ./.venv/bin/python -m uvicorn app.gateway.app:app --host 127.0.0.1 \
      --port "'"$DF_API_PORT"'" >/tmp/df2.log 2>&1 &
    _try=0
    while [ $_try -lt 4 ]; do
      i=0
      while [ $i -lt 150 ]; do
        grep -qE "SSE reconcile|installed \(tools=|Uvicorn running" /tmp/df2.log 2>/dev/null && break
        grep -q "address already in use" /tmp/df2.log 2>/dev/null && break
        i=$((i+1)); sleep 2
      done
      grep -q "address already in use" /tmp/df2.log 2>/dev/null || break
      # the port was still held: wait for it, then boot once more
      _try=$((_try+1))
      echo "phase2 EADDRINUSE, retry $_try" >> /out/phase2_retries
      python3 -c "import socket,time
for _ in range(120):
    s=socket.socket(); s.settimeout(0.3)
    if s.connect_ex(('127.0.0.1', '"$DF_API_PORT"'))!=0: break
    time.sleep(0.5)" 2>/dev/null || true
      : > /tmp/df2.log
      nohup ./.venv/bin/python -m uvicorn app.gateway.app:app --host 127.0.0.1 \
        --port "'"$DF_API_PORT"'" >/tmp/df2.log 2>&1 &
    done
    echo phase2_done > /out/phase2
  ' >"$out/phase2.log" 2>&1 || true

  # The verdict is the SDK ledger; the adapter only waits for it.
  if [ "${LIFECYCLE:-0}" != "1" ]; then
    l2_wait_ack "$out" 180 || true
  fi

  # ── phase 3 (optional): contract C8 host side — same thread ⇒ same host thread ─────
  # deerflow keeps its threads in the app's own store (tables named *thread*), so the judgement
  # reads THOSE rows. Discovery is deliberate: the schema is not part of the contract, so the
  # fixture finds the store instead of hard-coding a path (hermes cost me two runs by guessing).
  # s9 (C15): second client 409 + the holder still delivering — must run inside the journey.
  case " ${STAGES:-} " in
  *" s9 "*) slot_check "$out" "$addr" "$((GW_SMTP + 1))" ;;
  esac

  case " ${STAGES:-} " in
  *" s6 "*|*" s7 "*|*" s8 "*)
    _s6_inject() {
      python3 - "$addr" "$((GW_SMTP + 1))" "$1" "$2" "$3" <<'PY6' >>"$out/inject.log" 2>&1
import smtplib, sys
from email.message import EmailMessage
addr, port, mid, irt, refs = sys.argv[1], int(sys.argv[2]), sys.argv[3], sys.argv[4], sys.argv[5]
m = EmailMessage()
m["From"] = "ext-sender@example.com"; m["To"] = addr
m["Subject"] = "C8 threading probe"; m["Message-ID"] = mid
if irt:  m["In-Reply-To"] = irt
if refs: m["References"] = refs
m.set_content("threading probe " + mid)
s = smtplib.SMTP("127.0.0.1", port, timeout=20); s.send_message(m); s.quit()
print("s6_sent " + mid)
PY6
    }
    _s6_wait_ack() {  # pending drain read from the PRODUCT ledger, never from the table
      local i
      for i in $(seq 1 900); do
        ledger_has "$out/audit.log" ack && return 0
        sleep 0.2
      done
      return 1
    }
    _s6_threads() {  # print one thread id per line, read from the HOST store
      docker exec "$name" bash -lc '
        for db in $(find /app -maxdepth 6 \( -name "*.sqlite" -o -name "*.sqlite3" -o -name "*.db" \) 2>/dev/null | head -6); do
          DB="$db" /app/backend/.venv/bin/python - <<PY 2>/dev/null
import os, sqlite3
try: c = sqlite3.connect(os.environ["DB"]); c.execute("select 1")
except Exception: raise SystemExit
for (t,) in c.execute("select name from sqlite_master where type=\"table\""):
    if "thread" not in t.lower(): continue
    cols = [r[1] for r in c.execute("pragma table_info(%s)" % t)]
    key = "thread_id" if "thread_id" in cols else ("id" if "id" in cols else None)
    if not key: continue
    for (v,) in c.execute("select %s from %s" % (key, t)):
        print(v)
PY
        done | sort -u
      ' 2>/dev/null || :
    }
    _s6_snap() {
      _s6_threads > "$out/s6_threads_$1.txt" 2>/dev/null || :
      docker exec "$name" bash -lc 'find /app -maxdepth 5 -newermt "-3 minutes" -type f 2>/dev/null | head -40' > "$out/s6_files_$1.txt" 2>/dev/null || :
    }

    _s6_idle() {  # wait until the host stops writing (no file touched in the last 10s, twice in a row)
      local i busy a=1 b=1
      for i in $(seq 1 90); do
        busy="$(docker exec "$name" bash -lc 'find /app -maxdepth 4 -newermt "-10 seconds" -type f 2>/dev/null | head -1' 2>/dev/null)"
        if [ -z "$busy" ]; then
          b="$a"; a=1
          [ "$b" = 1 ] && return 0
        else
          a=0
        fi
        sleep 2
      done
      return 1
    }

    _s6_snap 0
    _s6_inject "<s6-a@example.com>" "" "" >/dev/null 2>&1
    if _s6_wait_ack; then A1=1; else A1=0; fi
    sleep 20; _s6_snap 1
    _s6_idle || echo "host still busy before the reply; injecting anyway" >>"$out/inject.log"
    _s6_inject "<s6-reply@example.com>" "<s6-a@example.com>" "<s6-a@example.com>" >/dev/null 2>&1
    if _s6_wait_ack; then A2=1; else A2=0; fi
    sleep 20; _s6_snap 2
    _s6_inject "<s6-b@example.com>" "" "" >/dev/null 2>&1
    if _s6_wait_ack; then A3=1; else A3=0; fi
    sleep 20; _s6_snap 3

    python3 - "$out" "$A1" "$A2" "$A3" <<'PY6JSON' > "$out/s6.json" 2>"$out/s6.err" || true
import json, os, sys
out, a1, a2, a3 = sys.argv[1:5]
def ids(i):
    p = os.path.join(out, "s6_threads_%s.txt" % i)
    if not os.path.exists(p): return None
    return [l.strip() for l in open(p, encoding="utf-8", errors="replace") if l.strip()]
k0, k1, k2, k3 = ids(0), ids(1), ids(2), ids(3)
def new(before, after):
    if before is None or after is None: return []
    return [x for x in after if x not in before]
n1, n2, n3 = new(k0, k1), new(k1, k2), new(k2, k3)
doc = {
  "acked": [a1 == "1", a2 == "1", a3 == "1"],
  "root1": "s6-a@example.com", "root2": "s6-a@example.com", "root3": "s6-b@example.com",
  "session1": n1[0] if n1 else "-",
  "session2": n2[0] if n2 else (n1[0] if n1 else "-"),
  "session3": n3[0] if n3 else "-",
  "new_on_reply": len(n2), "new_on_newthread": len(n3),
  "sessions1": len(k1) if k1 is not None else -1,
  "sessions2": len(k2) if k2 is not None else -1,
  "sessions3": len(k3) if k3 is not None else -1,
  "workspace": "",
}
try:
    b = json.load(open(os.path.join(out, "binding.json")))
    doc["workspace"] = b.get("workspace_path") or ""
except Exception: pass
print(json.dumps(doc, indent=2))
PY6JSON

    # ── s7 (contract C17): delete the thread the mail landed in, then reply to that mail.
    case " ${STAGES:-} " in
    *" s7 "*)
      if [ -f "$out/s6.json" ]; then
        _victim="$(python3 -c "import json;d=json.load(open('$out/s6.json'));print(d.get('session1') or '')" 2>/dev/null)"
        if [ -n "$_victim" ] && [ "$_victim" != "-" ]; then
          _s6_snap 6
          docker exec "$name" python3 /opt/v2lib/threads_db.py delete /app/backend/.deer-flow/data/deerflow.db "$_victim" >"$out/s7_delete.log" 2>&1 || true
          _s7_acked=false
          _s6_inject "<s7-reply@example.com>" "<s6-a@example.com>" "<s6-a@example.com>" || true
          _s6_wait_ack && _s7_acked=true
          _s6_snap 7
          # Capture the host's own log NOW: the session-gone marker (§9.3) is only in the window
          # right after the delivery — the evidence collector at the end of the run reads a later one.
          docker exec "$name" bash -lc 'cat /tmp/df.log /tmp/df2.log 2>/dev/null; true' >"$out/s7_hostlog.txt" 2>/dev/null || true
          python3 - "$out" "$_victim" "$_s7_acked" <<'PY7' > "$out/s7_gone.json" 2>"$out/s7.err" || true
import json, os, re, sys, time
out, victim, acked = sys.argv[1], sys.argv[2], sys.argv[3]
def ids(i):
    p = os.path.join(out, "s6_threads_%s.txt" % i)
    if not os.path.exists(p):
        return None
    return sorted({l.strip() for l in open(p, encoding="utf-8", errors="replace") if l.strip()})
k6, k7 = ids(6), ids(7)
# Landing, NOT novelty. The thread id is derived from (system, address, root), so re-attaching
# after a delete recreates the SAME id — "a new id appeared" can never be the landing criterion.
# That older version reported used='' while the mail was sitting in the recreated thread (and
# therefore called a healthy re-attach "acked and dropped").
recreated = bool(victim and k7 and victim in k7)
new = [] if (k6 is None or k7 is None) else [k for k in k7 if k not in k6]
used = victim if recreated else (new[0] if new else "")
# The reason comes from the host's own dispatch line, never invented here: a hardcoded "" made this
# assertion impossible to pass (it was red regardless of what the product did).
try:
    log = open(os.path.join(out, "s7_hostlog.txt"), encoding="utf-8", errors="replace").read()
except Exception:
    log = ""
try:
    ledger = open(os.path.join(out, "audit.log"), encoding="utf-8", errors="replace").read()
except Exception:
    ledger = ""
_hits = re.findall(r'"event"[\s]*:[\s]*"dispatch"[^}]*?"reason"[\s]*:[\s]*"([^"]*)"', ledger)
if _hits:
    reason = _hits[-1]                      # the product's own record (pysdk, since 2026-12-01)
elif "session-gone" in log:
    reason = "session-gone"
else:
    reason = None                            # not observed ⇒ null ⇒ GAP, never a fabricated ""
def root_of(mid):
    """The thread root the product recorded for this mail (meta record), "" when absent."""
    import glob as _g
    safe = mid.strip().strip("<>").replace("@", "_").replace("/", "_")
    for pat in ("/app/.aimail", "/root/.aimail", "/opt/data/.aimail"):
        for path in _g.glob(os.path.join(pat, "systems", "*", "*", "mail", "meta", "*", safe + ".json")):
            try:
                d = json.load(open(path, encoding="utf-8", errors="replace"))
            except Exception:
                continue
            r = str(d.get("thread_id") or "").strip()
            if r:
                return r
    return ""


# A real root comparison (audit D7) from the product's own dispatch records (threadRoot on the
# last two deliveries: the mail replied to, then the reply); meta is the fallback.
# Bound by OBJECT: the mail this fixture replies to is `<s6-a@example.com>` (no References ⇒ its
# root is its own id); the reply's recorded threadRoot must equal it. "The last two dispatches"
# picked up an unrelated s6-b delivery and fabricated a lineage break.
_rb = "s6-a@example.com"
# Bounded wait for the reply's own dispatch record: reading the last threadRoot right after the ack
# samples a window and can catch an unrelated delivery (measured: it read s6-b).
def _root_count():
    try:
        blob = open(os.path.join(out, "audit.log"), encoding="utf-8", errors="replace").read()
    except Exception:
        return 0
    return len(re.findall(r'"threadRoot"[\s]*:[\s]*"%s"' % re.escape(_rb), blob))


_before = _root_count()
_deadline = time.time() + 90
while time.time() < _deadline and _root_count() <= _before:
    time.sleep(2)
_roots = re.findall(r'"threadRoot"[\s]*:[\s]*"([^"]*)"', ledger)
_ra = _rb if _root_count() > _before else root_of("<s7-reply@example.com>")
def _norm(v):
    # angle brackets differ between a root taken from References and one that is the mail
    # itself; compare identity, not representation
    return v.strip().strip("<>").strip().lower()
root_ok = None if not (_rb and _ra) else (_norm(_rb) == _norm(_ra))
# deerflow derives the thread id from the root, so there is no redirect to record: out of scope for
# the record obligation (contract §16 C17 适用范围), stated instead of silently skipped.

print(json.dumps({"acked": acked == "true", "deleted": victim, "used": used, "reason": reason,
                  "root_ok": root_ok, "root_before": _rb, "root_after": _ra, "landed_in_existing": recreated,
                  "delivered_anywhere": bool(used),
                  "session_gone_observed": reason == "session-gone"}, indent=2))
PY7
        fi
      fi
      ;;
    esac
    # ── s8 (contract C16): the thread's recorded session belongs to ANOTHER anchor ──────────
    case " ${STAGES:-} " in
    *" s8 "*)
      # Same driver as dsh/openclaw (one implementation): it rewrites the SDK thread meta's
      # workspace_path to a foreign anchor, sends a reply on that thread, and reads back whether the
      # product acked it in the CURRENT anchor and recorded `anchor-moved`. deerflow's thread store
      # lives in its app DB, so the session list comes from `threads_db.py list` (the enumerator its
      # s6/s7 already use) instead of a directory glob.
      docker exec "$name" python3 /opt/v2lib/s8_drive.py \
        --addr "$addr" --smtp-port "$((GW_SMTP + 1))" \
        --db /gw/storage/aimail.db --out /out \
        --session-root /app/backend/.deer-flow/data \
        --session-cmd "python3 /opt/v2lib/threads_db.py list /app/backend/.deer-flow/data/deerflow.db" \
        --aimail-home /app/.aimail --settle 20 \
        >> "$out/s8_drive.log" 2>&1 || true
      ;;
    esac
    ;;
  esac

  m3_deerflow_host_stages "$out" "$addr"
  docker exec "$name" bash -lc 'find /app/.aimail /root/.aimail -name agentmail.log -exec cat {} + > /out/audit.log 2>/dev/null || true; cat /tmp/df.log /tmp/df2.log > /out/host.log 2>/dev/null || true; for f in /out/turn_*.log; do [ -f "$f" ] && cat "$f" >> /out/host.log; done; true' >/dev/null 2>&1 || true
  docker rm -f "$name" >/dev/null 2>&1 || true

  if grep -q "SSE reconcile: [1-9]" "$out/host.log" 2>/dev/null; then
    echo armed > "$out/gateway_state"
  else
    echo unknown > "$out/gateway_state"
  fi
  local c1 c2 c3 mx
  c1="$(cat "$out/bindings_count" 2>/dev/null || echo 0)"
  c2="$(cat "$out/bindings_count_after2" 2>/dev/null || echo "$c1")"
  c3="$(cat "$out/bindings_count_final" 2>/dev/null || echo "$c2")"
  mx="$c1"; [ "${c2:-0}" -gt "$mx" ] 2>/dev/null && mx="$c2"
  [ "${c3:-0}" -gt "$mx" ] 2>/dev/null && mx="$c3"
  printf 'max_bindings=%s paused_seen=%s final_bindings=%s\n' \
    "$mx" "$(cat "$out/paused" 2>/dev/null || echo False)" "$c3" > "$out/journey_state"
  return 0
}

host_s1_activate() { host_journey "$1" "$2" "$3" "${4:-NONE}"; }
m3_deerflow_host_stages() {
  local out="$1" addr="$2" stages="" _s
  for _s in $STAGES; do
    case "$_s" in s10|s11|s12) stages="$stages $_s" ;; esac
  done
  [ -n "$stages" ] || return 0
  stages="${stages# }"
  m3_whitelist_host "$addr"
  m3_run_py "l2df-$$" "/app/.aimail" "/app/backend/.venv/bin/python" "$addr" "$stages" "/app/backend/.deer-flow" "/app" >> "$out/m3_stage.log" 2>&1 || true
  return 0
}
host_s3_delivery() { :; }
host_s6_threading() { :; }   # evidence is produced inside the s1 journey (same container ⇒ binding survives)
host_stop() { docker rm -f "l2df-$$" >/dev/null 2>&1 || true; }

host_negative() {
  local jour="$1" addr="$2" out
  out="$jour/neg"; mkdir -p "$out"
  docker run --rm --network host --name "l2df-neg-$$" \
    -e "LLM_API_KEY=${LLM_API_KEY:?}" -e "AH=$addr" -e "GWURL=${GW_URL}" -e "DF_PORT=$DF_API_PORT" \
    -e "M3_ATTESTATION_TRUST_ROOT=${M3_ATTESTATION_TRUST_ROOT:-}" \
    -v "$V2_ROOT/lib:/opt/v2lib:ro" -v "$V2_ROOT/lib/host-hardware/hardware-fingerprint:/run/aimail-host/hardware-fingerprint:ro" -v "${SDK_TARBALL_DIR:?}:/opt/sdk:ro" -v "$out:/out" \
    --entrypoint bash "$DF_IMAGE" -lc '
      set -u
      VPY=/app/backend/.venv/bin/python
      UV="$(command -v uv || true)"
      [ -n "$UV" ] && "$UV" pip install --python "$VPY" /opt/sdk/*.whl >/dev/null 2>&1 || true
      cd /app/backend
      export PYTHONPATH=. DEER_FLOW_AUTH_DISABLED=1 AIMAIL_HOME=/app/.aimail
      export DEERFLOW_HOME=/app AIMAIL_AGENT_HOME=/app
      "$VPY" -m aimail.tools.aimail_agent host-init --host-home /app --if-missing --trust-roots-file <(printf "[\"%s\"]" "$M3_ATTESTATION_TRUST_ROOT") \
        > /out/host_init.log 2>&1 || { echo "Host initialization failed"; cat /out/host_init.log; exit 3; }
      # Deterministic negative: the same `aimail_address` handler the model would call.
      "$VPY" - <<PY > /tmp/neg.log 2>&1
import json
from aimail.tools.aimail_tools import aimail_address
print(json.dumps(aimail_address(action="bind", code="addr-0000-deadbeef", email="$AH", gateway_url="$GWURL")))
PY
      ls /app/.aimail/systems/*/*/agentmail.json 2>/dev/null | wc -l > /out/bindings_count  # contract-allowed: shell glob inside the host container; the canonical value is asserted by run-matrix via BINDING_FILE derived from pysdk/aimail/aimail_contract.py
      tail -n 150 /tmp/neg.log > /out/act.log 2>/dev/null || true
    ' >"$out/rc" 2>&1
  rm -f "$jour/bindings_count" 2>/dev/null || true
  { cp "$out/bindings_count" "$jour/bindings_count"; } 2>/dev/null || echo 0 > "$jour/bindings_count"
  return 0
}
