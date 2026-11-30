#!/usr/bin/env bash
# The user's SECOND message in the L3 activation interaction — ONE text for every host.
#
# Owner ruling 2026-11-30: the activation prompt and the interaction around it must not differ per
# host — every extra sentence is an extra interaction, and a host that needs one is a host that was
# being helped. The only per-host difference allowed is mechanical (dsh has to restart the host so
# the freshly installed plugin is in the booted tree), and that must not be spoken by the user.
#
# Turn 1 (identical everywhere) is the activation mail body verbatim (`$SPOOL.prompt.txt`).
# Turn 2 is this: the user says "continue" and repeats that same body verbatim.
set -uo pipefail

l3_turn2_prompt() {  # l3_turn2_prompt <activation-prompt-file> <out-file>
  local src="$1" out="$2"
  [ -f "$src" ] || return 1
  {
    printf 'Continue with the activation I sent you earlier — here is the activation prompt again:\n\n'
    cat "$src"
  } >"$out"
}
