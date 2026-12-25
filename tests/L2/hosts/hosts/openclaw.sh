#!/usr/bin/env bash
# OpenClaw host adapter — one gateway lifetime, sequential turns over /hooks/agent.
#
#   host_journey <out> <addr> <code> <token>
#     install dev build -> config -> boot gateway -> (bind1 [, bind2] [, pause] [, unbind])
#     -> restart (arm) -> wait for the injected mail to be acked.
set -uo pipefail
HOST_NAME=openclaw
# Measured 2026-11-27: two binding files coexisted (b1=1, b2=2) under
# /app/.aimail/systems/*/*/agentmail.json  # contract-allowed: in-container fixture glob; the repo contract is not mounted in the host image — the multi-address layout. Declared explicitly so the
# capability cannot be inherited from whichever host was sourced before this one.
HOST_ADDRESS_MODEL=multi
HOST_DELIVERY_CONFIRMATION=unconfirmed  # 附 E: 200＝cron job 入队，无 run/session 查询；C17 仍受判（需证据，缺则 GAP）
HOST_RISK_ACCEPTED="owner 2026-11-25: openclaw 200=入队、无 run 查询；接受 ack-未落地风险"
OC_IMAGE="${OC_IMAGE:-aimail-host-openclaw:latest}"
V2_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"

# s9's client #2: a second REAL process in the SAME container (its own client id — the kernel locks one
# per process, C1.8). Same home ⇒ same binding; different process ⇒ real contention for the slot.
slot_second_turn() {  # slot_second_turn <out>
  local out="$1"
  timeout 120 docker exec "l2oc-$$" bash -lc \
    'export HOME=/app; openclaw agent --local --message "Reply with the single word: ready."' \
    >"$out/s9_second.log" 2>&1 || true
}

host_journey() {
  local out="$1" addr="$2" code="$3" token="$4"
  mkdir -p "$out"
  local second="" lifecycle="${LIFECYCLE:-0}"
  if [ -n "${S4_ADDR:-}" ] && [ -n "${S4_CODE:-}" ]; then second="${S4_ADDR}|${S4_CODE}"; fi
  S6FLAG=0; S7FLAG=0; S8FLAG=0; S9FLAG=0; M3FLAG=0
  case " ${STAGES:-} " in *" s9 "*) S9FLAG=1 ;; esac
  case " ${STAGES:-} " in *" s7 "*) S7FLAG=1 ;; esac
  case " ${STAGES:-} " in *" s8 "*) S8FLAG=1 ;; esac
  case " ${STAGES:-} " in *" s6 "*) S6FLAG=1 ;; esac
  for _m3st in s10 s11 s12; do m3_wanted "$_m3st" && M3FLAG=1; done
  # The image's default user is not the host runner's uid, and /out is a host directory: every
  # write inside the container failed with "Permission denied" (phases/binding/audit all lost,
  # which read as "no binding written and no environment error" — measured 2026-12-13).
  mkdir -p "$out"; chmod 777 "$out" 2>/dev/null || true
  docker run --rm --network host --name "l2oc-$$" \
    -e "LLM_API_KEY=${LLM_API_KEY:?}" -e "AH=$addr" -e "AC=$code" -e "GWURL=${GW_URL}" \
    -e "M3_ATTESTATION_TRUST_ROOT=${M3_ATTESTATION_TRUST_ROOT:-}" \
    -e "SECOND=$second" -e "LIFECYCLE=$lifecycle" -e "TOKEN=$token" -e "GWSMTP=$((GW_SMTP + 1))" \
    -e "S6=$S6FLAG" -e "S7=$S7FLAG" -e "S8=$S8FLAG" -e "S9=$S9FLAG" -e "M3=$M3FLAG" -e "OPENCLAW_SKIP_CRON=1" \
    -v "$V2_ROOT/lib:/opt/v2lib:ro" -v "$V2_ROOT/lib/host-hardware/hardware-fingerprint:/run/aimail-host/hardware-fingerprint:ro" -v "${SDK_TARBALL_DIR:?}:/opt/sdk:ro" \
    -v "${GW_WORK}:/gw:ro" -v "$out:/out" \
    --entrypoint bash "$OC_IMAGE" -lc '
      set -u
      export HOME=/app
      # Phase marks (epoch seconds) so a run can be attributed without guesswork: the container
      # writes /out/phases.txt and the matrix copies it into the evidence dir.
      _ph() { echo "t=$(date +%s) phase=$1 ${2:-}" >> /out/phases.txt; }
      _ph container_start
      python3 - <<PY
import json, os, pathlib
p = pathlib.Path("/app/.openclaw/openclaw.json")
c = json.loads(p.read_text()) if p.exists() else {}
provs = ((c.setdefault("models", {})).setdefault("providers", {}))
prov = provs.setdefault("custom-api-xiaomimimo-com", {
    "baseUrl": "https://api.xiaomimimo.com/v1", "api": "openai-completions",
    "models": [{"id": "mimo-v2.6-flash"}]})
prov["apiKey"] = os.environ["LLM_API_KEY"]
c.setdefault("agents", {}).setdefault("defaults", {})["model"] = "custom-api-xiaomimimo-com/mimo-v2.6-flash"
c.setdefault("plugins", {}).update({"enabled": True, "allow": ["agent-aimail"]})
c["plugins"].setdefault("entries", {})["agent-aimail"] = {"enabled": True}
# The image default starts a managed memory-core dreaming cron job; its agent turn competes
# with S3/S9 and is what produced the 503 "did not start before admission timeout".
mc = c["plugins"]["entries"].setdefault("memory-core", {})
mc["enabled"] = False
mc.setdefault("config", {}).setdefault("dreaming", {})["enabled"] = False
# The image also has a managed cron (heartbeat/dreaming) that runs an agent turn and holds
# the runner; disable scheduling at the config and environment level.
c.setdefault("cron", {})["enabled"] = False
# capability-registered tools: no tools.alsoAllow (a stale allow-list hides them)
c.setdefault("hooks", {}).update({"enabled": True, "token": "l2-hook-token",
                                   "defaultSessionKey": "agent:main:main"})
# C8 (same thread ⇒ same host session) is OPT-IN on this host: the plugin only forwards its
# thread-derived sessionKey when the host allows request session keys and the prefix is whitelisted
# (tssdk .../openclaw/inbound.ts:274-280). Without this the host mints hook:<uuid> per email and every
# mail looks like a new session — measured 3 → 4 → 5 before this line existed.
# Gated on S6: enabling this broke DELIVERY in the s6 run (acked=false for all three mails, one
# session in the host list), so it must not silently change the s1-s5 path before that is understood.
if os.environ.get("S6") == "1":
    # The gateway REFUSES TO START unless the whitelist also carries "hook:" (verified in-container:
    # "hooks.allowedSessionKeyPrefixes must include 'hook:' when hooks.defaultSessionKey is unset").
    # With only "agent:" the gateway never came up, so nothing was pulled and all three s6 mails stayed
    # unacked — that is what the earlier "switch on ⇒ delivery stops" measurement actually was.
    c["hooks"].update({"allowRequestSessionKey": True,
                       "allowedSessionKeyPrefixes": ["agent:", "hook:"]})
c.setdefault("gateway", {}).update({"mode": "local", "port": 39200, "auth": {"token": "l2-oc-token"}})
p.parent.mkdir(parents=True, exist_ok=True); p.write_text(json.dumps(c, indent=2))
PY
      if [ "'${SDK_KIND:-ts}' " = none ]; then echo "L3: SDK install skipped (host must install the published package)" >>/tmp/plugin.log; else
      TGZ="$(ls /opt/sdk/*.tgz | head -1)"
      openclaw plugins install "$TGZ" --force --accept-capabilities >/tmp/plugin.log 2>&1 || { echo "plugin install failed"; tail -8 /tmp/plugin.log; exit 3; }
      openclaw plugins enable agent-aimail --accept-capabilities >/tmp/enable.log 2>&1 || true
      openclaw config set plugins.allow "[\"agent-aimail\"]" --json >>/tmp/enable.log 2>&1 || true
      # An enabled plugin is not a LOADED one: L3 measured this host listing the plugin in its
      # registry while the session had none of its tools. The only route that actually loads it is
      # an explicit `plugins.load.paths` entry pointing at the package directory — write it from
      # wherever the install landed, then prove the load with `plugins list`.
      _pkgdir="$(find /app/.openclaw -maxdepth 7 -path '*agent-aimail/package.json' 2>/dev/null | head -1)"
      if [ -n "$_pkgdir" ]; then
        _pkgdir="$(dirname "$_pkgdir")"
        openclaw config set plugins.load.paths "[\"$_pkgdir\"]" --json >>/tmp/enable.log 2>&1 || true
      fi
      [ -n "$_pkgdir" ] || { echo "agent-aimail package not found"; exit 3; }
      node "$_pkgdir/bin/host-init.mjs" --host-home /app/.openclaw --if-missing --trust-roots-file <(printf "[\"%s\"]" "$M3_ATTESTATION_TRUST_ROOT") \
        > /out/host_init.log 2>&1 || { echo "Host initialization failed"; cat /out/host_init.log; exit 3; }
      { echo "── plugins list (aimail rows)"; openclaw plugins list 2>&1 | grep -i aimail || echo "<no aimail row>";
        echo "── plugins.load.paths"; openclaw config get plugins.load.paths 2>&1 | head -3;
        echo "── package dir: ${_pkgdir:-<none>}"; } > /out/plugin-evidence.log 2>&1
      fi
      _ph plugin_installed
      pkill -f "openclaw gateway" 2>/dev/null; sleep 2
      . /opt/v2lib/turnlib.sh
      TURN_CEILING=240
      echo "boot: embedded agent mode (no gateway during turns)" >/tmp/gw.log
      # _oc_calls: the aimail_address calls this host recorded in its transcript. A REFUSED call is a
      # completed turn too, so it must count as progress — otherwise a refusal can only end at the ceiling.
      _oc_calls() {
        python3 - <<'PY' 2>/dev/null || echo 0
import sqlite3
db = "/app/.openclaw/agents/main/agent/openclaw-agent.sqlite"
c = sqlite3.connect("file:" + db + "?mode=ro", uri=True)
q = "select count(*) from transcript_events where event_json like ?"
print(c.execute(q, ("%aimail_address%",)).fetchone()[0])
PY
      }
      # _turn <message> [<effect-cmd>]
      #
      # A turn ends on what it produced, never on the CLI exiting: `openclaw agent --local` does not
      # exit after its tool call (measured 2026-11-29: binding visible at 34 s, process still running
      # at 244 s). The wait is lib/turnlib.sh; the progress token adds the recorded tool calls above.
      _turn() {
        local _msg="$1" _when="${2:-}"
        _ph turn_start "$(echo "$_msg" | cut -c1-40 | tr " " "_")"
        pkill -f "openclaw gateway" 2>/dev/null; sleep 2
        : > /tmp/turn.log
        TURN_EXTRA=_oc_calls turn_run /tmp/turn.log "$_when" -- \
          openclaw agent --local --message "$_msg"
        cat /tmp/turn.log >> /tmp/turns.log 2>/dev/null || true
        echo "turn: $(tail -3 /tmp/turn.log | tr "\n" " " | cut -c1-200)"
      }
      # _bind <addr> <code> <want-count>
      #
      # The effect watched is the BINDING COUNT reaching <want-count>, not "a binding file exists":
      # with the old watch the second bind returned immediately because the first address already
      # satisfied it, and S4 reported "only 1 binding(s) after the second activation".
      #
      # Attempts are bounded by evidence, not by time: 2 turns at most, and the second one carries
      # what the first left behind. A recorded call that moved nothing may be a mangled code (worth
      # the literal retry); two turns without a recorded call at all means the host never dispatched.
      _bind() {
        local _a=0 _bad=0 _hint="" _c0 _s
        while [ "$_a" -lt 3 ]; do
          _a=$((_a+1))
          local _watch="test \"\$(ls -d /app/.aimail/systems/*/*/agentmail.json 2>/dev/null | wc -l)\" -ge ${3:-1}"   # contract-allowed: in-container fixture counts the SDK binding files
          _c0="$(_oc_calls)"
          _turn "Dispatch exactly this tool call and nothing else -- tool id aimail_address, args {\"action\":\"bind\",\"code\":\"$2\",\"email\":\"$1\",\"gateway_url\":\"$GWURL\"}.$_hint The code has five dash-separated groups; copy it character by character. Report only the tool result." "$_watch"
          # The turn is killed the moment its effect is observable, but the file write can land a beat
          # later (measured: 0 bindings at the check, 1 one second after) — settle before judging,
          # otherwise a turn that DID work is retried and the cell reports "no dispatch".
          _s=0
          while [ "$_s" -lt 10 ]; do
            eval "$_watch" >/dev/null 2>&1 && return 0
            _s=$((_s+1)); sleep 1
          done
          if [ "$(_oc_calls)" -gt "$_c0" ]; then
            _bad=$((_bad+1))
            echo "REFUSED $_a: the tool call completed and the binding count did not move" >> /tmp/turns.log
            _ph bind_refused "want=${3:-1} attempt=$_a"
            _hint=" The previous attempt ran the tool and the binding count did not move: dispatch_action with id aimail_address, and copy the code character by character."
          elif [ "${TURN_HOW:-}" = dead ]; then
            _bad=$((_bad+1))
            echo "NODISPATCH $_a: no tool call and no output for ${TURN_ABSENCE}s (ms=${TURN_MS})" >> /tmp/turns.log
            _hint=" The previous attempt dispatched nothing (the host transcript has no aimail_address call): use dispatch_action with id aimail_address."
          fi
          [ "$_bad" -ge 2 ] && break
        done
        echo "RETRY: $((_a-1)) retries exhausted without a binding" >> /tmp/turns.log
        return 1
      }
      # openclaw exposes plugin tools through the meta-tool surface: the model must
      # dispatch by id (dispatch_action), not call aimail_address directly.
      _bind "$AH" "$AC" 1
      _ph bind_done
      python3 /opt/v2lib/dsh_state.py /app/.aimail count > /out/b1 2>/dev/null || echo 0 > /out/b1
      if [ -n "$SECOND" ]; then
        SADDR="${SECOND%%|*}"; SCODE="${SECOND##*|}"
        # Deterministic S4: the same aimail_address handler writes the second address BEFORE the
        # gateway boots, so the gateway own startInboundPull sees both bindings and the
        # "aggregate stream from 2+ bindings" evidence still comes from the HOST reconcile, not
        # from a model turn.
        _pedist="$(dirname "$(dirname "$(find /app/.openclaw/extensions -name tool-registry.js 2>/dev/null | head -1)")")"
        AIMAIL_HOME=/app/.aimail AIMAIL_AGENT_HOME=/app/.openclaw \
          AIMAIL_HOST_ADDRESS_MODEL=multi TSSDK_DIST="$_pedist" \
          node /opt/v2lib/s4_direct.mjs "$SCODE" "$SADDR" "$GWURL" > /out/s4_second.log 2>&1 || true
        python3 /opt/v2lib/dsh_state.py /app/.aimail count > /out/b2 2>/dev/null || echo 0 > /out/b2
      fi
      if [ "$LIFECYCLE" = "1" ]; then
        _turn "Use the dispatch_action tool with id \"aimail_address\" and args {\"action\":\"pause\",\"email\":\"$AH\"}. Copy the code character by character (it contains dashes). Do not ask questions; just dispatch it and report the result." \
          "python3 /opt/v2lib/dsh_state.py /app/.aimail paused | grep -qix true"
        python3 /opt/v2lib/dsh_state.py /app/.aimail paused > /out/paused 2>/dev/null || echo unknown > /out/paused
        _turn "Use the dispatch_action tool with id \"aimail_address\" and args {\"action\":\"unbind\",\"email\":\"$AH\"}. Copy the code character by character (it contains dashes). Do not ask questions; just dispatch it and report the result." \
          "! ls /app/.aimail/systems/*/*/agentmail.json >/dev/null 2>&1"   # contract-allowed: in-container fixture glob (unbind watch)
        python3 /opt/v2lib/dsh_state.py /app/.aimail count > /out/b3 2>/dev/null || echo 0 > /out/b3
      fi
      B=$(ls /app/.aimail/systems/*/*/agentmail.json 2>/dev/null | head -1)  # contract-allowed: fixture globs the SDK binding file; the repo contract is not mounted inside the host image
      [ -n "$B" ] && { install -m 644 "$B" /out/binding.json; stat -c %a "$B" > /out/mode; }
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

      python3 /opt/v2lib/dsh_state.py /app/.aimail count > /out/bindings_count 2>/dev/null || echo 0 > /out/bindings_count
      if [ -n "$B" ] && [ "$LIFECYCLE" != "1" ]; then
        _ph gateway_boot_start
        pkill -f "openclaw gateway" 2>/dev/null; sleep 4
        setsid nohup openclaw gateway --force >/tmp/gw2.log 2>&1 &
        # A fixed sleep is wrong here: this image takes ~96s to finish its gateway startup
        # (measured 2026-11-27: startup-maintenance total=96064ms), and 317 s under a loaded
        # five-host run (2026-12-06: startup.maintenance total=316990ms). The old 240 s ceiling
        # wrote `ready` BEFORE the gateway armed, so S3 was delivered by the embedded agent and S9
        # then probed a gateway pull that was not up (probe 200, first_still_ok=0). Wait for the
        # actual pull arm, and allow 360 s for the slow startup.
        i=0; _gw_t0=$(date +%s)
        while [ $i -lt 180 ]; do
          grep -qaE "pull entry armed|agent-aimail|aimail-pull" /tmp/gw2.log 2>/dev/null && break
          i=$((i+1)); sleep 2
        done
        _ph gateway_ready "waited_s=$(( $(date +%s) - _gw_t0 ))"
        # Warm the model runtime with a direct hook (not a mail: an unacked warmup mail is retried
        # forever and competes with the S3 probe). The first call can answer 502 publication
        # superseded; retry until accepted, then wait for the accepted run to finish.
        _warm_code=000
        for _attempt in 1 2 3 4 5; do
          _warm_code="$(curl -sS --max-time 30 -o /tmp/oc-warmup.out -w "%{http_code}" \
            -X POST "http://127.0.0.1:39200/hooks/agent" \
            -H "Authorization: Bearer l2-oc-token" -H "Content-Type: application/json" \
            -d "{\"message\":\"Reply with the single word: ready.\",\"name\":\"aimail\",\"agentId\":\"main\",\"deliver\":false}" \
            2>/tmp/oc-warmup.err || true)"
          [ "$_warm_code" = "200" ] && break
          sleep 5
        done
        echo "warmup HTTP $_warm_code" >> /tmp/gw2.log
        if [ "$_warm_code" = "200" ]; then
          _warm_before="$(grep -c "hook agent run completed.*status=ok" /tmp/gw2.log 2>/dev/null || true)"
          _warm_before="${_warm_before:-0}"
          i=0
          while [ $i -lt 300 ]; do
            _warm_now="$(grep -c "hook agent run completed.*status=ok" /tmp/gw2.log 2>/dev/null || true)"
            _warm_now="${_warm_now:-0}"
            [ "$_warm_now" -gt "$_warm_before" ] && break
            i=$((i+1)); sleep 2
          done
          _ph warmup_done "waited_s=$((i*2))"
        fi
        date +%s > /out/ready
        # This container IS the pull client: if it exits, the host-side ack probe below can never see
        # the ack (measured 2026-11-29: exiting right after gateway_ready left `final=1` for the full
        # 120 s window). It used to stay alive by polling pending_deliveries for up to 240 s, but that
        # poll ran every 2 s while the ack lands in 1-2 s, so it either caught it (4 s) or missed the
        # whole window and burned 240 s — same verdict, two very different run times.
        # Handshake instead: the host writes /out/inject_done when its probe finishes, this waits for it.
        _ph gateway_up_for_inject
        # The artifact upload has been unreliable for this host, so the dispatch facts are printed on
        # stdout as well: without them "inbound but no ack" is unreadable from the outside.
        { echo "── gw2.log dispatch lines";
          grep -aiE "dispatch|hooks|ack|error" /tmp/gw2.log 2>/dev/null | tail -25;
          echo "── hooks config in effect";
          openclaw config get hooks 2>&1 | head -12;
          echo "── ledger dispatch lines";
          grep -ah "dispatch" /app/.aimail/systems/*/*/agentmail.log 2>/dev/null | tail -5; } || true
        # The container is the pull client, so it must outlive the ack. Two release conditions:
        # (a) the SDK ledger already carries `event=ack` — that is the product saying it happened
        #     (usually within 1-2 s); (b) the host probe finished (fallback, e.g. no ledger write).
        _inj=0
        while [ "$_inj" -lt 180 ]; do
          if grep -qa '"event":"ack"' /app/.aimail/systems/*/*/agentmail.log 2>/dev/null; then
            _ph ledger_ack_seen "waited_s=$_inj"; break
          fi
          [ -f /out/inject_done ] && { _ph inject_done_seen "waited_s=$_inj"; break; }
          _inj=$((_inj+1)); sleep 1
        done
      else
        date +%s > /out/ready
      fi
      _ph journey_end
      # s9 (C15): the host must still be RUNNING when the slot probe runs. The openclaw pull lives in
      # the gateway process started above with setsid; until this handshake the entrypoint bash exited
      # at journey_end and the injector found no puller (measured 2026-12-05: s9_sent 1 s after
      # journey_end, no inbound, "first client did not ack"). Same go/done handshake as dsh.
      if [ "${S9:-0}" = "1" ]; then
        i=0
        while [ ! -f /out/s9_go ] && [ $i -lt 240 ]; do i=$((i+1)); sleep 1; done
        echo "s9_go seen after ${i}s" >> /out/s9_go_seen.log
        # S3 is acked when admitted, while its agent turn may still be running. Wait for that
        # turn to complete before releasing the S9 probe (five-host concurrency otherwise
        # answers 503 "hook agent run did not start before admission timeout").
        python3 - <<PY
import glob, json, re, time
from datetime import datetime, timezone

def parse(value):
    when = datetime.fromisoformat(value.replace("Z", "+00:00"))
    return when if when.tzinfo else when.replace(tzinfo=timezone.utc)

s3 = None
for path in glob.glob("/app/.aimail/systems/*/*/agentmail.log"):
    for line in open(path, errors="ignore"):
        try:
            row = json.loads(line)
        except Exception:
            continue
        if row.get("event") == "inbound" and row.get("subject") == "L2 delivery probe":
            s3 = row.get("ts") or s3
if s3:
    want = parse(s3)
    for _ in range(450):
        for path in ("/tmp/gw2.log", "/tmp/gw.log"):
            try:
                lines = open(path, errors="ignore")
            except OSError:
                continue
            for line in lines:
                match = re.match(r"^(\d{4}-\d\d-\d\dT[0-9:.+-]+) \[hooks\] hook agent run completed", line)
                if match and parse(match.group(1)) >= want:
                    raise SystemExit(0)
        time.sleep(2)
    print("s9: timed out waiting for the S3 hook run to finish", flush=True)
PY
        : > /out/s9_ready
        # S9 sends A, then B. B must not race the A agent turn (the same admission limit).
        _a_before="$(grep -c "hook agent run completed" /tmp/gw2.log 2>/dev/null || true)"
        _a_before="${_a_before:-0}"
        i=0
        while [ $i -lt 900 ]; do
          _a_now="$(grep -c "hook agent run completed" /tmp/gw2.log 2>/dev/null || true)"
          _a_now="${_a_now:-0}"
          [ "$_a_now" -gt "$_a_before" ] && break
          i=$((i+1)); sleep 1
        done
        : > /out/s9_a_done
        : > /out/s9_waited
        i=0
        while [ ! -f /out/s9_done ] && [ $i -lt 900 ]; do i=$((i+1)); sleep 1; done
      fi
      # the plugin keeps a per-agent JSONL (core/log.ts) that records, per dispatch,
      # sessionKeyRequested + the sessionKey it asked the host for — without it, "did the plugin
      # even ask for session reuse?" is unanswerable from the outside.
      # core/log.ts writes to $AIMAIL_HOME/systems/<system>/<addr>/agentmail.log (not a "logs" dir —
      # my first attempt copied a path that never exists and silently produced an empty directory)
      mkdir -p /out/aimail-logs 2>/dev/null || true
      find /app/.aimail/systems -name 'agentmail.log' -exec cp {} /out/aimail-logs/ \; 2>/dev/null || true
      find /app/.aimail/systems -name agentmail.log -exec cat {} + 2>/dev/null | tee -a /out/agentmail.log > /out/audit.log || true
      # The second native file (pre-system): refusals and slot competition live here, and s9 reads it.
      cat /app/.aimail/logs/aimail-*.log 2>/dev/null >> /out/aimail-system.log || true
      # The arming lines are written by the EMBEDDED agent turns (openclaw agent --local), not by
      # the gateway: measured 2026-11-27, rc held "[aimail-pull] system l2openc..." while gw2.log
      # did not exist. Grepping only the gateway logs made S2 flip green or red depending on which
      # turn happened to be the last one in /tmp/turn.log. Collect the turns instead.
      grep -a "agent-aimail\|aimail-pull\|polling enabled\|SSE reconcile" \
        /tmp/turns.log /tmp/gw.log /tmp/gw2.log > /out/host.log 2>/dev/null || true
      cp /tmp/turns.log /out/turns.log 2>/dev/null || true
      # Keep the gateway logs: without them a missing arming line cannot be classified as
      # product (plugin never armed) vs fixture (gateway never started). Measured 2026-11-27:
      # host.log held only the embedded-mode line and gw2.log was not preserved, so the S2 RED
      # was unattributable. NOTE: no apostrophes here -- this block is a single-quoted -lc body.
      cp /tmp/gw.log /out/gw.log 2>/dev/null || true
      cp /tmp/gw2.log /out/gw2.log 2>/dev/null || true
      tail -n 200 /tmp/gw.log /tmp/gw2.log >> /out/host.log 2>/dev/null || true
      # s6 (contract C8): openclaw keeps transcripts in sqlite, so the driver discovers the store
      # (session-named dirs + session tables) rather than guessing a path. Placed after the if/else
      # so it does not depend on which startup branch the adapter took (that cost dsh a run).
      if [ "${S6:-0}" = "1" ]; then
        i=0
        while [ ! -f /out/s6_go ] && [ $i -lt 300 ]; do i=$((i+1)); sleep 1; done
        python3 /opt/v2lib/s6_drive.py --addr "$AH" --smtp-port "$GWSMTP" \
          --db /gw/storage/aimail.db --out /out \
          --session-cmd "openclaw sessions --json --limit all 2>/dev/null" \
          --session-root /app --settle 25 >> /out/s6_drive.log 2>&1 || true
      fi
      # s8 (contract C16 anchor isolation): same driver dsh uses. It needs the plugin home and the
      # host session listing, because the check is whether the reply landed in a session of the
      # CURRENT anchor while the thread pointer named a live session of ANOTHER anchor.
      # Measured 2026-11-27: openclaw had no s8 driver at all, so C16 came back as GAP forever.
      if [ "${S8:-0}" = "1" ]; then
        python3 /opt/v2lib/s8_drive.py --addr "$AH" --smtp-port "$GWSMTP" \
          --db /gw/storage/aimail.db --out /out \
          --session-cmd "openclaw sessions --json --limit all 2>/dev/null" \
          --session-root /app --settle 25 --aimail-home /app/.aimail \
          >> /out/s8_drive.log 2>&1 || true
      fi
      # M3 s10/s11/s12: keep the host gateway pull alive while the harness drives the SDK and
      # reads the host session stores. The adapter can spend up to 900s draining the hook agent
      # admission queue before S10 and again before S12, so the old 900s ceiling killed this
      # container mid-run in the middle of those waits. Keep it alive for the whole M3 phase.
      if [ "${M3:-0}" = "1" ]; then
        i=0; while [ ! -f /out/m3_stages_done ] && [ $i -lt 3600 ]; do i=$((i+1)); sleep 1; done
      fi
    ' >"$out/rc" 2>&1 &
  local pid=$!
  # Product log feed: the cases judge the SDK ledger, and the adapter needs the ack while the
  # journey still runs — one watcher flattens it as it grows (lib/ledger.sh).
  ledger_watch_start "l2oc-$$" "$out" /app/.aimail/systems
  # 900s, not 600s: measured cold start for this image was ~15 min (gateway "http server listening" at
  # 10:29 for a 10:14 run). The old 10-minute window expired first, so `ready` was absent when the
  # whitelist block was evaluated and every later mail was rejected 550 "Sender not whitelisted".
  for i in $(seq 1 450); do [ -f "$out/ready" ] && break; sleep 2; done
  if [ -f "$out/ready" ] && [ "${LIFECYCLE:-0}" != "1" ]; then
    if [ "$M3FLAG" = "1" ] && ! case " ${STAGES:-} " in *" s3 "*) true ;; *) false ;; esac; then
      # M3-only run without the S3 stage: do not inject the S3 probe. Its hook agent turn
      # monopolises the host's /hooks/agent admission slot and made S10/S12 race a 503. The S3
      # probe evidence is covered by the separate clean S3 run.
      : > "$out/inject_done"
    else
    # The container's warmup is complete at ready; remember how many successful agent runs are in
    # the host log so the M3 hook can wait for the S3 probe's agent run to finish before opening
    # the direct s10 send. Without this the s10 dispatch hit
    # "hook agent run did not start before admission timeout" (503) while the S3 turn was busy.
    docker exec "l2oc-$$" bash -lc 'grep -ac "hook agent run completed.*status=ok" /tmp/gw2.log 2>/dev/null || true' \
      > "$out/hook_ok_before" 2>/dev/null || echo 0 > "$out/hook_ok_before"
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
    # Same port fix as hosts/dsh.sh: the inbound listener is $((GW_SMTP + 1)), GW_SMTP is
    # the sink. See the comment there and REQ1-ingress-evidence.md §3.
    python3 - "$addr" "$token" "$((GW_SMTP + 1))" <<'PY' >>"$out/inject.log" 2>&1
import smtplib, sys
from email.message import EmailMessage
addr, token, port = sys.argv[1], sys.argv[2], int(sys.argv[3])
m = EmailMessage(); m["From"] = "ext-sender@example.com"; m["To"] = addr
m["Subject"] = "L2 delivery probe"; m["Message-ID"] = "<l2-s3@example.com>"
m.set_content("delivery probe token " + token)
s = smtplib.SMTP("127.0.0.1", port, timeout=20); s.send_message(m); s.quit(); print("sent")
PY
    # The verdict is the SDK ledger; the adapter only waits for it (no table poll, no stderr grep).
    # Baseline the count: the warmup mail above may be acked too, and an any-ack wait would then
    # release the container before the real S3 probe is delivered.
    _ack_base="$(ledger_count "$out/audit.log" ack)"
    l2_wait_ack "$out" 180 "$_ack_base" || true
    : > "$out/inject_done"   # release the container's pull client (see the handshake above)
    fi
  fi

  # The handover MUST obey the same gate as the whitelist above: with LIFECYCLE=1 (second boot) the
  # whitelist is skipped, and releasing s6 anyway sent three mails the gateway rejected with
  # "550 Sender not whitelisted" — which then looked like a C8 gap in the product.
  # s9 (C15): second client 409 + the holder still delivering — must run inside the journey.
  case " ${STAGES:-} " in
  *" s9 "*)
    # Keep the host (and its gateway pull) alive for the slot check: the container now waits on
    # s9_go/s9_done (see the S9 block in the container body). Before this handshake the entrypoint
    # had already exited at journey_end, so the injected mail had no puller at all.
    rm -f "$out/s9_done" "$out/s9_ready" "$out/s9_a_done"; : > "$out/s9_go"
    i=0; while [ ! -f "$out/s9_ready" ] && [ $i -lt 500 ]; do i=$((i+1)); sleep 2; done
    SLOT_A_DONE_FILE="$out/s9_a_done" slot_check "$out" "$addr" "$((GW_SMTP + 1))"
    : > "$out/s9_done"
    ;;
  esac

  case " ${STAGES:-} " in
  *" s6 "*)
    if [ -f "$out/whitelist.json" ] && [ "${LIFECYCLE:-0}" != "1" ]; then
    : > "$out/s6_go"
    for _i in $(seq 1 900); do [ -f "$out/s6.json" ] && break; sleep 1; done
    [ -f "$out/s6.json" ] || echo "s6 driver produced no evidence (see s6_drive.log)" > "$out/s6_missing"
    fi
    ;;
  esac
  m3_openclaw_host_stages "$out" "$addr"
  wait "$pid"
  ledger_watch_stop "$out"
  ledger_dedupe "$out"
  # aggregate state for the cases
  local maxb final p
  maxb="$(cat "$out/b2" 2>/dev/null || cat "$out/b1" 2>/dev/null || echo 0)"
  final="$(cat "$out/b3" 2>/dev/null || cat "$out/bindings_count" 2>/dev/null || echo "$maxb")"
  p="$(cat "$out/paused" 2>/dev/null || echo None)"
  printf 'max_bindings=%s paused_seen=%s final_bindings=%s turns=na\n' "$maxb" "$p" "$final" > "$out/journey_state"
  return 0
}

host_s1_activate() { host_journey "$@"; }
m3_openclaw_host_stages() {
  local out="$1" addr="$2" stages="" _s dist
  for _s in $STAGES; do
    case "$_s" in s10|s11|s12) stages="$stages $_s" ;; esac
  done
  [ -n "$stages" ] || return 0
  stages="${stages# }"
  M3_WHITELIST_LOG="$out/whitelist.json" m3_whitelist_host "$addr"
  local _before _now _i _wanted_s10=0 _wanted_s11=0 _wanted_s12=0
  case " $stages " in *" s10 "*) _wanted_s10=1 ;; esac
  case " $stages " in *" s11 "*) _wanted_s11=1 ;; esac
  case " $stages " in *" s12 "*) _wanted_s12=1 ;; esac
  _before="$(cat "$out/hook_ok_before" 2>/dev/null || echo 0)"
  # /hooks/agent admits one agent run at a time in this image. When the S3 stage is in the run its
  # agent turn starts after the probe is acked and can still be running when M3's direct sends
  # arrive; give it up to 180s to release admission before the first direct send.
  case " ${STAGES:-} " in
  *" s3 "*)
    for _i in $(seq 1 90); do
      _now="$(docker exec "l2oc-$$" bash -lc 'grep -ac "hook agent run completed.*status=ok" /tmp/gw2.log 2>/dev/null || true' 2>/dev/null || echo 0)"
      [ "${_now:-0}" -gt "${_before:-0}" ] 2>/dev/null && break
      sleep 2
    done
    ;;
  esac
  dist="$(docker exec "l2oc-$$" bash -lc 'dirname "$(dirname "$(find /app/.openclaw/extensions -name tool-registry.js 2>/dev/null | head -1)")"' 2>/dev/null)"
  if [ -z "$dist" ] || [ "$dist" = "." ]; then
    echo "m3: no SDK dist found under /app/.openclaw/extensions" > "$out/m3_error.log"
  else
    # Run the selected M3 stages in the harness's requested order (s11 grows client membership and
    # must therefore come after mail/ack stages). openclaw admits one hook agent run at a time. The
    # S9 mail's run can still be active when M3 starts, and S10's run is still active when S12 is
    # due: both used to answer HTTP 503 "hook agent run did not start before admission timeout"
    # (measured 2026-12-25: S12 acks 4 -> 4, two inbounds, no ack). A fixed sleep is not reliable
    # (worker watchdog 300-461s, and the host event loop can freeze for 200s under load).
    #
    # The accurate busy signal is accepted deliveries minus completed hook runs: `delivery
    # dispatched` in the SDK ledger means hooks/agent accepted the work (it is the ack path), while
    # `hook agent run completed` is written for every finished run (whatever its status). Wait for
    # that queue to drain before the next mail-driven stage. This is host-adapter pacing only.
    _oc_hooks_idle() {
      local _h_i _h_line _h_a _h_c
      for _h_i in $(seq 1 450); do
        _h_line="$(docker exec "l2oc-$$" bash -lc 'a=$(cat /app/.aimail/systems/*/*/agentmail.log 2>/dev/null | grep -ac "\"status\":\"delivered\"" || true); c=$(grep -ac "hook agent run completed" /tmp/gw2.log 2>/dev/null || true); echo "${a:-0} ${c:-0}"' 2>/dev/null || echo '0 0')"
        read -r _h_a _h_c <<< "$_h_line"
        [ "${_h_a:-0}" -le "${_h_c:-0}" ] 2>/dev/null && return 0
        sleep 2
      done
      echo "m3: openclaw hook admission did not go idle within 900s (accepted=$_h_a completed=$_h_c)" >> "$out/m3_error.log"
      return 1
    }
    local _ran_s10=0
    for _s in $STAGES; do
      case "$_s" in
        s10)
          _oc_hooks_idle
          m3_run_ts "l2oc-$$" "/app/.aimail" "$dist" "$addr" "s10" "/app/.openclaw" "/app/.openclaw" >> "$out/m3_stage.log" 2>&1 || true
          _ran_s10=1
          ;;
        s11)
          m3_run_ts "l2oc-$$" "/app/.aimail" "$dist" "$addr" "s11" "/app/.openclaw" "/app/.openclaw" >> "$out/m3_stage.log" 2>&1 || true
          ;;
        s12)
          _oc_hooks_idle
          m3_run_ts "l2oc-$$" "/app/.aimail" "$dist" "$addr" "s12" "/app/.openclaw" "/app/.openclaw" >> "$out/m3_stage.log" 2>&1 || true
          ;;
      esac
    done
  fi
  : > "$out/m3_stages_done"
  return 0
}
host_s6_threading() { :; }   # evidence is produced inside host_journey (same container)
host_s3_delivery() { :; }
host_stop() { docker rm -f "l2oc-$$" >/dev/null 2>&1 || true; }

host_negative() {
  local out="$1" addr="$2"
  mkdir -p "$out"
  docker run --rm --network host \
    -e "LLM_API_KEY=${LLM_API_KEY:?}" -e "AH=$addr" -e "GWURL=${GW_URL}" \
    -e "M3_ATTESTATION_TRUST_ROOT=${M3_ATTESTATION_TRUST_ROOT:-}" \
    -v "$V2_ROOT/lib:/opt/v2lib:ro" -v "$V2_ROOT/lib/host-hardware/hardware-fingerprint:/run/aimail-host/hardware-fingerprint:ro" -v "${SDK_TARBALL_DIR:?}:/opt/sdk:ro" -v "$out:/out" \
    --entrypoint bash "$OC_IMAGE" -lc '
      set -u
      export HOME=/app
      TGZ="$(ls /opt/sdk/*.tgz | head -1)"
      openclaw plugins install "$TGZ" --force --accept-capabilities >/tmp/plugin.log 2>&1 || { echo "install failed"; tail -8 /tmp/plugin.log; exit 3; }
      _negpkg="$(find /app/.openclaw/extensions -name tool-registry.js 2>/dev/null | head -1)"
      [ -n "$_negpkg" ] || { echo "agent-aimail SDK dist not found"; exit 3; }
      _negdist="$(dirname "$(dirname "$_negpkg")")"
      node "$(dirname "$_negdist")/bin/host-init.mjs" --host-home /app/.openclaw --if-missing --trust-roots-file <(printf "[\"%s\"]" "$M3_ATTESTATION_TRUST_ROOT") \
        > /out/host_init.log 2>&1 || { echo "Host initialization failed"; cat /out/host_init.log; exit 3; }
      AIMAIL_HOME=/app/.aimail AIMAIL_AGENT_HOME=/app/.openclaw \
        AIMAIL_HOST_ADDRESS_MODEL=multi TSSDK_DIST="$_negdist" \
        node /opt/v2lib/s4_direct.mjs addr-0000-deadbeef "$AH" "$GWURL" >/tmp/neg.log 2>&1 || true
      python3 /opt/v2lib/dsh_state.py /app/.aimail count > /out/bindings_count 2>/dev/null || echo 0 > /out/bindings_count
      tail -n 120 /tmp/neg.log > /out/act.log 2>/dev/null || true
    ' >"$out/rc" 2>&1
  return 0
}
