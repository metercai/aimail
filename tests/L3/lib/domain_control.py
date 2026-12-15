#!/usr/bin/env python3
"""Ensure an L3 domain exists and wait for its DomainControl TXT value.

The gateway's management endpoint is the one that creates the DomainControl anchor
in chain-owner and records the TXT value.  L3 needs the domain once per session;
the per-host journeys call this helper too, so it is idempotent: an existing
domain is accepted, and a concurrent duplicate POST is redriven through the
public status endpoint.  The helper prints only the TXT value on stdout; it is
captured by the gateway session and served by txt_dns.py.

Management authentication stays on the intentionally-retained system-key HMAC
surface; this is not an agent credential.
"""
from __future__ import annotations

import argparse
import hashlib
import hmac
import json
import sys
import time
import urllib.error
import urllib.request


def _txt_from_status(value: object) -> str:
    if not isinstance(value, dict):
        return ""
    nested = value.get("data")
    if isinstance(nested, dict) and "txt_value" in nested:
        value = nested
    return str(value.get("txt_value") or "").strip()


def _status(url: str) -> tuple[int, str, str]:
    req = urllib.request.Request(url, method="GET")
    try:
        with urllib.request.urlopen(req, timeout=15) as resp:
            raw = resp.read()
            try:
                body = json.loads(raw.decode("utf-8") or "{}")
            except ValueError:
                body = {}
            return resp.status, _txt_from_status(body), (raw[:400]).decode("utf-8", "replace")
    except urllib.error.HTTPError as exc:
        raw = exc.read() or b""
        return exc.code, "", raw[:400].decode("utf-8", "replace")
    except Exception as exc:  # noqa: BLE001 - the caller turns this into a GAP/FAIL
        return 0, "", str(exc)


def _post_domain(gateway: str, admin_key: str, system_id: str, domain: str) -> tuple[int, str]:
    path = f"/api/v1/admin/systems/{system_id}/domains"
    body = json.dumps({"id": domain, "domain": domain}).encode("utf-8")
    ts = str(int(time.time() * 1000))
    digest = hashlib.sha256(body).hexdigest()
    base = f"POST\n{path}\n{ts}\n{digest}"
    key = hashlib.sha256(admin_key.encode("utf-8")).hexdigest().encode("utf-8")
    signature = hmac.new(key, base.encode("utf-8"), hashlib.sha256).hexdigest()
    req = urllib.request.Request(
        gateway.rstrip("/") + path,
        data=body,
        method="POST",
        headers={
            "Content-Type": "application/json",
            "X-Api-Identity": system_id,
            "X-Api-Timestamp": ts,
            "X-Api-Signature": signature,
        },
    )
    try:
        with urllib.request.urlopen(req, timeout=20) as resp:
            return resp.status, (resp.read() or b"")[:400].decode("utf-8", "replace")
    except urllib.error.HTTPError as exc:
        return exc.code, (exc.read() or b"")[:400].decode("utf-8", "replace")
    except Exception as exc:  # noqa: BLE001
        return 0, str(exc)


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--gateway", required=True)
    ap.add_argument("--admin-key", required=True)
    ap.add_argument("--system-id", required=True)
    ap.add_argument("--domain", required=True)
    args = ap.parse_args()

    status_url = f"{args.gateway.rstrip('/')}/api/v1/domain-control/{args.domain}/status"
    code, txt, detail = _status(status_url)
    if code == 200 and txt:
        print(txt)
        return 0

    # Not there yet (or the row exists without its TXT): ask management to create it.  In M3 this
    # creates the DomainControl anchor in chain-owner and records the exact TXT value.
    code, detail = _post_domain(args.gateway, args.admin_key, args.system_id, args.domain)
    if code not in (200, 201):
        # Another host (or a previous attempt) may have won the race.  The status endpoint is
        # authoritative and is safe to query without management auth.
        print(f"domain create answered HTTP {code}: {detail}", file=sys.stderr)

    deadline = time.monotonic() + 20.0
    last = ""
    while True:
        scode, txt, detail = _status(status_url)
        if scode == 200 and txt:
            print(txt)
            return 0
        last = f"HTTP {scode}: {detail}"
        if time.monotonic() >= deadline:
            break
        time.sleep(0.25)

    print(
        "domain-control TXT unavailable for "
        f"{args.domain}: {last} (create HTTP {code}: {detail})",
        file=sys.stderr,
    )
    return 1


if __name__ == "__main__":
    raise SystemExit(main())
