#!/usr/bin/env python3
"""slot_probe.py — C15: a second client on the same (AgentSystemId, Gateway) slot must get 409.

Contract §16 C15: "同 (AgentSystemId, Gateway) 第二客户端 409，第一个不受影响". The slot belongs to
the *gateway* (`http.rs`), so this probe runs from the harness against the shared gateway using the
host's own binding — the second client is simply a different `X-Aimail-Client` value.

What it reports (JSON on stdout):
  {"status": 409, "body": "…occupied…", "client": "<the id we presented>"}

Never guesses: an unreachable endpoint or a missing binding is reported as status 0 with an `error`
field, and the case records a GAP rather than a verdict.

Usage: python3 slot_probe.py --binding <binding.json> --client <id> [--timeout 10]
"""
from __future__ import annotations

import argparse
import json
import os
import sys
import urllib.error
import urllib.request

HERE = os.path.dirname(os.path.abspath(__file__))
REPO = os.path.abspath(os.path.join(HERE, "..", "..", "..", ".."))  # tests/L2/hosts/lib -> repo root
sys.path.insert(0, os.path.join(REPO, "python", "aimail"))

STREAM_PATH = "/api/v1/admin/pending/stream"


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--binding", required=True)
    ap.add_argument("--client", required=True)
    ap.add_argument("--timeout", type=float, default=10.0)
    a = ap.parse_args()

    try:
        cfg = json.load(open(a.binding, encoding="utf-8"))
    except Exception as e:  # noqa: BLE001
        print(json.dumps({"status": 0, "body": "", "error": "binding unreadable: %s" % e}))
        return 0

    gateway = str(cfg.get("gateway_url") or "").rstrip("/")
    api_key = str(cfg.get("api_key") or "")
    email = str(cfg.get("email") or "")
    asid = str(cfg.get("agent_system_id") or "")
    if not gateway or not api_key:
        print(json.dumps({"status": 0, "body": "", "error": "binding lacks gateway_url/api_key"}))
        return 0

    headers = {"Accept": "text/event-stream", "X-Aimail-Client": a.client}
    if email:
        headers["X-Api-Identity"] = email
    if asid:
        # The aggregation header rides on every leg; the gateway authorizes the AgentSystemId per
        # request, so the probe must present the same one the host uses.
        headers["X-Aimail-Agent-System-Id"] = asid
    try:
        from aimail_base import compute_api_signature  # the same signer the SDK uses

        headers.update(compute_api_signature(api_key, "GET", STREAM_PATH, b"") or {})
    except Exception as e:  # noqa: BLE001
        print(json.dumps({"status": 0, "body": "", "error": "cannot sign: %s" % e}))
        return 0

    req = urllib.request.Request(gateway + STREAM_PATH, headers=headers, method="GET")
    try:
        with urllib.request.urlopen(req, timeout=a.timeout) as resp:
            body = resp.read(200).decode("utf-8", "replace")
            print(json.dumps({"status": resp.status, "body": body, "client": a.client}))
    except urllib.error.HTTPError as e:
        try:
            body = e.read(400).decode("utf-8", "replace")
        except Exception:  # noqa: BLE001
            body = ""
        print(json.dumps({"status": e.code, "body": body, "client": a.client}))
    except Exception as e:  # noqa: BLE001
        print(json.dumps({"status": 0, "body": "", "error": "request failed: %s" % e,
                          "client": a.client}))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
