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
from pathlib import Path
import urllib.error
import urllib.request

HERE = os.path.dirname(os.path.abspath(__file__))
REPO = os.path.abspath(os.path.join(HERE, "..", "..", "..", ".."))  # tests/L2/hosts/lib -> repo root
sys.path.insert(0, os.path.join(REPO, "pysdk", "aimail"))

# Current transport (the per-address/system-scope endpoints answer 410 `pull_scope_retired`):
# agent-system stream, with an agent-scope key plus X-Aimail-Client-Id and X-Aimail-Anchor.
STREAM_PATH = "/api/v1/aimail-client/pending/stream"


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--binding", required=True)
    ap.add_argument("--client", required=True)
    ap.add_argument("--members", default="",
                    help="JSON list of {email, workspace_path} for every address of the group")
    ap.add_argument("--timeout", type=float, default=30.0)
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
    m3 = os.environ.get("L2_M3") == "1"
    if m3:
        site = os.environ.get("M3_PYTHONPATH") or ""
        home = os.environ.get("L2_M3_HOME") or os.environ.get("AIMAIL_HOME") or ""
        if not site or not home:
            print(json.dumps({"status": 0, "body": "", "error": "M3 probe requires M3_PYTHONPATH and a binding home"}))
            return 0
        sys.path.insert(0, site)
        os.environ["AIMAIL_HOME"] = home
    if not gateway or (not m3 and not api_key):
        print(json.dumps({"status": 0, "body": "", "error": "binding lacks gateway_url/api_key"}))
        return 0

    headers = {"Accept": "text/event-stream", "X-Aimail-Client": a.client}
    if email and not m3:
        headers["X-Api-Identity"] = email
    if asid:
        # Both headers ride every leg of the agent-system transport; the gateway authorizes the
        # AgentSystemId and the anchor claims per request, so the probe presents the same ones the host
        # does. The anchor claim is `email;sha256(anchor)` (contract §7.1) — without it the request is
        # rejected for the wrong reason and the probe would "prove" nothing about the slot.
        headers["X-Aimail-Client-Id"] = asid
        # The claim is `email;sha256(addr + "\x00" + anchor)` for EVERY address of the group
        # (contract §7.1). A multi-address host registers an anchor per address, and the gateway
        # refuses a partial claim with 403 `anchor_mismatch` naming the missing one (measured on
        # deerflow: the probe presented only the first address). `--members` supplies the group;
        # without it the single binding is the only member.
        import hashlib

        pairs = []
        if a.members:
            try:
                data = json.load(open(a.members, encoding="utf-8"))
            except Exception:
                data = []
            for member in data if isinstance(data, list) else []:
                e = str(member.get("email") or "").strip().lower()
                w = str(member.get("workspace_path") or "")
                if e and w:
                    pairs.append((e, w))
        if not pairs:
            anchor = str(cfg.get("workspace_path") or "")
            if email and anchor:
                pairs = [(email.lower(), anchor)]
        if pairs:
            headers["X-Aimail-Anchor"] = ",".join(
                "%s;%s" % (e, hashlib.sha256((e + "\u0000" + w).encode("utf-8")).hexdigest())
                for e, w in pairs
            )
    try:
        if m3:
            from aimail.com import _ffi

            extra = {k: v for k, v in headers.items() if not k.lower().startswith("x-api-")}
            headers.update(json.loads(_ffi.signed_headers_json(
                email, "", "GET", STREAM_PATH, b"", json.dumps(extra))))
        else:
            sys.path.insert(0, str(Path(__file__).resolve().parents[4] / "pysdk"))
            from aimail.com import _ffi  # the harness calls the legacy signer through the native core

            headers.update(_ffi.core_module().compute_api_signature(
                api_key, "GET", STREAM_PATH, b"") or {})
    except Exception as e:  # noqa: BLE001
        print(json.dumps({"status": 0, "body": "", "error": "cannot sign: %s" % e}))
        return 0

    req = urllib.request.Request(gateway + STREAM_PATH, headers=headers, method="GET")
    try:
        # Status is the whole answer. Reading the SSE body would block on a 200 until the first
        # heartbeat (or the timeout) and, worse, keep the slot held by this probe — the check must
        # not compete with the host beyond the one request it needs to make.
        resp = urllib.request.urlopen(req, timeout=a.timeout)
        status = resp.status
        resp.close()
        print(json.dumps({"status": status, "body": "", "client": a.client, "transport": "sse"}))
    except urllib.error.HTTPError as e:
        try:
            body = e.read(400).decode("utf-8", "replace")
        except Exception:  # noqa: BLE001
            body = ""
        print(json.dumps({"status": e.code, "body": body, "client": a.client, "transport": "sse"}))
    except Exception as e:  # noqa: BLE001
        print(json.dumps({"status": 0, "body": "", "error": "request failed: %s" % e,
                          "client": a.client}))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
