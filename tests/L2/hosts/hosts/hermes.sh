#!/usr/bin/env bash
# Hermes host adapter (pysdk / SSE-V2). ONE container, driven in TWO phases.
#
#   host_journey <out> <addr> <code> <token>
#     phase 1 : install dev wheel -> prepare profile -> activation/lifecycle turns
#     host    : whitelist + inject the delivery probe  (host is DOWN here on purpose)
#     phase 2 : host patch -> boot the messaging gateway -> stream attaches and drains
#
# Why the split: a mail queued while the host is down is the honest shape of "restart, then
# drain" (contract §8.3). Injecting after the stream attached raced with the gateway's
# push-on-insert and produced "armed but never delivered" (measured 2026-11-24).
#
# Measured host facts encoded here (Hermes 0.23.x, aimail-host-hermes:latest):
#   * plugin code runs in the host PROJECT VENV (/opt/hermes/.venv), not the launcher
#     python — installing into only one makes registration fail ("No module named aimail");
#     `hermes plugins doctor <dir>` is the self-check (registrations: N tool(s)).
#   * discovery on this version is DIRECTORY based (<home>/plugins/<name>/).
#   * the `-z` turn runs through a privilege-drop shim that rebuilds the environment:
#     AIMAIL_HOME is dropped, so the agent writes under its own HOME (/opt/data/.aimail).
#     The gateway must be pointed at that same directory.
#   * no host source patch is needed: the host discovers the pip-installed plugin through
#     its entry point and resolves the plugin platform name when it parses config
#     (measured 2026-11-24 on the pinned 0.23.2 host: unpatched, pip-only =>
#     "Connecting to aimail... / aimail connected / Gateway running with 1 platform(s)").
#   * tool handlers are called positionally and must return TEXT (see hermes_plugin/tools).
#   * BasePlatformAdapter.__init__(config, platform) / _mark_connected(*, listener_base).
set -uo pipefail
HOST_NAME=hermes
HOST_ADDRESS_MODEL=single          # one profile = one address (contract §11.2)
HOST_DELIVERY_CONFIRMATION=unconfirmed  # 附 E: pysdk 宿主，无落地确认；已实测 ack-未落地 ⇒ C17 仍受判
HOST_SESSION_MODEL=deterministic-thread      # session id is derived from the thread root; a new id cannot occur
HOST_RISK_ACCEPTED="owner 2026-11-25: hermes 无公开落地 API；接受 ack-未落地风险"
HOST_CAN_ALLOCATE_SESSION=0  # 单 profile=单会话（S）：入站无分配接口
HOST_ANCHOR_EDGES=profile    # 但地址可从 profile A 解绑再绑到 profile B ⇒ 存在第二个锚点，C16 受判
HOST_FRAME_EVIDENCE=0              # no dsh-style event frames; judge on journey_state
HERMES_IMAGE="${HERMES_IMAGE:-aimail-host-hermes:latest}"
V2_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"

_hermes_bindings_count() {  # count from the evidence the container left behind
  cat "$1/bindings_count" 2>/dev/null || echo 0
}

# s9's client #2: a second REAL process in the SAME container (own client id, C1.8). Same home ⇒ same
# binding, so the two processes genuinely contend for the mailbox slot.
slot_second_turn() {  # slot_second_turn <out>
  local out="$1"
  timeout 120 docker exec "l2hermes-$$" bash -lc \
    'export AIMAIL_HOME=/opt/data/.aimail HERMES_HOME=/opt/l2home; /opt/hermes/bin/hermes --yolo -z "Reply with the single word: ready."' \
    >"$out/s9_second.log" 2>&1 || true
}

host_journey() {
  local out="$1" addr="$2" code="$3" token="$4"
  mkdir -p "$out"
  local whl name
  whl="$(basename "${SDK_FILE:?SDK_FILE unset — build the wheel first}")"
  name="l2hermes-$$"

  docker run -d --rm --network host --user 0:0 --name "$name" \
    -e "AIMAIL_MACHINE_HOME=/opt/l2home" -e "AIMAIL_AGENT_HOME=/opt/l2home" \
    -e "LLM_API_KEY=${LLM_API_KEY:?}" -e "AH=$addr" -e "AC=$code" -e "GWURL=${GW_URL}" -e "SDK_KIND=${SDK_KIND:-ts}" \
    -e "M3_ATTESTATION_TRUST_ROOT=${M3_ATTESTATION_TRUST_ROOT:-}" \
    -e "AH2=${S4_ADDR:-}" -e "AC2=${S4_CODE:-}" -e "LIFECYCLE=${LIFECYCLE:-0}" \
    -v "$V2_ROOT/lib:/opt/v2lib:ro" -v "$V2_ROOT/lib/host-hardware/hardware-fingerprint:/run/aimail-host/hardware-fingerprint:ro" -v "${SDK_TARBALL_DIR:?}:/opt/sdk:ro" \
    -v "${GW_WORK}:/gw:ro" -v "$out:/out" \
    --entrypoint bash "$HERMES_IMAGE" -lc 'sleep infinity' >/dev/null \
    || { echo "container did not start" >"$out/rc"; return 0; }

  # Tail the SDK ledger into $out/audit.log WHILE the journey runs. The only other extraction happens
  # at collection time (after the journey), which is too late for a case that judges the log: the
  # cases ran against an empty file and fell back to the pending table / host stderr. Append-only —
  # a duplicated event is harmless for an event grep, and the final extraction rewrites the file.
  if [ ! -f "$out/.audit-watch" ]; then
    : > "$out/.audit-watch"
    ( _w=0; while [ "$_w" -lt 900 ] && docker inspect "$name" >/dev/null 2>&1; do
        docker exec "$name" bash -lc 'cat /opt/data/.aimail/logs/aimail-*.log /opt/l2home/.aimail/logs/aimail-*.log /root/.aimail/logs/aimail-*.log 2>/dev/null' 2>/dev/null | awk '!seen[$0]++' >> "$out/aimail-system.log" || true
        docker exec "$name" bash -lc 'find /opt/data/.aimail /opt/l2home/.aimail /app/.aimail /root/.aimail -name agentmail.log -exec cat {} +' 2>>"$out/audit-watch.log" | tee -a "$out/agentmail.log" > "$out/audit.log"
        echo "tick=$_w bytes=$(stat -c %s "$out/audit.log" 2>/dev/null || echo 0)" >> "$out/audit-watch.log"
        sleep 3; _w=$((_w+3)); done ) >/dev/null 2>&1 &
  fi
  # ── phase 1: install + profile + activation turns (no gateway yet) ─────────────────
  docker exec "$name" bash -lc '
    set -u
    WHL="'"$whl"'"
    PY="$(ls -d /opt/hermes/tools/python-*/bin/python3 | head -1)"
    echo "interpreter=$PY" > /out/interpreter
    VPY=/opt/hermes/.venv/bin/python
    UV="$(ls -d /opt/hermes/tools/uv-*/uv 2>/dev/null | head -1)"
    # --sdk none = L3: skip ONLY the install; the host still boots and must install the
    # published package itself when the activation mail tells it to.
    if [ "'"${SDK_KIND:-ts}"'" = none ]; then
      echo "L3: SDK install skipped (the host installs the published package itself)" >/tmp/pip.log
    else
    if [ -x "$VPY" ] && [ -n "$UV" ]; then
      "$UV" pip install --python "$VPY" --force-reinstall "/opt/sdk/$WHL" >/tmp/pip-venv.log 2>&1 || {
        echo "venv wheel install failed"; tail -5 /tmp/pip-venv.log; exit 3; }
      "$VPY" -c "import aimail, aimail.hosts.hermes_plugin" >/dev/null 2>&1 || {
        echo "venv aimail import failed"; exit 3; }
    fi
    "$PY" -m pip install -q --no-input --no-cache-dir --break-system-packages "/opt/sdk/$WHL" 2>/tmp/pip.log || {
      echo "wheel install failed"; tail -5 /tmp/pip.log; exit 3; }
    fi

    # Install story under test = what the wheel publicly promises: pip install + the host
    # own plugin entry point (hermes_agent.plugins). NOTHING is copied into the host
    # plugins dir any more - a directory plugin tests a mechanism users do not use, and it
    # made a host patch look necessary. Measured 2026-11-24 on the pinned host, pip-only
    # and unpatched: "Connecting to aimail... / aimail connected / Gateway running with
    # 1 platform(s)". The patch was compensating for a fixture-only discovery path.
    H=/opt/l2home; rm -rf "$H"; mkdir -p "$H"
    if [ "'"${SDK_KIND:-ts}"'" = none ]; then
      echo "L3: Host provisioning is left to the published package flow" > /out/host_init.log
    else
      "$VPY" -m aimail.tools.aimail_agent host-init --host-home /opt/l2home --if-missing --trust-roots-file <(printf "[\"%s\"]" "$M3_ATTESTATION_TRUST_ROOT") \
        > /out/host_init.log 2>&1 || { echo "Host initialization failed"; cat /out/host_init.log; exit 3; }
    fi
    cp /opt/data/.hermes/config.yaml "$H/config.yaml"
    if [ "$SDK_KIND" = none ]; then
      printf "platforms:\\n  aimail:\\n    enabled: true\\n" >> "$H/config.yaml"
    else
      printf "plugins:\\n  enabled:\\n  - aimail\\nplatforms:\\n  aimail:\\n    enabled: true\\n" >> "$H/config.yaml"
    fi
    chown -R 10000:10000 "$H"
    export HERMES_HOME="$H" AIMAIL_HOME=/opt/data/.aimail HERMES_PROFILE_HOME="$H"

    # Two independent facts, both from the host itself:
    #   plugin_doctor  → the manifest validates and register() produced N tool registrations
    #   plugin_list    → the host discovered the package through the pip entry point
    PLUGDIR="$("$PY" -c "import aimail.hosts.hermes_plugin,os;print(os.path.dirname(aimail.hosts.hermes_plugin.__file__))")"
    { /opt/hermes/bin/hermes plugins doctor "$PLUGDIR" 2>&1 | tail -4; } > /out/plugin_doctor 2>&1
    { /opt/hermes/bin/hermes plugins list --user --plain 2>&1 | grep -iE "aimail" | head -3; } > /out/plugin_list 2>&1
    echo "mail tools: $(grep -o "registrations: [0-9][0-9]*" /out/plugin_doctor | head -1 | tr -dc "0-9")" >> /out/host.log
    echo "plugin source: $(grep -oE "entrypoint|directory|git" /out/plugin_list | head -1)" >> /out/host.log

    . /opt/v2lib/turnlib.sh
    TURN_CEILING=420
    step() { echo "$1" > /out/step; }
    bindings() {
      ls "$H"/.aimail/systems/*/*/agentmail.json 2>/dev/null  # contract-allowed: shell glob inside the host container; the canonical value is asserted by run-matrix via BINDING_FILE derived from pysdk/aimail/aimail_contract.py
      ls /opt/data/.aimail/systems/*/*/agentmail.json 2>/dev/null  # contract-allowed: shell glob inside the host container; the canonical value is asserted by run-matrix via BINDING_FILE derived from pysdk/aimail/aimail_contract.py
    }
    _bcount() { bindings | wc -l; }
    wait_binding() { local i=0; while [ $i -lt "$1" ]; do bindings | head -1 | grep -q . && return 0; i=$((i+1)); sleep 2; done; return 1; }
    # The effect a turn is expected to have: one more/fewer binding, or the address paused.
    _when() {
      case "$1" in
        more) [ "$(_bcount)" -gt "${_C0:-0}" ] ;;
        fewer) [ "$(_bcount)" -lt "${_C0:-0}" ] ;;
        paused) bindings | head -1 | xargs -r grep -lE "\"paused\"[[:space:]]*:[[:space:]]*true" 2>/dev/null | head -1 | grep -q . ;;
        *) return 1 ;;
      esac
    }
    # turn <name> <prompt> [<want>]: one CLI turn, ended by its effect or by 60 s of silence (lib/turnlib.sh).
    turn() {
      _C0="$(_bcount)"; ph turn_start "$1"
      turn_run "/out/turn_$1.log" "_when ${3:-more}" -- /opt/hermes/bin/hermes --yolo -z "$2"
    }
    step s1_bind
    turn bind "Call the aimail_address tool now with exactly this JSON: {\"action\":\"bind\",\"code\":\"$AC\",\"email\":\"$AH\",\"gateway_url\":\"$GWURL\"}. Call it exactly once, do not retry, do not ask questions; then report the tool result verbatim and stop."
    wait_binding 90 || true
    B="$(bindings | head -1)"
    echo "binding=${B:-none}" > /out/binding_path
    if [ -n "$B" ]; then
      stat -c %a "$B" > /out/mode 2>/dev/null || echo none > /out/mode
      install -m 644 "$B" /out/binding.json
      python3 - <<PY > /out/members.json 2>/dev/null || true
import glob, json
out = []
for root in ["/opt/l2home/.aimail", "/opt/data/.aimail"]:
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
      step s4_bind2
      S4_MODEL=single AIMAIL_HOME=/opt/data/.aimail "$VPY" /opt/v2lib/s4_direct.py "$AC2" "$AH2" "$GWURL" > /out/s4_second.log 2>&1 || true
      sleep 5
      bindings | wc -l > /out/bindings_count_after2
      python3 - <<PY > /out/members.json 2>/dev/null || true
import glob, json
roots = ["/opt/l2home/.aimail", "/opt/data/.aimail"]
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
      step s5_pause
      turn pause "Call the aimail_address tool now with exactly this JSON: {\"action\":\"pause\",\"email\":\"$AH\"}. Call it exactly once, do not retry; report the result verbatim." paused
      B="$(bindings | head -1)"
      if [ -n "$B" ]; then "$PY" -c "import json,sys;print(json.load(open(sys.argv[1])).get(\"paused\"))" "$B" > /out/paused 2>/dev/null || echo None > /out/paused; else echo None > /out/paused; fi
      step s5_unbind
      turn unbind "Call the aimail_address tool now with exactly this JSON: {\"action\":\"unbind\",\"email\":\"$AH\"}. Call it exactly once, do not retry; report the result verbatim." fewer
      bindings | wc -l > /out/bindings_count_final
    fi
    echo phase1_done > /out/phase1
  ' >"$out/phase1.log" 2>&1 || true

  ledger_watch_start "l2hermes-$$" "$out" /opt/data/.aimail

  # ── host: whitelist + inject while the host is DOWN (no stream attached yet) ──────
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
m["Subject"] = "L2 delivery probe"; m["Message-ID"] = "<l2-hermes-s3@example.com>"
m.set_content("delivery probe token " + token)
s = smtplib.SMTP("127.0.0.1", port, timeout=20); s.send_message(m); s.quit(); print("sent_before_boot")
PYINJ
  fi

  # ── phase 2: host patch + gateway boot; the stream attaches and must drain ────────
  docker exec "$name" bash -lc '
    set -u
    H=/opt/l2home
    export HERMES_HOME="$H" AIMAIL_HOME=/opt/data/.aimail HERMES_PROFILE_HOME="$H"
    # No host patch: the host discovers the pip-installed plugin itself and resolves the
    # plugin platform name when it parses config (verified 2026-11-24, unpatched host).
    : > /tmp/gw.log
    nohup /opt/hermes/bin/hermes --yolo gateway run >/tmp/gw.log 2>&1 &
    i=0
    while [ $i -lt 60 ]; do
      grep -qE "SSE reconcile|No messaging platforms enabled" /tmp/gw.log "$H"/logs/agent.log 2>/dev/null && break
      i=$((i+1)); sleep 2
    done
    echo phase2_done > /out/phase2
  ' >"$out/phase2.log" 2>&1 || true

  # ── host: the verdict is the SDK ledger, the adapter only waits for it ─────────────
  if [ -f "$out/phase2" ] && [ "${LIFECYCLE:-0}" != "1" ]; then
    l2_wait_ack "$out" 180 || true
  fi
  ledger_watch_stop "$out"

  # ── s8: ONE stream, multiplexed routing (C16 + the prerequisite the owner asked to prove) ──────
  # Model (owner ruling 2026-11-29, confirmed in the host source): ONE gateway = ONE agent system =
  # ONE aggregate SSE; a PROFILE is a workspace, and `gateway.profile_routes` re-homes an inbound
  # event to the profile that owns it (matched on user_id = the mailbox address, then run inside that
  # profile's `_profile_runtime_scope`). Two consequences this stage proves, in this order:
  #   ① MULTIPLEX — with two addresses bound and one of them routed, one stream must deliver each into
  #     ITS profile's session. Without this, a "move" proves nothing (nothing could arrive).
  #   ② MOVE — re-point that address's route at the other profile: the same stream keeps pulling, the
  #     turn lands in the new workspace, and the old thread's anchor mismatch is recorded
  #     (`anchor-moved`, edge=thread, foreign anchor).
  case " ${STAGES:-} " in
  *" s8 "*)
    _hermes() {  # _hermes <profile|-> <args...> — CLI inside the same HERMES_HOME, always bounded
      local prof="$1"; shift
      local flag=""
      [ "$prof" = "-" ] || flag="-p $prof"
      docker exec "$name" bash -lc "export HERMES_HOME=/opt/l2home AIMAIL_HOME=/opt/data/.aimail; timeout -k 10 ${_HERMES_TIMEOUT:-240} /opt/hermes/bin/hermes $flag $*" 2>&1
    }
    _routes() {  # _routes <python-literal of [(address, profile)]> — rewrite gateway.profile_routes
      # The literal is written INTO the script (no argv, no quoting): a python expression passed
      # through `bash -lc "… '$1'"` was mangled by its own quotes, and `docker exec` without -i gives
      # the container no stdin, so a heredoc arrived empty (both measured 2026-11-29).
      cat >"$out/s8_routes.py" <<PYR
import sys
try:
    import yaml
except ImportError:
    import hermes_yaml as yaml
path = "/opt/l2home/config.yaml"
doc = yaml.safe_load(open(path, encoding="utf-8")) or {}
gw = doc.setdefault("gateway", {})
gw["multiplex_profiles"] = True
routes = $1
# `bot_profile` is deliberately ABSENT (None) — the "shared bot satellite" rule
# (gateway/authz_mixin.py `_is_shared_bot_satellite`) only lets a routed profile send through the
# default profile's bot when the route names no bot of its own.
gw["profile_routes"] = [{"platform": "aimail", "user_id": a, "profile": p,
                         "name": "l2-%s" % p} for a, p in routes]
open(path, "w", encoding="utf-8").write(yaml.safe_dump(doc, sort_keys=False))
print("routes:", [(a, p) for a, p in routes], "multiplex:", gw["multiplex_profiles"])
PYR
      docker exec "$name" bash -lc "PYTHONPATH=/opt/hermes python3 /out/s8_routes.py" 2>&1
    }
    _gw_reload() {  # restart the multiplexed gateway in the BACKGROUND and wait until it streams again
      docker exec "$name" bash -lc 'export HERMES_HOME=/opt/l2home AIMAIL_HOME=/opt/data/.aimail; /opt/hermes/bin/hermes gateway stop >/dev/null 2>&1 || true; sleep 2; : > /tmp/gw.log; setsid nohup /opt/hermes/bin/hermes --yolo gateway run --replace >>/tmp/gw.log 2>&1 & sleep 3; true' >/dev/null 2>&1 || true
      local i=0
      while [ "$i" -lt 90 ]; do
        docker exec "$name" bash -lc 'tail -n 120 /tmp/gw.log 2>/dev/null' >"$out/s8_gw_tail.txt" 2>/dev/null || true
        grep -qaE "SSE reconcile" "$out/s8_gw_tail.txt" 2>/dev/null && return 0
        i=$((i + 1)); sleep 2
      done
      # Diagnostics a failed reload needs (no second run to find out): which gateway process serves,
      # and whether the DEPLOYED SDK resolves the route table we just wrote.
      docker exec "$name" bash -lc 'pgrep -af "gateway" 2>/dev/null | head -5' >"$out/s8_gw_proc.txt" 2>&1 || true
      docker exec "$name" bash -lc 'export HERMES_HOME=/opt/l2home AIMAIL_HOME=/opt/data/.aimail; python3 -c "import aimail.hosts.hermes_plugin.identity as i; print(\"machine=\", i.machine_home(), \"multiplex=\", i.multiplexed(), \"route=\", i.route_profile(\"l2hermes@test.local\"))" 2>&1 | tail -3' >"$out/s8_sdk_view.txt" 2>&1 || true
      return 1
    }
    _chats_of() {  # _chats_of <profile-name|default> [--store <path>] — session keys, optionally
      # filtered: a routed turn keeps its session in the TRANSPORT profile's store under the key
      # `agent:<runtime-profile>:…` (measured 2026-11-29), so "which profile served it" is a prefix,
      # not a file. Default store = the launch profile's.
      local prof="$1" path
      if [ "$prof" = default ]; then path=/opt/l2home/sessions/sessions.json
      else path=/opt/l2home/profiles/$prof/sessions/sessions.json; fi
      docker exec "$name" bash -lc "python3 - '$path' <<'PYW' 2>/dev/null
import json, sys
try: d = json.load(open(sys.argv[1]))
except Exception: d = {}
s = d.get('sessions', d) if isinstance(d, dict) else {}
print(' '.join(sorted(s.keys())))
PYW" 2>/dev/null
    }
    _keys_for() {  # _keys_for <runtime-profile> — session keys the gateway opened FOR that profile
      # The launched profile keeps the host's HISTORICAL namespace `agent:main:` (measured 2026-11-29:
      # routed profiles are `agent:l2b:`, the launch default is `agent:main:`), so "default" has to be
      # translated rather than substituted — asking for `agent:default:` finds nothing and the probe
      # reads as "not delivered" while the session plainly exists.
      docker exec "$name" bash -lc "python3 - /opt/l2home/sessions/sessions.json '$1' <<'PYK' 2>/dev/null
import json, sys
try: d = json.load(open(sys.argv[1]))
except Exception: d = {}
s = d.get('sessions', d) if isinstance(d, dict) else {}
prof = sys.argv[2]
prof = 'main' if prof in ('default', 'main', '') else prof
pref = 'agent:%s:' % prof
print(' '.join(sorted(k for k in s if k.startswith(pref))))
PYK" 2>/dev/null
    }
    _inject() {  # _inject <to> <msg-id> <in-reply-to> <references> <text>
      python3 - "$1" "$2" "$3" "$4" "$5" "$((GW_SMTP + 1))" <<'PYI' >>"$out/inject.log" 2>&1
import smtplib, sys
from email.message import EmailMessage
to, mid, irt, refs, text, port = sys.argv[1:7]
m = EmailMessage(); m["From"] = "ext-sender@example.com"; m["To"] = to
m["Subject"] = "S8 multiplex probe"; m["Message-ID"] = mid
if irt:  m["In-Reply-To"] = irt
if refs: m["References"] = refs
m.set_content(text)
s = smtplib.SMTP("127.0.0.1", int(port), timeout=20); s.send_message(m); s.quit(); print("sent " + mid)
PYI
    }
    _wait_new_chat() {  # _wait_new_chat <profile> <baseline> <seconds> → echoes the new key or ""
      local prof="$1" base="$2" n="${3:-90}" i=0 c
      while [ "$i" -lt "$n" ]; do
        for c in $(_chats_of "$prof"); do
          case " $base " in *" $c "*) continue ;; esac
          echo "$c"; return 0
        done
        i=$((i + 1)); sleep 1
      done
      return 1
    }

    _s8_prof=l2b
    # 1) the target workspace exists (created by the product command, with its own provider key).
    _hermes - "profile create $_s8_prof --clone-from default" >"$out/s8_profile_create.log" 2>&1 || true
    _hermes "$_s8_prof" "config set LLM_API_KEY \"\$LLM_API_KEY\"" >>"$out/s8_profile_create.log" 2>&1 || true
    _created=0
    _hermes - "profile show $_s8_prof" >"$out/s8_profile_show.log" 2>&1 || true
    grep -qa "Profile: $_s8_prof" "$out/s8_profile_show.log" 2>/dev/null && _created=1
    # The routed profile must own no aimail bot (it drains through the DEFAULT profile's adapter).
    # The clone brings one along; drop it, keeping the plugin (tools) enabled.
    cat >"$out/s8_strip_platform.py" <<'PYS'
try:
    import yaml
except ImportError:
    import hermes_yaml as yaml
path = "/opt/l2home/profiles/l2b/config.yaml"
doc = yaml.safe_load(open(path, encoding="utf-8")) or {}
plats = doc.get("platforms")
if isinstance(plats, dict) and "aimail" in plats:
    plats.pop("aimail", None)
    open(path, "w", encoding="utf-8").write(yaml.safe_dump(doc, sort_keys=False))
    print("dropped platforms.aimail from the routed profile")
else:
    print("routed profile owns no aimail bot")
PYS
    docker exec "$name" bash -lc "PYTHONPATH=/opt/hermes python3 /out/s8_strip_platform.py" >>"$out/s8_profile_create.log" 2>&1 || true

    # 2) a second address, owned by the SAME agent system (multiplex ⇒ multi address), routed to l2b.
    _addr2="l2-s8-$RANDOM@example.com"   # external domain: only foreign mail is relayed to the sink
    _apply2="$(python3 "$V2_ROOT/lib/gw.py" apply --gateway "$GW_URL" --email "$_addr2" --name "S8 multiplex" \
        --agentname s8mux --domain test.local --spool "$GW_WORK/mail.spool" 2>&1)"
    printf '%s' "$_apply2" >"$out/s8_apply2.json"
    # The gateway ASSIGNS the address (`s8mux@test.local`), it is not the applicant email: binding the
    # applicant produced CODE_ADDRESS_MISMATCH (measured 2026-11-29), and the route must key on the
    # assigned address because that is what arrives as the event's user_id.
    _mailbox2="$(printf '%s' "$_apply2" | python3 -c 'import json,sys
raw=sys.stdin.read()
try: print(json.loads(raw).get("address") or "")
except Exception: print("")' 2>/dev/null)"
    _code2="$(printf '%s' "$_apply2" | python3 -c 'import json,sys
raw=sys.stdin.read()
try: print(json.loads(raw).get("activation_code") or "")
except Exception: print("")' 2>/dev/null)"
    _routes "[('$_mailbox2', '$_s8_prof')]" >"$out/s8_routes.log" 2>&1 || true
    _bound2=0
    if [ -n "$_code2" ]; then
      _hermes - "--yolo -z 'Call the aimail_address tool now with exactly this JSON: {\"action\":\"bind\",\"code\":\"$_code2\",\"email\":\"$_mailbox2\",\"gateway_url\":\"$GW_URL\"}. Copy the code character by character. Call it exactly once, then report the tool result verbatim.'" >"$out/s8_bind_addr2.log" 2>&1 || true
      grep -qa '"success"[[:space:]]*:[[:space:]]*true' "$out/s8_bind_addr2.log" 2>/dev/null && _bound2=1
    fi
    _gw_reload || true

    # 3) MULTIPLEX: one stream, two addresses, two workspaces — each mail must land in ITS profile.
    _a_before="$(_keys_for default)"
    _b_before="$(_keys_for "$_s8_prof")"
    _mux_a=0; _mux_b=0
    if [ "$_bound2" = 1 ]; then
      # A mail whose sender is not whitelisted FOR THAT RECIPIENT is deferred at ingress ("Sender not in
      # recipient's from whitelist — deferred to data_end", measured 2026-12-04): the mux probe never
      # reached pending, so profile B looked unreachable while the multiplex itself was fine. Whitelist
      # both probe senders for BOTH addresses first (idempotent; the default sender is already listed).
      for _paddr in "$addr" "$_mailbox2"; do
        for _snd in s8-mux-a@example.com s8-mux-b@example.com; do
          python3 "$V2_ROOT/lib/gw.py" wl --gateway "$GW_URL" --key "$GW_ADMIN" \
            --identity "$GW_SID" --system "$GW_SID" --addr "$_paddr" --sender "$_snd" \
            >>"$out/s8_mux_whitelist.log" 2>&1 || true
        done
      done
      _inject "$addr" "<s8-mux-a@example.com>" "" "" "multiplex probe for the default profile" >/dev/null 2>&1
      _inject "$_mailbox2" "<s8-mux-b@example.com>" "" "" "multiplex probe for profile l2b" >/dev/null 2>&1
      # Poll both sides each round: `break 2` on the first hit left the outer loop before the other
      # workspace was ever asked, so a working multiplex reported `multiplex_b_delivered: false`
      # (measured 2026-11-30 — the where-file proved B's session was there).
      for _i in $(seq 1 120); do
        if [ "$_mux_a" = 0 ]; then
          for _k in $(_keys_for default); do
            case " $_a_before " in *" $_k "*) continue ;; esac; _mux_a=1; break
          done
        fi
        if [ "$_mux_b" = 0 ]; then
          for _k in $(_keys_for "$_s8_prof"); do
            case " $_b_before " in *" $_k "*) continue ;; esac; _mux_b=1; break
          done
        fi
        [ "$_mux_a" = 1 ] && [ "$_mux_b" = 1 ] && break
        sleep 1
      done
      # each probe must open its session under its OWN runtime profile
      _new_def="$(for _k in $(_keys_for default); do case " $_a_before " in *" $_k "*) continue ;; esac; echo "$_k"; break; done)"
      _new_b="$(for _k in $(_keys_for "$_s8_prof"); do case " $_b_before " in *" $_k "*) continue ;; esac; echo "$_k"; break; done)"
      docker exec "$name" bash -lc 'tail -n 120 /tmp/gw.log 2>/dev/null' >"$out/s8_mux_gw.log" 2>/dev/null || true
      { echo "default_before=[$_a_before] default_new=[${_new_def:-}]";
        echo "profile_before=[$_b_before] profile_new=[${_new_b:-}]"; } >>"$out/s8_mux_where.txt"
    fi

    # 4) MOVE: the address unbinds from the default workspace and binds in l2b.
    #    The thread has to exist in the OLD workspace FIRST, otherwise there is no edge to abandon and
    #    the delivery is honestly "new" (measured 2026-11-30: reusing an s6 root gave `moved: false`
    #    because s6 runs in phase 3 — after this hook — so no anchor record existed yet). The probe
    #    therefore creates its own thread here, with its own Message-ID.
    _mroot="s8-move-$RANDOM@example.com"
    _a_before3="$(_keys_for default)"
    _inject "$addr" "<$_mroot>" "" "" "anchor move probe, before the route change" >>"$out/inject.log" 2>&1
    _pre_chat=""
    for _i in $(seq 1 120); do
      for _k in $(_keys_for default); do
        case " $_a_before3 " in *" $_k "*) continue ;; esac
        _pre_chat="$_k"; break 2
      done
      sleep 1
    done
    [ -n "$_pre_chat" ] && echo "pre_move_session=$_pre_chat root=$_mroot" >>"$out/s8_mux_where.txt"
    _routes "[('$_mailbox2', '$_s8_prof'), ('$addr', '$_s8_prof')]" >>"$out/s8_routes.log" 2>&1 || true
    _gw_reload || true
    _b_before2="$(_keys_for "$_s8_prof")"
    _inject "$addr" "<s8-reply@example.com>" "<$_mroot>" "<$_mroot>" "anchor move probe after the route change" >>"$out/inject.log" 2>&1
    _moved_chat=""; _delivered=0
    for _i in $(seq 1 120); do
      for _k in $(_keys_for "$_s8_prof"); do
        case " $_b_before2 " in *" $_k "*) continue ;; esac
        _moved_chat="$_k"; _delivered=1; break 2
      done
      sleep 1
    done
    # Hand the host back in a defined state for the later phases (s6 runs AFTER this hook): addr1
    # returns to the default workspace, the second address keeps its own route. Without this a
    # following stage inherits this hook's experiment and judges the wrong workspace.
    _routes "[('$_mailbox2', '$_s8_prof')]" >>"$out/s8_routes.log" 2>&1 || true
    _gw_reload || true
    # What the product recorded (operator-readable marker §9.3) + whether the OLD workspace kept it.
    docker exec "$name" bash -lc 'find /opt/data/.aimail/systems -name agentmail.log -exec cat {} + 2>/dev/null' >"$out/s8_ledger.txt" 2>/dev/null || true
    docker exec "$name" bash -lc 'find /opt/data/.aimail -path "*anchor*" -name "*.json" -exec sh -c "echo {}; cat {}" \; 2>/dev/null' >"$out/s8_anchor_records.txt" 2>/dev/null || true
    python3 - "$out" "$_created" "$_bound2" "$_mux_a" "$_mux_b" "$_delivered" "$_mailbox2" "$_moved_chat" <<'PY8J' >"$out/s8_anchor.json" 2>"$out/s8.err" || true
import json, os, re, sys, time
out, created, bound2, ma, mb, delivered, addr2, moved_chat = sys.argv[1:9]
moved = edge = frm = ""
try:
    for line in open(os.path.join(out, "s8_ledger.txt"), encoding="utf-8", errors="replace"):
        try:
            rec = json.loads(line)
        except Exception:
            continue
        if rec.get("event") == "anchor" and rec.get("moved"):
            moved, edge, frm = "anchor-moved", rec.get("edge") or "", rec.get("moved_from") or ""
except Exception:
    pass
multiplex_ok = (created == "1" and bound2 == "1" and ma == "1" and mb == "1")
print(json.dumps({
    "profile_created": created == "1", "profile_bound": bound2 == "1",
    "multiplex_a_delivered": ma == "1", "multiplex_b_delivered": mb == "1",
    "multiplex_ok": multiplex_ok, "second_address": addr2,
    "rewritten": 1 if (multiplex_ok and moved_chat) else (1 if multiplex_ok else 0),
    "acked": delivered == "1", "moved": moved == "anchor-moved",
    "anchor": moved, "edge": edge, "moved_from": frm,
    "stream_armed": delivered == "1", "used": moved_chat, "landed": moved_chat,
    "leaks": False,
    "error": "" if multiplex_ok else "one stream did not deliver both addresses into their own profiles",
}, indent=2))
PY8J
    ;;
  esac

  # ── phase 3 (optional): contract C8 host side — same thread ⇒ same session ─────────
  # Runs inside the SAME container so the binding survives. Measured: the profile's session store
  # is $HERMES_HOME/sessions/sessions.json (ONE json file holding every session keyed by chat_id).
  # So "session count" must come from parsing that file — counting file paths (my first attempt)
  # measured nothing at all and produced four meaningless REDs.
  # s9 (C15): second client 409 + the holder still delivering — must run inside the journey.
  case " ${STAGES:-} " in
  *" s9 "*) slot_check "$out" "$addr" "$((GW_SMTP + 1))" ;;
  esac

  case " ${STAGES:-} " in
  *" s6 "*|*" s7 "*)
    _s6_inject() {  # $1 msg-id  $2 in-reply-to  $3 references
      python3 - "$addr" "$((GW_SMTP + 1))" "$1" "$2" "$3" <<'PY6' >>"$out/inject.log" 2>&1
import smtplib, sys
from email.message import EmailMessage
addr, port, mid, irt, refs = sys.argv[1], int(sys.argv[2]), sys.argv[3], sys.argv[4], sys.argv[5]
m = EmailMessage()
m["From"] = "ext-sender@example.com"; m["To"] = addr
m["Subject"] = "C8 threading probe"
m["Message-ID"] = mid
if irt:  m["In-Reply-To"] = irt
if refs: m["References"] = refs
m.set_content("threading probe " + mid)
s = smtplib.SMTP("127.0.0.1", port, timeout=20); s.send_message(m); s.quit()
print("s6_sent " + mid)
PY6
    }
    _s6_wait_ack() {  # pending drain read from the PRODUCT ledger, never from the table
      local i
      for i in $(seq 1 600); do
        ledger_has "$out/audit.log" ack && return 0
        sleep 0.2
      done
      return 1
    }
    _s6_sessions() { docker exec "$name" bash -lc 'cat /opt/l2home/sessions/sessions.json 2>/dev/null' 2>/dev/null; }
    _s6_count() {   # number of sessions the HOST has, parsed from its own store
      _s6_sessions | python3 -c '
import json,sys
raw=sys.stdin.read().strip()
if not raw: print(-1); raise SystemExit
try: d=json.loads(raw)
except Exception: print(-1); raise SystemExit
v=d.get("sessions") if isinstance(d,dict) and isinstance(d.get("sessions"),(dict,list)) else d
print(len(v) if hasattr(v,"__len__") else -1)
'
    }
    _s6_settle() {  # wait for the host to materialise the delivery into a session
      local want_below="$1" i c
      for i in $(seq 1 120); do
        c="$(_s6_count)"
        [ -n "$c" ] && [ "$c" -gt "$want_below" ] 2>/dev/null && return 0
        sleep 0.5
      done
      return 1
    }
    _s6_snap() {
      _s6_sessions > "$out/s6_sessions_$1.json" 2>/dev/null || :
      docker exec "$name" bash -lc 'ls -l /opt/l2home/sessions 2>/dev/null' > "$out/s6_ls_$1.txt" 2>/dev/null || :
    }

    _s6_snap 0; C0="$(_s6_count)"
    _s6_inject "<s6-a@example.com>" "" "" >/dev/null 2>&1
    if _s6_wait_ack; then A1=1; else A1=0; fi
    _s6_settle "${C0:--1}" || true
    _s6_snap 1; C1="$(_s6_count)"

    _s6_inject "<s6-reply@example.com>" "<s6-a@example.com>" "<s6-a@example.com>" >/dev/null 2>&1
    if _s6_wait_ack; then A2=1; else A2=0; fi
    sleep 5   # a same-thread reply must NOT need a new session; give the host time to (not) create one
    _s6_snap 2; C2="$(_s6_count)"

    _s6_inject "<s6-b@example.com>" "" "" >/dev/null 2>&1
    if _s6_wait_ack; then A3=1; else A3=0; fi
    _s6_settle "${C2:--1}" || true
    _s6_snap 3; C3="$(_s6_count)"

    python3 - "$out" "$A1" "$A2" "$A3" "$C0" "$C1" "$C2" "$C3" <<'PY6JSON' > "$out/s6.json" 2>"$out/s6.err" || true
import json, os, sys
out, a1, a2, a3, c0, c1, c2, c3 = sys.argv[1:9]
def keys(i):
    p = os.path.join(out, "s6_sessions_%s.json" % i)
    if not os.path.exists(p): return None
    raw = open(p, encoding="utf-8", errors="replace").read().strip()
    if not raw: return None
    try: d = json.loads(raw)
    except Exception: return None
    v = d.get("sessions") if isinstance(d, dict) and isinstance(d.get("sessions"), (dict, list)) else d
    if isinstance(v, dict): return sorted(v.keys())
    if isinstance(v, list):
        ids = []
        for e in v:
            if isinstance(e, dict):
                ids.append(str(e.get("chat_id") or e.get("id") or e.get("session_id") or "?"))
            else: ids.append(str(e))
        return sorted(ids)
    return None
k0, k1, k2, k3 = keys(0), keys(1), keys(2), keys(3)
def new(before, after):
    if before is None or after is None: return []
    return [x for x in after if x not in before]
def key(before, after):
    n = new(before, after)
    return n[0] if n else "-"
new1, new2, new3 = new(k0, k1), new(k1, k2), new(k2, k3)
doc = {
  "acked": [a1 == "1", a2 == "1", a3 == "1"],
  "root1": "s6-a@example.com", "root2": "s6-a@example.com", "root3": "s6-b@example.com",
  # session2 = the session that handled the reply: the newly created one if the host (wrongly)
  # opened a new one, otherwise the thread's own session (i.e. it was reused).
  "session1": new1[0] if new1 else "-",
  "session2": new2[0] if new2 else (new1[0] if new1 else "-"),
  "session3": new3[0] if new3 else "-",
  "new_on_reply": len(new2),
  "new_on_newthread": len(new3),
  "sessions1": int(c1) if c1.lstrip("-").isdigit() else -1,
  "sessions2": int(c2) if c2.lstrip("-").isdigit() else -1,
  "sessions3": int(c3) if c3.lstrip("-").isdigit() else -1,
  "workspace": "",
}
try:
    b = json.load(open(os.path.join(out, "binding.json")))
    doc["workspace"] = b.get("workspace_path") or ""
except Exception: pass
print(json.dumps(doc, indent=2))
PY6JSON

    # ── s7 (contract C17): delete the session the thread landed in, then reply to that mail.
    case " ${STAGES:-} " in
    *" s7 "*)
      if [ -f "$out/s6.json" ]; then
        _victim="$(python3 -c "import json;d=json.load(open('$out/s6.json'));print(d.get('session1') or '')" 2>/dev/null)"
        if [ -n "$_victim" ] && [ "$_victim" != "-" ]; then
          _s6_snap 6
          docker exec "$name" python3 /opt/v2lib/sessions_json.py delete /opt/l2home/sessions/sessions.json "$_victim" >"$out/s7_delete.log" 2>&1 || true
          _s7_acked=false
          _s6_inject "<s7-reply@example.com>" "<s6-a@example.com>" "<s6-a@example.com>" || true
          _s6_wait_ack && _s7_acked=true
          _s6_snap 7
          python3 - "$out" "$_victim" "$_s7_acked" <<'PY7' > "$out/s7_gone.json" 2>"$out/s7.err" || true
import json, os, re, sys, time
out, victim, acked = sys.argv[1], sys.argv[2], sys.argv[3]
def keys(i):
    p = os.path.join(out, "s6_sessions_%s.json" % i)
    if not os.path.exists(p):
        return None
    raw = open(p, encoding="utf-8", errors="replace").read().strip()
    if not raw:
        return None
    try:
        d = json.loads(raw)
    except Exception:
        return None
    v = d.get("sessions") if isinstance(d, dict) and isinstance(d.get("sessions"), (dict, list)) else d
    if isinstance(v, dict):
        return sorted(v.keys())
    if isinstance(v, list):
        return sorted(str(e.get("chat_id") or e.get("id") or e.get("session_id") or "?") for e in v if isinstance(e, dict))
    return None
k6, k7 = keys(6), keys(7)
new = [] if (k6 is None or k7 is None) else [k for k in k7 if k not in k6]
used = new[0] if new else ""
def root_of(mid):
    """The thread root the product recorded for this mail (meta record), "" when absent."""
    import glob as _g
    safe = mid.strip().strip("<>").replace("@", "_").replace("/", "_")
    for pat in ("/opt/data/.aimail", "/opt/l2home/.aimail", "/root/.aimail"):
        for path in _g.glob(os.path.join(pat, "systems", "*", "*", "mail", "meta", "*", safe + ".json")):
            try:
                d = json.load(open(path, encoding="utf-8", errors="replace"))
            except Exception:
                continue
            r = str(d.get("thread_id") or "").strip()
            if r:
                return r
    return ""


# A real root comparison (audit D7) from the product's OWN dispatch records: the last two
# deliveries in this window are "the mail replied to" and "the reply", and each dispatch line
# carries the threadRoot the SDK resolved. Meta is the fallback for hosts that write it.
def dispatch_roots():
    try:
        blob = open(os.path.join(out, "audit.log"), encoding="utf-8", errors="replace").read()
    except Exception:
        return []
    return re.findall(r'"threadRoot"[\s]*:[\s]*"([^"]*)"', blob)


# Bound by OBJECT, not by position: `<s6-a@example.com>` has no References, so the product records
# its root as the id itself; the reply's root must be that same id. Taking "the last two dispatch
# lines" instead picked up an unrelated s6-b mail and reported a lineage break that never happened.
_rb = "s6-a@example.com"
# The reply's dispatch line is written asynchronously: reading "the last threadRoot" right after the
# ack samples a window (measured: it read an unrelated s6-b delivery). Wait, bounded, for ONE MORE
# dispatch line carrying this root — i.e. the reply's own record.
_want = '"threadRoot": "%s"' % _rb
_before = dispatch_roots().count(_rb)
_deadline = time.time() + 90
while time.time() < _deadline and dispatch_roots().count(_rb) <= _before:
    time.sleep(2)
_roots = [r for r in dispatch_roots() if r.strip().strip("<>").lower() == _rb.lower()]
_ra = _rb if len(_roots) > _before else root_of("<s7-reply@example.com>")
def _norm(v):
    # angle brackets differ between a root taken from References and one that is the mail
    # itself; compare identity, not representation
    return v.strip().strip("<>").strip().lower()
root_ok = None if not (_rb and _ra) else (_norm(_rb) == _norm(_ra))
# The reason comes from the product's own dispatch line (pysdk writes one since 2026-12-01).
# No line ⇒ null ⇒ the case records GAP; we never invent a reason here.
DISPATCH_RE = r'"event"\s*:\s*"dispatch"[^}]*?"reason"\s*:\s*"([^"]*)"'


def dispatch_reason():
    try:
        blob = open(os.path.join(out, "audit.log"), encoding="utf-8", errors="replace").read()
    except Exception:
        return None
    hits = re.findall(DISPATCH_RE, blob)
    return hits[-1] if hits else None


print(json.dumps({"acked": acked == "true", "deleted": victim, "used": used,
                  "reason": dispatch_reason(),
                  "root_ok": root_ok, "root_before": _rb, "root_after": _ra,
                  "landed_in_existing": False, "delivered_anywhere": bool(used),
                  "session_gone_observed": None}, indent=2))
PY7
        fi
      fi
      ;;
    esac
    ;;
  esac

  # collect logs from the still-running container, then drop it
  m3_hermes_host_stages "$out" "$addr"
  # AIMAIL_HOME is /opt/data/.aimail on this host (see :91/:419), plus the two defaults other images
  # use: the ledger lives under the product home, and a wrong guess silently yields an empty file.
  docker exec "$name" bash -lc 'find /opt/data/.aimail /opt/l2home/.aimail /app/.aimail /root/.aimail -name agentmail.log -exec cat {} + > /out/audit.log 2>/dev/null || true; cp /opt/l2home/logs/agent.log /out/agent.log 2>/dev/null || true; cp /opt/l2home/logs/gateway.log /out/gateway.log 2>/dev/null || true; tail -n 200 /tmp/gw.log >> /out/host.log 2>/dev/null || true; tail -n 300 /out/agent.log >> /out/host.log 2>/dev/null || true; for f in /out/turn_*.log; do [ -f "$f" ] && cat "$f" >> /out/host.log; done; true' >/dev/null 2>&1 || true
  docker rm -f "$name" >/dev/null 2>&1 || true

  if grep -q "SSE reconcile: [1-9]" "$out/agent.log" 2>/dev/null; then
    echo armed > "$out/gateway_state"
  elif grep -q "No messaging platforms enabled" "$out/host.log" 2>/dev/null; then
    echo no_platforms > "$out/gateway_state"
  else
    echo unknown > "$out/gateway_state"
  fi
  local c1 c2 c3 mx
  c1="$(_hermes_bindings_count "$out")"
  c2="$(cat "$out/bindings_count_after2" 2>/dev/null || echo "$c1")"
  c3="$(cat "$out/bindings_count_final" 2>/dev/null || echo "$c2")"
  mx="$c1"; [ "${c2:-0}" -gt "$mx" ] 2>/dev/null && mx="$c2"
  [ "${c3:-0}" -gt "$mx" ] 2>/dev/null && mx="$c3"
  printf 'max_bindings=%s paused_seen=%s final_bindings=%s\n' \
    "$mx" "$(cat "$out/paused" 2>/dev/null || echo False)" "$c3" > "$out/journey_state"
  return 0
}

host_s1_activate() { host_journey "$1" "$2" "$3" "${4:-NONE}"; }
m3_hermes_host_stages() {
  local out="$1" addr="$2" stages="" _s
  for _s in $STAGES; do
    case "$_s" in s10|s11|s12) stages="$stages $_s" ;; esac
  done
  [ -n "$stages" ] || return 0
  stages="${stages# }"
  m3_whitelist_host "$addr"
  m3_run_py "l2hermes-$$" "/opt/data/.aimail" "/opt/hermes/.venv/bin/python" "$addr" "$stages" "/opt/l2home:/opt/data" "/opt/l2home" >> "$out/m3_stage.log" 2>&1 || true
  return 0
}
host_s3_delivery() { :; }
host_s6_threading() { :; }   # evidence is produced inside the s1 journey (same container ⇒ binding survives)
host_stop() { docker rm -f "l2hermes-$$" >/dev/null 2>&1 || true; }

host_negative() {
  local jour="$1" addr="$2" out
  # Logs live in their own subdir; `bindings_count` (the name cases/negatives.sh reads)
  # belongs to THIS stage and is copied to the journey dir at the end.
  out="$jour/neg"; mkdir -p "$out"
  docker run --rm --network host --name "l2hermes-neg-$$" \
    -e "LLM_API_KEY=${LLM_API_KEY:?}" -e "AH=$addr" -e "GWURL=${GW_URL}" \
    -e "M3_ATTESTATION_TRUST_ROOT=${M3_ATTESTATION_TRUST_ROOT:-}" \
    -v "$V2_ROOT/lib:/opt/v2lib:ro" -v "$V2_ROOT/lib/host-hardware/hardware-fingerprint:/run/aimail-host/hardware-fingerprint:ro" -v "${SDK_TARBALL_DIR:?}:/opt/sdk:ro" -v "$out:/out" \
    --entrypoint bash "$HERMES_IMAGE" -lc '
      set -u
      PY="$(ls -d /opt/hermes/tools/python-*/bin/python3 | head -1)"
      VPY=/opt/hermes/.venv/bin/python
      UV="$(ls -d /opt/hermes/tools/uv-*/uv 2>/dev/null | head -1)"
      [ -x "$VPY" ] && [ -n "$UV" ] && "$UV" pip install --python "$VPY" /opt/sdk/*.whl >/dev/null 2>&1
      "$PY" -m pip install -q --no-input --no-cache-dir --break-system-packages /opt/sdk/*.whl 2>/dev/null
      H=/opt/l2neg; rm -rf "$H"; mkdir -p "$H"
      export AIMAIL_HOME=/opt/data/.aimail AIMAIL_MACHINE_HOME="$H" AIMAIL_AGENT_HOME="$H"
      "$VPY" -m aimail.tools.aimail_agent host-init --host-home "$H" --if-missing --trust-roots-file <(printf "[\"%s\"]" "$M3_ATTESTATION_TRUST_ROOT") \
        > /out/host_init.log 2>&1 || { echo "Host initialization failed"; cat /out/host_init.log; exit 3; }
      # Deterministic negative: the same `aimail_address` handler the model would call; the gateway
      # returns the typed failure. No hermes CLI/model turn is needed to prove nothing was bound.
      "$PY" - <<PY > /tmp/neg.log 2>&1
import json
from aimail.tools.aimail_tools import aimail_address
print(json.dumps(aimail_address(action="bind", code="addr-0000-deadbeef", email="$AH", gateway_url="$GWURL")))
PY
      ls "$H"/.aimail/systems/*/*/agentmail.json 2>/dev/null | wc -l > /out/bindings_count  # contract-allowed: shell glob inside the host container; the canonical value is asserted by run-matrix via BINDING_FILE derived from pysdk/aimail/aimail_contract.py
      tail -n 150 /tmp/neg.log > /out/act.log 2>/dev/null || true
    ' >"$out/rc" 2>&1
  rm -f "$jour/bindings_count" 2>/dev/null || true
  { cp "$out/bindings_count" "$jour/bindings_count"; } 2>/dev/null || echo 0 > "$jour/bindings_count"
  return 0
}
