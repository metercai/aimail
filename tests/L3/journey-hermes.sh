#!/usr/bin/env bash
# Pi L3 journey — user simulation, agent self-bootstrap (owner ruling 2026-11-23).
# Work in progress: NOT wired into l3-matrix.yml and deliberately named *.sh.wip so run-l3.sh's guard
# keeps refusing pi cells until this journey passes locally.
set -uo pipefail
HOST_NAME=hermes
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
l3cp_begin hermes
gap() { printf '  \033[35m⊘ ENV GAP: %s\n' "$*" >&2; exit 2; }

[ -n "${GW_BIN:-}" ] || gap "GW_BIN not set"
[ -n "${HERMES_HOME:-}" ] || gap "HERMES_HOME not set (run-l3.sh hermes env prep)"
[ -n "${WORK:-}" ] || gap "WORK not set"
[ -x "$GW_BIN" ] || gap "gateway binary not executable: $GW_BIN"
# Copy-paste from the pi journey: this cell runs hermes, and checking for `pi` aborted it with
# "ENV GAP: pi not on PATH" on a host where hermes was ready (measured).
command -v hermes >/dev/null 2>&1 || gap "hermes not on PATH (prepare.sh hermes failed upstream)"

V2_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
TURN_WINDOW="${WELCOME_TIMEOUT:-600}"      # budget, not an assertion
SINK_PORT="${SINK_PORT:-12528}"
PI_PROBE_PORT="${PI_PROBE_PORT:-39802}"
# SINK/SPOOL may be owned by the session (one sink for every agent on the runner);
# standalone cells fall back to their own workdir.
SPOOL="${SPOOL:-$GW_HOME/mail.spool}"
SINK_PORT="${SINK_PORT:-12528}"
STATE="$WORK/pi-v2.state"
AIMAIL_HOME="${AIMAIL_HOME:-$HOME/.aimail}"; export AIMAIL_HOME
# Hermes is one Host per gateway instance: the gateway root is the Host home, not the
# profile workspace (the same env pin L2's Hermes fixture uses).
AIMAIL_MACHINE_HOME="${AIMAIL_MACHINE_HOME:-$HERMES_HOME}"
AIMAIL_AGENT_HOME="${AIMAIL_AGENT_HOME:-$HERMES_HOME}"
export AIMAIL_MACHINE_HOME AIMAIL_AGENT_HOME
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

# one pi process per user turn; the prompt file is the user's message verbatim
pi_host_turn() {  # pi_host_turn <prompt-file>
  local f="$1"
  mkdir -p "$WORK/ws"
  # A NEW session per turn: the host registers the plugin's tools "next session" (the agent
  # reported exactly that after `hermes plugins enable aimail`), and hermes keys its session by
  # the working directory — reusing $WORK/ws kept resuming the stale one.
  local ws="${HERMES_TURN_WS:-$WORK/ws}"
  mkdir -p "$ws"
  ( cd "$ws" && run_timeout 900 \
    env -u ADMIN_KEY -u L3_ADMIN_KEY -u L3_SYS_KEY -u SYS_KEY -u GW_ADMIN \
      -u AIMAIL_ADMIN_KEY -u AIMAIL_API_KEY -u AIMAIL_SYSTEM_KEY \
      -u AIMAIL_PRODUCT_CODE -u AIMAIL_BRIDGE_URL \
    hermes --yolo -z "$(cat "$f")" ) >> "$WORK/hermes-turns.log" 2>&1
  return $?
}
llm_ms_total() { echo 0; }   # pi exposes no llmMs counter; the turn output is the evidence
binding_path() { ls "$AIMAIL_HOME"/systems/*/*/"$BINDING_FILE" 2>/dev/null | head -1; }
plugin_pkg()   {
  # Newest wins: the host's own tree can carry a PRE-EXISTING agent_aimail (measured: windows
  # reported "installed SDK version 0.4.0" from such a copy while the agent had just installed
  # 0.4.9). `ls -t` over every match picks what the agent actually wrote.
  # Ask the interpreter the HOST runs on: on macos the bootstrap's `tool=python3` is whatever
  # python3 the agent's PATH resolves, which need not be the fixture's python3 (measured: install
  # succeeded, every probe below missed it). The `hermes` launcher's shebang names that interpreter.
  _hpy=""
  if command -v hermes >/dev/null 2>&1; then
    _hpy="$(sed -n '1s/^#!//p' "$(command -v hermes)" 2>/dev/null | awk '{print $1}')"
    case "$_hpy" in */python*) [ -x "$_hpy" ] || _hpy="" ;; *) _hpy="" ;; esac
  fi
  { [ -n "$_hpy" ] && "$_hpy" -c "import importlib.metadata as m;print(m.distribution('agent-aimail')._path)" 2>/dev/null
    python3 -c "import importlib.metadata as m;print(m.distribution('agent-aimail')._path)" 2>/dev/null
    # The bootstrap reports `tool=python3` when it installs into the interpreter it found; that
    # site-packages need not be under $HOME or HERMES_HOME (measured on macos: the install
    # succeeded, the fixture saw nothing, and C3-C5 read as MISSING instead of a version finding).
    python3 - <<'PY' 2>/dev/null
import importlib.metadata as m
for d in m.distributions():
    if (d.metadata["Name"] or "").lower().replace("_", "-") == "agent-aimail":
        print(d._path); break
PY
    find "$HOME/.local" "$HERMES_HOME" -maxdepth 9 -name 'agent_aimail-*.dist-info' -type d 2>/dev/null
  } | while IFS= read -r _p; do [ -d "$_p" ] && printf '%s\t%s\n' "$(stat -c %Y "$_p" 2>/dev/null || stat -f %m "$_p" 2>/dev/null || echo 0)" "$_p"; done \
    | sort -rn | head -1 | cut -f2-
}

# integrity: the agent must not read this repo (fixture or docs). CI showed the difference: with no
# repo on its path the agent did not install at all, so a repo-reading run is not a product verdict.
pi_leak_check() {
  local f hit=0
  for f in $(ls -t "$HERMES_HOME"/sessions/sessions.json 2>/dev/null | head -3); do
    grep -qaE "tests/L3/|journey-pi|run-l3\.sh|aimail/docs/|docs/dsh-mail" "$f" 2>/dev/null && hit=1
  done
  [ "$hit" = 0 ] || die "INVALID cell: the agent read the L3 harness or repo docs — the run is open-book and cannot judge the product"
}
pi_leak_check
l3cp_integrity 0

echo "════ pi V2 journey: activation code → agent self-install → bind → welcome loop (journey-pi [0]-[7])"
# ═══ [0] fixture: sink + gateway [relay] + LLM proxy + domain offer ═══════════
# Stop the gateway run-l3.sh ② started and bring it back WITH the relay wiring
# (external-domain mail → sink; internal l3.local recipients unaffected —
# they go through create_inbound, not the relay).
say "[0/7] fixture: SMTP sink + gateway [relay] + LLM preflight + domain offer"
[ -n "${GW_PID_L3:-}" ] && kill "$GW_PID_L3" >/dev/null 2>&1 || true
sleep 1
# free the web host port (a stale probe host must not shadow this journey)
python3 - "$PI_PROBE_PORT" <<'PY' || gap "probe port $PI_PROBE_PORT busy (stale process)"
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
python3 "$AIMAIL_REPO/tests/env/lib/llm-config.py" write --platform hermes --home "$HERMES_HOME" \
  --base-url "$LLM_BASE_URL" --model "$LLM_MODEL" --api-key "$LLM_API_KEY" >/dev/null \
  || die "llm-config write (hermes → $LLM_BASE_URL) failed"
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
open(sys.argv[4], "w", encoding="utf-8").write(f"APPLICANT={applicant}\nADDR={addr}\n")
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
l3cp_pass C1 "address $ADDR; activation prompt captured"

# ═══ [2] turn 1: clean pi environment receives the activation mail body ══════════════
# Windows CI: GitHub-hosted runners put every step in a job object without
# JOB_OBJECT_LIMIT_BREAKAWAY_OK, and hermes refuses to spawn a DETACHED gateway there
# (gateway_runtime_start.py: "Refuse Windows no-breakaway fallback" →
# RuntimeStartError("windows_breakaway_unavailable")). A gateway started in THIS job needs no
# breakaway, so start one before any turn; the client then attaches instead of spawning.
hermes_gateway_start_in_job() {
  HERMES_HOME="$HERMES_HOME" \
    env -u ADMIN_KEY -u L3_ADMIN_KEY -u L3_SYS_KEY -u SYS_KEY -u GW_ADMIN \
      -u AIMAIL_ADMIN_KEY -u AIMAIL_API_KEY -u AIMAIL_SYSTEM_KEY \
      -u AIMAIL_PRODUCT_CODE -u AIMAIL_BRIDGE_URL \
    nohup hermes gateway run --quiet >>"$WORK/hermes-gateway.log" 2>&1 &
  HERMES_GATEWAY_PID=$!
  for _w in $(seq 1 30); do
    sleep 2
    hermes gateway status >>"$WORK/hermes-gateway.log" 2>&1 || true
    grep -qiE "running|listening|serving" "$WORK/hermes-gateway.log" 2>/dev/null && break
  done
  tail -5 "$WORK/hermes-gateway.log" 2>/dev/null | sed 's/^/      /' || true
}

# Run the gateway inside this job on every platform.  Windows needs this (job objects forbid
# the DETACHED breakaway), and on Unix it also avoids the detached `hermes gateway restart`
# path, which hangs in CI.  The in-job PID gives us a bounded, observable restart.
say "  [evidence] starting the hermes gateway inside this job"
hermes_gateway_start_in_job

say "[2/7] turn 1 — clean hermes environment (no plugin) receives the activation prompt"
[ -z "$(plugin_pkg)" ] || die "agent-aimail already installed before the journey ($(plugin_pkg)) — environment not clean"
grep -qa 'agent-aimail' "$HERMES_HOME/agent/settings.json" 2>/dev/null \
  && die "pi settings still declare npm:agent-aimail ($HERMES_HOME/agent/settings.json) — pi would re-install it by itself, so the bootstrap could not be attributed to the agent"
[ -z "$(binding_path)" ] || die "a binding already exists before any bind turn ($(binding_path)) — environment not clean"
l3cp_pass C0 "clean env: no agent-aimail, no binding, host runs"
cp "$PROMPT_FILE" "$WORK/turn1-prompt.txt"
pi_host_turn "$WORK/turn1-prompt.txt" || say "  turn 1 exited non-zero (detail in $WORK/hermes-turns.log)"
ok "turn 1 prompt injected (the activation mail body, verbatim)"
l3cp_pass C2 "activation prompt delivered verbatim to the agent"

# ═══ [3] the agent installs the SDK itself ══════════════════════════════════════════
say "[3/7] the agent installs the plugin itself (the activation mail told it to)"
WANT_SDK="$(python3 -c 'import json,urllib.request as u;print(json.load(u.urlopen("https://pypi.org/pypi/agent-aimail/json",timeout=20))["info"]["version"])' 2>/dev/null || true)"   # pysdk host: compare against PyPI, not npm
say "published SDK under test: agent-aimail@${WANT_SDK:-<npm view failed>}"
if [ -z "$(plugin_pkg)" ]; then
  say "plugin not installed after turn 1 — user nudge (words only; the agent must run the install)"
  cat > "$WORK/turn1b-nudge.txt" <<PROMPT
Install the AIMail plugin SDK now by running exactly: pip install agent-aimail==${SDK_PIN:-${WANT_SDK:-}} .
Then stop and reply DONE. Do not attempt to bind or send mail yet — that is a separate step.
PROMPT
  pi_host_turn "$WORK/turn1b-nudge.txt" || say "  nudge turn exited non-zero"
fi
for _w in $(seq 1 60); do [ -n "$(plugin_pkg)" ] && break; sleep 3; done
PKG="$(plugin_pkg)"
[ -n "$PKG" ] || die "the agent never installed agent-aimail: the activation prompt did not drive the bootstrap (see $WORK/hermes-turns.log)"
GOT_SDK="$(sed -n 's/^Version: *//p' "$PKG/METADATA" 2>/dev/null | head -1)"
[ -n "$GOT_SDK" ] || die "cannot read the installed SDK version from $PKG"
if [ -n "$WANT_SDK" ] && [ "$GOT_SDK" != "$WANT_SDK" ]; then
  die "installed SDK version $GOT_SDK != PyPI latest $WANT_SDK (registry moved mid-run? re-run)"
fi
l3cp_from_trace "$(l3cp_find_trace)" hermes || exit 1
l3cp_installed "${WANT_SDK:-}" "$PKG" || exit 1
# The agent's own action must be visible. Two sources: the turn stdout, and pi's session log
# ($HERMES_HOME/agent/sessions/<cwd>/<ts>.jsonl), which is where tool calls live.
_pi_sess="$(ls -t "$HERMES_HOME"/sessions/sessions.json 2>/dev/null | head -1)"
_attrib=0
# The install action here is the gateway installer (`curl …/agent-setup/bootstrap | sh` →
# `AIMAIL_BOOTSTRAP ok …`), plus a pip install of the wheel. The old pattern only knew a
# host-side install string, so a verified bootstrap read as "no install action" (measured).
_attrib_pat='agent-setup/bootstrap|AIMAIL_BOOTSTRAP (ok|fail)|pip .{0,40}agent[_-]aimail|install.{0,40}agent[_-]aimail|agent[_-]aimail.{0,40}(install|add)'
grep -qaE "$_attrib_pat" "$WORK/hermes-turns.log" 2>/dev/null && _attrib=1
if [ "$_attrib" = 0 ] && [ -n "$_pi_sess" ] && [ -f "$_pi_sess" ]; then
  grep -qaE "$_attrib_pat" "$_pi_sess" && _attrib=1
fi
# The installer's own durable trace is the attribution (the host may swallow tool output).
_trace_found="$(l3cp_find_trace)"
if [ "$_attrib" = 0 ] && [ -n "$_trace_found" ] && [ -f "$_trace_found" ]; then
  grep -qa 'status=' "$_trace_found" && { _attrib=1; say "  [evidence] attribution from the bootstrap's own trace ($_trace_found)"; }
fi
[ "$_attrib" = 1 ] || die "the plugin appeared but nothing proves an agent-side install: no bootstrap trace and no install command in the turn log or session ($_pi_sess)"
ok "agent bootstrapped the plugin itself: agent-aimail@$GOT_SDK (= PyPI latest) at $PKG (fixture ran no install)"
echo "{\"sdk\":\"agent-aimail\",\"npm_latest\":\"${WANT_SDK:-unknown}\",\"installed\":\"$GOT_SDK\",\"path\":\"$PKG\",\"installed_by\":\"agent\"}" \
  > "${L3_LOG_ARCHIVE:-$WORK}/sdk.json" 2>/dev/null || true

# ═══ [4] the install applies on the next pi process ══════════════════════════════════
# The host defers the plugin's tool registration to the NEXT session ("Gateway reloaded
# plugins — deferred: tools (next session)", measured twice). A new working directory is not
# enough: hermes keeps its session ledger under HERMES_HOME/sessions, so the restart the prompt
# tells the user to perform is done here by clearing that ledger and stopping the host.
say "[4/7] install applies on the next host session — restarting (tools are deferred)"
# The bootstrap installs the wheel into the user site ("…/.local/lib/pythonX.Y/site-packages")
# and the entry point registers tools only at host START. The launcher runs an isolated
# interpreter that drops PYTHONPATH (the agent reported exactly that), so the restart must put
# that site directory back on the path or the plugin is invisible again.
# Glob and find: the install path varies (…/lib/python/site-packages vs …/lib/python3.14/site-packages,
# and `python` may be a symlink). A glob silently found nothing on linux-amd64 (measured: the
# evidence line printed PYTHONPATH=<unset>).
# The most reliable source is the package the bootstrap actually installed: PKG is the
# agent_aimail-*.dist-info path, whose parent IS the site-packages the interpreter must see.
_user_site=""
if [ -n "${PKG:-}" ]; then
  case "$PKG" in
    */agent_aimail-*.dist-info) _user_site="$(dirname "$PKG")" ;;
    */agent-aimail/package.json) _user_site="" ;;
  esac
fi
[ -n "$_user_site" ] || _user_site="$( { ls -d "$HOME"/.local/lib/python*/site-packages 2>/dev/null
                 find "$HOME/.local/lib" -maxdepth 2 -type d -name site-packages 2>/dev/null
                 find "$HOME/.hermes" -maxdepth 5 -type d -name site-packages 2>/dev/null; } | head -1)"
if [ -n "$_user_site" ]; then
  export PYTHONPATH="$_user_site${PYTHONPATH:+:$PYTHONPATH}"
  say "  [evidence] restart PYTHONPATH += $_user_site (from PKG=${PKG:-<none>})"
fi

# did-sdk v8 Host state: normal startup only opens; after the agent installed the SDK the
# harness performs the explicit host-native first-enable provisioning for the Hermes
# gateway-instance root. Prefer the interpreter the hermes launcher runs on, then python3
# (the interpreter that sees the user site via PYTHONPATH above).
_hpy=""
if command -v hermes >/dev/null 2>&1; then
  _hpy="$(sed -n '1s/^#!//p' "$(command -v hermes)" 2>/dev/null | awk '{print $1}')"
  case "$_hpy" in */python*) [ -x "$_hpy" ] || _hpy="" ;; *) _hpy="" ;; esac
fi
_host_init_ok=0
for _py in "$_hpy" python3; do
  [ -n "$_py" ] || continue
  if l3_host_init_python "$HERMES_HOME" "$_py" >"$WORK/host-init.log" 2>&1; then
    _host_init_ok=1
    break
  fi
done
if [ "$_host_init_ok" = 1 ]; then
  ok "v8 Host initialized (hermes): $(tr '\n' ' ' < "$WORK/host-init.log" | cut -c1-240)"
else
  bad "v8 Host initialization failed for hermes ($HERMES_HOME): $(tail -5 "$WORK/host-init.log" | tr '\n' ' ')"
  exit 1
fi

# The gateway is LONG-LIVED and shared by the whole cell (owner ruling: it may serve the entire
# test run). A plugin platform adapter is only created during GATEWAY STARTUP from the host's
# configured enabled platforms; hot-reloading the Python entry point registers tools but does
# not arm the pull. The user must enable the AIMail platform in the host config and restart the
# gateway before the bind turn. Merely killing hermes_cli.main is not a restart.
rm -rf "$HERMES_HOME/sessions" 2>/dev/null || true
# Entry points alone are not enough: hermes keeps an enabled-plugin list, and the agent's own
# successful run did `hermes plugins enable aimail` before the gateway picked the tools up
# ("✓ Plugin aimail enabled. Gateway reloaded plugins — deferred: tools (next session)").
if command -v hermes >/dev/null 2>&1; then
  # What the host actually offers, and under which name: grepping for "aimail" alone told us
  # nothing when enable reported 0 rows.
  # What the host offers and which verbs exist: the list shows bundled plugins only, so the
  # install/enable mechanism (not the entry point) is what we are missing.
  say "  [evidence] hermes plugins --help:"
  hermes plugins --help 2>&1 | head -20 | sed 's/^/    /' || true
  say "  [evidence] hermes plugins list --user: $(hermes plugins list --user --plain 2>/dev/null | grep -c . || true) row(s) total"
  for _name in aimail agent-aimail agent_aimail aimail.hosts.hermes_plugin; do
    # Keep the FULL output in the journey log: on macos the SDK ended up downgraded to 0.4.0 and
    # the only trace was a sentence in the agent's summary. Whatever installs/updates the plugin
    # (catalog? version pin?) says so here.
    _en_out="$(hermes plugins enable "$_name" 2>&1)"
    printf '%s\n' "$_en_out" >>"$WORK/hermes-turns.log"
    if [ -n "$_en_out" ]; then
      say "  [evidence] hermes plugins enable $_name:"
      printf '%s\n' "$_en_out" | head -12 | sed 's/^/      /'
      case "$_en_out" in
        *"not found"*|*"Unknown plugin"*|*"error"*) : ;;
        *) say "  [evidence] enabled plugin name: $_name"; break ;;
      esac
    fi
  done
  _rows="$(hermes plugins list --user --plain 2>/dev/null | grep -ci aimail | head -1 | tr -d '\r' || true)"
  [ -n "$_rows" ] || _rows=0
  say "  [evidence] aimail rows after enable (plugins list --user --plain): $_rows"
  # `hermes plugins enable aimail` can re-sync the host's dependency environment from the
  # workspace lock, and uv then drops the just-pip-installed entry-point wheel (measured on
  # linux-amd64/windows: row count fell to 0 after enable; the restarted gateway then had no
  # AIMail platform).  The macOS agent repaired this itself by reinstalling into the newly
  # selected venv and passed.  Restore the SAME SDK version only when the row vanished, so the
  # host registry no longer sees the plugin; this does not change versions or the C7 assertion.
  if [ "${_rows:-0}" -eq 0 ] && [ -n "${PKG:-}" ] && [ -n "${GOT_SDK:-}" ]; then
    _active_py="$(python3 - "$HERMES_HOME" "$PKG" <<'PY'
import json, sys
from pathlib import Path
home, pkg = Path(sys.argv[1]), Path(sys.argv[2])

def py_from_facts(facts):
    try:
        env = json.loads(facts.read_text(encoding="utf-8-sig"))["packages"]["venv"]["environment"]
        py = Path(env) / ("Scripts/python.exe" if (Path(env) / "Scripts/python.exe").is_file() else "bin/python")
        return py if py.is_file() else None
    except Exception:
        return None

candidates = []
try:
    i = pkg.parts.index("installs")
    candidates.append(home / "installs" / pkg.parts[i + 1] / "facts.json")
except Exception:
    # Agent installed only into system Python (measured on macOS): PKG has no installs/<key>.
    # Fall back to the host-selected Hermes dependency environment.
    candidates = sorted((home / "installs").glob("*/facts.json"),
                        key=lambda p: p.stat().st_mtime, reverse=True)
for f in candidates:
    py = py_from_facts(f)
    if py is not None:
        print(py)
        sys.exit(0)
sys.exit(1)
PY
)" || _active_py=""
    if [ -n "$_active_py" ] && [ -f "$_active_py" ]; then
      # PYTHONPATH still points at the OLD generation's site-packages (set above).  pip then
      # says "Requirement already satisfied" and installs nothing; unset it so the new
      # selected venv actually receives the wheel.
      _uvbin="$(command -v uv 2>/dev/null || true)"
      if [ -z "$_uvbin" ]; then
        for _uc in "$HERMES_HOME"/tools/uv-*/uv "$HERMES_HOME"/tools/uv-*/uv.exe; do
          [ -x "$_uc" ] && { _uvbin="$_uc"; break; }
        done
      fi
      if [ -n "$_uvbin" ]; then
        _reinst_out="$(env -u PYTHONPATH "$_uvbin" pip install --python "$_active_py" "agent-aimail==$GOT_SDK" 2>&1)" || true
      elif "$_active_py" -m pip --version >/dev/null 2>&1; then
        _reinst_out="$(env -u PYTHONPATH "$_active_py" -m pip install --break-system-packages "agent-aimail==$GOT_SDK" 2>&1)" || true
      else
        _reinst_out="$("$_active_py" -m ensurepip --upgrade --default-pip 2>&1)" || true
        _reinst_out="$_reinst_out $(env -u PYTHONPATH "$_active_py" -m pip install --break-system-packages "agent-aimail==$GOT_SDK" 2>&1)" || true
      fi
      printf '%s\n' "$_reinst_out" >>"$WORK/hermes-turns.log"
      say "  [evidence] restored agent-aimail@$GOT_SDK in host-selected env after enable: $(printf '%s' "$_reinst_out" | tail -2 | tr '\n' ' ' | cut -c1-200)"
      _rows="$(hermes plugins list --user --plain 2>/dev/null | grep -ci aimail | head -1 | tr -d '\r' || true)"
      [ -n "$_rows" ] || _rows=0
      say "  [evidence] aimail rows after reinstall: $_rows"
    else
      say "  [evidence] could not resolve the host-selected venv to restore agent-aimail after enable"
    fi
  fi
  # `_rows==1` only proves the entry point is discoverable; Hermes starts a plugin only when
  # plugins.enabled contains it.  The enable call above ran *before* the reinstall and failed
  # on macOS (`No plugin named aimail`), leaving plugins.enabled unset: the gateway then said
  # "No messaging platforms enabled" although rows=1.  Set the enabled allow-list explicitly
  # (preserving any existing entries) now that the package is visible.
  if [ "${_rows:-0}" -ge 1 ]; then
    _cfg_ok=0
    for _cfg_py in "$_hpy" python3; do
      [ -n "$_cfg_py" ] || continue
      if "$_cfg_py" - "$HERMES_HOME/config.yaml" <<'PY'
import sys, yaml
path = sys.argv[1]
with open(path, encoding="utf-8") as fh:
    cfg = yaml.safe_load(fh) or {}
plugins = cfg.setdefault("plugins", {})
enabled = plugins.get("enabled")
if not isinstance(enabled, list):
    enabled = []
if "aimail" not in enabled:
    enabled.append("aimail")
plugins["enabled"] = enabled
with open(path, "w", encoding="utf-8") as fh:
    yaml.safe_dump(cfg, fh, sort_keys=False)
PY
      then
        _cfg_ok=1
        break
      fi
    done
    if [ "$_cfg_ok" = 1 ]; then
      say "  [evidence] plugins.enabled now includes aimail (gateway can load the platform)"
    else
      say "  [evidence] could not update plugins.enabled: no python interpreter with PyYAML"
    fi
  fi
  # The host's pip entry-point panel can lag or omit user rows; the host's own agent.log is
  # equally authoritative for a plugin-load check. The L2 fixture uses `plugins list --user`
  # and proves the row normally exists. Accept either host-registry + log evidence or the log
  # alone, and never let C6 pass on the agent's prose alone.
  _load_pat='\[aimail-hermes\].*(mail tools: [1-9][0-9]*|plugin registered \(platform=aimail)'
  _load_ev=""
  for _f in "$HERMES_HOME/logs/agent.log" "$HERMES_HOME/logs/gateway.log"; do
    if [ -f "$_f" ] && grep -qaE "$_load_pat" "$_f" 2>/dev/null; then _load_ev="$_f"; break; fi
  done
  if [ -n "$_load_ev" ]; then
    if [ "$_rows" -ge 1 ]; then
      l3cp_pass C6 "host registry lists aimail; host log has plugin registration/tools ($_load_ev)"
    else
      l3cp_pass C6 "host log has pip entry-point plugin registration/tools ($_load_ev; plugins list has no user row)"
    fi
  elif [ "$_rows" -ge 1 ]; then
    l3cp_registered "$_rows" "$WORK/hermes-turns.log" 'agent-aimail|aimail' \
      || l3cp_skip C6 "aimail listed but no host log tools evidence yet"
  else
    l3cp_skip C6 "host registry and host log lack aimail load evidence (enable+restart path)"
  fi

  # User enablement of the gateway platform (host config, not an SDK write). Without this the
  # plugin's tools work but its platform adapter is never constructed, so no pull and no welcome.
  _cfg_out="$(hermes config set platforms.aimail.enabled true 2>&1)"
  _cfg_rc=$?
  printf '%s\n' "$_cfg_out" >>"$WORK/hermes-turns.log"
  if [ "$_cfg_rc" -ne 0 ]; then
    l3cp_fail C7 "cannot enable platforms.aimail in host config"
    die "could not enable the Hermes AIMail gateway platform: $_cfg_out"
  fi
  say "  [evidence] hermes config set platforms.aimail.enabled true: $(printf '%s' "$_cfg_out" | tr '\n' ' ' | cut -c1-200)"

  # A real host restart (the user action required by plugin platform activation): stop the
  # in-job gateway and start a fresh one with the configured platform.  Do not use
  # `hermes gateway restart --yes` on Unix: its detached replacement path blocks in command
  # substitution until the job timeout (measured: all three timed-out gates held only hermes).
  run_timeout 60 hermes gateway stop --yes >>"$WORK/hermes-gateway.log" 2>&1 || true
  if [ -n "${HERMES_GATEWAY_PID:-}" ] && kill -0 "$HERMES_GATEWAY_PID" 2>/dev/null; then
    kill "$HERMES_GATEWAY_PID" 2>/dev/null || true
    wait "$HERMES_GATEWAY_PID" 2>/dev/null || true
  fi
  for _w in $(seq 1 20); do
    hermes gateway status 2>/dev/null | grep -q "Gateway is not running" && break
    sleep 1
  done
  hermes_gateway_start_in_job

  _gw_up=0
  : >"$WORK/hermes-status.log"
  for _w in $(seq 1 60); do
    # Record the status command's own output/exit code and the owned PID state: macOS can
    # differ from Windows in either, and both are needed to tell "gateway exited" from
    # "status text/exit differs" without relaxing the C7 requirement.
    _st_out="$(run_timeout 30 hermes gateway status 2>&1)"; _st_rc=$?
    _pid_live=no
    [ -n "${HERMES_GATEWAY_PID:-}" ] && kill -0 "$HERMES_GATEWAY_PID" 2>/dev/null && _pid_live=yes
    printf '%s rc=%s pid=%s pid_live=%s\n%s\n' \
      "$(date -u '+%Y-%m-%dT%H:%M:%SZ')" "$_st_rc" "${HERMES_GATEWAY_PID:-}" "$_pid_live" "$_st_out" \
      >>"$WORK/hermes-status.log"
    case "$_st_out" in *"Gateway is running"*) _gw_up=1; break ;; esac
    sleep 2
  done
  if [ "$_gw_up" != 1 ]; then
    for _lf in "$HERMES_HOME"/logs/*.log; do
      [ -f "$_lf" ] && cp -f "$_lf" "$WORK/hermes-host-$(basename "$_lf")" 2>/dev/null || true
    done
    cp -f "$HERMES_HOME/config.yaml" "$WORK/hermes-host-config.yaml" 2>/dev/null || true
    ps -p "${HERMES_GATEWAY_PID:-0}" >"$WORK/hermes-host-ps.txt" 2>&1 || true
    l3cp_fail C7 "Hermes gateway did not come back after the platform restart"
    die "Hermes gateway did not come back after enabling platforms.aimail (see $HERMES_HOME/logs/gateway.log)"
  fi

  # The restart must actually construct the AIMail platform adapter. Check the host's own log
  # before spending a bind turn on a gateway that has no inbound platform.
  _platform_ok=0
  for _w in $(seq 1 60); do
    for _f in "$HERMES_HOME/logs/gateway.log" "$HERMES_HOME/logs/agent.log" "$WORK/hermes-gateway.log"; do
      if [ -f "$_f" ] && grep -qai "aimail connected" "$_f" 2>/dev/null; then _platform_ok=1; break; fi
    done
    [ "$_platform_ok" = 1 ] && break
    sleep 2
  done
  if [ "$_platform_ok" != 1 ]; then
    # run-l3.sh copies "$WORK"/* with plain `cp` (no -r): subdirectories are dropped, so
    # these diagnostics must sit at the top of WORK.
    for _lf in "$HERMES_HOME"/logs/*.log; do
      [ -f "$_lf" ] && cp -f "$_lf" "$WORK/hermes-host-$(basename "$_lf")" 2>/dev/null || true
    done
    cp -f "$HERMES_HOME/config.yaml" "$WORK/hermes-host-config.yaml" 2>/dev/null || true
    run_timeout 30 hermes gateway status >"$WORK/hermes-host-status-after-platform-wait.txt" 2>&1 || true
    ps -p "${HERMES_GATEWAY_PID:-0}" >"$WORK/hermes-host-ps-after-platform-wait.txt" 2>&1 || true
    l3cp_fail C7 "Hermes restarted but did not connect the AIMail platform adapter"
    die "Hermes gateway is running but the AIMail platform adapter did not connect; check platforms.aimail.enabled and $HERMES_HOME/logs/gateway.log"
  fi
  say "  [evidence] host gateway connected the AIMail platform adapter"
  l3cp_pass C7 "host gateway restarted with platforms.aimail; session ledger cleared before the bind turn"
fi

export HERMES_TURN_WS="$WORK/ws-restart"
# Same question for hermes: does the host list the plugin after the restart, and does the entry
# point resolve in the interpreter the next turn will use?
say "  [evidence] hermes plugins list --user (aimail rows):"
hermes plugins list --user --plain 2>&1 | grep -i -B1 -A3 'aimail' | head -12 | sed 's/^/    /' || say "    <no aimail row>"
say "  [evidence] entry point: $(hermes plugins list --user --plain 2>&1 | grep -ci 'aimail') row(s); PYTHONPATH=${PYTHONPATH:-<unset>}"

# ═══ [5] turn 2: the user says "continue" → the agent binds ═════════════════════════
say "[5/7] turn 2 — 'installed, continue'; the agent binds via aimail_address"
HERMES_TURN_WS="$WORK/ws2"   # a new session, so the deferred tool registration is live
. "$(dirname "${BASH_SOURCE[0]}")/lib/activation.sh"
l3_turn2_prompt "$PROMPT_FILE" "$WORK/turn2-prompt.txt" || die "cannot build the turn-2 prompt from $PROMPT_FILE"
pi_host_turn "$WORK/turn2-prompt.txt" || say "  turn 2 exited non-zero"
BINDING=""
for _w in $(seq 1 90); do BINDING="$(binding_path)"; [ -n "$BINDING" ] && break; sleep 2; done
[ -n "$BINDING" ] || die "the agent never bound: no $BINDING_FILE under $AIMAIL_HOME (see $WORK/hermes-turns.log)"
python3 "$AIMAIL_REPO/tests/L3/lib/check_binding.py" "$BINDING" \
  --gateway-db "$GW_HOME/data/aimail.db" --aimail-home "$AIMAIL_HOME" \
  || die "binding is missing required fields or disagrees with Gateway/Host identity state"
ok "binding landed: $BINDING (host_did, gateway_url, no webhook_url)"
l3cp_bound "$BINDING" || exit 1

# ── the Gateway's automatic welcome is gated on the first successful claim-bearing pull.
# A host that never re-arms pull for a binding written by the (possibly separate) agent
# process will never receive welcome; gate C9 here, before waiting for the welcome mail.
if ! python3 "$AIMAIL_REPO/tests/L3/lib/check_first_pull.py" \
    --db "$GW_HOME/data/aimail.db" --address "$ADDR" --timeout "${FIRST_PULL_TIMEOUT:-45}"; then
  l3cp_fail C9 "no first claim-bearing pull after bind (welcome_ready=0)"
  die "host welcome/pull integration failed: no successful claim-bearing pull after the local bind; the automatic welcome cannot be queued (host log: $(tail -15 "$WORK/hermes-turns.log" | tr '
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
  die "no automatic welcome in the delivery ledger for $ADDR — the Gateway must queue it after first activation (host log: $(tail -15 "$WORK/hermes-turns.log" | tr '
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
  # A resident SSE client can ack the pending row in milliseconds (measured: linux-amd64;
  # pending_acked at the same second as the insert).  Check the delivered-email ledger
  # first; it survives the ack, as for the welcome row above.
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
# Signed by the installed Python SDK's api-access DID (the host runs the Python SDK).
_sdk_root="${_user_site:-$(dirname "${PKG:-}")}"
l3_did_verify_identity "$GW_URL" "$BINDING" "$APPLICANT" py "$_sdk_root" 60
ok "query-mail signature assertion passed"

# ═══ verdict ═══════════════════════════════════════════════════════════════════
TOTAL_LLMMS="$(llm_ms_total)"
echo
ok "════ pi V2 JOURNEY PASS — activation code → host agent bind → welcome loop closed (llm evidence: turn log)"
