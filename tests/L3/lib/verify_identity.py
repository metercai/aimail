#!/usr/bin/env python3
"""L3 identity-card/signature assertion, signed with the installed M3 SDK's DID.

The helper never reimplements the wire signature: it asks the host's installed SDK
(Python FFI or Node addon) for AIMail-HttpSig-v1 headers and sends the query + whoami
requests with those headers. Missing SDK/keystore state is a GAP (exit 2); a wrong or
missing identity card/signature remains a product failure (exit 1).
"""
from __future__ import annotations

import argparse
import json
import subprocess
import sys
import time
import urllib.error
import urllib.request
from pathlib import Path
from typing import NoReturn

REQUIRED_BINDING = (
    "email",
    "gateway_url",
    "host_did",
    "did_mail",
    "key_agreement_public_key",
    "host_id",
    "workspace_binding",
    "mapping_version",
    "did_anchor_id",
)
REQUIRED_HEADERS = (
    "x-aimail-did",
    "x-aimail-address",
    "x-aimail-timestamp",
    "x-aimail-nonce",
    "x-aimail-signature",
)


def gap(message: str) -> NoReturn:
    print(f"GAP: {message}", file=sys.stderr)
    raise SystemExit(2)


def fail(message: str) -> NoReturn:
    print(f"FAIL: {message}", file=sys.stderr)
    raise SystemExit(1)


def run_signer(args: argparse.Namespace, identity: str, method: str, path: str, body: bytes) -> dict:
    helper_dir = Path(__file__).resolve().parent
    if args.signer_kind == "node":
        cmd = [
            "node",
            str(helper_dir / "did_sign.mjs"),
            "--sdk-root",
            args.sdk_root,
            "--home",
            args.home,
            "--identity",
            identity,
            "--method",
            method,
            "--path",
            path,
        ]
    elif args.signer_kind == "py":
        cmd = [
            sys.executable,
            str(helper_dir / "did_sign.py"),
            "--sdk-root",
            args.sdk_root,
            "--home",
            args.home,
            "--identity",
            identity,
            "--method",
            method,
            "--path",
            path,
        ]
    else:
        gap(f"unknown --signer-kind {args.signer_kind!r}")

    proc = subprocess.run(
        cmd,
        input=body,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        timeout=90,
        check=False,
    )
    if proc.returncode != 0:
        detail = proc.stderr.decode("utf-8", "replace").strip()
        if detail:
            print(detail, file=sys.stderr)
        gap(
            f"{args.signer_kind} SDK signer failed with exit {proc.returncode} "
            f"(sdk_root={args.sdk_root}, home={args.home})"
        )
    try:
        headers = json.loads(proc.stdout.decode("utf-8"))
    except Exception as exc:  # noqa: BLE001
        gap(f"cannot parse signer output: {exc}")
    if not isinstance(headers, dict) or not headers:
        gap("signer returned no DID headers")
    return headers


def lower_headers(headers: dict) -> dict:
    return {str(k).lower(): str(v) for k, v in headers.items()}


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--gateway", required=True)
    ap.add_argument("--binding", required=True)
    ap.add_argument("--manager", required=True)
    ap.add_argument("--signer-kind", choices=("node", "py"), required=True)
    ap.add_argument("--sdk-root", required=True)
    ap.add_argument("--home", required=True)
    ap.add_argument("--whoami-poll-seconds", type=float, default=0.0)
    args = ap.parse_args()

    try:
        with open(args.binding, encoding="utf-8") as fh:
            b = json.load(fh)
    except Exception as exc:  # noqa: BLE001
        fail(f"binding unreadable: {exc}")
    if not isinstance(b, dict):
        fail("binding is not a JSON object")
    missing = [k for k in REQUIRED_BINDING if not str(b.get(k) or "").strip()]
    if missing:
        fail(f"binding missing DID fields: {missing} (keys: {sorted(b)})")
    email = str(b["email"]).strip()
    did_mail = str(b["did_mail"]).strip()
    key_agreement_public_key = str(b["key_agreement_public_key"]).strip()
    print(f"  agent address : {email}")
    print(f"  did_mail      : {did_mail}")
    print(f"  key agreement : {key_agreement_public_key}")

    def signed(method: str, path: str, body_obj=None):
        body = json.dumps(body_obj).encode("utf-8") if body_obj is not None else b""
        headers = run_signer(args, email, method, path, body)
        low = lower_headers(headers)
        missing_h = [h for h in REQUIRED_HEADERS if not low.get(h)]
        if missing_h:
            fail(f"SDK DID signer returned incomplete headers: missing {missing_h}")
        if not low["x-aimail-did"].startswith("did:key:"):
            fail(f"SDK DID signer returned a non-did:key DID: {low['x-aimail-did']}")
        if low["x-aimail-address"].strip().lower() != email.strip().lower():
            fail(
                "SDK DID signer returned address "
                f"{low['x-aimail-address']!r} for binding address {email!r}"
            )
        req = urllib.request.Request(
            args.gateway.rstrip("/") + path,
            data=body or None,
            method=method,
        )
        req.add_header("Content-Type", "application/json")
        for name, value in headers.items():
            req.add_header(str(name), str(value))
        try:
            with urllib.request.urlopen(req, timeout=30) as resp:
                return resp.status, json.load(resp)
        except urllib.error.HTTPError as exc:
            return exc.code, (exc.read() or b"").decode(errors="replace")
        except urllib.error.URLError as exc:
            return 0, {"error": f"network: {exc}"}

    marker = f"L3D2-{int(time.time())}"
    st, resp = signed(
        "POST",
        "/api/v1/send",
        {
            "to": args.manager,
            "subject": f"query {marker}",
            "markdown": f"query {marker}: identity + signature check",
        },
    )
    if st not in (200, 201, 202):
        fail(f"query mail send failed: HTTP {st} {str(resp)[:200]}")
    print(f"  query mail sent (HTTP {st})")

    deadline = time.monotonic() + max(0.0, args.whoami_poll_seconds)
    persona = ""
    sig = ""
    who = {}
    while True:
        st, who = signed("GET", "/api/v1/whoami")
        if st == 200:
            persona = str(who.get("agent_persona") or "").strip()
            sig = str(who.get("agent_signature") or "").strip()
            if persona and sig:
                break
        if time.monotonic() >= deadline:
            break
        if st != 200:
            print(f"  whoami retry: HTTP {st} {str(who)[:120]}")
        elif not persona or not sig:
            print("  whoami retry: identity card/signature not written yet")
        time.sleep(2)

    if st != 200:
        fail(f"whoami failed: HTTP {st} {str(who)[:200]}")
    print(f"  agent_persona    : {persona[:60] or '(empty)'}")
    print(f"  agent_signature  : {sig[:60] or '(empty)'}")
    if not persona or not sig:
        fail("identity card / signature not in effect after welcome approve")
    print("  ✓ identity card (persona) + email signature in effect")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
