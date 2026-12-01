#!/usr/bin/env bash
# run-mutants.sh — the bite test for L2.
#
# Every L2 assertion claims "if the product breaks this way, I go red". Until that is *observed*, the
# claim rests on history ("it was red once"). A mutant applies one surgical break to the product,
# runs only the row that should catch it, and demands the expected RED — then restores the file and
# proves the tree is clean again.
#
# Two things this is NOT:
#   * it is not a fuzz run: each mutant targets one clause and names the case/line that must flip;
#   * it must never leave the working tree dirty — restore is verified with `git diff --quiet`.
#
# Usage:
#   bash tests/L2/mutants/run-mutants.sh --list
#   bash tests/L2/mutants/run-mutants.sh                 # every mutant (slow: one L2 row each)
#   bash tests/L2/mutants/run-mutants.sh --only m02     # one or more ids
set -uo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO="$(cd "$HERE/../../.." && pwd)"
OUT_ROOT="${MUTANT_OUT:-/tmp/l2-mutants}"

MUTANTS=(
  "m01|c9-ack|py hermes|s1 s3|S3 delivery|no ack for it followed|C9: a delivery that is not acked must show up as RED, not as 'queued then acked'"
  "m02|c17-reason|ts dsh|s1 s6 s7|S7 session-gone|wants the downgrade named session-gone|C17: a redirect that is not recorded must show up as RED"
  "m03|c1-second-address|py hermes|s1 s4|S4 multi-address|reported as SUCCESS|C1: a refusal reported as success must show up as RED"
  "m04|c8-session-reuse|ts dsh|s1 s6|S6 threading|new host session|C8: a reply that forks the thread into a new session must show up as RED"
  "m05|c16-anchor-marker|ts dsh|s1 s8|S8 anchor isolation|anchor-moved|C16: an unrecorded re-rank must show up as RED"
)

list_mutants() {
  printf '%-6s %-22s %-10s %-12s %s\n' id name host stages "expected RED in"
  for entry in "${MUTANTS[@]}"; do
    IFS='|' read -r id name host stages case_name needle _why <<<"$entry"
    printf '%-6s %-22s %-10s %-12s %s :: %s\n' "$id" "$name" "$host" "$stages" "$case_name" "$needle"
  done
}

selected=("$@")
want() {
  [ ${#selected[@]} -eq 0 ] && return 0
  local id="$1"
  for s in "${selected[@]}"; do [ "$s" = "$id" ] && return 0; done
  return 1
}

[ "${1:-}" = "--list" ] && { list_mutants; exit 0; }
if [ "${1:-}" = "--only" ]; then shift; selected=("$@"); fi

mkdir -p "$OUT_ROOT"
fails=0
for entry in "${MUTANTS[@]}"; do
  IFS='|' read -r id name host stages case_name needle why <<<"$entry"
  want "$id" || continue
  script="$HERE/$id-$name.sh"
  printf '\n════ mutant %s (%s) — %s\n' "$id" "$name" "$why"
  if [ ! -f "$script" ]; then
    printf '   ✗ no script: %s\n' "$script"; fails=$((fails+1)); continue
  fi
  # The tree must be clean before a mutant runs: otherwise a failed restore is invisible.
  if ! git -C "$REPO" diff --quiet; then
    printf '   ✗ working tree is dirty before %s — refusing to mutate\n' "$id"
    fails=$((fails+1)); continue
  fi
  out="$OUT_ROOT/$id"
  rm -rf "$out"
  MUTANT_OUT="$out" MUTANT_HOST="$host" MUTANT_STAGES="$stages" \
  MUTANT_CASE="$case_name" MUTANT_NEEDLE="$needle" \
    bash "$script"
  rc=$?
  if ! git -C "$REPO" diff --quiet; then
    printf '   ✗ tree still dirty after %s — restore failed, fix before continuing\n' "$id"
    fails=$((fails+1))
  elif [ "$rc" -ne 0 ]; then
    printf '   ✗ mutant %s did NOT produce the expected red\n' "$id"
    fails=$((fails+1))
  else
    printf '   ✓ mutant %s produced the expected red and the tree is clean\n' "$id"
  fi
done

echo
if [ "$fails" -eq 0 ]; then
  echo "MUTANTS PASS — every exercise broke the product and the gate said so"
  exit 0
fi
echo "MUTANTS FAIL — $fails mutant(s) did not bite"
exit 1
