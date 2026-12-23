#!/usr/bin/env python3
"""L2 fixture support: explicitly provision one Host in a host profile home.

Normal host startup only opens the Host; the test harness must provide that first
explicit initialization. The host's SDK is imported from the interpreter running this
script (the host venv in the L2 images). `--if-missing` makes multi-phase journeys
idempotent; a corrupt/partial state still fails closed in the host's own open call.

usage: python host_init.py <host-home> [--if-missing]
"""
from __future__ import annotations

import json
import os
import sys


def main(argv: list[str]) -> int:
    if_missing = "--if-missing" in argv
    positional = [arg for arg in argv if arg != "--if-missing"]
    if len(positional) != 1:
        print("usage: python host_init.py <host-home> [--if-missing]", file=sys.stderr)
        return 2
    home = os.path.abspath(os.path.expanduser(positional[0]))
    state = os.path.join(home, ".aimail-host", "host-state.json")
    if if_missing and os.path.exists(state):
        print(json.dumps({"initialized": False, "reason": "existing"}))
        return 0
    from aimail.com.host_identity import initialize_host_identity

    identity = initialize_host_identity(home)
    print(
        json.dumps(
            {
                "initialized": True,
                "host_id": identity["host_id"],
                "host_did": identity["host_did"],
            }
        )
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main(sys.argv[1:]))
