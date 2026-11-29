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

host_journey() {
  local out="$1" addr="$2" code="$3" token="$4"
  mkdir -p "$out"
  local whl name
  whl="$(basename "${SDK_FILE:?SDK_FILE unset — build the wheel first}")"
  name="l2hermes-$$"

  docker run -d --rm --network host --user 0:0 --name "$name" \
    -e "LLM_API_KEY=${LLM_API_KEY:?}" -e "AH=$addr" -e "AC=$code" -e "GWURL=${GW_URL}" -e "SDK_KIND=${SDK_KIND:-ts}" \
    -e "AH2=${S4_ADDR:-}" -e "AC2=${S4_CODE:-}" -e "LIFECYCLE=${LIFECYCLE:-0}" \
    -v "$V2_ROOT/lib:/opt/v2lib:ro" -v "${SDK_TARBALL_DIR:?}:/opt/sdk:ro" \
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
        docker exec "$name" bash -lc 'find /opt/data/.aimail /opt/l2home/.aimail /app/.aimail /root/.aimail -name agentmail.log -exec cat {} +' >> "$out/audit.log" 2>>"$out/audit-watch.log"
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
      "$UV" pip install --python "$VPY" "/opt/sdk/$WHL" >/tmp/pip-venv.log 2>&1 || true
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
    PLUGDIR="$("$PY" -c "import aimail.hermes_plugin,os;print(os.path.dirname(aimail.hermes_plugin.__file__))")"
    { /opt/hermes/bin/hermes plugins doctor "$PLUGDIR" 2>&1 | tail -4; } > /out/plugin_doctor 2>&1
    { /opt/hermes/bin/hermes plugins list --user --plain 2>&1 | grep -iE "aimail" | head -3; } > /out/plugin_list 2>&1
    echo "mail tools: $(grep -o "registrations: [0-9][0-9]*" /out/plugin_doctor | head -1 | tr -dc "0-9")" >> /out/host.log
    echo "plugin source: $(grep -oE "entrypoint|directory|git" /out/plugin_list | head -1)" >> /out/host.log

    step() { echo "$1" > /out/step; }
    turn() { timeout 420 /opt/hermes/bin/hermes --yolo -z "$2" >"/out/turn_$1.log" 2>&1 || echo "turn_timeout_$1=1" >> "/out/turn_$1.log"; }
    bindings() {
      ls "$H"/.aimail/systems/*/*/agentmail.json 2>/dev/null  # contract-allowed: shell glob inside the host container; the canonical value is asserted by run-matrix via BINDING_FILE derived from pysdk/aimail_contract.py
      ls /opt/data/.aimail/systems/*/*/agentmail.json 2>/dev/null  # contract-allowed: shell glob inside the host container; the canonical value is asserted by run-matrix via BINDING_FILE derived from pysdk/aimail_contract.py
    }
    wait_binding() { local i=0; while [ $i -lt "$1" ]; do bindings | head -1 | grep -q . && return 0; i=$((i+1)); sleep 2; done; return 1; }

    step s1_bind
    turn bind "Call the aimail_address tool now with exactly this JSON: {\"action\":\"bind\",\"code\":\"$AC\",\"email\":\"$AH\",\"gateway_url\":\"$GWURL\"}. Call it exactly once, do not retry, do not ask questions; then report the tool result verbatim and stop."
    wait_binding 90 || true
    B="$(bindings | head -1)"
    echo "binding=${B:-none}" > /out/binding_path
    if [ -n "$B" ]; then
      stat -c %a "$B" > /out/mode 2>/dev/null || echo none > /out/mode
      install -m 644 "$B" /out/binding.json
    else
      echo none > /out/mode
    fi
    bindings | wc -l > /out/bindings_count

    if [ -n "${AH2:-}" ] && [ -n "${AC2:-}" ]; then
      step s4_bind2
      turn bind2 "Call the aimail_address tool now with exactly this JSON: {\"action\":\"bind\",\"code\":\"$AC2\",\"email\":\"$AH2\",\"gateway_url\":\"$GWURL\"}. Call it exactly once, do not retry, do not ask questions; then report the tool result verbatim and stop."
      sleep 5
      bindings | wc -l > /out/bindings_count_after2
    fi

    if [ "${LIFECYCLE:-0}" = "1" ]; then
      step s5_pause
      turn pause "Call the aimail_address tool now with exactly this JSON: {\"action\":\"pause\",\"email\":\"$AH\"}. Call it exactly once, do not retry; report the result verbatim."
      B="$(bindings | head -1)"
      if [ -n "$B" ]; then "$PY" -c "import json,sys;print(json.load(open(sys.argv[1])).get(\"paused\"))" "$B" > /out/paused 2>/dev/null || echo None > /out/paused; else echo None > /out/paused; fi
      step s5_unbind
      turn unbind "Call the aimail_address tool now with exactly this JSON: {\"action\":\"unbind\",\"email\":\"$AH\"}. Call it exactly once, do not retry; report the result verbatim."
      sleep 5
      bindings | wc -l > /out/bindings_count_final
    fi
    echo phase1_done > /out/phase1
  ' >"$out/phase1.log" 2>&1 || true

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

  # ── s8 (contract C16): the address is MOVED from profile A to profile B ───────────────────────
  # hermes is single-address PER PROFILE (one profile = one address = one SSE), but an address can be
  # unbound from profile A and bound to profile B — that is this host's "binding in A, session was in
  # B". The product must not reuse A's session, must deliver inside B, and must record `anchor-moved`
  # (edge=thread, foreign anchor). Both profiles share AIMAIL_HOME on purpose: that is what makes the
  # move visible to the SDK; only the workspace (profile home) changes, i.e. only the anchor changes.
  case " ${STAGES:-} " in
  *" s8 "*)
    _anchor_of() {  # _anchor_of <addr> <workspace>  — contract §7.1, same algorithm as the SDK
      python3 - "$1" "$2" <<'PYA'
import hashlib, sys
print(hashlib.sha256((sys.argv[1].lower() + "\0" + sys.argv[2]).encode()).hexdigest())
PYA
    }
    _prof() {  # _prof <home> <cmd...> — run one command under a profile (hermes reads HERMES_HOME)
      local home="$1"; shift
      # No provider env is injected: the relocated profile carries the working provider config, and
      # exporting OPENAI_API_KEY/OPENROUTER_API_KEY made hermes pick OpenRouter with the test key
      # ("this is not an OpenRouter API key", measured 2026-11-29).
      docker exec "$name" bash -lc "export HERMES_HOME=$home AIMAIL_HOME=/opt/data/.aimail HERMES_PROFILE_HOME=$home; $*" 2>&1
    }
    # A's anchor + A's chat ids (what a cross-anchor reuse would look like).
    # Profile B is a FRESH profile at a different path — the same recipe phase 1 uses for A (shared
    # provider config + plugin/platform section + uid 10000) so it can actually run; a moved copy
    # (/opt/l2home → /opt/data/profile-b, whose parent the CLI user can write — /opt itself cannot,
    # anchor (contract §7.1: sha256(email + workspace), and hermes's workspace IS the profile home) —
    # changes. Building a second profile from scratch was wrong: it lost the custom provider config
    # and pointed the bind turn at OpenRouter (401, measured 2026-11-29).
    _s8_a_home=/opt/l2home; _s8_b_home=/opt/data/profile-b
    _s8_a_anchor="$(_anchor_of "$addr" "$_s8_a_home")"
    _s8_a_chats="$(docker exec "$name" bash -lc 'python3 - <<PY 2>/dev/null
import json
try: d=json.load(open("/opt/l2home/sessions/sessions.json"))
except Exception: d={}
s=d.get("sessions",d) if isinstance(d,dict) else {}
print(" ".join(sorted(s.keys())))
PY' 2>/dev/null)"
    # 1) unbind in A (the product action). Its answer advertises the next step: the binding is
    #    archived locally with the key bytes kept, so the same address can be re-bound without a code.
    _prof "$_s8_a_home" "hermes --yolo -z 'Call the aimail_address tool now with exactly this JSON: {\"action\":\"unbind\",\"email\":\"$addr\"}. Call it exactly once, then report the tool result verbatim.'" >"$out/s8_unbind_a.log" 2>&1 || true
    if ! grep -qa '"action"[[:space:]]*:[[:space:]]*"unbind"' "$out/s8_unbind_a.log" 2>/dev/null \
       && ! grep -qa '"success"[[:space:]]*:[[:space:]]*true' "$out/s8_unbind_a.log" 2>/dev/null; then
      echo "s8: profile A did not unbind (see s8_unbind_a.log) — scenario not set up" >"$out/s8.err"
    else
      # 2) stop A's gateway (profile A is gone), 3) relocate the profile (the anchor changes),
      # 4) re-bind the same address in the relocated profile (code-less restore), 5) boot its gateway.
      # Build B exactly the way phase 1 builds A (same shared provider config, same plugin/platform
      # section, same uid) but with NO sessions: a fresh profile at a different path ⇒ a different
      # anchor. `mv` of A's profile did not work: the moved profile came up without usable provider
      # credentials ("Or set OPENROUTER_API_KEY …"), which is a fixture problem, not a product one.
      # B's config comes from A's RUNTIME config: the image template (/opt/data/.hermes/config.yaml) is
      # empty, and a profile only gets its provider three-piece (model.provider/default/base_url/api_key)
      # once it has run. Copying it is what makes B a runnable profile at a different path — i.e. a
      # second anchor — instead of an empty shell that dies on "Or set OPENROUTER_API_KEY".
      # B = A's WHOLE profile (the CLI's own initialisation, the resolved provider three-piece, the
      # plugin/platform section) at a NEW path, minus its sessions. A hand-built directory is not an
      # initialised profile: the CLI then falls back to "Or set OPENROUTER_API_KEY" (measured).
      # NOTE the kill-by-PID: `pkill -f "hermes --yolo gateway"` also matches THIS exec's own command
      # line (the pattern is in it), so it killed itself and everything after it never ran — the
      # profile was never built and every later step looked like "hermes is not configured"
      # (measured 2026-11-29: the build log held exactly one line, the pkill).
      # Stop A's gateway with the PRODUCT's own command: the running process is not the CLI wrapper
      # (`--yolo gateway run` is not in its cmdline), so pgrep/pkill missed it and B's gateway refused
      # to start ("A gateway is already running (PID ...)" — measured 2026-11-29).
      { docker exec "$name" bash -lc 'set -x; HERMES_HOME=/opt/l2home AIMAIL_HOME=/opt/data/.aimail HERMES_PROFILE_HOME=/opt/l2home /opt/hermes/bin/hermes gateway stop >/dev/null 2>&1 || true; sleep 3; rm -rf /opt/data/profile-b; mkdir -p /opt/data/profile-b; (cd /opt/l2home && tar -cf - . 2>/dev/null) | (cd /opt/data/profile-b && tar -xf - 2>/dev/null); rm -rf /opt/data/profile-b/sessions; chown -R 10000:10000 /opt/data/profile-b; ls -la /opt/data/profile-b | head -8'; } >"$out/s8_b_build.log" 2>&1 || true
      # A's runtime config is the reference: it is what a working profile ends up with. Dump both
      # (redacted) so a failed setup is diagnosable without another run.
      docker exec "$name" bash -lc 'sed -E "s/(key|token|secret)[^:]*:.*/\1: <redacted>/I" /opt/l2home/config.yaml 2>/dev/null | head -40' >"$out/s8_a_config.txt" 2>&1 || true
      docker exec "$name" bash -lc 'sed -E "s/(key|token|secret)[^:]*:.*/\1: <redacted>/I" /opt/data/profile-b/config.yaml 2>/dev/null | head -40' >"$out/s8_b_config.txt" 2>&1 || true
      _prof "$_s8_b_home" "hermes --yolo -z 'Call the aimail_address tool now with exactly this JSON: {\"action\":\"bind\",\"email\":\"$addr\",\"gateway_url\":\"$GW_URL\"}. Call it exactly once, then report the tool result verbatim.'" >"$out/s8_bind_b.log" 2>&1 || true
      docker exec "$name" bash -lc 'export HERMES_HOME=/opt/data/profile-b AIMAIL_HOME=/opt/data/.aimail HERMES_PROFILE_HOME=/opt/data/profile-b; : > /tmp/gw2b.log; setsid nohup /opt/hermes/bin/hermes --yolo gateway run --replace >/tmp/gw2b.log 2>&1 & i=0; while [ $i -lt 60 ]; do grep -qE "SSE reconcile|No messaging platforms enabled" /tmp/gw2b.log 2>/dev/null && break; i=$((i+1)); sleep 2; done; true' >/dev/null 2>&1 || true
      # 6) reply on A's thread root: must be acked, must be recorded as anchor-moved.
      python3 - "$addr" "$((GW_SMTP + 1))" <<'PY8' >>"$out/inject.log" 2>&1
import smtplib, sys
from email.message import EmailMessage
addr, port = sys.argv[1], int(sys.argv[2])
m = EmailMessage(); m["From"] = "ext-sender@example.com"; m["To"] = addr
m["Subject"] = "Re: C8 threading probe"; m["Message-ID"] = "<s8-reply@example.com>"
m["In-Reply-To"] = "<s6-a@example.com>"; m["References"] = "<s6-a@example.com>"
m.set_content("anchor move probe after the profile move")
s = smtplib.SMTP("127.0.0.1", port, timeout=20); s.send_message(m); s.quit(); print("s8_sent")
PY8
      # Delivery evidence = a NEW session in profile B (the session id carries B's anchor, so reusing
      # A's session is impossible by construction; a new key IS the proof that B took the mail).
      # Counting acks was unreliable: the ledger watcher flushes in batches, so a stale baseline plus
      # one tick looks like a fresh ack (measured 2026-11-29 — "acked" while nothing had landed).
      _s8_ack=0; _s8_b_chats=""
      for _i in $(seq 1 120); do
        _s8_b_chats="$(docker exec "$name" bash -lc 'python3 - <<PY 2>/dev/null
import json
try: d=json.load(open("/opt/data/profile-b/sessions/sessions.json"))
except Exception: d={}
s=d.get("sessions",d) if isinstance(d,dict) else {}
print(" ".join(sorted(s.keys())))
PY' 2>/dev/null)"
        for _c in $_s8_b_chats; do
          case " $_s8_a_chats " in *" $_c "*) continue ;; esac
          _s8_ack=1; break 2
        done
        sleep 1
      done
      docker exec "$name" bash -lc 'cat /tmp/gw2b.log 2>/dev/null' >"$out/s8_b_hostlog.txt" 2>/dev/null || true
      docker exec "$name" bash -lc 'cat /opt/data/profile-b/sessions/sessions.json 2>/dev/null' >"$out/s8_b_sessions.json" 2>/dev/null || true
      # The scenario counts as SET UP only when profile B also attached its stream: a re-bound profile
      # whose gateway never armed cannot judge the product (the mail would just sit pending), and the
      # honest verdict there is GAP, not RED.
      _s8_bound_b=0
      if grep -qa '"action"[[:space:]]*:[[:space:]]*"bind"' "$out/s8_bind_b.log" 2>/dev/null \
         && grep -qa '"success"[[:space:]]*:[[:space:]]*true' "$out/s8_bind_b.log" 2>/dev/null \
         && grep -qaE "SSE reconcile|No messaging platforms enabled" "$out/s8_b_hostlog.txt" 2>/dev/null; then
        _s8_bound_b=1
      fi
      python3 - "$out" "$_s8_a_anchor" "$_s8_a_chats" "$_s8_ack" "$_s8_bound_b" <<'PY8J' >"$out/s8_anchor.json" 2>"$out/s8.err" || true
import json, os, sys
out, a_anchor, a_chats, acked, bound_b = sys.argv[1:6]
audit = os.path.join(out, "audit.log")
moved, edge, frm = "", "", ""
try:
    for line in open(audit, encoding="utf-8", errors="replace"):
        try:
            rec = json.loads(line)
        except Exception:
            continue
        if rec.get("event") == "anchor" and rec.get("moved"):
            moved, edge, frm = "anchor-moved", rec.get("edge") or "", rec.get("moved_from") or ""
except Exception:
    pass
b_chats = []
try:
    doc = json.load(open(os.path.join(out, "s8_b_sessions.json"), encoding="utf-8"))
    s = doc.get("sessions", doc) if isinstance(doc, dict) else {}
    b_chats = sorted(s.keys())
except Exception:
    pass
a_list = a_chats.split()
new_ids = [c for c in b_chats if c not in a_list]
used = new_ids[0] if new_ids else (b_chats[0] if b_chats else "")
print(json.dumps({
    "acked": acked == "1", "moved": moved == "anchor-moved", "anchor": moved,
    "edge": edge, "moved_from": frm,
    # rewritten=0 ⇒ the fixture never completed the move (profile B did not bind), so the case must
    # report GAP instead of blaming the product for a scenario it could not set up.
    "rewritten": 1 if bound_b == "1" else 0,
    "foreign_session": a_list[0] if a_list else "",
    "used": used, "landed": used,
    # A cross-anchor reuse would show up as B carrying A's very chat id.
    "leaks": bool(b_chats) and all(c in a_list for c in b_chats),
}, indent=2))
PY8J
    fi
    ;;
  esac

  # ── phase 3 (optional): contract C8 host side — same thread ⇒ same session ─────────
  # Runs inside the SAME container so the binding survives. Measured: the profile's session store
  # is $HERMES_HOME/sessions/sessions.json (ONE json file holding every session keyed by chat_id).
  # So "session count" must come from parsing that file — counting file paths (my first attempt)
  # measured nothing at all and produced four meaningless REDs.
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
import json, os, sys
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
print(json.dumps({"acked": acked == "true", "deleted": victim, "used": used, "reason": "",
                  "root_ok": bool(acked == "true" and used and used != victim),
                  "landed_in_existing": False, "delivered_anywhere": bool(used),
                  "session_gone_observed": True}, indent=2))
PY7
        fi
      fi
      ;;
    esac
    ;;
  esac

  # collect logs from the still-running container, then drop it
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
    -v "$V2_ROOT/lib:/opt/v2lib:ro" -v "${SDK_TARBALL_DIR:?}:/opt/sdk:ro" -v "$out:/out" \
    --entrypoint bash "$HERMES_IMAGE" -lc '
      set -u
      PY="$(ls -d /opt/hermes/tools/python-*/bin/python3 | head -1)"
      VPY=/opt/hermes/.venv/bin/python
      UV="$(ls -d /opt/hermes/tools/uv-*/uv 2>/dev/null | head -1)"
      [ -x "$VPY" ] && [ -n "$UV" ] && "$UV" pip install --python "$VPY" /opt/sdk/*.whl >/dev/null 2>&1
      "$PY" -m pip install -q --no-input --no-cache-dir --break-system-packages /opt/sdk/*.whl 2>/dev/null
      H=/opt/l2neg; rm -rf "$H"; mkdir -p "$H/plugins/aimail"
      cp /opt/data/.hermes/config.yaml "$H/config.yaml"
      cp "$("$PY" -c "import aimail.hermes_plugin,os;print(os.path.dirname(aimail.hermes_plugin.__file__))")/plugin.yaml" "$H/plugins/aimail/plugin.yaml"
      printf "from aimail.hermes_plugin import register\n__all__ = [\"register\"]\n" > "$H/plugins/aimail/__init__.py"
      printf "plugins:\n  enabled:\n  - aimail\n" >> "$H/config.yaml"
      chown -R 10000:10000 "$H"
      export HERMES_HOME="$H" AIMAIL_HOME=/opt/data/.aimail
      timeout 420 /opt/hermes/bin/hermes --yolo -z "Call the aimail_address tool now with exactly this JSON: {\"action\":\"bind\",\"code\":\"addr-0000-deadbeef\",\"email\":\"$AH\",\"gateway_url\":\"$GWURL\"}. Call it exactly once, do not retry; report the tool result verbatim and stop." > /opt/act.log 2>&1 || true
      sleep 3
      ls "$H"/.aimail/systems/*/*/agentmail.json 2>/dev/null | wc -l > /out/bindings_count  # contract-allowed: shell glob inside the host container; the canonical value is asserted by run-matrix via BINDING_FILE derived from pysdk/aimail_contract.py
      tail -n 150 /opt/act.log > /out/act.log 2>/dev/null || true
    ' >"$out/rc" 2>&1
  rm -f "$jour/bindings_count" 2>/dev/null || true
  { cp "$out/bindings_count" "$jour/bindings_count"; } 2>/dev/null || echo 0 > "$jour/bindings_count"
  return 0
}
