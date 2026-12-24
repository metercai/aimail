#!/usr/bin/env python3
"""L3: require an M3 DID-only agent binding (no agent api_key fallback)."""
from __future__ import annotations

import argparse
import json
import re
import sqlite3
import sys
from pathlib import Path

REQUIRED = (
    "email",
    "gateway_url",
    "domain",
    "system_id",
    "host_did",
    "host_id",
    "workspace_binding",
    "did_mail",
    "key_agreement_public_key",
    "agent_id",
    "mapping_version",
    "did_anchor_id",
)


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("binding")
    ap.add_argument("--quiet", action="store_true")
    ap.add_argument("--gateway-db", help="Gateway SQLite DB: compare the authoritative AddressWorkspaceBinding row")
    ap.add_argument("--aimail-home", help="AIMAIL_HOME: verify the binding's Host SelfIdentity state")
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
    if str(b.get("host_did") or "").strip() and not str(
        b["host_did"]
    ).startswith("z6Mk"):
        problems.append("host_did is not a bare HostDID did:key")
    host_id = str(b.get("host_id") or "").strip()
    if host_id and not re.fullmatch(r"host_[0-9a-f]{64}", host_id):
        problems.append("host_id is not host_<64 lowercase hex>")
    workspace_binding = str(b.get("workspace_binding") or "").strip()
    if workspace_binding and not re.fullmatch(r"[0-9a-f]{64}", workspace_binding):
        problems.append("workspace_binding is not 64 lowercase hex")
    mapping_version = b.get("mapping_version")
    if (
        not isinstance(mapping_version, int)
        or isinstance(mapping_version, bool)
        or mapping_version <= 0
    ):
        problems.append("mapping_version is not a positive integer")
    did_mail = str(b.get("did_mail") or "").strip()
    if did_mail and not did_mail.startswith("did:key:"):
        problems.append("did_mail is not a did:key")
    key_agreement_public_key = str(b.get("key_agreement_public_key") or "").strip()
    if key_agreement_public_key:
        import base64
        if re.fullmatch(r"[A-Za-z0-9_-]{43}", key_agreement_public_key) is None:
            problems.append("key_agreement_public_key is not canonical unpadded base64url")
        else:
            try:
                decoded = base64.urlsafe_b64decode(key_agreement_public_key + "=")
            except Exception:  # noqa: BLE001
                decoded = b""
            if len(decoded) != 32 or not any(decoded):
                problems.append("key_agreement_public_key is not a 32-byte X25519 key")

    if args.gateway_db:
        try:
            db_path = Path(args.gateway_db)
            if not db_path.is_file():
                raise FileNotFoundError(f"gateway DB not found: {db_path}")
            con = sqlite3.connect(str(db_path), timeout=5)
            con.execute("PRAGMA query_only=ON")
            row = con.execute(
                "SELECT holder_host_id, workspace_binding, mapping_version, state, "
                "welcome_state, welcome_ready FROM address_workspace_binding "
                "WHERE lower(email_address)=lower(?)",
                (b.get("email", ""),),
            ).fetchone()
            con.close()
        except Exception as exc:  # noqa: BLE001 - report the DB as an unreadable authority
            problems.append(f"gateway binding row unreadable: {exc}")
        else:
            if row is None:
                problems.append("gateway has no address_workspace_binding row for this address")
            else:
                holder_host_id, ws_binding, mapping_version, state, welcome_state, welcome_ready = row
                if host_id and holder_host_id != host_id:
                    problems.append(
                        f"gateway holder_host_id {holder_host_id!r} != binding host_id {host_id!r}"
                    )
                if workspace_binding and ws_binding != workspace_binding:
                    problems.append("gateway workspace_binding != local binding")
                if isinstance(b.get("mapping_version"), int) and mapping_version != b["mapping_version"]:
                    problems.append(
                        f"gateway mapping_version {mapping_version!r} != binding mapping_version "
                        f"{b['mapping_version']!r}"
                    )
                if state != "active":
                    problems.append(f"gateway binding state is {state!r}, expected 'active'")
                if welcome_state == "none":
                    problems.append("gateway welcome_state is 'none' for a first activation")
                if welcome_ready not in (0, 1):
                    problems.append(f"gateway welcome_ready is {welcome_ready!r}")

    if args.aimail_home and host_id:
        identity_path = Path(args.aimail_home) / "hosts" / host_id / "self-identity.json"
        try:
            state_doc = json.loads(identity_path.read_text(encoding="utf-8"))
        except Exception as exc:  # noqa: BLE001
            problems.append(f"Host SelfIdentity state unreadable at {identity_path}: {exc}")
        else:
            identities = state_doc.get("identities") if isinstance(state_doc, dict) else None
            identity = identities.get(host_id) if isinstance(identities, dict) else None
            if not isinstance(identity, dict):
                problems.append(f"Host SelfIdentity state has no active identity for {host_id}")
            else:
                if identity.get("self_id") != host_id:
                    problems.append("Host SelfIdentity self_id != binding host_id")
                if identity.get("state") != "active":
                    problems.append(f"Host SelfIdentity state is {identity.get('state')!r}, expected 'active'")
                active = str(identity.get("active_did") or "").removeprefix("did:key:")
                if str(b.get("host_did") or "").removeprefix("did:key:") != active:
                    problems.append(
                        "binding host_did is not the current active HostDID in SelfIdentity state"
                    )

    if problems:
        print("binding incomplete: " + "; ".join(problems), file=sys.stderr)
        return 1
    if not args.quiet:
        print(
            "binding complete: "
            f"{b['email']} did_mail={did_mail} key_agreement_public_key={key_agreement_public_key} "
            f"provenance={b['host_id']}/{b['workspace_binding'][:12]}…"
            f"/v{b['mapping_version']} "
            f"anchor={b['did_anchor_id']}"
        )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
