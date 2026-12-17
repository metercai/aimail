#!/usr/bin/env python3
"""L3: require an M3 DID-only agent binding (no agent api_key fallback)."""
from __future__ import annotations

import argparse
import json
import sys

REQUIRED = (
    "email",
    "gateway_url",
    "agent_system_id",
    "did_mail",
    "did_api",
    "did_anchor_id",
    "did_api_anchor_id",
)


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("binding")
    ap.add_argument("--quiet", action="store_true")
    args = ap.parse_args()

    try:
        with open(args.binding, encoding="utf-8") as fh:
            b = json.load(fh)
    except Exception as exc:  # noqa: BLE001 - the shell classifier is the gate
        print(f"binding unreadable: {exc}", file=sys.stderr)
        return 1

    if not isinstance(b, dict):
        print("binding is not a JSON object", file=sys.stderr)
        return 1

    missing = [k for k in REQUIRED if not str(b.get(k) or "").strip()]
    problems = [f"missing {missing}"] if missing else []
    if b.get("api_key"):
        problems.append("legacy agent api_key is present")
    if b.get("webhook_url"):
        problems.append("webhook_url is present")
    if str(b.get("agent_system_id") or "").strip() and not str(
        b["agent_system_id"]
    ).startswith("z6Mk"):
        problems.append("agent_system_id is not a bare client did:key")
    for key in ("did_mail", "did_api"):
        value = str(b.get(key) or "").strip()
        if value and not value.startswith("did:key:"):
            problems.append(f"{key} is not a did:key")
    did_mail = str(b.get("did_mail") or "").strip()
    did_api = str(b.get("did_api") or "").strip()
    if did_mail and did_api and did_mail == did_api:
        problems.append("mail-signing and api-access DID must be distinct")

    if problems:
        print("binding incomplete: " + "; ".join(problems), file=sys.stderr)
        return 1
    if not args.quiet:
        print(
            "binding complete: "
            f"{b['email']} did_mail={did_mail} did_api={did_api} "
            f"anchors={b['did_anchor_id']},{b['did_api_anchor_id']}"
        )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
