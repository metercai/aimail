#!/usr/bin/env python3
"""L3: wait for the Gateway's first successful claim-bearing pull.

The approved welcome trigger is server-side and only runs the automatic welcome after a
successful pull/stream/ack with the matching active workspace-binding claim. `welcome_ready`
is that persisted first-pull gate. A host that never arms a pull after the local binding
lands therefore never receives the automatic welcome; this helper makes that integration
failure explicit before the welcome timeout.
"""
from __future__ import annotations

import argparse
import sqlite3
import sys
import time
from pathlib import Path


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--db", required=True)
    ap.add_argument("--address", required=True)
    ap.add_argument("--timeout", type=float, default=45.0)
    args = ap.parse_args()

    deadline = time.monotonic() + max(0.0, args.timeout)
    last = ""
    while True:
        try:
            db_path = Path(args.db)
            if not db_path.is_file():
                raise sqlite3.OperationalError(f"gateway DB not found: {db_path}")
            con = sqlite3.connect(str(db_path), timeout=5)
            con.execute("PRAGMA query_only=ON")
            row = con.execute(
                "SELECT holder_host_id, workspace_binding, mapping_version, state, "
                "welcome_state, welcome_ready FROM address_workspace_binding "
                "WHERE lower(email_address)=lower(?)",
                (args.address,),
            ).fetchone()
            con.close()
        except sqlite3.Error as exc:
            last = f"gateway DB unreadable: {exc}"
            row = None
        if row is not None:
            host_id, ws_binding, mapping_version, state, welcome_state, welcome_ready = row
            last = (
                f"host_id={host_id} workspace_binding={str(ws_binding)[:12]}… "
                f"mapping_version={mapping_version} state={state} "
                f"welcome_state={welcome_state} welcome_ready={welcome_ready}"
            )
            if state != "active":
                print(f"first pull refused: binding is {state!r} ({last})", file=sys.stderr)
                return 1
            if welcome_ready == 1:
                if welcome_state not in ("pending", "sending", "sent"):
                    print(
                        f"first pull accepted but welcome_state is {welcome_state!r} ({last})",
                        file=sys.stderr,
                    )
                    return 1
                print(f"first claim-bearing pull accepted: welcome_ready=1 ({last})")
                return 0
        if time.monotonic() >= deadline:
            break
        time.sleep(min(1.0, max(0.0, deadline - time.monotonic())))
    print(
        f"no successful claim-bearing pull within {args.timeout:g}s; the Gateway's automatic "
        f"welcome is gated on this first pull: {last or 'no address_workspace_binding row'}",
        file=sys.stderr,
    )
    return 1


if __name__ == "__main__":
    raise SystemExit(main())
