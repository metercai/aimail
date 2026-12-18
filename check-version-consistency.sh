#!/usr/bin/env bash
# Release workflow tool — version consistency, checked BEFORE tagging/publishing.
# (2026-10-08 layering fix: it checks version metadata and runs no code, so it is a release tool, not an integration layer;
#  called before tagging by the publish.yml `version` job and advanced run-e2e.sh.)
#
# Version semantics (v0.1.7+, single product version line):
#   base X.Y.Z is shared by: git tag (vX.Y.Z / vX.Y.Z-rc.N), PyPI
#   (X.Y.Z stable / X.Y.ZrcN PEP440 prerelease), and every TS package
#   (X.Y.Z stable / X.Y.Z-rc.N). Release type must MATCH across all three:
#   dev iterations are rc on every source, go-live is stable everywhere.
#   A stable (non-rc) TS version is what makes bare-name host installs
#   (openclaw plugins install agent-aimail) work — host installers
#   reject prerelease versions from bare-name resolution.
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"  # this script lives at the repo root
cd "$ROOT"
# ── npm_version <pkg> [<ver>] ────────────────────────────────────────────────────
# Distinguishes the two "npm view cannot get the version" cases (audit 2026-09-21):
#   · E404 / no match found                           → genuinely NOT published (normal state)
#   · ETIMEDOUT / EAI_AGAIN / ENOTFOUND / permission… → **query failed** (hard failure)
# The old `npm view … 2>/dev/null || true` collapsed both into an empty string, so a network blip
# read as "not published" and the root cause was lost (the historical E415 incident was this class).
# Inlined 2026-11-28: it used to be scripts/_npmview.sh sourced by several gate scripts; only this
# one is left, and a 30-line shim with a single consumer is indirection, not sharing.
#   published → prints the version, rc=0 · not published → empty, rc=0 · failed → empty, rc=2
npm_version() {
  local pkg="$1" ver="${2:-}" spec out
  if [ -n "$ver" ]; then spec="$pkg@$ver"; else spec="$pkg"; fi
  if out=$(npm view "$spec" version --prefer-online 2>&1); then
    # --prefer-online: bypass the npm cache — an immediate post-publish recheck against the cache still
    # reports E404 for the just-published version (measured 2026-09-21: published, yet unqueryable) ⇒ false red.
    printf '%s' "$out"; return 0
  fi
  if printf '%s' "$out" | grep -qiE 'E404|no match found|not found|could not be found'; then
    return 0
  fi
  printf '%s\n' "npm query failed for $spec: $out" >&2
  return 2
}

TAG_ARG="${1:-}"
python3 - "$TAG_ARG" <<'PYEOF'
import json, os, re, subprocess, sys

def base_and_rc(v):
    """'0.1.7' -> ('0.1.7', False); '0.1.7rc1' / '0.1.7-rc.1' -> ('0.1.7', True)."""
    m = re.match(r'^(\d+\.\d+\.\d+)', v)
    return (m.group(1) if m else None, bool(re.search(r'rc', v, re.I)))

fail = []
VERS = {}
DEPS = {}
pyproj = re.search(r'^version = "([^"]+)"', open('pyproject.toml').read(), re.M).group(1)
pyinit = re.search(r'__version__ = "([^"]+)"', open('pysdk/aimail/__init__.py').read()).group(1)
if pyproj != pyinit:
    fail.append(f'PyPI dual-source drift: pyproject={pyproj} pysdk={pyinit}')
print(f'[L1] pyproject={pyproj} pysdk={pyinit}')
py_base, py_rc = base_and_rc(pyproj)

tag = sys.argv[1] if len(sys.argv) > 1 else ''
if not tag:
    # Only tags with the **same base** as the local version are considered; when several share the base (e.g. v0.1.12 and v0.1.12-rc.2)
    # **prefer the one whose shape matches the local version** (stable → exact vX.Y.Z, rc → vX.Y.Z-rc.N).
    # The original used `git tag --sort=-v:refname` to take the "latest", but git's version sort places
    # '0.1.12-rc.2' **after** '0.1.12' ⇒ a stable release would read the stale rc tag and falsely report
    # "release-type mismatch" (measured false-red on v0.1.12, 2026-09-21).
    out = subprocess.run(['git', 'tag', '-l', 'v*'], capture_output=True, text=True).stdout
    cands = [t for t in out.split() if re.match(r'^v\d', t)]
    same = [t for t in cands if base_and_rc(t[1:])[0] == py_base]
    if same:
        exact = [t for t in same if base_and_rc(t[1:])[1] == py_rc]
        tag = (exact or same)[0]
if tag:
    t_base, t_rc = base_and_rc(tag[1:])
    print(f'[L1] tag {tag} base={t_base} rc={t_rc}')
    if t_base != py_base:
        fail.append(f'tag {tag} base {t_base} != PyPI base {py_base}')
    if t_rc != py_rc:
        fail.append(f'release-type mismatch: tag rc={t_rc} vs PyPI rc={py_rc} (dev=rc, go-live=stable)')

# Audit M-04: the four platform packages (native addons) are part of the same release and
# must carry exactly the main package's version. agent-aimail's optionalDependencies must
# point at those exact versions, otherwise `npm i agent-aimail@X` resolves addons that do
# not exist (or a mismatched one).
PLATFORMS = ['linux-x64', 'linux-arm64', 'darwin-arm64', 'win32-x64']
for p in ['agent-aimail'] + [f'agent-aimail-{x}' for x in PLATFORMS]:
    d = json.load(open(f'tssdk/packages/{p}/package.json'))
    v = d['version']
    b, rc = base_and_rc(v)
    if not b or rc is None:
        fail.append(f'{p} version {v} is not valid semver')
    VERS[p] = v
    DEPS[p] = set((d.get('dependencies') or {}).keys()) | set((d.get('optionalDependencies') or {}).keys())
    print(f'[L1] {p} {v} (base={b} rc={rc})')

_main = json.load(open('tssdk/packages/agent-aimail/package.json'))
_main_ver = _main['version']
_opt = _main.get('optionalDependencies') or {}
for _plat in PLATFORMS:
    _dep = f'@aimail/agent-aimail-{_plat}'
    if _dep not in _opt:
        fail.append(f'agent-aimail optionalDependencies missing {_dep}')
    elif _opt[_dep] != _main_ver:
        fail.append(f'{_dep} optionalDependency {_opt[_dep]} != agent-aimail {_main_ver}')
    if VERS.get(f'agent-aimail-{_plat}') != _main_ver:
        fail.append(f'platform package agent-aimail-{_plat} version {VERS.get(f"agent-aimail-{_plat}")} != agent-aimail {_main_ver}')
_extra = set(_opt) - {f'@aimail/agent-aimail-{x}' for x in PLATFORMS}
if _extra:
    fail.append(f'agent-aimail optionalDependencies has unexpected entries: {sorted(_extra)}')

# Audit D8: the workspace root package must stay private (it is not a publishable artifact). If it were
# mistakenly made publishable, a future `pnpm -r publish` would ship the wrong version and this gate would not catch it.
_root = json.load(open('tssdk/package.json'))
if not _root.get('private'):
    fail.append('tssdk/package.json must stay private (workspace root is not published)')
print(f"[L1] workspace root {_root.get('name')} {_root.get('version')} (private={bool(_root.get('private'))})")

_grp = {'agent-aimail'}
_ch = True
while _ch:
    _ch = False
    for _p, _ds in DEPS.items():
        if _p not in _grp and any(d in _grp or d.endswith('/mail-core') for d in _ds):
            _grp.add(_p); _ch = True
_gv = {VERS[p] for p in _grp if p in VERS}
if len(_gv) > 1:
    print('[L1] note (not a failure): versions within the closure group are independent ' + str(sorted(_gv)) + ' — owner decision 2026-10-07 ✓')
print(f'[L1] closure(mail-core) = {sorted(_grp)} versions={sorted(_gv)}')

# Desktop plugin (.piplug): the manifest is what a user installs, the package.json is what builds
# it. They drifted once (manifest 0.2.1 while the release was plugin-v0.2.2) and the published
# artifact claimed an older version, so the pair is checked here like every other version pair.
_pdir = 'tssdk/packages/aimail-desktop-plugin'
if os.path.isdir(_pdir):
    _pv = json.load(open(os.path.join(_pdir, 'package.json')))['version']
    _mv = json.load(open(os.path.join(_pdir, 'manifest.json')))['version']
    print(f'[L1] desktop-plugin package={_pv} manifest={_mv}')
    if _pv != _mv:
        fail.append(f'desktop-plugin version drift: package.json={_pv} manifest.json={_mv}')

if fail:
    print('[L1] FAIL: ' + '; '.join(fail))
    sys.exit(1)
print('[L1] PASS (versions aligned, release type consistent)')
PYEOF

echo "[L1] npm dependency-order gate (registry lookups may be slow)"
# ── Same-batch pending semantics ────────────────────────────────────────────────
# RELEASE_BATCH="agent-aimail-linux-x64,agent-aimail-linux-arm64,agent-aimail-darwin-arm64,agent-aimail-win32-x64,agent-aimail"
#   Comma-separated, ordered by **publish order**. Allowing one "dependency not on the registry yet" requires all three:
#     1) the dependency is in this batch list;
#     2) the dependency's position in the list is **earlier** than the depender's (publish-npm.sh publishes serially in the same order);
#     3) the dependency's local workspace version == the version resolved from the dependency declaration.
#   Missing any one ⇒ still red by the original criterion. **Not setting RELEASE_BATCH = exactly the original strict behavior**,
#   so CI / third-party callers are unaffected; the batch just makes "published in this same batch" explicit.
# Bash 3.2 (macOS) has no associative arrays, so the batch is kept in parallel indexed
# arrays (owner L-03 portability: this script is also run by hand on developer machines).
BATCH_NAMES=(); BATCH_POS=(); BATCH_VER=()
batch_pos() {
  local _n="$1" _i
  for _i in "${!BATCH_NAMES[@]}"; do
    if [ "${BATCH_NAMES[$_i]}" = "$_n" ]; then printf '%s' "${BATCH_POS[$_i]}"; return 0; fi
  done
  return 1
}
batch_ver() {
  local _n="$1" _i
  for _i in "${!BATCH_NAMES[@]}"; do
    if [ "${BATCH_NAMES[$_i]}" = "$_n" ]; then printf '%s' "${BATCH_VER[$_i]}"; return 0; fi
  done
  return 1
}
BATCH="${RELEASE_BATCH:-}"
if [ -n "$BATCH" ]; then
  while read -r _bn _bi _bv; do
    [ -n "$_bn" ] || continue
    BATCH_NAMES+=("$_bn"); BATCH_POS+=("$_bi"); BATCH_VER+=("$_bv")
  done < <(python3 - "$BATCH" <<'PY'
import json, os, sys
for i, n in enumerate([x.strip() for x in sys.argv[1].split(',') if x.strip()]):
    f = os.path.join('tssdk/packages', n, 'package.json')
    v = json.load(open(f))['version'] if os.path.isfile(f) else ''
    print(n, i, v)
PY
)
  echo "[L1] release batch declared (publish order): ${BATCH}"
fi
for p in agent-aimail; do
  dir="tssdk/packages/$p"
  ver=$(python3 -c "import json;print(json.load(open('$dir/package.json'))['version'])")
  # Audit P2: a query failure (network/registry) must be distinguished from "not published" (see npm_version above)
  if ! published=$(npm_version "$p" "$ver"); then
    echo "[L1] FAIL: registry query failed for $p@$ver"; exit 1
  fi
  if [ -n "$published" ]; then
    echo "  skip $p@$ver (already on registry)"
    continue
  fi
  deps=$(python3 -c "
import json
d = json.load(open('$dir/package.json'))
out = []
for group in ('dependencies', 'optionalDependencies'):
    for k, v in (d.get(group) or {}).items():
        if 'aimail' in k:
            out.append(f'{k}:{v}')
print(' '.join(out))")
  for dep in $deps; do
    dname="${dep%%:*}"; dspec="${dep#*:}"
    if [[ "$dspec" == workspace:* ]]; then
      dver=$(python3 -c "
import json, os
root = '$ROOT/tssdk/packages'
for sub in os.listdir(root):
    f = os.path.join(root, sub, 'package.json')
    if os.path.isfile(f):
        m = json.load(open(f))
        if m.get('name') == '$dname':
            print(m['version']); break")
    else
      dver="$dspec"  # concrete registry range, e.g. ^0.1.7
    fi
    dver="${dver#^}"; dver="${dver#~}"
    if ! ok=$(npm_version "$dname" "$dver"); then
      echo "[L1] FAIL: registry query failed for $dname@$dver"; exit 1
    fi
    if [ -z "$ok" ]; then
      base="${dname##*/}"
      if pos_dep=$(batch_pos "$base"); then
        pos_self=$(batch_pos "$p" || true)
        if [ -z "$pos_self" ]; then
          echo "[L1] FAIL: $p@$ver depends on $dname@$dver (declared in batch) but $p itself is not in RELEASE_BATCH"
          exit 1
        fi
        if [ "$pos_dep" -ge "$pos_self" ]; then
          echo "[L1] FAIL: batch order wrong: $p(pos=$pos_self) depends on $dname(pos=$pos_dep) — dependency must come earlier"
          exit 1
        fi
        bver=$(batch_ver "$base" || true)
        if [ "$bver" != "$dver" ]; then
          echo "[L1] FAIL: $p@$ver declares $dname@$dver but the batch has $dname@$bver"
          exit 1
        fi
        echo "  pending(batch[$pos_dep<$pos_self]): $p deps $dname@$dver (not on registry yet; lands earlier in this batch)"
        continue
      fi
      echo "[L1] FAIL: $p@$ver depends on $dname@$dver which is NOT on the registry"
      exit 1
    fi
    echo "  ok: $p deps $dname@$dver (published)"
  done
done
echo "[L1] PASS"
