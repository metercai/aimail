#!/usr/bin/env python3
"""Fixture-side gateway client for the L2/L3 harness.

Independent of the SDK under test on purpose: provisioning/asserting the fixture
must not go through the code being gated. Implements the v1 API signature
(same canonical algorithm as pysdk.aimail_base.compute_api_signature).

subcommands
  apply   --gateway URL --email E --name N --agentname A --domain D
          -> prints {"address":..., "activation_code":...}
  wl      --gateway URL --key ADMIN --identity SID --system SID --addr A --sender S
          -> creates a bidirectional whitelist entry (fixture convenience)
  code    --gateway URL --key ADMIN --identity SID --system SID --domain D --addr A
          -> batch address activation code (admin/batch path; for negative tests)
"""
import argparse
import hashlib
import hmac
import json
import sys
import time
import urllib.error
import urllib.parse
import urllib.request


def sign(api_key: str, method: str, path: str, body: bytes) -> dict:
    if not api_key:
        return {}
    key_hash = hashlib.sha256(api_key.encode()).hexdigest()
    ts = str(int(time.time() * 1000))
    base = f"{method.upper()}\n{path}\n{ts}\n{hashlib.sha256(body).hexdigest()}"
    sig = hmac.new(key_hash.encode(), base.encode(), hashlib.sha256).hexdigest()
    return {"X-Api-Timestamp": ts, "X-Api-Signature": sig}


def call(gateway, method, path, body=None, key="", identity=""):
    data = b"" if body is None else json.dumps(body).encode()
    headers = {"content-type": "application/json"}
    if key:
        headers.update(sign(key, method, path, data))
        if identity:
            headers["X-Api-Identity"] = identity
    req = urllib.request.Request(gateway + path, data=data if method != "GET" else None,
                                 headers=headers, method=method)
    try:
        with urllib.request.urlopen(req, timeout=30) as r:
            raw = r.read()
            return r.status, (json.loads(raw) if raw else {})
    except urllib.error.HTTPError as e:
        raw = e.read()
        try:
            return e.code, json.loads(raw) if raw else {}
        except Exception:
            return e.code, {"body": raw.decode("utf-8", "replace")[:400]}


def inbox(gateway, email):
    q = urllib.parse.urlencode({"email": email})
    return call(gateway, "GET", f"/api/v1/public/mock-inbox?{q}")[1]


def _codes_in(text):
    """Six-digit codes, the one right after "verification code" FIRST.

    A plain `\b\d{6}\b` sweep also matches timestamps/ids in the same body, and the check endpoint
    burns an attempt per rejection — measured 2026-11-29: hermes failed verify-check with a single
    candidate that was not the code while dsh/deerflow happened to get the right one first.
    """
    import re
    ctx = re.findall(r"(?:verification code|code)\D{0,24}(\d{6})", text, re.I)
    rest = [c for c in re.findall(r"\b\d{6}\b", text)]
    out = []
    for c in ctx + rest:
        if c not in out:
            out.append(c)
    return out


def _apply_once(a):
    """Send one code, then wait (bounded) for it to show up and pass the check.

    Sources, in cost order: the SMTP sink spool (a local file the relay writes), then the gateway's
    mock inbox (404 on this build — kept as a secondary, it is authoritative when a deployment has
    it). The wait is DEADLINE based: an attempt counter multiplied by per-call timeouts turned one
    stuck gateway into a 15-minute hang (measured 2026-11-29).
    """
    import re as _re, time as _t
    st, body = call(a.gateway, "POST", "/api/v1/public/email-verify/send",
                    {"email": a.email, "name": a.name})
    if st not in (200, 201, 204):
        # 429 here is the gateway's per-email send cooldown: re-sending cannot help, and doing it
        # anyway turned one fixture hiccup into four GAPs (measured 2026-11-29).
        return {"ok": False, "stage": "verify-send", "status": st, "body": body}
    deadline = _t.time() + 60
    box = {}
    while _t.time() < deadline:
        codes = []
        if a.spool:
            try:
                txt = open(a.spool, errors="replace").read()
            except FileNotFoundError:
                txt = ""
            # The sink separates records with `---AIMAIL-MESSAGE---` (tests/env/lib/smtp_sink.py).
            # Splitting on header lines merged neighbouring messages, so codes from OTHER addresses
            # leaked in and every candidate was wrong (measured 2026-11-29: three candidates, none
            # accepted). Newest record first: the current code is the last one written.
            for block in reversed(txt.split("---AIMAIL-MESSAGE---")):
                if a.email in block:
                    codes += _codes_in(block)
        if not codes:
            box = inbox(a.gateway, a.email)
            for m in box.get("messages", []):
                if not isinstance(m, dict):
                    continue
                for cand in (m.get("text"), m.get("body"), m.get("html")):
                    if cand:
                        codes += _codes_in(str(cand))
        seen, cands = set(), []
        for c in codes:
            if c not in seen:
                seen.add(c); cands.append(c)
        for c in cands[:3]:                # the endpoint has a small attempt budget
            st2, body2 = call(a.gateway, "POST", "/api/v1/public/apply-address",
                              {"email": a.email, "name": a.name, "agentname": a.agentname,
                               "domain": a.domain, "email_verify_code": c})
            if st2 == 201 and body2.get("activation_code"):
                return {"ok": True, "address": body2["address"],
                        "activation_code": body2["activation_code"]}
            if st2 not in (400, 403, 422):     # a real error, not "wrong/expired code"
                return {"ok": False, "stage": "apply", "status": st2, "body": body2}
        _t.sleep(1)
    return {"ok": False, "stage": "verify-check", "inbox": box, "candidates": cands[:3]}


def cmd_apply(a):
    return _apply_once(a)


def cmd_wl(a):
    st, body = call(a.gateway, "POST", "/api/v1/whitelists",
                    {"system_id": a.system, "domain_addr": a.addr,
                     "direction": "all", "value": a.sender,
                     "description": "qa fixture"}, key=a.key, identity=a.identity)
    return {"ok": st in (200, 201), "status": st, "body": body}


def cmd_code(a):
    st, body = call(a.gateway, "POST", "/api/v1/admin/activation-codes/batch",
                    {"code_type": "address", "system_id": a.system, "domain": a.domain,
                     "email_address": a.addr, "count": 1},
                    key=a.key, identity=a.identity)
    codes = (body or {}).get("codes") or []
    return {"ok": st == 200 and bool(codes), "status": st,
            "code": codes[0] if codes else None, "body": body}


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("cmd", choices=["apply", "wl", "code"])
    ap.add_argument("--gateway", default="http://127.0.0.1:18080")
    ap.add_argument("--email", default=""); ap.add_argument("--name", default="QA User")
    ap.add_argument("--agentname", default="qaagent"); ap.add_argument("--domain", default="test.local")
    ap.add_argument("--key", default=""); ap.add_argument("--identity", default="")
    ap.add_argument("--system", default=""); ap.add_argument("--addr", default="")
    ap.add_argument("--sender", default="")
    ap.add_argument("--spool", default="")
    a = ap.parse_args()
    fn = {"apply": cmd_apply, "wl": cmd_wl, "code": cmd_code}[a.cmd]
    out = fn(a)
    print(json.dumps(out))
    return 0 if out.get("ok") else 1


if __name__ == "__main__":
    sys.exit(main())
