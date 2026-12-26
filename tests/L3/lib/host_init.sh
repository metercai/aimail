#!/usr/bin/env bash
# L3 host-adapter provisioning for did-sdk v8.
#
# Normal host startup only opens the host's did-sdk Host state. The first Host must be
# explicitly initialized by the host-native setup command, so the L3 journeys call the
# installed SDK's host-init after the agent's bootstrap and before the restarted host
# process opens it:
#
#   TypeScript hosts: <installed package>/bin/host-init.mjs --host-home <home> --if-missing
#   Python hosts:     python -m aimail.tools.aimail_agent host-init --host-home <home> ...
#
# The Host home is the host adapter's profile/gateway-instance root (not AIMAIL_HOME):
# DSH $DSH_HOME/profiles/web, Pi ~/.pi, OpenClaw ~/.openclaw, Hermes HERMES_HOME.
# --if-missing makes re-entry idempotent (L3 cells start from a clean host home).
# --trust-roots-file carries this run's chain-owner attestation signer from the M3
# fixture; without it did-sdk falls back to its compiled bundle, which has no such signer.

l3_host_trust_roots_file() {
  local f="${L3_M3_GATEWAY_HOST_TRUST_ROOTS:-}"
  if [ -n "$f" ] && [ -f "$f" ]; then
    printf '%s\n' "$f"
    return 0
  fi
  if [ -n "${L3_M3_ATTESTATION_TRUST_ROOT:-}" ] && [ -n "${WORK:-}" ]; then
    f="$WORK/host-trust-roots.json"
    printf '["%s"]' "$L3_M3_ATTESTATION_TRUST_ROOT" > "$f"
    printf '%s\n' "$f"
    return 0
  fi
  return 1
}

l3_host_init_node() {  # l3_host_init_node <host-home> <installed package.json|package dir>
  local home="$1" pkg="$2" root trust out rc
  case "$pkg" in
    */package.json) root="$(dirname "$pkg")" ;;
    *) root="$pkg" ;;
  esac
  if [ ! -f "$root/bin/host-init.mjs" ]; then
    printf 'host-init.mjs not found under %s\n' "$root"
    return 1
  fi
  trust="$(l3_host_trust_roots_file || true)"
  if [ -n "$trust" ]; then
    out="$(node "$root/bin/host-init.mjs" --host-home "$home" --if-missing --trust-roots-file "$trust" 2>&1)"
    rc=$?
  else
    out="$(node "$root/bin/host-init.mjs" --host-home "$home" --if-missing 2>&1)"
    rc=$?
  fi
  printf '%s\n' "$out"
  return "$rc"
}

l3_host_init_python() {  # l3_host_init_python <host-home> [python executable]
  local home="$1" py="${2:-python3}" trust out rc
  trust="$(l3_host_trust_roots_file || true)"
  if [ -n "$trust" ]; then
    out="$("$py" -m aimail.tools.aimail_agent host-init --host-home "$home" --if-missing --trust-roots-file "$trust" 2>&1)"
    rc=$?
  else
    out="$("$py" -m aimail.tools.aimail_agent host-init --host-home "$home" --if-missing 2>&1)"
    rc=$?
  fi
  printf '%s\n' "$out"
  return "$rc"
}
