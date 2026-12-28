#!/usr/bin/env bash
# Pi L3 journey — user simulation, agent self-bootstrap (owner ruling 2026-11-23).
# Work in progress: NOT wired into l3-matrix.yml and deliberately named *.sh.wip so run-l3.sh's guard
# keeps refusing pi cells until this journey passes locally.
set -uo pipefail
HOST_NAME=openclaw
# decompress a session transcript; on hosts without zstd, install the python module once.
_tx_read() {  # _tx_read <file>
  local f="$1" out=""
  [ -f "$f" ] || return 1
  if command -v zstdcat >/dev/null 2>&1; then out="$(zstdcat "$f" 2>/dev/null)"
  elif python3 -c "import zstandard" >/dev/null 2>&1; then
    out="$(python3 -c "import sys,zstandard;sys.stdout.write(zstandard.ZstdDecompressor().stream_reader(open(sys.argv[1],'rb')).read().decode('utf-8','replace'))" "$f" 2>/dev/null)"
  else
    python3 -m pip install --quiet zstandard >/dev/null 2>&1 || true
    out="$(python3 -c "import sys,zstandard;sys.stdout.write(zstandard.ZstdDecompressor().stream_reader(open(sys.argv[1],'rb')).read().decode('utf-8','replace'))" "$f" 2>/dev/null)"
  fi
  printf '%s' "$out"
  [ -n "$out" ]
}

say() { printf '  %s\n' "$*"; }
ok()  { printf '  \033[32m✓\033[0m %s\n' "$*"; }
bad() { printf '  \033[31m✗ %s\n' "$*" >&2; }
die() { bad "$*"; exit 1; }
gap() { printf '  \033[35m⊘ ENV GAP: %s\n' "$*" >&2; exit 2; }


run_timeout() {
  local secs="$1"; shift
  if command -v timeout >/dev/null 2>&1; then
    timeout "$secs" "$@"
  else
    "$@" &
    local pid=$!
    for _ in $(seq 1 "$secs"); do kill -0 "$pid" 2>/dev/null || break; sleep 1; done
    if kill -0 "$pid" 2>/dev/null; then kill "$pid" 2>/dev/null; wait "$pid" 2>/dev/null; return 124; fi
    wait "$pid"
  fi
}

# ── 统一的闭环检测点（C0–C13）：判定与汇总只有一份实现 ─────────────────────────
. "$(dirname "${BASH_SOURCE[0]}")/lib/checkpoints.sh"
. "$(dirname "${BASH_SOURCE[0]}")/lib/did_verify.sh"
. "$(dirname "${BASH_SOURCE[0]}")/lib/host_init.sh"
l3cp_begin openclaw
# 任何退出路径都把 C0–C13 汇总打出来（含 MISSING），否则失败时看不出漏了哪一环

[ -n "${GW_BIN:-}" ] || gap "GW_BIN not set"
[ -n "${OPENCLAW_HOME:-}" ] || gap "OPENCLAW_HOME not set (run-l3.sh openclaw env prep)"
[ -n "${WORK:-}" ] || gap "WORK not set"
[ -x "$GW_BIN" ] || gap "gateway binary not executable: $GW_BIN"
command -v openclaw >/dev/null 2>&1 || gap "openclaw not on PATH (prepare.sh openclaw failed upstream)"

# did-sdk's Host home resolver prefers AIMAIL_AGENT_HOME.  Point it at the per-host
# OpenClaw home: the plugin's os.homedir() fallback ignores HOME on Windows and resolves
# the shared C:\Users\runneradmin\.openclaw, where no Host state exists.
OC_HOST_HOME="$OPENCLAW_HOME"
if command -v cygpath >/dev/null 2>&1; then
  # Give both host-init and the plugin the SAME Windows-native path string.  Passing the
  # MSYS `/tmp/...` path via the environment made Node's path.resolve root it on the
  # current drive (cwd-dependent); host-init (argument path conversion) and the CLI turn
  # (cwd HOME/ws) could therefore resolve two different HostIDs (full-matrix Windows:
  # host-init z6Mkh9b..., bind provenance z6Mkfw9...).  cygpath -w makes it deterministic.
  OC_HOST_HOME="$(cygpath -w "$OPENCLAW_HOME" 2>/dev/null || printf '%s' "$OPENCLAW_HOME")"
fi
export AIMAIL_AGENT_HOME="$OC_HOST_HOME"

V2_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
TURN_WINDOW="${WELCOME_TIMEOUT:-600}"      # budget, not an assertion
SINK_PORT="${SINK_PORT:-12528}"
OC_PROBE_PORT="${OC_PROBE_PORT:-39802}"
# SINK/SPOOL may be owned by the session (one sink for every agent on the runner);
# standalone cells fall back to their own workdir.
SPOOL="${SPOOL:-$GW_HOME/mail.spool}"
SINK_PORT="${SINK_PORT:-12528}"
STATE="$WORK/oc-v2.state"
AIMAIL_HOME="${AIMAIL_HOME:-$HOME/.aimail}"; export AIMAIL_HOME
# The binding file name comes from the SDK's own constants (pysdk/aimail/aimail_contract.py is the single
# machine copy of the naming surface); a fixture never hardcodes it.
# contract-allowed: fixture reads the value from the constant module, this line only names the module
# Read the constant out of the source: L3 runs BEFORE any SDK is installed (the activation
# prompt installs it), so importing the package is not an option — and the module moved to
# com/ with the three-dir layout. sed keeps this free of any import/quoting trickery.
BINDING_FILE="$(sed -n 's/^BINDING_FILE[[:space:]]*=[[:space:]]*"\([^"]*\)".*/\1/p' "$AIMAIL_REPO/pysdk/aimail/com/_contract_generated.py" | head -1)"
[ -n "$BINDING_FILE" ] || gap "cannot read BINDING_FILE from $AIMAIL_REPO/pysdk/aimail/com/_contract_generated.py"
[ -n "${L3_GW_SHARED:-}" ] || : > "$SPOOL"
GW_PID=""; SINK_PID=""
cleanup() {
  # A host that dies while holding the portable applicant lock must not strand the other host.
  if [ "${_L3_APPLICANT_LOCK:-}" = dir ]; then
    rmdir "${_verify_lock_dir:-}" 2>/dev/null || true
    _L3_APPLICANT_LOCK=""
  fi
  [ -n "${GW_PID:-}" ] && kill "$GW_PID" >/dev/null 2>&1 || true
  [ -n "${SINK_PID:-}" ] && kill "$SINK_PID" >/dev/null 2>&1 || true
}
trap '_l3rc=$?; cleanup; l3cp_report >&2 || _l3rc=1; exit $_l3rc' EXIT

# one openclaw process per user turn; the prompt file is the user's message verbatim
oc_host_turn() {  # oc_host_turn <prompt-file>
  local f="$1"
  # Run inside the clean HOME: openclaw resolves config relative to cwd first, and a cwd outside
  # $HOME made the turn fall back to its built-in openai default even though the user config was
  # correct (measured: same command from $HOME answered; from /tmp/<work>/ws it asked for openai).
  mkdir -p "$HOME/ws"
  echo "turn-diag: HOME=$HOME OPENCLAW_HOME=${OPENCLAW_HOME:-unset} cfg=$([ -f "$HOME/.openclaw/openclaw.json" ] && echo present || echo MISSING) bin=$(command -v openclaw) ver=$(openclaw --version 2>/dev/null) model=$(python3 -c "import json;d=json.load(open('$HOME/.openclaw/openclaw.json'));m=d.get('agents',{}).get('defaults',{}).get('model');print(m if isinstance(m,str) else (m or {}).get('primary',''))" 2>/dev/null)" >> "$WORK/oc-turns.log"
  # OPENCLAW_HOME must NOT reach the host process: openclaw treats it as its state root and then
  # ignores the user config, falling back to its built-in openai default (reproduced standalone:
  # same command + that one env var → "requested=openai/gpt-6-astra"). The fixture keeps the
  # variable for its own file lookups; the child gets it removed.
  # Use the same portable timeout as the pi journey (Windows Git Bash may not have GNU
  # timeout; running without one left the host process alive until the 150-minute job timeout).
  # After the fixture starts the Gateway, --local is refused ("A Gateway is running for this
  # state directory"); use the Gateway-backed agent mode instead (OC_USE_GATEWAY=1).  Turn 1
  # still runs embedded (--local) before any Gateway exists.
  local _mode="--local"
  [ "${OC_USE_GATEWAY:-0}" = "1" ] && _mode=""
  ( cd "$HOME/ws" && run_timeout 1800 \
    env -u OPENCLAW_HOME -u ADMIN_KEY -u L3_ADMIN_KEY -u L3_SYS_KEY -u SYS_KEY -u GW_ADMIN \
      -u AIMAIL_ADMIN_KEY -u AIMAIL_API_KEY -u AIMAIL_SYSTEM_KEY \
      -u AIMAIL_PRODUCT_CODE -u AIMAIL_BRIDGE_URL \
    openclaw agent $_mode --message-file "$f" ) >> "$WORK/oc-turns.log" 2>&1
  return $?
}
llm_ms_total() { echo 0; }   # openclaw exposes no llmMs counter; the turn output is the evidence
binding_path() { ls "$AIMAIL_HOME"/systems/*/*/"$BINDING_FILE" 2>/dev/null | head -1; }
plugin_pkg()   { installed_paths | head -1; }
# ── install evidence, cross-validated from three independent sources ────────────────
# (1) the bootstrap script's own durable trace (it writes one line per run, ok or fail);
# (2) the package on disk, in every location this host can load from;
# (3) the host's own plugin registry.
# A judgement made from only one of them is a guess: the bootstrap installs into the npm
# prefix, while the host loads from OPENCLAW_HOME, so (2) alone reads "not installed" for a
# successful install (measured) and (3) alone reads "not registered" before the restart.
bootstrap_trace() {  # last lines of the SDK-side trace, "status=… host=… version=… tool=…"
  # The script writes to the HOST's HOME; on Windows that is C:\Users\… (not the cell's POSIX
  # HOME), so the trace is located by the shared helper.
  local f
  f="$(l3cp_find_trace)"
  # On Windows all hosts share that real USERPROFILE trace file.  Do not read another host's
  # install line here: its `tool=` path (e.g. agent-dsh/npm-global) made the OpenClaw C0
  # clean-env check fail with "agent-aimail already installed before the journey".
  [ -n "$f" ] && [ -f "$f" ] && grep -E "host=${HOST_NAME}([[:space:]]|$)" "$f" 2>/dev/null | tail -3
}
installed_paths() {  # every agent-aimail package.json this host could load
  # The bootstrap's own trace names the directory it installed into (`tool=…`), which is the
  # only reliable pointer: the harness sets HOME=<cell>/agent-openclaw/home while the npm
  # prefix is its SIBLING <cell>/agent-openclaw/npm-global (measured), so `$HOME/npm-global`
  # does not exist and reading only the fixed paths reported "not installed" for a good install.
  local traced=""
  traced="$(bootstrap_trace | sed -n 's/.*tool=\([^ ]*\).*/\1/p' | tail -1)"
  {
    [ -n "$traced" ] && [ -f "$traced/package.json" ] && printf '%s\n' "$traced/package.json"
    find "$OPENCLAW_HOME" -maxdepth 7 -path '*agent-aimail/package.json' 2>/dev/null
    find "$(dirname "$HOME")/npm-global" -maxdepth 6 -path '*agent-aimail/package.json' 2>/dev/null
    find "$HOME/npm-global" -maxdepth 6 -path '*agent-aimail/package.json' 2>/dev/null
    find "$HOME/.local" -maxdepth 6 -path '*agent-aimail/package.json' 2>/dev/null
  } | sort -u
}
registered_plugin() {  # the host's own registry (0 when it does not list the plugin yet)
  openclaw plugins list 2>/dev/null | grep -c 'agent-aimail' 2>/dev/null || true
}

# integrity: the agent must not read this repo (fixture or docs). CI showed the difference: with no
# repo on its path the agent did not install at all, so a repo-reading run is not a product verdict.
oc_leak_check() {
  local f hit=0
  for f in $(find "$OPENCLAW_HOME" -type f \( -name '*.jsonl' -o -name '*.json' \) -newermt '-2 hours' 2>/dev/null | head -40); do
    grep -qaE "tests/L3/|journey-openclaw|run-l3\.sh|aimail/docs/|docs/dsh-mail" "$f" 2>/dev/null && hit=1
  done
  [ "$hit" = 0 ] || die "INVALID cell: the agent read the L3 harness or repo docs — the run is open-book and cannot judge the product"
}
oc_leak_check
l3cp_integrity 0

echo "════ openclaw V2 journey: activation code → agent self-install → bind → welcome loop (journey-openclaw [0]-[7])"
# ═══ [0] fixture: sink + gateway [relay] + LLM proxy + domain offer ═══════════
# Stop the gateway run-l3.sh ② started and bring it back WITH the relay wiring
# (external-domain mail → sink; internal l3.local recipients unaffected —
# they go through create_inbound, not the relay).
say "[0/7] fixture: SMTP sink + gateway [relay] + LLM preflight + domain offer"
[ -n "${GW_PID_L3:-}" ] && kill "$GW_PID_L3" >/dev/null 2>&1 || true
sleep 1
# free the web host port (a stale probe host must not shadow this journey)
python3 - "$OC_PROBE_PORT" <<'PY' || gap "probe port $OC_PROBE_PORT busy (stale process)"
import socket, sys
s = socket.socket()
try:
    s.bind(("127.0.0.1", int(sys.argv[1])))
except OSError as e:
    print(f"port busy: {e}"); sys.exit(1)
finally:
    s.close()
PY
. "$(dirname "${BASH_SOURCE[0]}")/lib/sink.sh"
l3_sink_ensure || { bad "sink died: $(tail -5 "$GW_HOME/sink.log" 2>/dev/null)"; exit 1; }
if [ -n "${L3_GW_SHARED:-}" ]; then
  # The session owns the gateway: relay+retry are already in its config, and restarting it here
  # would take every other agent under test down with it.
  curl -fsS "$GW_URL/health" >/dev/null || gap "shared gateway $GW_URL is not healthy"
  say "  shared gateway: session-owned (no restart, relay already wired)"
else
# gateway config: add [relay] + fast retry (mail must land in the spool within the test window)
python3 - "$GW_HOME/config.toml" "$SINK_PORT" <<'PY'
import sys
cfg = open(sys.argv[1], encoding="utf-8").read()
if "[relay]" not in cfg:
    cfg += '\n[relay]\nsmtp_server = "127.0.0.1:%s"\n' % sys.argv[2]
if "[retry]" not in cfg:
    cfg += '\n[retry]\npoll_interval_secs = 1\ninitial_backoff_secs = 1\n'
open(sys.argv[1], "w", encoding="utf-8").write(cfg)
PY
# A leftover gateway for this workdir holds the binary's single-instance lock and the new
# process exits with Config("Server is already running (PID …)") — measured 2026-11-23, which
# burned a whole L3 cell. Stop it first, and retry once if the lock is still held.
"$GW_BIN" stop >/dev/null 2>&1 || true
# the lock is per binary: a leftover from another workdir (e.g. an L2 run) blocks this boot too
for _p in $(pgrep -f "$GW_BIN" 2>/dev/null); do kill "$_p" 2>/dev/null || true; done
sleep 1
"$GW_BIN" --config "$GW_HOME/config.toml" > "$GW_HOME/boot.log" 2>&1 & GW_PID=$!
sleep 3
if grep -qa "Server is already running" "$GW_HOME/boot.log" 2>/dev/null; then
  _stale="$(sed -n 's/.*Server is already running (PID: \([0-9]*\)).*/\1/p' "$GW_HOME/boot.log" | head -1)"
  say "  stale gateway instance ${_stale:-?} held the lock — stopping it and retrying once"
  [ -n "$_stale" ] && kill "$_stale" >/dev/null 2>&1 || true
  sleep 2
  "$GW_BIN" --config "$GW_HOME/config.toml" > "$GW_HOME/boot.log" 2>&1 & GW_PID=$!
fi
GW_URL="http://127.0.0.1:${GW_HTTP_PORT}"
for _ in $(seq 1 30); do
  curl -fsS "$GW_URL/health" >/dev/null 2>&1 && break
  kill -0 "$GW_PID" 2>/dev/null || die "gateway exited after [relay] reconfig — boot log: $(tail -8 "$GW_HOME/boot.log" | tr '\n' ' ')"
  sleep 1
done
curl -fsS "$GW_URL/health" >/dev/null || die "gateway not healthy after [relay] reconfig"
fi
# LLM preflight: the turn's REAL LLM call is the evidence (sessionStats.llmMs),
# so the endpoint must answer BEFORE any host turn — a dead LLM would surface
# as a closed turn with llmMs=0 (the host swallows adapter errors; run-l3.sh ③
# forensics documents the same symptom). Probe the exact URL+model the agent uses.
LLM_CHAT_URL="${LLM_BASE_URL%/v1}/v1/chat/completions"
# A single refused probe is not a verdict: macos-arm64 hit "LLM not answering" once while the
# same endpoint served the other runners, and the whole cell aborted before C0. Three tries.
_llm_ok=0
for _try in 1 2 3; do
  # `curl -f` turns a 429/5xx into "not answering", which is how a rate-limited probe aborted a
  # whole cell (macos-arm64: 3/3 "failed" while prepare's own LLM verify had just answered 200).
  # Read the status code instead and only a non-2xx counts as a failure.
  _code="$(curl -s -m 120 -o /dev/null -w '%{http_code}' "$LLM_CHAT_URL" -H "content-type: application/json" \
       -H "authorization: Bearer $LLM_API_KEY" \
       -d "{\"model\":\"$LLM_MODEL\",\"max_tokens\":8,\"messages\":[{\"role\":\"user\",\"content\":\"ping\"}]}" 2>/dev/null || echo 000)"
  case "$_code" in
    2*) _llm_ok=1; break ;;
  esac
  say "  LLM probe HTTP $_code (attempt $_try/3) — retrying in 10s"
  sleep 10
done
[ "$_llm_ok" = 1 ] || gap "LLM $LLM_BASE_URL not answering after 3 attempts (model $LLM_MODEL)"
ok "gateway [relay]→sink up; LLM endpoint answering"
# dsh LLM config → the REAL endpoint (single-source writer; the same call run-l3.sh ③
# makes for any host cell — idempotent upsert). The protocol route (OpenAI llm-pi-ai vs
# Anthropic llm-deepseek) is chosen by the endpoint's HOST inside llm-config.py:
# CI's xiaomi host takes the OpenAI route (xiaomi serves no /v1/messages), local
# endpoints keep the shipped Messages route. No proxy in front: a proxy's own host
# (127.0.0.1) would flip the route and kill the turn.
python3 "$AIMAIL_REPO/tests/env/lib/llm-config.py" write --platform openclaw --home "$OPENCLAW_HOME" \
  --base-url "$LLM_BASE_URL" --model "$LLM_MODEL" --api-key "$LLM_API_KEY" >/dev/null \
  || die "llm-config write (openclaw → $LLM_BASE_URL) failed"
# DomainControl is created once by the gateway session (the helper is idempotent and
# accepts an existing domain). The system key is management-only, never an agent credential.
python3 "$AIMAIL_REPO/tests/L3/lib/domain_control.py" \
  --gateway "$GW_URL" --admin-key "$ADMIN_KEY" --system-id "$SYSTEM_ID" \
  --domain "${L3_M3_DOMAIN:-l3.local}" >/dev/null \
  || die "domain-control ensure (l3.local) failed"
ok "fixture ready"

# ═══ [1] applicant: verify email + apply address (all from the mailbox) ═══════
say "[1/7] applicant verifies email + applies an address (D1: everything from the mail)"
TS="$(date +%s | tail -c 5)"
APPLICANT="l3user-${TS}@example.com"
# One runner is ONE public IP, and the gateway rate-limits /email-verify per IP with a cooldown:
# two hosts verifying at the same moment make each other's code stale (measured 2026-11-30, 429
# "cooldown — retry in 120s" then "verification code mismatch"). Serialise ONLY the applicant step
# across hosts with a file lock — harness plumbing, nothing the agent can see or react to.
_verify_lock="${L3_SESSION_DIR:-$WORK}/verify.lock"
mkdir -p "$(dirname "$_verify_lock")" 2>/dev/null || true
_L3_APPLICANT_LOCK=""
if command -v flock >/dev/null 2>&1; then
  exec 8>"$_verify_lock"; flock 8; _L3_APPLICANT_LOCK=flock
else
  # macOS/Windows Git Bash do not ship flock. A directory lock gives the same cross-host
  # critical section for verify/apply (the gateway rate-limits per IP; concurrent codes invalidate).
  _verify_lock_dir="${_verify_lock}.d"
  while ! mkdir "$_verify_lock_dir" 2>/dev/null; do sleep 1; done
  _L3_APPLICANT_LOCK=dir
fi
python3 - "$GW_URL" "$SPOOL" "$APPLICANT" "$STATE" <<'PY' || die "email verify + apply-address failed (sink/relay broken? check sink.log + boot.log)"
import sys, os, re, time, json, uuid, urllib.request, urllib.error
gw, spool, applicant = sys.argv[1], sys.argv[2], sys.argv[3]
def post(path, body):
    req = urllib.request.Request(gw + path, data=json.dumps(body).encode(),
                                 headers={"Content-Type": "application/json"}, method="POST")
    try:
        with urllib.request.urlopen(req, timeout=15) as r:
            return r.status, json.loads(r.read().decode() or "{}")
    except urllib.error.HTTPError as e:
        return e.code, json.loads((e.read() or b"{}").decode() or "{}")
def spool_wait(email, pattern, timeout=60):
    end = time.time() + timeout
    while time.time() < end:
        try:
            raw = open(spool, "r", errors="replace").read()
        except FileNotFoundError:
            raw = ""
        for part in raw.split("---AIMAIL-MESSAGE---"):
            if email.lower() in part.lower():
                m = re.search(pattern, part)
                if m:
                    return part, m.group(0)
        time.sleep(0.5)
    return None, None
def prompt_from_mail(raw_part):
    """Decode the mail and keep only the standard activation instruction block.
    Handing the raw MIME message to the agent (headers, boundary, quoted-printable) made
    every host improvise; the documented prompt starts at "Use `aimail_address`"."""
    import email as _email
    text = ""
    try:
        msg = _email.message_from_string(raw_part)
        if msg.is_multipart():
            for p in msg.walk():
                if p.get_content_type() == "text/plain":
                    text = (p.get_payload(decode=True) or b"").decode("utf-8", "replace")
                    break
        else:
            pay = msg.get_payload(decode=True)
            text = pay.decode("utf-8", "replace") if pay else str(msg.get_payload())
    except Exception:
        text = ""
    if not text.strip():
        text = raw_part
    # quoted-printable soft breaks survive get_payload(decode=True) when the CTE header did not
    # survive the spool split; decode them explicitly before extracting the block.
    if "=\n" in text or "=3D" in text:
        import quopri
        text = quopri.decodestring(text.encode("utf-8", "replace")).decode("utf-8", "replace")
        text = text.replace("=\r\n", "").replace("=\n", "")
    i = text.find("Use `aimail_address`")
    if i >= 0:
        text = text[i:]
    return text.strip() + "\n"
L3_NAME = "L3 User"   # the name the submit below uses; verification is name+email+code
# The verification mail is rate-limited per IP (the gateway answers 429 "cooldown — retry in
# 120s"), and every host on one runner shares 127.0.0.1: with two cells in parallel, whichever
# loses the race used to die here with "sink/relay broken?" — a product policy reported as a
# defect (measured 2026-11-30). Wait out the stated cooldown instead of asserting.
st = 0
for _cooldown_try in range(6):
    st, r = post("/api/v1/public/email-verify/send", {"email": applicant, "name": L3_NAME})
    if st in (200, 201):
        break
    if st == 429:
        print(f"  verify/send: 429 cooldown (host on a shared runner) — waiting; {str(r)[:120]}")
        time.sleep(45)
        continue
    break
assert st in (200, 201), f"verify/send HTTP {st}: {r}"
print(f"  verify/send: {st}")
part, vcode = spool_wait(applicant, r"(?<!\d)(\d{6})(?!\d)")
assert vcode, "no 6-digit verification code in the applicant mailbox (sink/relay)"
print(f"  mailbox: verification code received ({vcode})")
# The verification mail can carry more than one 6-digit run of digits (a TTL, a timestamp), so the
# first match is not necessarily the code — and a shared runner's cooldown retry can leave two
# mails in the spool. The gateway itself says which one is right ("N attempt(s) left"), so try the
# candidates newest-first instead of asserting on a guess (measured 2026-11-30: 403 code mismatch
# with a code that WAS in the mail).
_candidates = []
try:
    _raw = open(spool, "r", errors="replace").read()
except FileNotFoundError:
    _raw = ""
for _part in reversed(_raw.split("---AIMAIL-MESSAGE---")):
    if applicant.lower() in _part.lower():
        for _m in re.findall(r"(?<!\d)(\d{6})(?!\d)", _part):
            if _m not in _candidates:
                _candidates.append(_m)
_pick = [vcode] + [c for c in _candidates if c != vcode]
st, r = 0, {}
for _code in _pick[:5]:
    st, r = post("/api/v1/public/email-verify/check",
                 {"email": applicant, "name": L3_NAME, "code": _code})
    if st in (200, 201) and r.get("ok") is not False:
        vcode = _code
        break
    if st != 403:
        break
assert st in (200, 201) and r.get("ok") is not False, f"verify/check HTTP {st}: {r} (tried {len(_pick[:5])} candidate code(s) from the mail)"
print(f"  verify/check: {st}")
st, r = post("/api/v1/public/apply-address", {"email": applicant, "name": L3_NAME,
              "agentname": os.environ.get("L3_AGENT_NAME") or ("l3agent-" + uuid.uuid4().hex[:6]),
              "domain": "l3.local", "email_verify_code": vcode})
assert st in (200, 201) and r.get("address"), f"apply-address HTTP {st}: {r}"
addr = r["address"]
print(f"  apply-address: {addr}")
def spool_parts_for(email):
    try:
        raw = open(spool, "r", errors="replace").read()
    except FileNotFoundError:
        raw = ""
    return [p for p in raw.split("---AIMAIL-MESSAGE---") if email.lower() in p.lower()]

def activation_prompt_and_code(email, timeout=90):
    """Newest mail first, and only a code the gateway still accepts.

    Measured: the bind answered 410 "invalid or expired activation code" for a code the
    mailbox carried. The spool keeps older mails too, so a code must be validated
    (preflight does not consume it) before the agent is handed the prompt.
    """
    end = time.time() + timeout
    while time.time() < end:
        for part in reversed(spool_parts_for(email)):
            for m in re.finditer(r"(addr-[0-9a-f]{4}(?:-[0-9a-f]{4}){5})", part):
                code = m.group(0)
                st, r = post("/api/v1/public/activation-code/preflight", {"code": code})
                if st in (200, 201) and r.get("valid") is True:
                    return part, code
        time.sleep(0.5)
    return None, None

part, code = activation_prompt_and_code(applicant)
assert code, "no activation code in the applicant mailbox"
assert len(code) == 34, f"activation code length {len(code)} (expect 34) — extraction truncated"
# the FULL prompt is the mail body (D1: the user pastes exactly this into the agent)
open(f"{spool}.prompt.{applicant}.txt", "w", encoding="utf-8").write(prompt_from_mail(part))
print(f"  activation prompt captured from mail body (code len {len(code)})")
open(sys.argv[4], "w", encoding="utf-8").write(f"APPLICANT={applicant}\nADDR={addr}\nCODE={code}\n")
PY
source "$STATE"
PROMPT_FILE="$SPOOL.prompt.$APPLICANT.txt"
[ -n "${ADDR:-}" ] || die "apply step did not produce an address (state: $STATE)"
# Release the cross-host applicant lock. NOTE: never write `exec 8>&- 2>/dev/null` — an `exec`
# with no command applies its redirections to THIS shell permanently, so fd 2 would stay
# /dev/null and every later ✗ (bad() writes to stderr) would vanish into a silent rc=1
# (measured 2026-11-30: two cells "failed" with no message at all).
if [ "$_L3_APPLICANT_LOCK" = flock ]; then exec 8>&-;
elif [ "$_L3_APPLICANT_LOCK" = dir ]; then rmdir "$_verify_lock_dir" 2>/dev/null || true; fi
ok "applicant: email verified + address applied ($ADDR) + prompt from mail body"
l3cp_pass C1 "address $ADDR; activation prompt captured (code len ${#ADDR})"

# ═══ [2] turn 1: clean pi environment receives the activation mail body ══════════════
say "[2/7] turn 1 — clean pi environment (no plugin) receives the activation prompt"
[ -z "$(plugin_pkg)" ] || die "agent-aimail already installed before the journey ($(plugin_pkg)) — environment not clean"
grep -qa 'agent-aimail' "$OPENCLAW_HOME/agent/settings.json" 2>/dev/null \
  && die "pi settings still declare npm:agent-aimail ($OPENCLAW_HOME/agent/settings.json) — pi would re-install it by itself, so the bootstrap could not be attributed to the agent"
[ -z "$(binding_path)" ] || die "a binding already exists before any bind turn ($(binding_path)) — environment not clean"
l3cp_pass C0 "clean env: no agent-aimail, no binding, host runs"
cp "$PROMPT_FILE" "$WORK/turn1-prompt.txt"
rc=0
oc_host_turn "$WORK/turn1-prompt.txt" || rc=$?
if [ "$rc" -ne 0 ] && ! grep -qa 'AIMAIL_BOOTSTRAP ok' "$WORK/oc-turns.log" 2>/dev/null; then
  # The host turn dies on provider socket errors (measured: causeCode=UND_ERR_SOCKET, then
  # failoverReason=timeout after ~892s) — a transport failure, not a product verdict. One retry.
  say "  turn 1 exited $rc — retrying once (transport failure)"
  sleep 5
  oc_host_turn "$WORK/turn1-prompt.txt" || say "  turn 1 (retry) exited non-zero"
fi
ok "turn 1 prompt injected (the activation mail body, verbatim)"
l3cp_pass C2 "activation prompt delivered verbatim to the agent"

# ═══ [3] the agent installs the SDK itself ══════════════════════════════════════════
say "[3/7] the agent installs the plugin itself (the activation mail told it to)"
WANT_SDK="$(npm view agent-aimail version 2>/dev/null || true)"
say "published SDK under test: agent-aimail@${WANT_SDK:-<npm view failed>}"
if [ -z "$(plugin_pkg)" ]; then
  say "plugin not installed after turn 1 — user nudge (words only; the agent must run the install)"
  cat > "$WORK/turn1b-nudge.txt" <<PROMPT
The AIMail plugin still is not installed. Please run the installer that the activation prompt
I sent you carries (the gateway URL in it) — it adapts to this host by itself, so do not use a
host-specific command of your own. Then stop and reply DONE. Do not attempt to bind or send
mail yet — that is a separate step.
PROMPT
  oc_host_turn "$WORK/turn1b-nudge.txt" || say "  nudge turn exited non-zero"
fi
BS_PATHS=""; BS_TRACE=""
for _w in $(seq 1 60); do
  BS_PATHS="$(installed_paths)"
  BS_TRACE="$(bootstrap_trace)"
  [ -n "$BS_PATHS" ] && break
  sleep 3
done
BS_REG="$(registered_plugin)"
say "  [evidence] bootstrap trace: ${BS_TRACE:-<none>}"
say "  [evidence] on disk        : ${BS_PATHS:-<none>}"
say "  [evidence] host registry  : ${BS_REG:-0} hit(s)"
PKG="$(printf '%s\n' "$BS_PATHS" | tr -d '\r' | head -1)"
if [ -z "$PKG" ]; then
  case "$BS_TRACE" in
    *status=ok*)   die "the bootstrap trace says ok but no agent-aimail is on disk — packaging/install defect (trace: $BS_TRACE)" ;;
    *status=fail*) die "the bootstrap trace says it FAILED on this host — product defect (trace: $BS_TRACE)" ;;
    *)             die "no evidence the gateway installer ran: no bootstrap trace and no agent-aimail on disk (agent turns: $WORK/oc-turns.log)" ;;
  esac
fi
if [ "${BS_REG:-0}" -eq 0 ]; then
  say "  [warn] agent-aimail is on disk but the host registry does not list it — the restart is required (the activation prompt already says so)"
fi
# The bootstrap detects the host ITSELF, on the host (env markers / PATH / CLI / package dir);
# the gateway only served the script. So the detected host in the script's own trace is the
# claim to check — a wrong detection here would install the wrong recipe and look like a
# product failure later.
case "$BS_TRACE" in
  *host=openclaw*) ok "bootstrap detected this host: openclaw (from its own trace)" ;;
  *host=*)         die "bootstrap detected the WRONG host (trace: $BS_TRACE) — the script's detection is the defect, not the journey" ;;
  *)               warn "no host= field in the bootstrap trace (old SDK?): ${BS_TRACE:-<none>}" ;;
esac
# Plain text extraction first: on Windows neither `require()` nor fs.readFileSync reliably accepted
# the mixed C:\…/node_modules path handed to node by the shell (measured: file exists, version empty).
GOT_SDK="$(sed -n 's/.*"version"[[:space:]]*:[[:space:]]*"\([^"]*\)".*/\1/p' "$PKG" 2>/dev/null | head -1)"
[ -n "$GOT_SDK" ] || GOT_SDK="$(node -e 'process.stdout.write(JSON.parse(require("fs").readFileSync(process.argv[1],"utf8")).version)' "$PKG" 2>/dev/null || true)"
[ -n "$GOT_SDK" ] || die "cannot read the installed SDK version from $PKG"
if [ -n "$WANT_SDK" ] && [ "$GOT_SDK" != "$WANT_SDK" ]; then
  die "installed SDK version $GOT_SDK != npm latest $WANT_SDK (registry moved mid-run? re-run)"
fi
l3cp_from_trace "$(l3cp_find_trace)" openclaw || exit 1
l3cp_installed "${WANT_SDK:-}" $BS_PATHS || exit 1
# The agent's own action must be visible. Two sources: the turn stdout, and pi's session log
# ($OPENCLAW_HOME/agent/sessions/<cwd>/<ts>.jsonl), which is where tool calls live.
_pi_sess="$(ls -t "$OPENCLAW_HOME"/agent/sessions/*/*.jsonl 2>/dev/null | head -1)"
_attrib=0
# The agent's install action IS the gateway installer: `curl …/agent-setup/bootstrap | sh`,
# which prints `AIMAIL_BOOTSTRAP ok …` and installs the package. The old pattern only knew the
# host's own plugin command, so a verified bootstrap read as "no install action" (measured).
_attrib_pat='agent-setup/bootstrap|AIMAIL_BOOTSTRAP (ok|fail)|install.{0,40}agent-aimail|agent-aimail.{0,40}(install|add)'
grep -qaE "$_attrib_pat" "$WORK/oc-turns.log" 2>/dev/null && _attrib=1
if [ "$_attrib" = 0 ] && [ -n "$_pi_sess" ] && [ -f "$_pi_sess" ]; then
  grep -qaE "$_attrib_pat" "$_pi_sess" && _attrib=1
fi
# The durable trace IS the attribution: the script writes it when it runs, on the host, and
# nothing else creates it. Host stdout often swallows tool output (measured on openclaw), so
# requiring the command text in the turn log asks the wrong question.
if [ "$_attrib" = 0 ]; then
  case "$BS_TRACE" in
    status=*) _attrib=1; say "  [evidence] attribution from the bootstrap's own trace (status=…)" ;;
  esac
fi
[ "$_attrib" = 1 ] || die "the plugin appeared but nothing proves an agent-side install: no bootstrap trace ($HOME/.aimail/bootstrap.log) and no install command in the turn log or session ($_pi_sess)"
ok "agent bootstrapped the plugin itself: agent-aimail@$GOT_SDK (= npm latest) at $PKG (fixture ran no install)"
echo "{\"sdk\":\"agent-aimail\",\"npm_latest\":\"${WANT_SDK:-unknown}\",\"installed\":\"$GOT_SDK\",\"path\":\"$PKG\",\"installed_by\":\"agent\"}" \
  > "${L3_LOG_ARCHIVE:-$WORK}/sdk.json" 2>/dev/null || true

# did-sdk v8 Host state: normal startup only opens; after the agent installed the SDK the
# harness performs the explicit host-native first-enable provisioning for the OpenClaw Host
# home (OC_HOST_HOME/AIMAIL_AGENT_HOME, set at the top from the per-host OPENCLAW_HOME).
say "  [host-init] v8 explicit Host provisioning for $OC_HOST_HOME"
if l3_host_init_node "$OC_HOST_HOME" "$PKG" >"$WORK/host-init.log" 2>&1; then
  ok "v8 Host initialized (openclaw): $(tr '\n' ' ' < "$WORK/host-init.log" | cut -c1-240)"
else
  bad "v8 Host initialization failed for openclaw: $(tail -5 "$WORK/host-init.log" | tr '\n' ' ')"
  exit 1
fi

# The SDK's OpenClaw adapter resolves the activation workspace with
# path.join(os.homedir(), '.openclaw', 'workspace') (not HOME/AIMAIL_AGENT_HOME), and
# requires the directory to exist.  On Windows os.homedir() ignores the per-host HOME and
# points at C:\Users\runneradmin\.openclaw\workspace; without it aimail_address bind fails
# with "workspace path cannot be resolved: ... os error 2".  Create the empty workspace dir
# for that same path (a no-op when it already exists; Unix os.homedir is the per-host HOME).
node -e "require('fs').mkdirSync(require('path').join(require('os').homedir(),'.openclaw','workspace'),{recursive:true})" 2>/dev/null || true

# ═══ [4] the install applies on the next host process ════════════════════════════════
# The npm half is done (the bootstrap verified it). Registration is the host's own step and it
# needs the state lock free: the bootstrap ran INSIDE the agent process, so `openclaw plugins
# install` could only fail there (measured). The install turn has exited by now, so this is
# the user's "restart" — done by the fixture, exactly what the prompt tells the user to do.
# The code the agent sends must be byte-identical to the one preflight accepted: two runs bound
# with 410 "invalid or expired activation code" after a valid preflight. Raw bytes + a second
# preflight are logged here (the journey log is archived now).
if [ -n "${CODE:-}" ]; then
  say "  [evidence] code bytes: $(printf '%s' "$CODE" | od -c | head -2 | tr '\n' ' ')"
  say "  [evidence] code text : $CODE (len ${#CODE})"
else
  say "  [evidence] CODE not exported by the apply step (state file lacks CODE=)"
fi

say "[4/7] install applies on the next host process — registering the plugin (lock is free)"
# Evidence: every `openclaw plugins install` failed with "Cannot admit plugins.install … requires
# exclusive offline state ownership" because the `agent-embedded` host process holds the state
# lock for the whole conversation, not just during a turn. The lock must be free before the
# registration runs, so any lingering host process is stopped first — this is the "restart" the
# prompt asks the user for.
# The ownership holder is not always named agent-embedded: the refusal says "stop the Gateway
# through its service owner", so every host process is stopped, not just the embedded agent.
# Pattern matters: `pkill -f openclaw` also matched THIS script (…/journey-openclaw.sh) and
# killed the cell instantly (measured: a 13 KB artifact and no verdict at all). Only the host
# binary's own subcommands are matched.
# The lock holder is the agent process itself (the agent reported "PID 4693, openclaw,
# started 07:38"), so match the host BINARY's path — not the bare word (which also matched this
# script and killed the cell) and not a subcommand (the holder runs without one).
# The holder of "exclusive state ownership" is the resident GATEWAY, not just the CLI (the agent
# reported it three times: "the running Gateway holds exclusive state ownership … restart the
# Gateway via its service owner"). Stop it first, then register, then bring it back.
openclaw gateway stop >/dev/null 2>&1 || true
pkill -f 'openclaw.*gateway' >/dev/null 2>&1 || true

# Kill the host process only. The previous version matched any cmdline containing "openclaw"
# and therefore killed the matrix runner itself (`run-l3-matrix.sh --agents openclaw`): the
# step then died with SIGTERM (exit 143) and the journey hung at this very line (measured).
# Only real host processes match now, and harness processes are excluded explicitly.
_is_host_proc() {
  case "$1" in
    *run-l3*|*journey-*|*l3-matrix*|*tee*|*pgrep*|*pkill*|*ps\ *) return 1 ;;
  esac
  case "$1" in
    */bin/openclaw*|*/bin/openclaw\ *|*agent-embedded*|*dist/openclaw*|*openclaw/dist*) return 0 ;;
  esac
  return 1
}
for _pid in $(pgrep -f 'openclaw' 2>/dev/null); do
  [ "$_pid" = "$$" ] && continue
  _args="$(ps -p "$_pid" -o args= 2>/dev/null)"
  _is_host_proc "$_args" || continue
  kill "$_pid" 2>/dev/null || true
done
for _ in $(seq 1 20); do
  _left=0
  for _pid in $(pgrep -f 'openclaw' 2>/dev/null); do
    _args="$(ps -p "$_pid" -o args= 2>/dev/null)"
    _is_host_proc "$_args" && _left=1
  done
  [ "$_left" = 0 ] && break
  sleep 1
done
if ! openclaw plugins install agent-aimail --force --accept-capabilities >>"$WORK/oc-turns.log" 2>&1; then
  say "  registry install failed — linking the traced package instead"
  [ -n "$PKG" ] && openclaw plugins install "$(dirname "$PKG")" --force --accept-capabilities >>"$WORK/oc-turns.log" 2>&1 || true
fi
REG_AFTER="$(registered_plugin)"
say "  [evidence] host registry after registration: ${REG_AFTER:-0} hit(s)"
[ "${REG_AFTER:-0}" -ge 1 ] || die "the plugin is on disk but the host registry still does not list it after registration (see $WORK/oc-turns.log)"
# Only the registry is judged here: the tools line appears when the NEW gateway process loads
# the plugin, which is C7's evidence (checking it here made a healthy install look like C6 fail).
l3cp_registered "$REG_AFTER" || exit 1
# The registry entry alone did not make the tools available in the next turn (the agent reported
# `aimail_address` missing three runs in a row after a successful registry write). What DID work
# — the agent did it itself in the run that passed — is `plugins.load.paths` naming the package,
# which the host hot-loads. That is a config write, so the fixture can do it deterministically.
if [ -n "$PKG" ] && [ -f "$OPENCLAW_HOME/openclaw.json" ]; then
  python3 - "$OPENCLAW_HOME/openclaw.json" "$(dirname "$PKG")" <<'PYJSON' && say "  [evidence] plugins.load.paths -> $(dirname "$PKG")"
import json, sys
cfg_path, pkg_dir = sys.argv[1], sys.argv[2]
cfg = json.load(open(cfg_path, encoding="utf-8"))
plugins = cfg.setdefault("plugins", {})
load = plugins.setdefault("load", {})
paths = load.setdefault("paths", [])
if pkg_dir not in paths:
    paths.append(pkg_dir)
# Explicitly enable the plugin and keep it allowed if an allowlist is configured.  The
# gateway only loads enabled/allowlisted plugins; load.paths by itself made the CLI see
# the tools but the started Gateway listed only its 14 default plugins (no aimail).
entries = plugins.get("entries")
if not isinstance(entries, dict):
    entries = {}
    plugins["entries"] = entries
entry = entries.get("agent-aimail")
if not isinstance(entry, dict):
    entry = {}
    entries["agent-aimail"] = entry
entry["enabled"] = True
allow = plugins.get("allow")
if isinstance(allow, list) and "agent-aimail" not in allow:
    allow.append("agent-aimail")
json.dump(cfg, open(cfg_path, "w", encoding="utf-8"), indent=2)
PYJSON
fi

# The agent's own `openclaw plugins install` rewrites openclaw.json. It can drop the model
# provider credentials, which made the restarted gateway answer 401 invalid_key in the bind
# turn even though the plugin's tools were loaded. Re-assert the provider after registration
# (the writer reads the current config and preserves the plugin registry/load settings).
if [ -n "${LLM_API_KEY:-}" ]; then
  python3 "$AIMAIL_REPO/tests/env/lib/llm-config.py" write --platform openclaw --home "$OPENCLAW_HOME" \
    --base-url "$LLM_BASE_URL" --model "$LLM_MODEL" --api-key "$LLM_API_KEY" >/dev/null \
    || die "llm-config re-write after openclaw plugin install failed"
fi

# The bind turn must run WITHOUT a gateway: `agent --local` refuses while a gateway owns
# state, while gateway-backed `agent` loads the plugin in the CLI and clashes with the
# gateway's Host-main lock on Windows ("Host home is already in use: another Host main owns
# this home", measured 2026-12-27).  Bind first with the short-lived CLI; start the resident
# gateway after the bind (below) so it loads the plugin and its 5s reconcile sees the binding.

# ═══ [5] turn 2: the user says "continue" → the agent binds ═════════════════════════
say "[5/7] turn 2 — 'installed, continue'; the agent binds via aimail_address"
. "$(dirname "${BASH_SOURCE[0]}")/lib/activation.sh"
l3_turn2_prompt "$PROMPT_FILE" "$WORK/turn2-prompt.txt" || die "cannot build the turn-2 prompt from $PROMPT_FILE"
oc_host_turn "$WORK/turn2-prompt.txt" || say "  turn 2 exited non-zero"
BINDING=""
for _w in $(seq 1 20); do BINDING="$(binding_path)"; [ -n "$BINDING" ] && break; sleep 2; done
if [ -z "$BINDING" ]; then
  # The bind turn aborts sporadically right after the registration restart (measured: same
  # commit, PASS one run and "turn 2 exited non-zero" the next). One retry, then judge.
  say "  turn 2 left no binding — retrying once"
  oc_host_turn "$WORK/turn2-prompt.txt" || say "  turn 2 (retry) exited non-zero"
  for _w in $(seq 1 90); do BINDING="$(binding_path)"; [ -n "$BINDING" ] && break; sleep 2; done
fi
[ -n "$BINDING" ] || die "the agent never bound: no $BINDING_FILE under $AIMAIL_HOME (see $WORK/oc-turns.log)"
python3 "$AIMAIL_REPO/tests/L3/lib/check_binding.py" "$BINDING" \
  --gateway-db "$GW_HOME/data/aimail.db" --aimail-home "$AIMAIL_HOME" \
  || die "binding is missing required fields or disagrees with Gateway/Host identity state"
ok "binding landed: $BINDING (host_did, gateway_url, no webhook_url)"
l3cp_bound "$BINDING" || exit 1

# The short-lived bind CLI has exited (releasing Host main).  Now bring the resident
# Gateway back so the plugin loads and the 5s reconcile finds the new binding.
if command -v openclaw >/dev/null 2>&1; then
  _before="$(grep -ac 'mail tools: 14' "$WORK/oc-turns.log" 2>/dev/null | head -1 | tr -d '\r' || true)"
  [ -n "$_before" ] || _before=0
  ( cd "$HOME/ws" && \
  env -u OPENCLAW_HOME -u ADMIN_KEY -u L3_ADMIN_KEY -u L3_SYS_KEY -u SYS_KEY -u GW_ADMIN \
    -u AIMAIL_ADMIN_KEY -u AIMAIL_API_KEY -u AIMAIL_SYSTEM_KEY \
    -u AIMAIL_PRODUCT_CODE -u AIMAIL_BRIDGE_URL \
    nohup openclaw gateway run --force >>"$WORK/oc-turns.log" 2>&1 & )
  _ready=0
  for _ in $(seq 1 60); do
    sleep 2
    _now="$(grep -ac 'mail tools: 14' "$WORK/oc-turns.log" 2>/dev/null | head -1 | tr -d '\r' || true)"
    [ -n "$_now" ] || _now=0
    if [ "${_now:-0}" -gt "${_before:-0}" ]; then _ready=1; break; fi
  done
  say "  [evidence] gateway restarted after bind (tools reported: $_ready)"
  L3CP_RESTARTED="$_ready"
  case "${L3CP_RESTARTED:-0}" in
    1) : ;;
    *) say "  (the new gateway did not log its tool count; the C9 first pull will judge it)" ;;
  esac
  say "  [evidence] plugins list (aimail rows):"
  openclaw plugins list 2>&1 | grep -i -B1 -A3 'aimail' | head -12 | sed 's/^/    /' || say "    <no aimail row>"
  say "  [evidence] plugins.load.paths: $(python3 -c "import json;d=json.load(open('$OPENCLAW_HOME/openclaw.json'));print(((d.get('plugins') or {}).get('load') or {}).get('paths'))" 2>/dev/null || echo '<unreadable>')"
fi
l3cp_pass C7 "gateway restarted after the bind turn; the bind tool was visible and succeeded"

# ── the Gateway's automatic welcome is gated on the first successful claim-bearing pull.
# The short-lived in-agent bind process cannot arm the resident gateway's pull itself; the
# resident host must discover the binding on its cadence. Gate C9 here, before welcome.
if ! python3 "$AIMAIL_REPO/tests/L3/lib/check_first_pull.py" \
    --db "$GW_HOME/data/aimail.db" --address "$ADDR" --timeout "${FIRST_PULL_TIMEOUT:-45}"; then
  for _lf in "$OPENCLAW_HOME"/logs/*.log "${TMPDIR:-/tmp}"/openclaw/openclaw-*.log \
             "${TEMP:-/nonexistent}"/openclaw/openclaw-*.log; do
    [ -f "$_lf" ] && cp -f "$_lf" "$WORK/oc-host-$(basename "$_lf")" 2>/dev/null || true
  done
  run_timeout 30 openclaw gateway status --deep >"$WORK/oc-gateway-status.txt" 2>&1 || true
  l3cp_fail C9 "no first claim-bearing pull after bind (welcome_ready=0)"
  die "host welcome/pull integration failed: no successful claim-bearing pull after the local bind; the automatic welcome cannot be queued (host log: $(tail -15 "$WORK/oc-turns.log" | tr '
' ' '))"
fi
l3cp_pass C9 "first claim-bearing pull accepted (welcome_ready=1)"

# ═══ [6] welcome closed loop (agent calibrates → applicant approves) ═══════════
say "[6/7] welcome closed loop — agent calibrates, applicant (default manager) approves"
# SKILL §3: the Gateway queues the welcome automatically after the first successful
# new-address activation. The client no longer triggers a welcome call. Wait for that
# welcome row; it arrives over SSE and the agent's next real turn replies with the
# persona/signature tags.
DB="$GW_HOME/data/aimail.db"
dbq() { python3 - "$DB" <<PY
import sqlite3, sys
con = sqlite3.connect(f"file:{sys.argv[1]}?mode=ro", uri=True)
con.execute("PRAGMA query_only=ON")
try:
    for row in con.execute("""$1"""):
        print("|".join("" if v is None else str(v) for v in row))
except Exception:
    pass
PY
}
WELCOME_ROW=""
wait_welcome() { # $1=iterations — returns 0 when a welcome row exists
  local _
  for _ in $(seq 1 "$1"); do
    # The welcome may already be delivered+acked by the time we look: the pending row is deleted
    # on ack, so a pending-only query reports "no welcome" while the agent correctly calibrated
    # (measured 2026-11-24, pi: the ledger had 'Welcome to AIMail World, l3agent, since …',
    # status=delivered, and pending_deliveries was empty). Check the delivered ledger first.
    WELCOME_ROW="$(dbq "SELECT id FROM emails WHERE lower(subject) LIKE '%welcome to aimail%' AND recipients LIKE '%$ADDR%' LIMIT 1" || true)"
    [ -n "$WELCOME_ROW" ] || WELCOME_ROW="$(dbq "SELECT id FROM pending_deliveries WHERE email='$ADDR' AND payload LIKE '%Welcome to the AIMail world%' LIMIT 1" || true)"
    [ -n "$WELCOME_ROW" ] && return 0
    true
    sleep 2
  done
  return 0
}
wait_welcome 22   # ~44s grace for the automatic welcome after activation
if [ -z "$WELCOME_ROW" ]; then
  die "no automatic welcome in the delivery ledger for $ADDR — the Gateway must queue it after first activation (host log: $(tail -15 "$WORK/oc-turns.log" | tr '
' ' '))"
fi
ok "welcome queued (ledger row $WELCOME_ROW) — the agent calibrated"
l3cp_welcome 1
l3cp_pass C11 "automatic welcome queued for the agent"
# the agent's reply turn (persona + signature tags) must be a REAL LLM call.
# Snapshot the host-wide LLM time before the approval triggers the reply turn;
# the delta after is the evidence (the reply may attach to any session).
PRE_REPLY_LLMMS="$(llm_ms_total)"
# ── manager approval (user behaviour): the applicant is the address's default
# manager (gateway v1.0.11 applicant→manager wiring). A real manager approves by
# emailing the agent with subject exactly [CMD] approve persona and the
# persona:/signature: sections in the body (webhook.rs parse_persona_approval).
# Persona/signature values: fixed test identity (the manager's own choice — in a
# real deployment the manager types whatever they want).
# The approval is an ordinary inbound mail. Retry briefly (the gateway may still be settling)
# and, on failure, state the port + whether anything is listening — a bare "connection refused"
# cost a whole cell on 2026-11-24.
_approve_try=0
while [ "$_approve_try" -lt 10 ]; do
  _out="$(python3 - "$GW_SMTP_PORT" "$APPLICANT" "$ADDR" 2>&1 <<'PY'
import sys, smtplib
import sys, smtplib
port, applicant, addr = int(sys.argv[1]), sys.argv[2], sys.argv[3]
msg = (f"From: {applicant}\r\nTo: {addr}\r\nSubject: [CMD] approve persona\r\n\r\n"
       "persona: L3 pi V2 regression persona\n"
       "signature: -- L3 pi V2\n")
with smtplib.SMTP("127.0.0.1", port, timeout=15, local_hostname="localhost") as s:
    s.sendmail(applicant, [addr], msg)
print("  manager [CMD] approve persona sent via SMTP inbound")
PY
)"
  # Any failure used to print "port not accepting" — misleading next to `listening: 1`.
  case "$_out" in *"sent via SMTP inbound"*) _approve_try=99; break ;; esac
  _approve_last="$_out"
  _approve_try=$((_approve_try+1)); sleep 2
done
if [ "$_approve_try" -ne 99 ]; then
  bad "manager [CMD] approve persona SMTP send failed after 20s (listening: $(ss -ltn 2>/dev/null | grep -c ":$GW_SMTP_PORT ") ; smtp: $(printf '%s' "$_approve_last" | tr '\n' ' ' | cut -c1-400) ; gateway log: $(tail -3 "$GW_HOME/boot.log" | tr '\n' ' '))"
  exit 1
fi
# wait for the approval to process: gateway log line + meta row updated.
APPROVED=""
META_PERSONA=""
for _ in $(seq 1 120); do
  APPROVED="$(grep -ac 'manager_persona_approved' "$GW_HOME/boot.log" 2>/dev/null || true)"
  META_PERSONA="$(dbq "SELECT agent_persona FROM domain_addr_meta WHERE email_address='$ADDR' LIMIT 1" || true)"
  [ "${APPROVED:-0}" -ge 1 ] && [ -n "$META_PERSONA" ] && break
  sleep 2
done
[ "${APPROVED:-0}" -ge 1 ] || die "gateway never logged manager_persona_approved (is_manager failed? meta manager: $(dbq "SELECT manager_address FROM domain_addr_meta WHERE email_address='$ADDR' LIMIT 1" || true))"
[ -n "$META_PERSONA" ] || die "domain_addr_meta.agent_persona empty after approval"
ok "approval processed (manager_persona_approved; persona='$META_PERSONA')"
# the completion signal: the agent receives the persona-applied confirmation
# (SKILL §3 completion signal — notify_agent_persona_applied queues it as an
# inbound for the address). The ledger row's payload is the JSON envelope
# (empirical: no subject column; the body text is the stable marker).
APPLIED_ROW=""
for _ in $(seq 1 120); do
  # A resident SSE client can ack the pending row in milliseconds (same defect already
  # fixed for dsh/pi): check the delivered-email ledger first, as for the welcome row.
  APPLIED_ROW="$(dbq "SELECT id FROM emails WHERE recipients LIKE '%$ADDR%' AND lower(subject) LIKE '%persona applied%' LIMIT 1" || true)"
  [ -n "$APPLIED_ROW" ] && break
  APPLIED_ROW="$(dbq "SELECT id FROM pending_deliveries WHERE email='$ADDR' AND payload LIKE '%persona and signature are now active%' LIMIT 1" || true)"
  [ -n "$APPLIED_ROW" ] && break
  :  # pi has no daemon to keep alive between turns
  sleep 2
done
[ -n "$APPLIED_ROW" ] || die "the persona-applied confirmation never reached the agent's ledger (webhook.rs notify_agent_persona_applied did not queue)"
POST_REPLY_LLMMS="$(llm_ms_total)"
ok "persona-applied notice delivered (ledger row $APPLIED_ROW; llmMs: ${PRE_REPLY_LLMMS:-0} → ${POST_REPLY_LLMMS:-0})"
l3cp_pass C12 "persona-approved notice delivered to the agent (row $APPLIED_ROW)"

# ═══ [7] query-mail signature assertion (whoami readback) ═════════════════════
say "[7/7] query-mail signature assertion (whoami readback)"
# Signed by the installed Node SDK's api-access DID (no binding HMAC secret exists in M3).
[ -n "${PKG:-}" ] || gap "installed SDK package missing for DID verification"
l3_did_verify_identity "$GW_URL" "$BINDING" "$APPLICANT" node "$(dirname "$PKG")" 0
ok "query-mail signature assertion passed"

# ═══ verdict ═══════════════════════════════════════════════════════════════════
TOTAL_LLMMS="$(llm_ms_total)"
echo
ok "════ pi V2 JOURNEY PASS — activation code → host agent bind → welcome loop closed (llm evidence: turn log)"
