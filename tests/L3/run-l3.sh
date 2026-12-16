#!/usr/bin/env bash
# @level L3
# @scenario 1,2,3
# ═══════════════════════════════════════════════════════════════════════
# run-l3.sh — L3 integration closed-loop regression (driven by the matrix in l3-matrix.yml).
#
# Regression content **completely identical**, does not vary with OS/agent (D3 ruling):
#   ① Install target agent system + configure LLM (deepseek-flash) + verify agent itself can run
#   ② Get published gateway (basic version, GitHub Release binary) and start it, capture system/admin key
#   ③ Get published CLI (bootstrap.sh online = real user entry point)
#   ④ SDK installation: host plugin mechanism only (dsh plugin add); the SDK CLI install path is retired
#   ⑤ welcome closed loop: welcome → agent replies with three tags → manager (security officer) approves persona
#   ⑥ Identity assertion: SDK isomorphic send_mail sends one query → whoami reads back the identity card (agent_persona)
#      + email signature (agent_signature) is effective (whoami.rs:44-52, welcome approve UPSERT read-back point)
#
# Activation flow: the dsh cell runs the full V2 activation-code journey (external
# applicant verifies email → applies an address code → the host agent binds over
# its web API) — dsh-v2.sh; pi uses the same activation-code journey through journey-pi.sh.
# The live L3 matrix is the 4 platforms × dsh/pi; hermes/openclaw are explicit-only journeys.
# Test targets: all from published channels (GitHub Release / npm), never from the working tree.
#
# Environment (injected by workflow):
#   L3_PLATFORM  linux-amd64|linux-arm64|macos-arm64|windows-amd64
#   L3_AGENT     dsh | pi | openclaw | hermes | deerflow — a host is accepted only when
#                its journey exists (tests/L3/journey-<host>.sh); an unimplemented host is
#                refused up front rather than run under another host's journey.
#                CI (.github/workflows/l3-matrix.yml) runs the cells that can bootstrap the
#                published SDK on their own: dsh and pi on 4 platforms. openclaw is an L2
#                host on this machine's platform; hermes is reached through its own gateway
#                session; deerflow has no execution ability (owner: N/A).
#   AIMAIL_REPO  aimail repo checkout (environment preparation single source + llm-config.py both in tests/env/)
#   LLM_BASE_URL / LLM_MODEL / LLM_API_KEY
#
# Process contract (README Quick Start scenario 4 for the host plugin mechanism):
#   ③ env four-piece set (AIMAIL_GW_URL/ADMIN_KEY/DOMAIN/MANAGER_ADDRESS) — dsh needs no published CLI
#   ④ dsh plugin --profile web add agent-aimail (host plugin mechanism; inside dsh-v2.sh)
#
# Exit codes: 0=green (closed loop complete) · 1=red (assertion failed in some stage, reason printed) · 2=environment missing prerequisites
# ═══════════════════════════════════════════════════════════════════════
set -uo pipefail
# Judge output carries ✓/✗/⊘; a Windows runner's cp1252 stdout made the JUDGE raise
# UnicodeEncodeError, so the cell went red with no verdict (measured 2026-11-29 windows-amd64/dsh).
export PYTHONIOENCODING=utf-8 PYTHONUTF8=1

# Portable timeout (macOS runner has no GNU timeout): use if available, otherwise background+watchdog, timeout rc=124 semantics same as GNU.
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

say() { printf '  %s\n' "$*"; }
ok()  { printf '  \033[32m✓\033[0m %s\n' "$*"; }
warn(){ printf '  \033[33m⚠ %s\n' "$*"; }
die() { printf '\033[31m✗ %s\n' "$*" ; exit 1; }
gap() { printf '\033[35m⊘ ENV GAP: %s\n' "$*"; exit 2; }

# Failure forensics (owner discipline: red must be able to "determine cause by read-only logs", no guessing, and no repeated reruns).
# welcome when not closed-loop, print **three-hop evidence** to stdout —— CI uses tee to capture stdout, so it also goes into the job log
# and l3-logs artifacts. Three hops = ① gateway delivery ② inbound ledger (agentmail.log) ③ host original words (agent host log);
# Also attach "which interpreter the SDK lands in" and hermes's platform_toolsets (historically known gap: missing it ⇒ agent
 # it can receive but not send out). Previously it only printed "no reply" ⇒ we could only guess; in practice the cause was undeterminable.
archive_agent_state() {
  # Bounded snapshot of what the agent actually persisted. Runs on failure AND
  # on success: a green cell needs the same evidence to prove *why* it was green
  # (e.g. did it look the mail up at all?), otherwise red/green differences get
  # attributed to the platform or the install path instead of to behaviour.
  [ -n "${L3_LOG_ARCHIVE:-}" ] || return 0
  [ -n "${_L3_ARCHIVED:-}" ] && return 0
  _L3_ARCHIVED=1
  local arch="$L3_LOG_ARCHIVE/state-archive" d
  mkdir -p "$arch" 2>/dev/null
  for d in "${DSH_HOME:-$HOME/.dsh}/storages" "${DSH_HOME:-$HOME/.dsh}/logs" \
           "${DSH_HOME:-$HOME/.dsh}/sessions" "$HOME/.aimail/systems"; do
    [ -d "$d" ] || continue
    ( cd "$(dirname "$d")" && tar czf "$arch/$(basename "$d").tgz" --exclude='*.db' --exclude='*.db-wal' --exclude='*.db-shm' "$(basename "$d")" 2>/dev/null )
  done
  find "$HOME/.aimail/systems" -maxdepth 4 -name '*.log' -size -2M 2>/dev/null | while read -r f; do
    mkdir -p "$arch/aimail-logs/$(dirname "${f#$HOME/.aimail/systems/}")" 2>/dev/null
    cp "$f" "$arch/aimail-logs/${f#$HOME/.aimail/systems/}" 2>/dev/null
  done
  echo "  [archive] state archived to $arch"
}

dump_failure_evidence() {
  local h g f found_am=0 skill pat
  # The skill name in the search terms is read from the SDK's constant module, never hardcoded:
  # pysdk/aimail/aimail_contract.py is the single machine copy of the naming surface.
  skill="$(python3 - "${AIMAIL_REPO:-}/pysdk/aimail" <<'PY'
import sys
sys.path.insert(0, sys.argv[1])
from aimail_contract import AGENT_SKILL_NAME
print(AGENT_SKILL_NAME)
PY
)"
  pat="Response for webhook|toolset|not registered|unknown name|send_mail|ImportError|ModuleNotFound"
  [ -n "$skill" ] && pat="$pat|$skill"
  echo "  ────────── Failure forensics dump ──────────"
  archive_agent_state
  for h in "$WORK"/*-host.log; do
    [ -f "$h" ] || continue
    echo "  [③Host original words] $h (tail -40)"
    tail -80 "$h" | sed 's/^/    /'
    echo "  [③Host original words: webhook/toolset/email tool key lines]"
    grep -aiE "$pat" "$h" | tail -25 | sed 's/^/    /'
  done
  for g in "$GW_HOME/boot.log" "$GW_HOME"/*.log; do
    [ -f "$g" ] || continue
    echo "  [①Gateway delivery] $g (webhook/deliver/pending related lines, tail -25)"
    grep -aiE "webhook|deliver|inbound|non_2xx|overlimit|pending" "$g" | tail -25 | sed 's/^/    /'
  done
  # Full text tail: if agent side actually sent emails, outbound records can only be seen here (filter words will miss other phrasings)
  [ -f "$GW_HOME/boot.log" ] && { echo "  [①Gateway delivery: boot.log full text tail -40]"; tail -40 "$GW_HOME/boot.log" | sed 's/^/    /'; }
  for f in "$HOME"/.aimail/systems/*/*/agentmail.log; do
    [ -f "$f" ] || continue
    found_am=1
    echo "  [②Inbound ledger] $f (tail -30)"
    tail -30 "$f" | sed 's/^/    /'
  done
  # Explicitly report "no agentmail.log" (previously silently skipped ⇒ cannot distinguish "file does not exist" from "sampling written incorrectly")
  [ "$found_am" = 1 ] || echo "  [②Inbound ledger] agentmail.log does not exist (glob: $HOME/.aimail/systems/*/*/agentmail.log; system dirs: $(ls -d "$HOME"/.aimail/systems/*/ 2>/dev/null | tr '\n' ' '))"
  # The key is not "whether system python3 has the SDK", but **whether the interpreter used by the agent runtime** has it ——
  # official hermes host runs on its bundled tools/python-*/bin/python3 (not in PATH).
  echo "  [SDK landing point] Per-interpreter import probe:"
  for p in "$(command -v python3)" "$HOME"/.hermes/tools/*/bin/python3 \
           "$HOME"/.hermes/hermes-agent/.venv/bin/python3 "$HOME"/.hermes/hermes-agent/venv/bin/python3 \
           "$HOME"/.hermes/*/venv/bin/python3 "$HOME"/.hermes/*/.venv/bin/python3; do
    [ -x "$p" ] || continue
    printf '    %-62s %s\n' "$p" \
      "$("$p" -c "import importlib.util as u; s=u.find_spec('aimail'); print(s.origin if s else 'NONE')" 2>&1 | tail -1)"
  done
  echo "  [agentmail.log location] $(find "$HOME" -name 'agentmail.log' 2>/dev/null | head -5 | tr '\n' ' ') (empty = SDK never wrote this log)"
  if [ -n "${HERMES_HOME:-}" ]; then
    # v1 hermes retired 2026-11-25: the source-patch adapter is gone, so there is no webhook
    # platform block, no platform_toolsets patching and no webhook_subscriptions route to inspect.
    # What still matters for a v2 hermes host is whether the plugin is discoverable, i.e. whether the
    # `hermes_agent.plugins` entry point resolves in the interpreter the host actually runs.
    echo "  [hermes v2] plugin entry point (source-patch adapter retired 2026-11-25)"
    for p in "$(command -v python3)" "$HOME"/.hermes/hermes-agent/venv/bin/python3 \
             "$HOME"/.hermes/hermes-agent/.venv/bin/python3; do
      [ -x "$p" ] || continue
      printf '    %-62s ' "$p"
      "$p" - <<'PY' 2>&1 | tail -1
from importlib.metadata import entry_points
try:
    eps = list(entry_points().select(group="hermes_agent.plugins"))
except Exception:
    eps = []
print("entries=" + (", ".join(e.value for e in eps) if eps else "NONE (plugin not installed)"))
PY
    done
  fi
  # dsh grid forensics blind spot: host agent conversations do not go through stdout (dsh-host.log only has startup frames, historically proven 4 lines),
  # session persistence is in $DSH_HOME/storages/ (workspace.json: global.sessionIds + tables;
  # single session is in storages/session_projcache/sessions/<id>.json —— three layers, L3 proven) ——
  # the real data source for dsh grid "③ host original text" (live experiment confirms dsh disk layout).
  if [ -n "${DSH_HOME:-}" ] && [ -d "$DSH_HOME/storages" ]; then
    echo "  [③ dsh session persistence] $DSH_HOME/storages/"
    find "$DSH_HOME/storages" -type f 2>/dev/null | head -10 | sed 's/^/    /'
    # Recursively get all session json (workspace + single session), not just the top two layers —— single session files are in
    # session_projcache/sessions/ third layer, which are the conversation records of the agent's actual turns.
    while IFS= read -r sf; do
      [ -f "$sf" ] || continue
      sz=$(wc -c < "$sf")
      echo "  [③ dsh session] ${sf#"$DSH_HOME"/storages/} ($sz bytes, full text ≤12KB / truncated if exceeded)"
      # Front part of session file = agent turn conversations (messages), tail part = metadata —— must read from the front,
      # cannot use tail (historically proven 8KB session, tail -40 only captured metadata, all turn content lost).
      if [ "$sz" -le 12000 ]; then
        cat "$sf" | sed 's/^/    /'
      else
        head -c 12000 "$sf" | sed 's/^/    /'
        echo "    ... (truncated at 12000/$sz bytes)"
      fi
    done < <(find "$DSH_HOME/storages" -type f -name '*.json' 2>/dev/null)
  elif [ -n "${DSH_HOME:-}" ]; then
    echo "  [③ dsh session persistence] does not exist $DSH_HOME/storages (dsh host not persisted —— host may never have booted to session layer)"
  fi
  # dsh grid LLM death cause localization: session proven llmMs=0 + response="" = LLM call failed before initiation
  # (dsh-llm-deepseek-api-key: throw an error at the adapter layer when the key is missing, the host swallows the error).
  # Two criteria: ① whether DEEPSEEK_API_KEY is really in the host process environment (env propagation chain proven, value only checks existence);
  # ② Actually hit the /anthropic endpoint once with the same key (401=key expired, 404=endpoint drift, 200=key valid).
  if [ -n "${HOST_PID:-}" ] && [ -r "/proc/$HOST_PID/environ" ]; then
    python3 - "/proc/$HOST_PID/environ" <<'PY' | sed 's/^/    /'
import sys
pref = b"LLM_" + b"API_KEY" + b"="   # Concatenation: avoid literal being masked as secret
data = open(sys.argv[1], "rb").read().split(b"\0")
v = next((d for d in data if d.startswith(pref) and len(d) > len(pref)), None)
if v:
    print("  [③ dsh LLM] ✓ host process environment contains LLM_API_KEY (non-empty, value not printed)")
else:
    print("  [③ dsh LLM] ✗ host process environment has no LLM_API_KEY or it is empty —— MISSING_CREDENTIAL, root cause of turn dying in 0ms")
PY
  else
    echo "  [③ dsh LLM] SKIP — host pid unavailable from this script (it lives in dsh-v2.sh, a subprocess); env propagation is judged by the endpoint probe below, not by reading another process's /proc"
  fi
  python3 - "$LLM_BASE_URL" "$LLM_MODEL" <<'PY' | sed 's/^/    /'
import os, sys, json, time, urllib.request
key = os.environ.get("LLM_API_KEY", "")
if not key:
    print("  ✗ forensics process itself has no LLM_API_KEY, skipping probe"); raise SystemExit
# Probe hits the endpoint actually called by the agent (OpenAI chat/completions, = llm-pi-ai / hermes custom same shape),
# no longer hardcoding deepseek/anthropic —— hardcoded probe disconnected from agent real path = false green light blind spot.
base = sys.argv[1].rstrip("/")
url = base + "/chat/completions" if base.endswith("/v1") else base + "/v1/chat/completions"
body = json.dumps({"model": sys.argv[2], "max_tokens": 8,
                   "messages": [{"role": "user", "content": "ping"}]}).encode()
req = urllib.request.Request(url, data=body, method="POST",
    headers={"Authorization": "Bearer " + key, "content-type": "application/json"})
t0 = time.time()
try:
    with urllib.request.urlopen(req, timeout=30) as r:
        print(f"  ✓ LLM probe: HTTP {r.status} in {time.time()-t0:.1f}s (key valid, endpoint reachable)")
except urllib.error.HTTPError as e:
    frag = (e.read() or b"")[:200].decode(errors="replace")
    print(f"  ✗ LLM probe: HTTP {e.code} in {time.time()-t0:.1f}s — {frag}")
except Exception as e:
    print(f"  ✗ LLM probe: {type(e).__name__} in {time.time()-t0:.1f}s — {str(e)[:120]}")
PY
  # Product's own criteria (historically in L2 it reported '✗ toolset: … platform_toolsets MISSING').
  # No CLI self-check here: the dsh cell ships no aimail CLI (install path retired); its
  # product-side criteria are asserted in dsh-v2.sh against the gateway + host state.
  echo "  ──────────────────────────────────"
}

# L3 always starts from a clean agent environment and the AIMail plugin is installed by the
# agent during the journey, so environment prep runs in PRE-INSTALL mode: wiring items the
# adapter adds at install time (openclaw's hooks.token via ensureHooksWiring) are checked
# later by the journey, not before the plugin exists.
export LLM_CONFIG_PRE_INSTALL=1
# The bootstrap script honours AIMAIL_HOST before probing markers/PATH (agent_setup.rs step 0).
# On Windows the runner has several hosts on PATH and the probe picked `pi` for an openclaw cell
# (measured: "detected host=pi but expected openclaw"). A real host exports its identity this way,
# so the cell passes it too — the script's own detection still runs where nothing is exported.
export AIMAIL_HOST="${L3_AGENT:-}"

PLATFORM="${L3_PLATFORM:?L3_PLATFORM not set}"
AGENT="${L3_AGENT:?L3_AGENT not set}"
AIMAIL_REPO="${AIMAIL_REPO:?AIMAIL_REPO not set}"
# ── matrix scope: any host whose journey exists ───────────────────────────────────
# Refuse an unimplemented host up front (fail loudly, never run a substitute journey):
#   dsh-aimail  the CLI entry no longer exists (`aimail install` retired)
#   hermes      reached through its own gateway session (tests/L3/journey-hermes.sh)
#   deerflow    no execution ability in the host (owner: N/A)
case "$AGENT" in
  dsh|dsh-plugin) : ;;
  pi|openclaw|hermes|deerflow)
                  [ -f "$(dirname "${BASH_SOURCE[0]}")/journey-$AGENT.sh" ] \
                    || die "agent '$AGENT' has no L3 journey yet (tests/L3/journey-$AGENT.sh) — see GATE.md §8; not running a substitute journey" ;;
  *)              die "agent '$AGENT' is retired or out of scope for L3 (see tests/L3/GATE.md)" ;;
esac
# Host-version pin check lives AFTER ① (see below): it is only meaningful once ① has
# installed the pinned host. Placing it here read $AGENT before assignment and killed
# every cell with 'AGENT: unbound variable' under `set -u`.

# Environment preparation single source = aimail repo tests/env/ (official install + basic environment + disable package manager age gate + LLM config;
# contract see tests/env/README.md). LLM writer is also only that one copy.
AGENT_ENV="$AIMAIL_REPO/tests/env"
LLMCFG="$AGENT_ENV/lib/llm-config.py"
[ -f "$AGENT_ENV/prepare.sh" ] || die "tests/env/prepare.sh missing at $AGENT_ENV (self-contained in the aimail repo)"
[ -f "$LLMCFG" ] || die "llm-config.py missing at $LLMCFG (self-contained in the aimail repo)"
LLM_BASE_URL="${LLM_BASE_URL:-https://api.xiaomimimo.com/v1}"
LLM_MODEL="${LLM_MODEL:-mimo-v2.6-flash}"
[ -n "${LLM_API_KEY:-}" ] || { echo "✗ LLM_API_KEY secret not set"; exit 2; }

# prepare.sh runs as a subprocess, so a PATH repair inside it does not reach this shell or the
# hosts it starts. Windows runners put npm's global bin somewhere this shell does not have
# (measured: pnpm installed, `dsh plugin` still failed with "pnpm unavailable").
if ! command -v pnpm >/dev/null 2>&1; then
  for _p in "$(npm prefix -g 2>/dev/null || true)" "$(npm config get prefix 2>/dev/null || true)" \
            "${APPDATA:-}/npm" "$HOME/AppData/Roaming/npm" "$HOME/.npm-global"; do
    [ -n "$_p" ] && [ -d "$_p" ] || continue
    [ -e "$_p/pnpm" ] || [ -e "$_p/pnpm.cmd" ] || [ -e "$_p/pnpm.exe" ] || continue
    PATH="$_p:$PATH"; export PATH
    command -v pnpm >/dev/null 2>&1 && { echo "  ✓ pnpm on PATH via $_p"; break; }
  done
fi
if ! command -v pnpm >/dev/null 2>&1; then
  # Last resort: install it in THIS shell, whose PATH we control (the prepare subprocess'
  # repair cannot reach the hosts it starts).
  echo "  · pnpm not visible — installing it here (npm i -g pnpm@${PNPM_VERSION:-})"
  npm install -g "pnpm@${PNPM_VERSION:-}" --prefix "$HOME/npm-global" --no-audit --no-fund >/dev/null 2>&1 || true
  for _p in "$(npm prefix -g 2>/dev/null || true)" "${APPDATA:-}/npm" "$HOME/AppData/Roaming/npm"; do
    [ -n "$_p" ] && [ -d "$_p" ] && PATH="$_p:$PATH"
  done
  export PATH
  command -v pnpm >/dev/null 2>&1 && echo "  ✓ pnpm installed: $(command -v pnpm)"
fi
if ! command -v pnpm >/dev/null 2>&1; then
  # A shim on the harness PATH that runs the pinned pnpm through npx: dsh resolves `pnpm`
  # from PATH, and this works even when npm's global bin is unreachable from this shell.
  mkdir -p "$HOME/.local/bin"
  printf '#!/bin/sh\nexec npx -y "pnpm@%s" "$@"\n' "${PNPM_VERSION:-}" > "$HOME/.local/bin/pnpm"
  chmod +x "$HOME/.local/bin/pnpm"
  PATH="$HOME/.local/bin:$PATH"; export PATH
  echo "  · pnpm shim: $HOME/.local/bin/pnpm (npx pnpm@${PNPM_VERSION:-})"
fi

WORK="$(mktemp -d /tmp/l3-XXXXXX)"
GW_HOME="$WORK/gw"
mkdir -p "$GW_HOME/data"
LOG="$WORK/l3.log"
# Log archive: on failure workflow uploads $HOME/l3-logs (full OS deterministic path); EXIT trap fallback lands final log
LOG_ARCHIVE="${L3_LOG_ARCHIVE:-$HOME/l3-logs}"
mkdir -p "$LOG_ARCHIVE" 2>/dev/null || true
trap 'command -v l3_m3_down >/dev/null 2>&1 && l3_m3_down >/dev/null 2>&1; archive_agent_state; cp -f "$WORK"/* "$LOG_ARCHIVE/" 2>/dev/null; cp -f "$LOG" "$LOG_ARCHIVE/" 2>/dev/null; true' EXIT

# Asset name platform → release asset suffix
asset_suffix() {
  case "$PLATFORM" in
    linux-amd64)    echo "linux-amd64" ;;
    linux-arm64)    echo "linux-arm64" ;;
    macos-arm64)    echo "macos-arm64" ;;
    windows-amd64)  echo "windows-amd64" ;;
    *) die "unknown platform $PLATFORM" ;;
  esac
}
ASSET="$(asset_suffix)"
EXT=""; [ "$PLATFORM" = "windows-amd64" ] && EXT=".exe"
GW_BIN="$GW_HOME/aimail-gateway$EXT"

echo "════ L3: $PLATFORM / $AGENT  (LLM=$LLM_MODEL @ $LLM_BASE_URL)"

# ── ① Install agent + configure LLM + verify runnable ─────────────────────────────
echo "── [1/6] agent env: $AGENT"
case "$AGENT" in
  dsh)
    # Official npm install dsh + pnpm (part of dsh's own base environment, must be pre-installed: cold container first call will fetch pnpm from network,
    # hangs on probe if network is bad; CI runner has no pnpm ⇒ plugin install will fail) + profile warm-up (profiles/web/
    # cordis.patch.yml is the landing point for LLM writes and plugin installs) + disable age gate + LLM config = single-source prepare.sh.
    DSH_HOME="${HOME}/.dsh"
    AGENT_HOME="$DSH_HOME"
    # Capture the prepare output: when it dies, its own message is the only thing that says
    # why (the cell summary showed only "prepare failed").
    if ! bash "$AGENT_ENV/prepare.sh" dsh --home "$DSH_HOME" \
      --llm-url "$LLM_BASE_URL" --llm-model "$LLM_MODEL" --llm-key "$LLM_API_KEY" \
      > "$WORK/prepare-dsh.log" 2>&1; then
      tail -20 "$WORK/prepare-dsh.log" | sed 's/^/    /'
      die "dsh env prepare failed (single source: tests/env)"
    fi
    VERIFY_HOME="$DSH_HOME"
    VERIFY_EXTRA=()
    ok "dsh env ready (official npm + pnpm + profile warmed + LLM configured; single source)"
    ;;
  pi)
    PI_HOME="${HOME}/.pi"; AGENT_HOME="$PI_HOME"
    if ! bash "$AGENT_ENV/prepare.sh" pi --home "$PI_HOME" \
      --llm-url "$LLM_BASE_URL" --llm-model "$LLM_MODEL" --llm-key "$LLM_API_KEY" \
      > "$WORK/prepare-pi.log" 2>&1; then
      tail -20 "$WORK/prepare-pi.log" | sed 's/^/    /'
      die "pi env prepare failed (single source: tests/env)"
    fi
    VERIFY_HOME="$PI_HOME"; VERIFY_EXTRA=()
    ok "pi env ready (npm-installed host + models.json; single source)"
    # pi has no home env var: put the config where this platform's CLI looks (measured on windows:
    # $HOME/agent and the Windows profile's agent/ were both empty, and the CLI said "No API key").
    if [ -f "$PI_HOME/agent/models.json" ] && [ -n "${USERPROFILE:-}" ]; then
      _up="$(case "$(uname -s 2>/dev/null)" in MINGW*|MSYS*|CYGWIN*) cygpath -u "$USERPROFILE" 2>/dev/null || printf '%s' "$USERPROFILE" ;; *) printf '%s' "$USERPROFILE" ;; esac)"
      if [ -n "$_up" ] && [ "$_up" != "$HOME" ] && [ -d "$_up" ]; then
        for _pd in "$_up/agent" "$_up/.pi/agent"; do
          mkdir -p "$_pd" 2>/dev/null && cp -f "$PI_HOME/agent/models.json" "$_pd/models.json" 2>/dev/null \
            && ok "pi models.json mirrored to $_pd/models.json"
        done
      fi
    fi
    ;;
  openclaw)
    # OPENCLAW_HOME is the CONFIG dir: llm-config writes ${OPENCLAW_HOME}/openclaw.json and the
    # host reads it from there. (Pointing it at $HOME moved the config and the agent then had
    # no credentials — measured.) The CLI's own plugin install appends .openclaw itself, which
    # is why the fixture registers the TRACED package path instead of calling that command.
    OPENCLAW_HOME="${HOME}/.openclaw"; AGENT_HOME="$OPENCLAW_HOME"
    if ! bash "$AGENT_ENV/prepare.sh" openclaw --home "$OPENCLAW_HOME" \
      --llm-url "$LLM_BASE_URL" --llm-model "$LLM_MODEL" --llm-key "$LLM_API_KEY" \
      > "$WORK/prepare-openclaw.log" 2>&1; then
      tail -30 "$WORK/prepare-openclaw.log" | sed 's/^/    /'
      die "openclaw env prepare failed (single source: tests/env)"
    fi
    VERIFY_HOME="$OPENCLAW_HOME"; VERIFY_EXTRA=()
    ok "openclaw env ready (npm-installed host; single source)"
    ;;
  hermes|deerflow)
    # pysdk hosts: the plugin arrives as a pip package (see the wheel's entry points
    # hermes_agent.plugins / deerflow.extensions), so there is no npm-side install here.
    case "$AGENT" in
      # The journey reads HERMES_HOME; without it it aborts with "ENV GAP" before doing
      # anything (measured). The host's home is <parent>/.hermes, where install.sh puts the tree.
      hermes)   H="$HOME"; export HERMES_HOME="$H/.hermes" ;;          # prepare.sh --home is the PARENT for hermes (writes $HOME/.hermes)
      deerflow) H="/app" ;;   # prepare.sh default_home(deerflow)=/app (container base)
esac
    if ! bash "$AGENT_ENV/prepare.sh" "$AGENT" --home "$H" --llm-url "$LLM_BASE_URL" --llm-model "$LLM_MODEL" --llm-key "$LLM_API_KEY" \
      > "$WORK/prepare-$AGENT.log" 2>&1; then
      tail -30 "$WORK/prepare-$AGENT.log" | sed 's/^/    /'
      die "$AGENT env prepare failed (single source: tests/env)"
    fi
    VERIFY_HOME="$H/.hermes"; [ "$AGENT" = deerflow ] && VERIFY_HOME="/app"; VERIFY_EXTRA=()
    # Keep the agent's `pip install` inside the scratch HOME. Without this it lands in the system
    # interpreter, which both pollutes the machine and makes the next run fail its "clean" check.
    # Do NOT export PIP_USER: hermes' bootstrap runs `pip install` inside the session venv, and
    # pip refuses there ("User site-packages are not visible in this virtualenv") — the agent's
    # own install then fails with install_failed (measured: trace code=install_failed). Keeping
    # PYTHONUSERBASE still pins user installs to the scratch HOME.
    export PYTHONUSERBASE="$HOME/.local"
    ok "$AGENT env ready (pysdk host; single source)"
    ;;
esac

# prepare.sh is a subprocess: launchers it installs are not on THIS shell's PATH, and the
# journey then aborts with "ENV GAP: <host> not on PATH" even though verify passed (measured on
# windows for hermes and openclaw). Put the usual install locations on PATH here.
# On Windows those launchers live under Windows-style paths (npm prints C:\…), which a POSIX
# shell cannot use in PATH — cygpath -u first, then the dir itself and its bin/.
_win_to_posix() { case "$(uname -s 2>/dev/null)" in MINGW*|MSYS*|CYGWIN*) cygpath -u "$1" 2>/dev/null || printf '%s' "$1" ;; *) printf '%s' "$1" ;; esac; }
for _d in "$HOME/.local/bin" "$HOME/bin" "$HOME/.cargo/bin" \
          "${HERMES_HOME:-$HOME/.hermes}/bin" "${HERMES_HOME:-$HOME/.hermes}/tools" \
          "${NPM_CONFIG_PREFIX:-}" "$(npm prefix -g 2>/dev/null || true)"; do
  [ -n "$_d" ] || continue
  _u="$(_win_to_posix "$_d")"
  [ -d "$_u/bin" ] && PATH="$_u/bin:$PATH"
  [ -d "$_u" ] && PATH="$_u:$PATH"
done
# Windows Hermes: its bootstrap chooses the `py` launcher. The hosted runner may have a newer
# default Python than the host's bundled tools/python-*, so the agent's own pip install would land
# where Hermes never looks. Point only the `py` launcher at the bundled interpreter (fixture
# `python3` remains the runner's).
case "$(uname -s 2>/dev/null)" in
  MINGW*|MSYS*|CYGWIN*)
    if [ "$AGENT" = hermes ]; then
      _hpy="$(ls "$HERMES_HOME"/tools/python-*/python.exe 2>/dev/null | head -1)"
      if [ -n "$_hpy" ]; then
        _hpy_posix="$(cygpath -u "$_hpy" 2>/dev/null || printf '%s' "$_hpy")"
        mkdir -p "$HOME/.local/bin"
        printf '#!/bin/sh\nexec "%s" "$@"\n' "$_hpy_posix" > "$HOME/.local/bin/py"
        chmod +x "$HOME/.local/bin/py"
        PATH="$HOME/.local/bin:$PATH"
      fi
    fi
    ;;
esac
export PATH

# pi has no home env var: the CLI reads os.homedir(), which on Windows is C:\Users\…, while the
# cell writes its config under the POSIX HOME (measured: "No API key found for the selected model").
if [ -f "$HOME/agent/models.json" ] && [ -n "${USERPROFILE:-}" ]; then
  _up="$(case "$(uname -s 2>/dev/null)" in MINGW*|MSYS*|CYGWIN*) cygpath -u "$USERPROFILE" 2>/dev/null || printf '%s' "$USERPROFILE" ;; *) printf '%s' "$USERPROFILE" ;; esac)"
  if [ -n "$_up" ] && [ "$_up" != "$HOME" ]; then
    mkdir -p "$_up/agent" 2>/dev/null && cp -f "$HOME/agent/models.json" "$_up/agent/models.json" 2>/dev/null \
      && echo "  [path] pi config mirrored to $_up/agent/models.json (os.homedir)"
  fi
fi

# ── host version must match the pin (a stale host would fake green) ───────────────
# Runs AFTER ① on purpose: prepare.sh installs the pinned host, so this is the first
# moment the version can be read. (Historically placed before ① ⇒ it read $AGENT
# before assignment under `set -u` ⇒ every cell died at ① with rc=127.)
PINS_HOST="$AIMAIL_REPO/tests/env/pins.env"
if [ -f "$PINS_HOST" ]; then
  # The pin key follows the AGENT: hardcoding dsh made every pi/openclaw cell die with
  # "host version mismatch for dsh: got ''" (2026-11-24, whole pi rows red on CI).
  case "$AGENT" in
    dsh|dsh-plugin) _pin_key=DSH_VERSION;       _pin_bin=dsh ;;
    pi)             _pin_key=PI_VERSION;        _pin_bin=pi ;;
    openclaw)       _pin_key=OPENCLAW_VERSION;  _pin_bin=openclaw ;;
    *)              _pin_key="";                _pin_bin="$AGENT" ;;
  esac
  if [ -n "$_pin_key" ]; then
    WANT="$(grep -E "^${_pin_key}=" "$PINS_HOST" | head -1 | cut -d= -f2-)"
    # openclaw prints "OpenClaw 2026.11.5 (e13cf15)"; take the first semver, fall back to the raw line.
    # The prerelease/build suffix is PART of the pin: `[0-9]+\.[0-9]+\.[0-9]+` matched only "0.2.2"
    # out of "0.2.2-rc.5" and compared it with the pin "0.2.2-rc.5", so a correctly installed host was
    # refused as "host version mismatch" (measured 2026-11-28 on the linux-arm64 cell: the install log
    # showed npm install -g @deepseek-ai/dsh@0.2.2-rc.5 and verify printed "dsh on PATH (0.2.2-rc.5)"
    # just before this line declared ENV GAP).
    _raw="$("$_pin_bin" --version 2>/dev/null | head -1)"
    GOT="$(printf '%s' "$_raw" | grep -oE '[0-9]+\.[0-9]+\.[0-9]+([-+][0-9A-Za-z.-]+)?' | head -1)"
    [ -n "$GOT" ] || GOT="$(printf '%s' "$_raw" | tr -d '[:space:]')"
    if [ -n "$WANT" ] && [ "$GOT" != "$WANT" ]; then
      gap "host version mismatch for $AGENT: got '$GOT', pin '$WANT' — refusing to judge"
    fi
    ok "host version matches the pin ($AGENT $GOT)"
  else
    warn "no pin key for agent '$AGENT' — host version not checked"
  fi
fi

# The agent itself is runnable (D3 prerequisite): probe that the LLM endpoint is reachable + the agent version can be printed
say "verifying agent runs + LLM endpoint reachable…"
python3 "$LLMCFG" verify \
  --platform "$AGENT" --home "$VERIFY_HOME" ${VERIFY_EXTRA[@]+"${VERIFY_EXTRA[@]}"} \
  --base-url "$LLM_BASE_URL" --model "$LLM_MODEL" \
  || warn "agent LLM verify returned non-zero (continuing; welcome will surface the real failure)"
ok "agent env ready: $AGENT"

# The gateway session (boot + key capture + reuse) lives in lib/gateway-session.sh: the single-cell
# path and the concurrent matrix path must not drift.
# shellcheck source=lib/gateway-session.sh
. "$(dirname "${BASH_SOURCE[0]}")/lib/gateway-session.sh"

# ── ② published gateway: reuse the shared session, else boot one and capture the keys ────────
echo "── [2/6] published gateway (basic edition, $PLATFORM)"
if l3_gw_reuse; then :; else l3_gw_up; fi

# ── ③ Fetch published CLI (README scenario 4 as-is: env four-piece set + online bootstrap)────────
# Strictly reproduce the user flow published in README (lines 130-135): first export four envs, then online curl|bash.
# bootstrap.sh persists env to ~/.aimail/.env (machine-level, config.rs:284 subsequent CLI commands read it),
# ④ AGENT_HOME install and ⑤ AGENT_HOME welcome rely on .env + pointer files, not on residual exports from this shell.
echo "── [3/6] published CLI (README scenario 4: env + online bootstrap)"
export AIMAIL_GW_URL="$GW_URL"
export AIMAIL_ADMIN_KEY="$SYS_KEY"
export AIMAIL_DOMAIN="l3.local"
# Security officer (manager) = external domain address: gateway anti-loop (receiver.rs:232-249) rejects **sender domain registered**
# inbound emails (MAIL FROM domain = l3.local ⇒ 550). Approval emails go via SMTP inbound (base version
# auth_from=manager), security officer must use unregistered domain to pass anti-loop. l3-mgr.example = RFC 2606
# reserved domain, no real MX, no real outbound email. Approval validation (webhook.rs:716) matches by sender == install
# registered manager_address, changing domain does not affect approval flow.
export AIMAIL_MANAGER_ADDRESS="manager@l3-mgr.example"
# arm64 slow runner: observed cold start turn exceeds default 120s reply window (llmMs=65.9s still in flight when timeout,
# 2026-10-15 run 38683702165 linux-arm64/dsh-aimail empirical: path alive, not dead) ⇒ relax to 300s.
# macos-arm64 same arm64 slow runner: 2026-10-16 run 38872198518 macos-arm64/dsh-aimail
# empirical same type flake——webhook 200 delivery success + dsh session forensics prove turn finished (output 1808
# tokens/step 6/llmRetry empty), turn falls outside (120s,140s] window ⇒ not product regression.
# Window itself is in published CLI (welcome poll_reply, --timeout flag configurable,
# default 120 unchanged) ⇒ this line requires corresponding CLI release to take effect in L3.
# 2026-11-02 (L3 runs 41553978770 / 41557017040 / 41465247989): the 120s window is
# not an arm64 property. On loaded runners the same cell passes at 300s on
# linux-amd64 (41557017040 success) and windows-amd64 (41465247989 success) while
# failing at 120s. Window is a wait budget, not an assertion: unify at 300s for
# every platform so a red means "the loop did not close", not "the runner was busy".
# An explicit WELCOME_TIMEOUT (e.g. workflow dispatch welcome_timeout) still wins.
case "${L3_PLATFORM:-}" in
  *) WELCOME_TIMEOUT="${WELCOME_TIMEOUT:-300}" ;;
esac
# The dsh cell is V2-only and needs no published CLI: the activation prompt is applied
# inside the host, the plugin is installed by the host's plugin mechanism, and the
# welcome/approval steps run against the gateway's HTTP API (dsh-v2.sh). The former
# `curl bootstrap.sh` CLI stage belonged to the retired CLI cells and is gone with them.

# ── dsh V2 journey (self-contained: dsh-v2.sh [0]-[7]) ────────────────────────
# V2 (owner ruling 2026-11-22): the dsh cell runs the full user journey —
# external applicant verifies email + applies the address code (D1: the code and
# the prompt come from the mailbox, never the DB), the real web host's agent
# binds through the LLM turn (D2), the user installs the plugin via the host's
# normal mechanism + restart, then the welcome/approval loop closes. dsh-v2.sh
# takes over the gateway from ② (GW_PID_L3): [0] restarts it WITH the [relay]
# wiring (external-domain mail → sink) and kills it on exit.
# ── other hosts (pi / openclaw): same doctrine, own journey script ────────────────────
if [ "$AGENT" != "dsh" ]; then
  echo "── [4/6] $AGENT V2 journey (activation code → agent self-install → bind → welcome loop)"
  export GW_BIN GW_HOME GW_URL GW_HTTP_PORT GW_SMTP_PORT
  export SYSTEM_ID ADMIN_KEY
  export LLM_API_KEY LLM_BASE_URL LLM_MODEL
  export WORK AIMAIL_REPO WELCOME_TIMEOUT
  export GW_PID_L3="$GW_PID"
  export PI_HOME="${PI_HOME:-$HOME/.pi}"
  export OPENCLAW_HOME="${OPENCLAW_HOME:-$HOME/.openclaw}"
  export L3_LOG_ARCHIVE
  bash "$(dirname "${BASH_SOURCE[0]}")/journey-$AGENT.sh"
  V2_RC=$?
  if [ "$V2_RC" -ne 0 ]; then
    [ "$V2_RC" -eq 2 ] && die "$AGENT V2 journey aborted on ENV GAP (rc=2) — environment incomplete" \
      || die "$AGENT V2 journey failed (rc=$V2_RC)"
  fi
  echo
  ok "════ L3 PASS: $PLATFORM / $AGENT — V2 activation code → agent self-install → bind → welcome loop closed"
  GW_PID=""
  exit 0
fi

if [ "$AGENT" = "dsh" ]; then
  echo "── [4/6] dsh V2 journey (activation code → host agent bind → welcome loop)"
  # dsh-v2.sh runs as a CHILD process (bash …) ⇒ it only inherits EXPORTED
  # variables. run-l3.sh assigns the journey's inputs as shell locals; export
  # the whole dependency set here (single point — keeps the child's contract
  # explicit instead of relying on scattered exports).
  export GW_BIN GW_HOME GW_URL GW_HTTP_PORT GW_SMTP_PORT
  export SYSTEM_ID ADMIN_KEY
  export LLM_API_KEY LLM_BASE_URL LLM_MODEL
  export WORK AIMAIL_REPO WELCOME_TIMEOUT
  export GW_PID_L3="$GW_PID"
  export DSH_HOME="${HOME}/.dsh"
  bash "$(dirname "${BASH_SOURCE[0]}")/dsh-v2.sh"
  V2_RC=$?
  if [ "$V2_RC" -ne 0 ]; then
    # rc=2 is an ENV GAP (dsh-v2.sh gap() = exit 2, same contract as run-l3.sh
    # gap()) — report it distinctly but still RED: a gap is an incomplete
    # environment, not a pass. rc=1 is an assertion failure.
    dump_failure_evidence
    [ "$V2_RC" -eq 2 ] && die "dsh V2 journey aborted on ENV GAP (rc=2) — environment incomplete" \
      || die "dsh V2 journey failed (rc=$V2_RC)"
  fi
  echo
  ok "════ L3 PASS: $PLATFORM / dsh — V2 activation code → host bind → welcome loop closed"
  # the journey killed ②'s gateway itself (GW_PID_L3); ②'s pid is already gone
  GW_PID=""
  exit 0
fi

# ── end of the dsh cell ──────────────────────────────────────────────────────────────
# Everything below this point used to be the CLI-cell tail (aimail install → host
# webhook up → CLI `aimail welcome` → CLI signature probe). It was unreachable once the
# matrix moved off the CLI install path and it depended on that retired path, so it was
# deleted (commit history keeps it). Reaching this line means the dsh journey fell
# through without exiting — that is a gate bug, not a pass.
die "internal: agent '$AGENT' reached the end of run-l3.sh without completing the dsh V2 journey"
