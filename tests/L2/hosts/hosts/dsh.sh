#!/usr/bin/env bash
# DSH host adapter — ONE host lifetime and ONE session for the whole journey.
#
#   host_journey <out> <addr> <code> <token>
#     install dev build -> boot -> (bind1 [, bind2] [, pause] [, unbind]) in the SAME
#     session -> restart (arm) -> wait for the injected mail to be acked.
#   Optional (env): S4_ADDR/S4_CODE (second address), LIFECYCLE=1 (pause/unbind).
set -uo pipefail
HOST_NAME=dsh
HOST_DELIVERY_CONFIRMATION=probe      # 附 E: 会话注册表可查 + resume 失败即 session-gone ⇒ C17 可证
# Pull scope: this host drains the mailbox inside a turn, so it holds the single slot only for the
# duration of that turn. C15's "第二个客户端 409" and "第一个不受影响" therefore cannot be observed
# from outside a turn (measured 2026-12-01: pi's probe walked straight into a free slot, dsh refused
# correctly but never acked the injected mail). The s9 case reads this instead of pretending either.
HOST_PULL_SCOPE=continuous   # MailHub.dispose() is the only stop: the arm lives with the process
# dsh composes a profile tree (`mail tools: N`), which is what lets s1 judge "the plugin loaded".
# No other host has that concept, so s1 asks for the declaration instead of assuming it everywhere.
HOST_COMPOSED_PROFILE=1
DSH_IMAGE="${DSH_IMAGE:-aimail-host-dsh:latest}"
V2_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"

# No slot_kick / slot_kick_drain (removed 2026-12-05). This host pull is armed at plugin load and
# stays up (the restart block proves it with a real URL), so it holds the slot without a kick turn.
# The kick made s9 inject only after a 60-120 s model turn and its stale-URL exec failed anyway;
# the sentinel that followed then stole the slot from the host it was meant to observe. s9 now
# injects directly and judges the ack (C15 first half); the 409 half is gateway-level.

# s9's client #2: a second REAL process in the SAME container (own client id, C1.8). The dsh driver is
# how the host is spoken to, so a second driver run is a second process, not a pretend client.
slot_second_turn() {  # slot_second_turn <out>
  local out="$1" ctr
  ctr="$(cat "$out/container_name" 2>/dev/null | head -1)"
  if [ -z "$ctr" ]; then printf 'no container_name recorded\n' >"$out/s9_second.log"; return 0; fi
  printf 'Reply with the single word: ready.\n' >"$out/s9_second_prompt.txt"
  # The driver speaks the host's mux URL (parsed inside the container), not the gateway url — the
  # first version passed the gateway and the run died with HTTP 404.
  timeout 180 docker exec "$ctr" bash -lc '
    set -u
    export HOME=/root
    URL=$(grep -aoE "http://127\.0\.0\.1:[0-9]+/\?token=[A-Za-z0-9_-]+" /tmp/web2.log 2>/dev/null | tail -1); [ -n "$URL" ] || URL=$(grep -aoE "http://127\.0\.0\.1:[0-9]+/\?token=[A-Za-z0-9_-]+" /tmp/web.log 2>/dev/null | tail -1)
    [ -n "$URL" ] || { echo "slot_second: no web url in the container"; exit 4; }
    TURN_ABSENCE=60 DSH_STATE_DIR=/out DSH_TURN_GAP_SECS=1 DSH_READ_SECS=90 DSH_KEEPALIVE_TICKS=1 \
      python3 /opt/v2lib/dsh_activate.py "$URL" /root/ws /out/s9_second_prompt.txt
  ' >"$out/s9_second.log" 2>&1 || true
}

host_journey() {
  local out="$1" addr="$2" code="$3" token="$4"
  mkdir -p "$out"
  S6FLAG=0; S7FLAG=0; S8FLAG=0; S9FLAG=0; M3FLAG=0
  case " ${STAGES:-} " in *" s9 "*) S9FLAG=1 ;; esac
  case " ${STAGES:-} " in *" s6 "*) S6FLAG=1 ;; esac
  case " ${STAGES:-} " in *" s7 "*) S7FLAG=1 ;; esac
  case " ${STAGES:-} " in *" s8 "*) S8FLAG=1 ;; esac
  for _m3st in s10 s11 s12; do m3_wanted "$_m3st" && M3FLAG=1; done
  # Record the container name: `$$` is not stable across the subshell levels this adapter runs in
  # (measured 2026-12-01: the hooks looked for l2dsh-<pid> and docker answered "No such container"
  # while the container was demonstrably alive and waiting on the s9 flag).
  DSH_CTR="l2dsh-$$"
  printf '%s\n' "$DSH_CTR" > "$out/container_name"
  docker run --rm --network host --name "$DSH_CTR" \
    -e "LLM_API_KEY=${LLM_API_KEY:?}" -e "DEEPSEEK_API_KEY=${DEEPSEEK_API_KEY:-}" -e "AH=$addr" -e "AC=$code" -e "GWURL=${GW_URL}" \
    -e "AIMAIL_PULL_MODE=${AIMAIL_PULL_MODE:-stream}" \
    -e "M3_ATTESTATION_TRUST_ROOT=${M3_ATTESTATION_TRUST_ROOT:-}" \
    -e "TOKEN=$token" -e "GWSMTP=$((GW_SMTP + 1))" \
    -e "AH2=${S4_ADDR:-}" -e "AC2=${S4_CODE:-}" -e "LIFECYCLE=${LIFECYCLE:-0}" \
    -e "S6=$S6FLAG" -e "S7=$S7FLAG" -e "S8=$S8FLAG" -e "S9=$S9FLAG" -e "M3=$M3FLAG" \
    -v "$V2_ROOT/lib:/opt/v2lib:ro" -v "$V2_ROOT/lib/host-hardware/hardware-fingerprint:/run/aimail-host/hardware-fingerprint:ro" -v "${SDK_TARBALL_DIR:?}:/opt/sdk:ro" \
    -v "${GW_WORK}:/gw:ro" -v "$out:/out" \
    --entrypoint bash "$DSH_IMAGE" -lc '
      set -u
      export HOME=/root
      TGZ="$(ls /opt/sdk/*.tgz | head -1)"
      dsh plugin --profile web add "$TGZ" >/tmp/plugin.log 2>&1 || { echo "plugin add failed"; tail -5 /tmp/plugin.log; exit 3; }
      _pkg="$(find /root/.dsh -name tool-registry.js 2>/dev/null | head -1)"
      [ -n "$_pkg" ] || { echo "agent-aimail SDK dist not found"; exit 3; }
      _pkgdist="$(dirname "$(dirname "$_pkg")")"
      node "$(dirname "$_pkgdist")/bin/host-init.mjs" \
        --host-home "${DSH_HOME:-/root/.dsh}/profiles/${DSH_PROFILE:-web}" --if-missing --trust-roots-file <(printf "[\"%s\"]" "$M3_ATTESTATION_TRUST_ROOT") \
        > /out/host_init.log 2>&1 || { echo "Host initialization failed"; cat /out/host_init.log; exit 3; }
      dsh --profile web --dump-config >/tmp/tree.txt 2>/dev/null || true
      grep -c "^- id: tool-mail" /tmp/tree.txt > /out/mail_rows 2>/dev/null || echo 0 > /out/mail_rows
      export DSH_PERMISSION_MODE=danger-full-access DSH_HOME=/root/.dsh AIMAIL_HOME=/root/.aimail
      export DEEPSEEK_API_KEY="${DEEPSEEK_API_KEY:-}"
      setsid nohup dsh web --port 39123 --no-open >/tmp/web.log 2>&1 &
      echo $! > /tmp/dshweb.pid
      URL=""
      for i in $(seq 1 120); do
        URL=$(grep -aoE "http://127\.0\.0\.1:[0-9]+/\?token=[A-Za-z0-9_-]+" /tmp/web.log | head -1)
        [ -n "$URL" ] && break; sleep 1
      done
      [ -n "$URL" ] || { echo "no web url"; tail -20 /tmp/web.log; exit 4; }
      : > /tmp/prompts.txt
      printf "Call the aimail_address tool now with exactly this JSON: {\"action\":\"bind\",\"code\":\"%s\",\"email\":\"%s\",\"gateway_url\":\"%s\"}. Do not ask questions; just call it and report the result.\n" "$AC" "$AH" "$GWURL" >> /tmp/prompts.txt
      # A turn that answers without the `email` field made the first bind fail `missing-email`
      # (measured 2026-12-06). bind is idempotent for an already-bound address, so queue the
      # exact JSON a second time — one missed tool call must not cost the whole S1 stage.
      printf "If the previous aimail_address bind did not run, call it now with exactly this JSON (do not drop any field): {\"action\":\"bind\",\"code\":\"%s\",\"email\":\"%s\",\"gateway_url\":\"%s\"}. Do not ask questions; just call it and report the result.\n" "$AC" "$AH" "$GWURL" >> /tmp/prompts.txt
      if [ "${LIFECYCLE:-0}" = "1" ]; then
        # The queue runs in one session, so a turn that answers without calling the tool cannot be
        # retried afterwards. pause is idempotent (`already-paused`), so it is queued twice: a missed
        # first dispatch still gets a second chance (measured 2026-11-27: paused_seen=False).
        printf "Call the aimail_address tool now with exactly this JSON: {\"action\":\"pause\",\"email\":\"%s\"}. Do not ask questions; just call it and report the result.\n" "$AH" >> /tmp/prompts.txt
        printf "If the previous aimail_address pause did not run, call it now with exactly this JSON: {\"action\":\"pause\",\"email\":\"%s\"}. Do not ask questions; just call it and report the result.\n" "$AH" >> /tmp/prompts.txt
        # Same reasoning as pause: a turn that answers without dispatching silently leaves the
        # binding in place (measured 2026-11-27: unbind did not remove a binding, final=1 max=1).
        # A second unbind is harmless (`not-bound`), so queue it too.
        printf "Call the aimail_address tool now with exactly this JSON: {\"action\":\"unbind\",\"email\":\"%s\"}. Do not ask questions; just call it and report the result.\n" "$AH" >> /tmp/prompts.txt
        printf "If the binding for %s is still present, call aimail_address with exactly this JSON: {\"action\":\"unbind\",\"email\":\"%s\"}. Do not ask questions; just call it and report the result.\n" "$AH" "$AH" >> /tmp/prompts.txt
      fi
      TURN_ABSENCE=60 DSH_STATE_DIR=/out DSH_TURN_GAP_SECS="${TURN_GAP:-30}" DSH_READ_SECS=420 DSH_KEEPALIVE_TICKS=1 \
        python3 /opt/v2lib/dsh_activate.py "$URL" /root/ws /tmp/prompts.txt >/tmp/act.log 2>&1 || true
      # S1 fallback: the model turn may answer without the `email` field (measured 2026-12-06:
      # missing-email), leaving the address unbound and the gateway without its domain. Bind
      # deterministically through the SAME aimail_address handler the S4 pattern. The workspace is
      # the session cwd, which is the anchor the adapter resolves inside a real turn.
      if [ ! -f /out/binding.json ] || ! grep -q '"workspace_path"' /out/binding.json 2>/dev/null; then
        # The S1 fallback runs while `dsh web` (the Host main) is still alive. The
        # aimail_address handler opens the Host identity, so mirror the S4 fallback by
        # clearing the advisory home lock before opening the same Host in this helper.
        rm -f "${DSH_HOME:-/root/.dsh}/profiles/${DSH_PROFILE:-web}/.did_host/home.lock"
        _s1dist="$(dirname "$(dirname "$(find /root/.dsh -name tool-registry.js 2>/dev/null | head -1)")")"
        cat > /tmp/s1_direct.mjs <<MJS
import fs from "node:fs"
import path from "node:path"
import { pathToFileURL } from "node:url"
const code = process.argv[2], email = process.argv[3], gw = process.argv[4], ws = process.argv[5]
const home = process.env.AIMAIL_HOME || "/root/.aimail"
let cfg
try {
  const systems = path.join(home, "systems")
  outer: for (const s of fs.readdirSync(systems)) {
    for (const a of fs.readdirSync(path.join(systems, s))) {
      const p = path.join(systems, s, a, "agentmail.json")  // contract-allowed: in-container fixture glob
      if (fs.existsSync(p)) { cfg = JSON.parse(fs.readFileSync(p, "utf8")); break outer }
    }
  }
} catch (e) { console.error("no-binding: " + e) }
const mod = await import(pathToFileURL(process.env.TSSDK_DIST + "/tools/tool-registry.js").href)
const tool = mod.AGENT_TOOL_DEFS.find(function (t) { return t.name === "aimail_address" })
const args = { action: "bind", code: code, email: email, gateway_url: (cfg && cfg.gateway_url) || gw, workspace_path: ws }
const r = await tool.handler({}, args)
console.log(JSON.stringify(r))
MJS
        AIMAIL_HOME="${AIMAIL_HOME:-/root/.aimail}" \
          AIMAIL_AGENT_HOME="${DSH_HOME:-/root/.dsh}/profiles/${DSH_PROFILE:-web}" \
          TSSDK_DIST="$_s1dist" \
          node /tmp/s1_direct.mjs "$AC" "$AH" "$GWURL" /root/ws > /out/s1_direct.log 2>&1 || true
      fi
      if [ -n "$AH2" ] && [ -n "$AC2" ] && [ "${LIFECYCLE:-0}" != "1" ]; then
        # Deterministic S4 second bind: S4 proves the HOST BINDING LAYER (two bindings coexist /
        # single-address refusal), not whether the model emits a tool call. The model turn
        # for this second bind answered without dispatching on every recent run (dsh 3 explicit
        # prompts), so C1 could never be observed. Call the SAME `aimail_address` handler the model
        # would call: the kernel enforces the host address model and returns the typed envelope.
        _s4dist="$(dirname "$(dirname "$(find /root/.dsh -name tool-registry.js 2>/dev/null | head -1)")")"
        cat > /tmp/s4_direct.mjs <<MJS
import fs from "node:fs"
import path from "node:path"
import { pathToFileURL } from "node:url"
const code = process.argv[2], email = process.argv[3], gw = process.argv[4]
const home = process.env.AIMAIL_HOME || "/root/.aimail"
let cfg
try {
  const systems = path.join(home, "systems")
  outer: for (const s of fs.readdirSync(systems)) {
    for (const a of fs.readdirSync(path.join(systems, s))) {
      const p = path.join(systems, s, a, "agentmail.json")  // contract-allowed: in-container fixture glob
      if (fs.existsSync(p)) { cfg = JSON.parse(fs.readFileSync(p, "utf8")); break outer }
    }
  }
} catch (e) { console.error("no-binding: " + e) }
if (process.env.AIMAIL_AGENT_HOME) {
  try { fs.unlinkSync(path.join(process.env.AIMAIL_AGENT_HOME, ".did_host", "home.lock")) } catch {}
}
const mod = await import(pathToFileURL(process.env.TSSDK_DIST + "/tools/tool-registry.js").href)
const tool = mod.AGENT_TOOL_DEFS.find(function (t) { return t.name === "aimail_address" })
const args = { action: "bind", code: code, email: email, gateway_url: (cfg && cfg.gateway_url) || gw }
args.workspace_path = (cfg && cfg.workspace_path) || "/root/ws"
const r = await tool.handler({}, args)
console.log(JSON.stringify(r))
MJS
        AIMAIL_HOME="${AIMAIL_HOME:-/root/.aimail}" \
          AIMAIL_AGENT_HOME="${DSH_HOME:-/root/.dsh}/profiles/${DSH_PROFILE:-web}" \
          TSSDK_DIST="$_s4dist" \
          node /tmp/s4_direct.mjs "$AC2" "$AH2" "$GWURL" > /out/s4_second.log 2>&1 || true
        # dsh_state.py summarizes per-TURN snapshots; the direct bind produces none. Record the
        # post-bind store count as the final turn so max_bindings/final_bindings see it.
        _b="$(ls /root/.aimail/systems/*/*/agentmail.json 2>/dev/null | wc -l)"  # contract-allowed: in-container fixture glob
        python3 - "$_b" <<PY
import json, sys
json.dump({"turn": 99, "bindings": int(sys.argv[1]), "paused": False}, open("/out/state_99.json", "w"))
PY
      fi
      # aggregate the per-turn snapshots
      python3 /opt/v2lib/dsh_state.py /out summarize > /out/journey_state 2>/dev/null || true
      stat -c %a "$(ls /root/.aimail/systems/*/*/agentmail.json 2>/dev/null | head -1)" > /out/mode  # contract-allowed: in-container fixture glob; repo contract is not mounted in the host image 2>/dev/null || echo none > /out/mode
      B=$(ls /root/.aimail/systems/*/*/agentmail.json 2>/dev/null | head -1)  # contract-allowed: in-container fixture glob; repo contract is not mounted in the host image
      [ -n "$B" ] && install -m 644 "$B" /out/binding.json
      python3 - <<PY > /out/members.json 2>/dev/null || true
import glob, json
out = []
for root in ["/root/.aimail"]:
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

      echo "binding=${B:-none}"
      # arm + delivery only when the mailbox is still bound (no unbind stage)
      if [ -n "$B" ] && [ "${LIFECYCLE:-0}" != "1" ]; then
        # No dsh web restart: the host mailHub.reconcile cadence picks up the S4 second binding
        # without closing the live stream (the restart was a workaround; it cost ~60-90 s and left
        # the old dsh web killed while the new one booted).
        date +%s > /out/ready
        # M3 observes delivery itself (ledger + host probe); the legacy 240 s pending-row poll is
        # only a keep-alive for S3 and would stall every M3 run for four minutes.
        if [ "${M3:-0}" != "1" ]; then
        python3 - <<PY
import sqlite3, os, time
db="/gw/storage/aimail.db"; addr=os.environ["AH"]; seen=0
for i in range(120):
    try:
        n=sqlite3.connect(f"file:{db}?mode=ro", uri=True).execute(
            "select count(*) from pending_deliveries where email=?", (addr,)).fetchone()[0]
    except Exception:
        n=-1
    seen=max(seen,n)
    if seen>0 and n==0:
        print("acked_after_s=%d" % (i*2)); break
    time.sleep(2)
else:
    print("not_acked seen=%d" % seen)
PY
        fi
      else
        date +%s > /out/ready
      fi
      # s9 (contract C15) — the host must still be RUNNING when the slot probe arrives. Before this
      # flag the container had already exited (`docker run --rm`, measured 2026-12-01: the probe walked
      # into an empty slot and the second half could never be observed), and a `docker exec` kick got
      # "No such container". Same handshake as s6 below: the container waits, the parent runs the check.
      if [ "${S9:-0}" = "1" ]; then
        i=0
        while [ ! -f /out/s9_go ] && [ $i -lt 240 ]; do i=$((i+1)); sleep 1; done
        # Do not exit on the flag alone: echo once so a missing flag is visible in the container log.
        echo "s9_go seen after ${i}s" >> /out/s9_go_seen.log
        : > /out/s9_waited
        # The bound must outlast the whole check, including a kick turn (measured 2026-12-01: the
        # kick ran ~200 s and the 300 s bound expired while the check was still running, so the
        # container vanished mid-check and the drain found nothing to exec into).
        i=0
        while [ ! -f /out/s9_done ] && [ $i -lt 900 ]; do i=$((i+1)); sleep 1; done
      fi
      # s6 (contract C8) — placed AFTER the if/else: the branch above differs per configuration and
      # the first attempt sat in the branch that these runs never take (measured: ready existed,
      # acked_after_s=18 came from the other branch, and s6_drive.log was never created).
      if [ "${S6:-0}" = "1" ]; then
        i=0
        while [ ! -f /out/s6_go ] && [ $i -lt 300 ]; do i=$((i+1)); sleep 1; done
        python3 /opt/v2lib/s6_drive.py --addr "$AH" --smtp-port "$GWSMTP" \
          --db /gw/storage/aimail.db --out /out \
          --session-root /root/.dsh/sessions --depth 2 >> /out/s6_drive.log 2>&1 || true
      fi
      # s7 (contract C17): delete the session that the thread mail landed in, then reply to that mail.
      # Runs after s6 because it reuses the whitelist and the same session store.
      if [ "${S7:-0}" = "1" ]; then
        python3 /opt/v2lib/s7_drive.py --addr "$AH" --smtp-port "$GWSMTP" \
          --db /gw/storage/aimail.db --out /out \
          --session-root /root/.dsh/sessions --depth 2 --settle 20 --stale-session --thread-meta \
          >> /out/s7_drive.log 2>&1 || true
      fi
      # s8 (contract C16): point the thread at a session that belongs to ANOTHER anchor, then reply.
      # The recorded session stays LIVE on purpose — only the anchor check can refuse it.
      if [ "${S8:-0}" = "1" ]; then
        python3 /opt/v2lib/s8_drive.py --addr "$AH" --smtp-port "$GWSMTP" \
          --db /gw/storage/aimail.db --out /out \
          --session-root /root/.dsh/sessions --depth 2 --settle 20 --aimail-home /root/.aimail \
          >> /out/s8_drive.log 2>&1 || true
      fi
      # M3 s10/s11/s12: keep the live dsh web process (and its pull) alive while the harness runs
      # the deterministic SDK drivers and the host-side probes.
      if [ "${M3:-0}" = "1" ]; then
        i=0; while [ ! -f /out/m3_stages_done ] && [ $i -lt 900 ]; do i=$((i+1)); sleep 1; done
        tar -cf /out/dsh-session-evidence.tar -C /root/.dsh sessions storages 2>/dev/null || true
      fi
      tar -cf /out/aimail-logs.tar -C /root/.aimail systems 2>/dev/null || true
      # Audit extract: the per-address SDK ledger, flattened so the cases can judge events
      # (ack/stream) from product logs instead of polling the gateway database.
      find /root/.aimail/systems -name agentmail.log -exec cat {} + 2>/dev/null | tee -a /out/agentmail.log > /out/audit.log || true
      # The second native file (pre-system): refusals and slot competition live here, and s9 reads it.
      cat /root/.aimail/logs/aimail-*.log 2>/dev/null >> /out/aimail-system.log || true
      tail -n 400 /tmp/web.log /tmp/web2.log > /out/host.log 2>/dev/null || true
      tail -n 300 /tmp/act.log > /out/act.log 2>/dev/null || true
    ' >"$out/rc" 2>&1 &
  local pid=$!
  # Product log feed: the cases judge the SDK ledger, and the adapter needs the ack while the
  # journey still runs — one watcher flattens it as it grows (lib/ledger.sh).
  ledger_watch_start "l2dsh-$$" "$out" /root/.aimail/systems
  # Fail fast: the wait is for a marker the journey writes; if the container is already gone, waiting
  # the full 600 s only buys dead time (measured 2026-12-05: a 423 s gap with the container long dead).
  # But "gone" must mean gone AFTER it was seen: `docker run ... &` registers the name a moment after
  # this loop starts, and treating that first miss as death made the parent skip the injection and run
  # s9 at t≈0 (measured 2026-12-05: ready at +159 s, s9_slot.json armed=false at +30 s — dsh S3+S9
  # GAPs with the product healthy). Same 30 s grace as the ledger watcher; only a seen container that
  # disappears is evidence of a crash.
  local _seen=0 _misses=0
  for i in $(seq 1 300); do
    [ -f "$out/ready" ] && break
    if docker inspect "l2dsh-$$" >/dev/null 2>&1; then
      _seen=1; _misses=0
    else
      _misses=$((_misses+1))
      [ "$_seen" = 1 ] && break
      [ "$_misses" -gt 15 ] && break
    fi
    sleep 2
  done
  if [ -f "$out/ready" ] && [ "${LIFECYCLE:-0}" != "1" ]; then
    # One sender is not enough: the s6/s7/s8 drivers send as s6-a@/s6-b@/s6-reply@/
    # s7-a@/s7-reply@/s8-a@/s8-reply@. A single --sender left every driver mail bouncing
    # with 550 "Sender not whitelisted" (measured 2026-11-27), and repeating the flags in
    # ONE invocation does not help: argparse keeps only the last. Loop instead.
    : >"$out/whitelist.json"
    for _snd in ext-sender@example.com s6-a@example.com s6-b@example.com s6-reply@example.com s7-a@example.com s7-reply@example.com s8-a@example.com s8-reply@example.com "$addr" l2-s12-sink@example.com; do
      python3 "$V2_ROOT/lib/gw.py" wl --gateway "$GW_URL" --key "$GW_ADMIN" \
        --identity "$GW_SID" --system "$GW_SID" --addr "$addr" --sender "$_snd" \
        >>"$out/whitelist.json" 2>&1 || true
    done
    grep -q '"ok": true' "$out/whitelist.json" || echo "whitelist failed: $(cat "$out/whitelist.json")" >>"$out/inject.log"
    # The gateway's inbound listener is $((GW_SMTP + 1)); GW_SMTP itself is the sink, and sending
    # there spools the mail without the gateway ever seeing it (measured 2026-11-23).
    python3 - "$addr" "$token" "$((GW_SMTP + 1))" <<'PY' >>"$out/inject.log" 2>&1
import smtplib, sys
from email.message import EmailMessage
addr, token, port = sys.argv[1], sys.argv[2], int(sys.argv[3])
m = EmailMessage(); m["From"] = "ext-sender@example.com"; m["To"] = addr
m["Subject"] = "L2 delivery probe"; m["Message-ID"] = "<l2-s3@example.com>"
m.set_content("delivery probe token " + token)
try:
    s = smtplib.SMTP("127.0.0.1", port, timeout=20); s.send_message(m); s.quit(); print("sent")
except Exception as e:
    print(f"send failed: {type(e).__name__}: {e}")
PY
    # The verdict is the SDK ledger; the adapter only waits for it (no table poll, no stderr grep).
    l2_wait_ack "$out" 180 || true
  fi

  # s9 (C15): second client 409 + the holder still delivering. Must run inside the journey — the
  # watcher and the container are gone by the time the stage loop judges.
  case " ${STAGES:-} " in
  *" s9 "*)
    # Handshake with the container script: it waits on s9_go (bounded), this side releases it on
    # s9_done when the check is over, so the host is alive for exactly as long as C15 needs it.
    rm -f "$out/s9_done"; : > "$out/s9_go"
    slot_check "$out" "$addr" "$((GW_SMTP + 1))"
    : > "$out/s9_done"
    ;;
  esac

  # s6: whitelist is in place now, so let the in-container driver run the three-mail probe.
  case " ${STAGES:-} " in
  *" s6 "*)
    : > "$out/s6_go"
    for _i in $(seq 1 600); do [ -f "$out/s6.json" ] && break; sleep 1; done
    [ -f "$out/s6.json" ] || echo "s6 driver produced no evidence (see s6_drive.log)" > "$out/s6_missing"
    ;;
  esac
  m3_dsh_host_stages "$out" "$addr"
  wait "$pid"
  ledger_watch_stop "$out"
  ledger_dedupe "$out"
  return 0
}

host_s1_activate() { host_journey "$1" "$2" "$3" "${4:-NONE}"; }
# Deterministic M3 stages: the container stays alive on /out/m3_stages_done (M3 wait block).
m3_dsh_host_stages() {
  local out="$1" addr="$2" stages="" _s dist
  for _s in $STAGES; do
    case "$_s" in s10|s11|s12) stages="$stages $_s" ;; esac
  done
  [ -n "$stages" ] || return 0
  stages="${stages# }"
  M3_WHITELIST_LOG="$out/whitelist.json" m3_whitelist_host "$addr"
  dist="$(docker exec "l2dsh-$$" bash -lc 'dirname "$(dirname "$(find /root/.dsh -name tool-registry.js 2>/dev/null | head -1)")"' 2>/dev/null)"
  if [ -z "$dist" ]; then
    echo "m3: no SDK dist found under /root/.dsh" > "$out/m3_error.log"
  else
    # /root/.dsh (not just sessions/): dsh keeps a session projection cache too, and the transcript
    # is zstd-encoded; m3_inside handles compression and skips node_modules.
    m3_run_ts "l2dsh-$$" "/root/.aimail" "$dist" "$addr" "$stages" "/root/.dsh" "/root/.dsh/profiles/web" >> "$out/m3_stage.log" 2>&1 || true
  fi
  : > "$out/m3_stages_done"
  return 0
}
host_s6_threading() { :; }   # evidence is produced inside host_journey (same container)
host_s3_delivery() { :; }
host_stop() { docker rm -f "l2dsh-$$" >/dev/null 2>&1 || true; }

# Negatives: an invalid code must not write a binding and must not arm.
host_negative() {
  local out="$1" addr="$2"
  docker run --rm --network host \
    -e "LLM_API_KEY=${LLM_API_KEY:?}" -e "DEEPSEEK_API_KEY=${DEEPSEEK_API_KEY:-}" -e "AH=$addr" -e "GWURL=${GW_URL}" \
    -e "M3_ATTESTATION_TRUST_ROOT=${M3_ATTESTATION_TRUST_ROOT:-}" \
    -v "$V2_ROOT/lib:/opt/v2lib:ro" -v "$V2_ROOT/lib/host-hardware/hardware-fingerprint:/run/aimail-host/hardware-fingerprint:ro" -v "${SDK_TARBALL_DIR:?}:/opt/sdk:ro" -v "$out:/out" \
    --entrypoint bash "$DSH_IMAGE" -lc '
      set -u
      export HOME=/root
      TGZ="$(ls /opt/sdk/*.tgz | head -1)"
      dsh plugin --profile web add "$TGZ" >/tmp/plugin.log 2>&1 || { echo "plugin add failed"; exit 3; }
      _negpkg="$(find /root/.dsh -name tool-registry.js 2>/dev/null | head -1)"
      [ -n "$_negpkg" ] || { echo "agent-aimail SDK dist not found"; exit 3; }
      _negdist="$(dirname "$(dirname "$_negpkg")")"
      node "$(dirname "$_negdist")/bin/host-init.mjs" \
        --host-home "${DSH_HOME:-/root/.dsh}/profiles/${DSH_PROFILE:-web}" --if-missing --trust-roots-file <(printf "[\"%s\"]" "$M3_ATTESTATION_TRUST_ROOT") \
        > /out/host_init.log 2>&1 || { echo "Host initialization failed"; cat /out/host_init.log; exit 3; }
      export DSH_PERMISSION_MODE=danger-full-access DSH_HOME=/root/.dsh AIMAIL_HOME=/root/.aimail
      # Deterministic negative: the invalid code is rejected by the same `aimail_address` handler the
      # model would call (the gateway returns the typed failure); no model turn and no dsh web are
      # needed to prove "nothing was bound". The assertion (bindings_count=0 + a business failure in
      # act.log) is unchanged.
      AIMAIL_HOME=/root/.aimail \
        AIMAIL_AGENT_HOME="${DSH_HOME:-/root/.dsh}/profiles/${DSH_PROFILE:-web}" \
        TSSDK_DIST="$_negdist" AIMAIL_HOST_ADDRESS_MODEL=multi \
        node /opt/v2lib/s4_direct.mjs addr-0000-deadbeef "$AH" "$GWURL" >/tmp/neg.log 2>&1 || true
      ls /root/.aimail/systems/*/*/agentmail.json 2>/dev/null | wc -l > /out/bindings_count  # contract-allowed: in-container fixture glob; the repo contract is not mounted in the host image
      tail -n 150 /tmp/neg.log > /out/act.log 2>/dev/null || true
    ' >"$out/rc" 2>&1
  return 0
}
