#!/usr/bin/env bash
#
# agent-env/prepare.sh — the SINGLE entry point that prepares a test environment for one
# of the five agent hosts (hermes | openclaw | dsh | pi | deerflow).
#
# Contract (authoritative text: README.md):
#   1. the agent is installed by its OFFICIAL method (no repo/snapshot builds);
#   2. the base environment is installed AND configured (interpreter, package manager,
#      LLM config) — never patched up during the test run;
#   3. the agent runs and its LLM answers (probe; SKIP-not-pass when unreachable);
#   4. the aimail CLI / pysdk / tssdk are NEVER pre-installed here (they are the thing
#      under test — verify.sh asserts they are absent);
#   5. NO package-manager release-age gate is left in the environment:
#        python/uv : <tree>/uv.toml with `exclude-newer = false`
#        node/pnpm : minimumReleaseAge = 0 (one npmrc, npm+pnpm both read it)
#      Why: uv walks up from the CWD and the hermes tree pins
#      `[tool.uv] exclude-newer = "14 days"` in its own pyproject.toml; pnpm applies a
#      release-age gate of its own. Both silently resolve an *older* agent-aimail than the
#      registry latest — the install "succeeds" and ships a stale package. That is a
#      property of the ENVIRONMENT, so it is removed once, here, not re-patched per run.
#   6. the result is verified by verify.sh (fail-closed): a prepare that cannot pass the
#      contract must fail loudly instead of producing a half-ready environment.
#
# Idempotent: re-running is a no-op for steps that are already in place.
#
# Usage:
#   prepare.sh <agent> [--home PATH] [--llm-url URL] [--llm-model M] [--llm-key K]
#                      [--extra-home PATH]... [--no-verify]
#
set -uo pipefail
CTX="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"

# Version pins (single source: pins.env next to this script, maintained by update-pins.sh).
# Tests must start from the same environment every time; "is it the latest?" is a
# maintenance decision, not a test-time one. Installs below are exact versions and
# verify.sh asserts what actually landed.
if [ -f "$CTX/pins.env" ]; then . "$CTX/pins.env"
else echo "✗ prepare: $CTX/pins.env missing (the pinned versions are the testing start point)" >&2; exit 1
fi

die() { echo "✗ prepare: $*" >&2; exit 1; }
say() { echo "  · $*"; }
ok()  { echo "  ✓ $*"; }

AGENT="${1:-}"; shift || true
[ -n "$AGENT" ] || die "usage: prepare.sh <hermes|openclaw|dsh|pi|deerflow> [--home PATH] [--llm-url URL] [--llm-model M] [--llm-key K] [--extra-home PATH] [--no-verify]"

HOME_DIR=""
LLM_URL="${LLM_BASE_URL:-}"
LLM_MODEL="${LLM_MODEL:-}"
LLM_KEY="${LLM_API_KEY:-${DEEPSEEK_API_KEY:-}}"
EXTRA_HOMES=()
NO_VERIFY=0
while [ $# -gt 0 ]; do
  case "$1" in
    --home)       HOME_DIR="${2:-}"; shift 2 ;;
    --llm-url)    LLM_URL="${2:-}"; shift 2 ;;
    --llm-model)  LLM_MODEL="${2:-}"; shift 2 ;;
    --llm-key)    LLM_KEY="${2:-}"; shift 2 ;;
    --extra-home) EXTRA_HOMES+=("${2:-}"); shift 2 ;;
    --no-verify)  NO_VERIFY=1; shift ;;
    *) die "unknown argument: $1" ;;
  esac
done

# Default platform home: HERMES_HOME/DSH_HOME already encode the docker-vs-host layout
# for the two python/node hosts that exist in both worlds.
default_home() {
  case "$1" in
    hermes)   echo "${HERMES_HOME:-$HOME/.hermes}" ;;
    openclaw) echo "${HOME}/.openclaw" ;;
    dsh)      echo "${DSH_HOME:-$HOME/.dsh}" ;;
    pi)       echo "${HOME}/.pi" ;;
    deerflow) echo "/app" ;;
    *) die "unknown agent: $1" ;;
  esac
}
[ -n "$HOME_DIR" ] || HOME_DIR="$(default_home "$AGENT")"

# ── (1) official install (idempotent) ────────────────────────────────────────────────

# npm_install_pinned <pkg> <version> <command>: install one exact version (idempotent) and
# never silently keep a different one.
npm_install_pinned() {
  local pkg="$1" ver="$2" cmd="$3" have=""
  [ -n "$ver" ] || die "$pkg: no pinned version in pins.env"
  command -v "$cmd" >/dev/null 2>&1 && have="$("$cmd" --version 2>/dev/null | head -1 | tr -d 'v')"
  if [ -n "$have" ] && [ "${have#"$ver"}" != "$have" ]; then
    say "$cmd already at pinned $ver"; return 0
  fi
  say "npm install -g $pkg@$ver${have:+ (replacing $have)}"
  # A pre-existing non-npm-owned shim (corepack's pnpm.js symlink is the known
  # case) makes npm refuse the bin with EEXIST without touching the package
  # itself; retry once with --force so the pinned binary actually lands.
  npm install -g "$pkg@$ver" --no-audit --no-fund \
    || { say "$cmd bin path likely held by a non-npm shim — retrying with --force"
         npm install -g "$pkg@$ver" --no-audit --no-fund --force || die "npm install $pkg@$ver failed"; }
}

install_hermes() {
  local hh="${HERMES_HOME:-$HOME/.hermes}"
  # L3 = clean HOME + pre-installed LLM config: the HOST itself is part of the machine, not something
  # a cell installs. Reinstalling it per cell cost 10-15 min (git clone + chromium) and is what made
  # hermes L3 look stuck. Set AIMAIL_PREINSTALLED_HOST=1 to skip the install and use the host as-is.
  if [ "${AIMAIL_PREINSTALLED_HOST:-0}" = "1" ] && command -v hermes >/dev/null 2>&1; then
    say "AIMAIL_PREINSTALLED_HOST=1 — using the pre-installed host ($(command -v hermes))"; return 0
  fi
  if [ -x /opt/hermes/bin/hermes ] || [ -x "$hh/hermes-agent/.hermes/bin/hermes" ] \
     || [ -f "$hh/bin/hermes.exe" ] || [ -f "$hh/hermes-agent/.hermes/bin/hermes.exe" ]; then
    say "hermes present (official layout) — skip install"; return 0
  fi
  local tmp; tmp="$(mktemp -d)"
  if [[ "$(uname -s)" == MINGW* ]]; then
    # Windows (git-bash): official installer install.sh rejects MINGW ("On Windows use install.ps1").
    # install.ps1 layout is same tree as install.sh: tree=$hh/hermes-agent, launcher→$hh/bin/hermes.exe.
    curl -fsSL --retry 2 --connect-timeout 20 --max-time 60 \
      https://hermes-agent.nousresearch.com/install.ps1 -o "$tmp/install.ps1" \
      || die "hermes install.ps1 download failed"
    _hps=(); [ -n "${HERMES_COMMIT:-}" ] && _hps=(-Commit "$HERMES_COMMIT")
    say "pinned hermes commit: ${HERMES_COMMIT:-<installer default>}"
    # Minimal: L3 only uses host + LLM + webhook inbound + aimail preprocessor,
    # browser stack (agent-browser/chromium) and computer-use (cua-driver) have zero consumers,
    # trimmed via hermes official trimming ports -SkipBrowser/-SkipComputerUse (pm declined record).
    HERMES_HOME="$hh" powershell -NoProfile -ExecutionPolicy Bypass -File "$tmp/install.ps1" \
      -SkipSetup -SkipBrowser -SkipComputerUse ${_hps[@]+"${_hps[@]}"} </dev/null \
      || die "hermes official install (install.ps1) failed"
    ok "hermes installed (official install.ps1) at $hh"
    return 0
  fi
  curl -fsSL --retry 2 --connect-timeout 20 --max-time 60 \
    https://hermes-agent.nousresearch.com/install.sh -o "$tmp/install.sh" \
    || die "hermes install.sh download failed"
  _hargs=(); [ -n "${HERMES_COMMIT:-}" ] && _hargs=(--commit "$HERMES_COMMIT")
  say "pinned hermes commit: ${HERMES_COMMIT:-<installer default>}"
  # A stale pip cache made the agent's own bootstrap install 0.4.0 while PyPI latest is 0.4.9
  # (measured on windows: "agent-aimail 0.4.0 installed successfully"). Purge it before the run.
  for _py in "$hh"/tools/python-*/bin/python3 "$hh"/tools/python-*/python.exe python3; do
    [ -x "$_py" ] || continue
    "$_py" -m pip cache purge >/dev/null 2>&1 || true
    break
  done
  HERMES_HOME="$hh" bash "$tmp/install.sh" ${_hargs[@]+"${_hargs[@]}"} </dev/null \
    || die "hermes official install failed"
  ok "hermes installed (official install.sh) at $hh"
}

install_dsh() {
  command -v npm >/dev/null 2>&1 || die "npm missing — dsh install needs node/npm on PATH"
  npm_install_pinned @deepseek-ai/dsh "${DSH_VERSION:-}" dsh
  # The warmup below runs `dsh` by name; on windows npm's global bin was not on PATH, so it died
  # with "timeout: failed to run command 'dsh': No such file or directory" (measured).
  l3_ensure_on_path dsh || warn "dsh installed but not on PATH yet"
  # pnpm is dsh's own plugin-manager backend: it is part of dsh's base environment and
  # must be prepared here (a cold container would otherwise pull it on first use).
  _l3_allow_scripts
  npm_install_pinned pnpm "${PNPM_VERSION:-}" pnpm
  # Windows runners do not always put npm's global bin on PATH in the same shell: resolve the
  # prefix from npm itself (and the known Windows locations) and prepend it before declaring
  # pnpm missing (measured: prepare died here twice while pnpm was installed).
  if ! command -v pnpm >/dev/null 2>&1; then
    _cands=""
    for _p in "$(npm prefix -g 2>/dev/null || true)" "$(npm config get prefix 2>/dev/null || true)" \
              "${APPDATA:-}/npm" "$HOME/AppData/Roaming/npm" "$HOME/.npm-global"; do
      [ -n "$_p" ] && _cands="$_cands $_p $_p/bin"
    done
    say "  [pnpm debug] npm=$(command -v npm 2>/dev/null || echo none) prefix=$(npm prefix -g 2>&1 | head -1)"
    for _cand in $_cands; do
      [ -d "$_cand" ] || continue
      say "  [pnpm debug] $_cand: $(ls "$_cand" 2>/dev/null | tr '\n' ' ' | cut -c1-160)"
      [ -e "$_cand/pnpm" ] || [ -e "$_cand/pnpm.cmd" ] || [ -e "$_cand/pnpm.exe" ] || continue
      PATH="$_cand:$PATH"; export PATH
      if command -v pnpm >/dev/null 2>&1 || command -v pnpm.cmd >/dev/null 2>&1; then
        say "pnpm found in $_cand (PATH repaired)"
        # A .cmd-only install is not invocable as `pnpm` from POSIX shells: provide the shim
        # the rest of the harness calls.
        if ! command -v pnpm >/dev/null 2>&1 && command -v pnpm.cmd >/dev/null 2>&1; then
          printf '#!/bin/sh\nexec pnpm.cmd "$@"\n' > "$_cand/pnpm" 2>/dev/null || true
          chmod +x "$_cand/pnpm" 2>/dev/null || true
        fi
        break
      fi
    done
  fi
  if ! command -v pnpm >/dev/null 2>&1; then
    say "  [pnpm] not visible — installing here (npm i -g pnpm@${PNPM_VERSION:-})"
    npm install -g "pnpm@${PNPM_VERSION:-}" --prefix "$HOME/npm-global" --no-audit --no-fund || true
    PATH="$HOME/npm-global/bin:$PATH"
    for _p in "$(npm prefix -g 2>/dev/null || true)" "${APPDATA:-}/npm" "$HOME/AppData/Roaming/npm"; do
      [ -n "$_p" ] && [ -d "$_p" ] && PATH="$_p:$PATH"
    done
    export PATH
  fi
  # Belt and braces: a shim in the per-agent ~/.local/bin (on the harness PATH) that runs the
  # pinned pnpm through npx. dsh resolves `pnpm` from PATH, so this is enough for plugin
  # installs even when npm's global bin is unreachable from this shell (windows-latest).
  if ! command -v pnpm >/dev/null 2>&1; then
    mkdir -p "$HOME/.local/bin"
    printf '#!/bin/sh\nexec npx -y "pnpm@%s" "$@"\n' "${PNPM_VERSION:-}" > "$HOME/.local/bin/pnpm"
    chmod +x "$HOME/.local/bin/pnpm"
    PATH="$HOME/.local/bin:$PATH"; export PATH
    say "pnpm shim written to $HOME/.local/bin/pnpm (npx pnpm@${PNPM_VERSION:-})"
  fi
  command -v pnpm >/dev/null 2>&1 || die "pnpm unavailable — dsh plugin install needs pnpm on PATH"
  # profile skeleton = the LLM writer target AND the plugin install target. Bounded so a
  # cold pnpm pull cannot hang the preparation.
  _to=""; command -v timeout >/dev/null 2>&1 && _to="timeout 180"
  # Windows: dsh is a native binary and does not understand the MSYS path the shell uses.
  _warm_home="$HOME_DIR"
  case "$(uname -s 2>/dev/null)" in
    MINGW*|MSYS*|CYGWIN*) command -v cygpath >/dev/null 2>&1 && _warm_home="$(cygpath -w "$HOME_DIR")" ;;
  esac
  _warm_out="$(DSH_HOME="$_warm_home" $_to dsh --profile web --dump-config 2>&1)" || {
    say "  [dsh warmup] output:"; printf '%s\n' "$_warm_out" | tail -12 | sed 's/^/      /'
    die "dsh profile warmup failed (profiles/web not created)"
  }
  [ -f "$HOME_DIR/profiles/web/cordis.patch.yml" ] \
    || die "dsh warmup did not create profiles/web/cordis.patch.yml"
  ok "dsh installed (official npm) + pnpm present + profile warmed"
}


# npm's global prefix is not always on PATH after an install (measured on windows: "added 360
# packages" then "not present", and pi "not on PATH"), and a .cmd-only launcher is not invocable
# with its bare name. Resolve the prefix, prepend it (cygpath on Windows) and add a sh shim.
l3_ensure_on_path() {  # <cmd>
  command -v "$1" >/dev/null 2>&1 && return 0
  local pfx u
  pfx="$(npm prefix -g 2>/dev/null || true)"
  for u in "$pfx" "${NPM_CONFIG_PREFIX:-}" "$HOME_DIR/npm-global"; do
    [ -n "$u" ] && [ -d "$u" ] || continue
    case "$(uname -s 2>/dev/null)" in
      MINGW*|MSYS*|CYGWIN*) u="$(cygpath -u "$u" 2>/dev/null || printf '%s' "$u")" ;;
    esac
    [ -e "$u/$1" ] || [ -e "$u/$1.cmd" ] || [ -e "$u/$1.exe" ] || continue
    PATH="$u:$PATH"; export PATH
    if ! command -v "$1" >/dev/null 2>&1 && [ -e "$u/$1.cmd" ]; then
      printf '#!/bin/sh\nexec "%s/%s.cmd" "$@"\n' "$u" "$1" > "$u/$1" 2>/dev/null || true
      chmod +x "$u/$1" 2>/dev/null || true
    fi
    say "  [$1] found in $u (PATH repaired)"
    return 0
  done
  return 1
}

# npm 11 blocks every install script unless the package is listed (measured one at a time:
# openclaw's postinstall, pnpm, dsh-subprocess-local's ensure-spawn-helper). One list up front.
_l3_allow_scripts() {
  npm config set allow-scripts '@deepseek-ai/dsh-subprocess-local,pnpm,openclaw,@google/genai,esbuild,protobufjs,@earendil-works/pi-coding-agent' --location=user >/dev/null 2>&1 || true
}
_l3_allow_scripts

install_pi() {
  command -v npm >/dev/null 2>&1 || die "npm missing — pi install needs node/npm on PATH"
  npm_install_pinned @earendil-works/pi-coding-agent "${PI_VERSION:-}" pi
  l3_ensure_on_path pi || warn "pi installed but not on PATH yet (journey prepends the npm prefix)"
  mkdir -p "$HOME_DIR/agent"
  ok "pi installed (official npm)"
}

install_openclaw() {
  if command -v openclaw >/dev/null 2>&1; then ok "openclaw present (official image)"; return 0; fi
  # The official distribution is the published image (owner ruling: container mode, not an
  # invented npm installer). The cell starts that container; this shim puts `openclaw` on
  # PATH so the journey's host calls execute inside it.
  if command -v docker >/dev/null 2>&1 && docker inspect "${OPENCLAW_CONTAINER:-aimail-l3-openclaw}" >/dev/null 2>&1; then
    mkdir -p "$HOME/.local/bin"
    printf '#!/bin/sh\nexec docker exec -i "${OPENCLAW_CONTAINER:-aimail-l3-openclaw}" openclaw "$@"\n' > "$HOME/.local/bin/openclaw"
    chmod +x "$HOME/.local/bin/openclaw"
    PATH="$HOME/.local/bin:$PATH"; export PATH
    ok "openclaw present (container ${OPENCLAW_CONTAINER:-aimail-l3-openclaw}; shim on PATH)"
    return 0
  fi
  # Fallback when the runner cannot host the image (owner: try the container first, then
  # switch). `openclaw` is published on npm and already a pinned dependency of the SDK.
  if [ -n "${OPENCLAW_VERSION:-}" ]; then
    # npm 11 blocks install scripts unless they are allowed explicitly; openclaw's postinstall
    # (bundled plugins, pm-store warning) is part of its install, and without it the CLI is not
    # usable ("openclaw not present … the npm fallback failed", measured on windows).
    npm config set allow-scripts '@google/genai,esbuild,protobufjs,openclaw' --location=user >/dev/null 2>&1 || true
    say "openclaw container unavailable — installing the pinned npm package ($OPENCLAW_VERSION)"
    npm_install_pinned openclaw "$OPENCLAW_VERSION" openclaw || true
    # npm 11 on Windows installs into its global prefix without putting it on PATH in this shell
    # ("added 360 packages in 7m" then "openclaw not present"). Resolve the prefix and prepend it.
    if ! command -v openclaw >/dev/null 2>&1; then
      for _p in "$(npm prefix -g 2>/dev/null || true)" "${APPDATA:-}/npm" "$HOME/AppData/Roaming/npm"; do
        [ -n "$_p" ] && [ -d "$_p" ] || continue
        [ -e "$_p/openclaw" ] || [ -e "$_p/openclaw.cmd" ] || [ -e "$_p/openclaw.exe" ] || continue
        # Windows paths are useless in a POSIX PATH: convert before prepending (measured: the
        # repair logged "found in C:\…" and the very next check still said "not present").
        case "$(uname -s 2>/dev/null)" in
          MINGW*|MSYS*|CYGWIN*) _pu="$(cygpath -u "$_p" 2>/dev/null || printf '%s' "$_p")" ;;
          *) _pu="$_p" ;;
        esac
        PATH="$_pu:$PATH"; export PATH
        # git-bash only resolves extension-less names or .exe; a .cmd-only install needs a shim
        # (measured: "openclaw found in …" then "openclaw not present").
        if ! command -v openclaw >/dev/null 2>&1 && [ -e "$_p/openclaw.cmd" ]; then
          printf '#!/bin/sh\nexec "%s/openclaw.cmd" "$@"\n' "$_p" > "$_p/openclaw" 2>/dev/null || true
          chmod +x "$_p/openclaw" 2>/dev/null || true
        fi
        say "openclaw found in $_p (PATH repaired)"
        break
      done
    fi
    if command -v openclaw >/dev/null 2>&1; then
      ok "openclaw installed from npm (pinned $OPENCLAW_VERSION)"
      return 0
    fi
  fi
  die "openclaw not present — container did not start and the npm fallback failed (pins: OPENCLAW_VERSION=${OPENCLAW_VERSION:-<unset>})"
}

require_deerflow_base() {
  [ -x /app/backend/.venv/bin/python ] \
    || die "deerflow base missing — build the source-rebuilt base image first (tests/.../rebuild-deerflow-base.sh)"
  ok "deerflow base present (source-rebuilt)"
}

# ── clean plugin/binding state from a previous journey ────────────────────────────────
# L3 requires a CLEAN agent environment: an agent-aimail left in a profile (or a binding left in
# ~/.aimail) from an earlier cell makes the self-bootstrap unattributable — measured 2026-11-23,
# where run N+1 failed with "agent-aimail was already installed before the agent's bootstrap".
# This is environment prep (verifier-owned), not a product behaviour.
clean_plugin_state() {
  local prof
  for prof in "$HOME"/.dsh/profiles/*/; do
    [ -d "$prof" ] || continue
    rm -rf "$prof/node_modules/agent-aimail" 2>/dev/null || true
    if [ -f "$prof/package.json" ] && grep -q 'agent-aimail' "$prof/package.json" 2>/dev/null; then
      python3 - "$prof/package.json" <<'PY' || true
import json, sys
p = sys.argv[1]
d = json.load(open(p))
for k in ("dependencies", "devDependencies", "peerDependencies"):
    if isinstance(d.get(k), dict) and "agent-aimail" in d[k]:
        d[k].pop("agent-aimail", None)
json.dump(d, open(p, "w"), indent=2)
PY
    fi
    if [ -f "$prof/pnpm-lock.yaml" ] && grep -q 'agent-aimail' "$prof/pnpm-lock.yaml" 2>/dev/null; then
      rm -f "$prof/pnpm-lock.yaml"   # let the agent's own install regenerate it
    fi
  done
  if [ -d "$HOME/.aimail" ]; then
    mv "$HOME/.aimail" "$HOME/.aimail.bak-$(date +%s)" 2>/dev/null || true
  fi
  # pi/openclaw keep their npm tree inside their own home (pi: agent/npm/node_modules), and an L2
  # run leaves agent-aimail there — that made the L3 clean-state assertion fire (measured
  # 2026-11-23: "agent-aimail already installed before the journey
  # (~/.pi/agent/npm/node_modules/agent-aimail/package.json)").
  local h pkg
  for h in "$HOME/.pi" "$HOME/.openclaw"; do
    [ -d "$h" ] || continue
    find "$h" -maxdepth 7 -type d -name agent-aimail -path '*node_modules*' 2>/dev/null | while read -r pkg; do
      rm -rf "$pkg" 2>/dev/null || true
    done
    find "$h" -maxdepth 4 -name package.json -not -path '*node_modules*' 2>/dev/null | while read -r pkg; do
      grep -q 'agent-aimail' "$pkg" 2>/dev/null || continue
      python3 - "$pkg" <<'PY' || true
import json, sys
p = sys.argv[1]
d = json.load(open(p))
for k in ("dependencies", "devDependencies", "optionalDependencies"):
    if isinstance(d.get(k), dict) and "agent-aimail" in d[k]:
        d[k].pop("agent-aimail", None)
json.dump(d, open(p, "w"), indent=2)
PY
    done
  done
  # pi/packages are DECLARATIVE: a settings entry re-installs the package on the next start, so a
  # leftover "npm:agent-aimail" in settings.json makes the environment unclean even after the tree
  # is removed (measured 2026-11-24: node_modules reappeared at 06:36:45 while the agent ran no
  # install command — pi restored it from settings).
  for _cfg in "$HOME/.pi/agent/settings.json" "$HOME/.openclaw/settings.json" "$HOME/.openclaw/config.json"; do
    [ -f "$_cfg" ] || continue
    grep -q 'agent-aimail' "$_cfg" 2>/dev/null || continue
    python3 - "$_cfg" <<'PY' || true
import json, sys
p = sys.argv[1]
try:
    d = json.load(open(p))
except Exception:
    sys.exit(0)
changed = False
if isinstance(d.get("packages"), list):
    keep = [x for x in d["packages"] if "agent-aimail" not in str(x)]
    if keep != d["packages"]:
        d["packages"] = keep; changed = True
if changed:
    json.dump(d, open(p, "w"), indent=2)
PY
  done
  ok "clean state: no agent-aimail in dsh profiles / pi home / openclaw home; previous ~/.aimail archived"
}

case "$AGENT" in
  hermes)   install_hermes ;;
  dsh)      install_dsh ; clean_plugin_state ;;
  pi)       install_pi ; clean_plugin_state ;;
  openclaw) install_openclaw ; clean_plugin_state ;;
  deerflow) require_deerflow_base ;;
  *) die "unknown agent: $AGENT" ;;
esac

# ── (5) remove package-manager release-age gates, once, in the environment ───────────
disable_age_gates() {
  local -a trees=()
  case "$AGENT" in
    hermes)   trees=(/opt/hermes "${HERMES_HOME:-$HOME/.hermes}/hermes-agent" /opt/data/hermes-agent) ;;
    deerflow) trees=(/app /app/backend) ;;
    *)        trees=(/app) ;;
  esac
  local t
  for t in "${trees[@]}"; do
    [ -d "$t" ] || continue
    [ -f "$t/pyproject.toml" ] || [ -f "$t/uv.toml" ] || continue
    # uv.toml in the same directory takes precedence over pyproject.toml's [tool.uv].
    # Canonical override = a far-future cutoff: every version ever published is older
    # than it, i.e. the gate is off. A far-future *timestamp string* is understood by
    # every uv (the hermes base ships 0.11.6, which rejects the newer `false` form with
    # "invalid type: boolean `false`, expected a timestamp string"); it is verified
    # functionally in verify.sh.
    if grep -qsE '^[[:space:]]*exclude-newer[[:space:]]*=[[:space:]]*(false|"2(1|2)[0-9][0-9])' "$t/uv.toml" 2>/dev/null; then
      continue
    fi
    printf '# Added by tests/env/prepare.sh: disable the release-age gate.\n' >> "$t/uv.toml"
    printf 'exclude-newer = "2100-01-01T00:00:00Z"\n' >> "$t/uv.toml" || die "cannot write $t/uv.toml"
    say "uv release-age gate disabled: $t/uv.toml"
  done
  # node side: npm writes $HOME/.npmrc, which pnpm reads too; then pnpm's own config.
  if command -v npm >/dev/null 2>&1; then
    npm config set minimumReleaseAge 0 >/dev/null 2>&1 \
      && say "npmrc: minimumReleaseAge=0" \
      || say "npm: could not set minimumReleaseAge (verify will judge)"
  fi
  if command -v pnpm >/dev/null 2>&1; then
    pnpm config set minimumReleaseAge 0 --location=global >/dev/null 2>&1 \
      || pnpm config set minimumReleaseAge 0 >/dev/null 2>&1 \
      || say "pnpm: could not persist minimumReleaseAge (verify will judge)"
  fi
}
disable_age_gates

# ── (2) LLM configuration (single-source writer) ─────────────────────────────────────
write_llm_config() {
  if [ -z "$LLM_URL" ] || [ -z "$LLM_MODEL" ]; then
    say "LLM not configured (no --llm-url/--llm-model) — SKIP write; verify will report it"
    return 0
  fi
  local -a args=(write --platform "$AGENT" --home "$HOME_DIR" --base-url "$LLM_URL" --model "$LLM_MODEL")
  [ -n "$LLM_KEY" ] && args+=(--api-key "$LLM_KEY")
  local e
  for e in ${EXTRA_HOMES[@]+"${EXTRA_HOMES[@]}"}; do [ -n "$e" ] && args+=(--extra-home "$e"); done
  python3 "$CTX/lib/llm-config.py" "${args[@]}" || die "LLM config write failed ($AGENT)"
  ok "LLM config written ($AGENT home=$HOME_DIR)"
}
write_llm_config

echo "════ agent-env prepare: $AGENT (home=$HOME_DIR)"
echo "── verify (fail-closed) ──"
if [ "$NO_VERIFY" = 1 ]; then
  say "verify skipped (--no-verify)"
  exit 0
fi
local_args=("$AGENT" --home "$HOME_DIR")
[ -n "$LLM_URL" ] && local_args+=(--llm-url "$LLM_URL")
[ -n "$LLM_MODEL" ] && local_args+=(--llm-model "$LLM_MODEL")
[ -n "$LLM_KEY" ] && local_args+=(--llm-key "$LLM_KEY")
for e in ${EXTRA_HOMES[@]+"${EXTRA_HOMES[@]}"}; do [ -n "$e" ] && local_args+=(--extra-home "$e"); done
{ echo "== prepare verify debug: AGENT=$AGENT HOME_DIR=$HOME_DIR HOME=$HOME"; ls -la "$HOME_DIR" 2>&1 | head -6; echo "-- llm: $LLM_URL $LLM_MODEL set=${LLM_API_KEY:+yes}"; } >> /tmp/prep-debug.log 2>&1
bash "$CTX/verify.sh" "${local_args[@]}"
