#!/usr/bin/env python3
"""L2 fixture support: explicitly provision one Host in a host profile home.

Normal host startup only opens the Host; the test harness must provide that first
explicit initialization. The host's SDK is imported from the interpreter running this
script (the host venv in the L2 images). `--if-missing` makes multi-phase journeys
idempotent; a corrupt/partial state still fails closed in the host's own open call.

usage: python host_init.py <host-home> [--if-missing] [--trust-roots-file FILE]
"""
from __future__ import annotations

import json
import os
import sys


def main(argv: list[str]) -> int:
    if_missing = "--if-missing" in argv
    trust_roots_file = None
    if "--trust-roots-file" in argv:
        index = argv.index("--trust-roots-file")
        if index + 1 >= len(argv):
            print("missing value for --trust-roots-file", file=sys.stderr)
            return 2
        trust_roots_file = argv[index + 1]
        argv = argv[:index] + argv[index + 2 :]
    positional = [arg for arg in argv if arg != "--if-missing"]
    if len(positional) != 1:
        print(
            "usage: python host_init.py <host-home> [--if-missing] [--trust-roots-file FILE]",
            file=sys.stderr,
        )
        return 2
    home = os.path.abspath(os.path.expanduser(positional[0]))
    state = os.path.join(home, ".aimail-host", "host-state.json")
    if if_missing and os.path.exists(state):
        print(json.dumps({"initialized": False, "reason": "existing"}))
        return 0
    from aimail.com.host_identity import initialize_host_identity

    identity = initialize_host_identity(home, trust_roots_file=trust_roots_file)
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
