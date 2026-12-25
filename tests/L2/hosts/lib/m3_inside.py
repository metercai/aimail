#!/usr/bin/env python3
"""M3 L2 host-side stage orchestrator (runs INSIDE the host container).

It drives the shipped SDK handlers through ``m3_direct.{mjs,py}`` and then observes the host's own
consumer state — never a mock, never a model turn:

  s10  send a sealed ``restricted`` mail with one attachment to this host's own address, then prove
       the live host pipeline received it: ledger inbound/ack, the sealed envelope opened
       (``did/slots.json``), the LOCAL inner-signature selfcheck accepted (``did/gateway.json``),
       and the plaintext body + decrypted attachment reached the HOST's own session store.
  s11  redeem a genuinely new activation code in an isolated home, then authenticate to the gateway
       with a DID-signed request from that new address. Records the binding fields, the absence of
       an agent API key row and the gateway's HMAC policy (management-plane HMAC is separate auth).
  s12  send the same plain signed mail and compare the gateway's ``did.results`` with the SDK's
       local verdict (status files). When the gateway has ``recipient_binding`` enabled it also
       re-injects the signed outbound MIME with a mismatched SMTP envelope (headers keep To+Cc; the
       envelope carries only the host address) and records the gateway's decision.

The case scripts read the JSON this writes; this file makes no PASS/RED decision.
"""
import argparse
import glob
import hashlib
import hmac
import json
import os
import random
import re
import shutil
import smtplib
import sqlite3
import subprocess
import sys
import time
import urllib.parse
import urllib.request
from email.message import EmailMessage

SCRIPT_DIR = os.path.dirname(os.path.abspath(__file__))


def jload(path, default=None):
    try:
        with open(path, encoding="utf-8") as handle:
            return json.load(handle)
    except Exception:
        return default


def write_json(path, value):
    with open(path, "w", encoding="utf-8") as handle:
        json.dump(value, handle, indent=2, sort_keys=True, default=str)
        handle.write("\n")
    try:
        os.chmod(path, 0o644)
    except OSError:
        pass


def run_json(cmd, env=None, timeout=120):
    merged = os.environ.copy()
    merged.update(env or {})
    proc = subprocess.run(cmd, env=merged, capture_output=True, text=True, timeout=timeout)
    lines = [line for line in proc.stdout.splitlines() if line.strip()]
    parsed = None
    if lines:
        try:
            parsed = json.loads(lines[-1])
        except Exception:
            parsed = None
    return {
        "ok": bool(parsed and parsed.get("ok") is not False) and proc.returncode == 0,
        "json": parsed,
        "stdout": proc.stdout[-4000:],
        "stderr": proc.stderr[-4000:],
        "returncode": proc.returncode,
    }


def find_binding(home, email):
    want = str(email or "").strip().lower()
    fallback = None
    for path in sorted(glob.glob(os.path.join(home, "systems", "*", "*", "agentmail.json"))):  # contract-allowed: in-container fixture glob
        doc = jload(path)
        if not isinstance(doc, dict):
            continue
        if want and str(doc.get("email") or "").strip().lower() == want:
            return doc, path
        if fallback is None:
            fallback = (doc, path)
    return None if want else fallback


def ledger_files(home):
    return sorted(glob.glob(os.path.join(home, "systems", "*", "*", "agentmail.log")))


def ledger_events(home):
    out = []
    for path in ledger_files(home):
        try:
            with open(path, encoding="utf-8", errors="replace") as handle:
                for line in handle:
                    line = line.strip()
                    if not line:
                        continue
                    try:
                        out.append(json.loads(line))
                    except Exception:
                        continue
        except OSError:
            continue
    return out


def ack_count(home):
    return sum(1 for row in ledger_events(home) if row.get("event") == "ack")


def inbound_count(home, subject):
    return sum(
        1
        for row in ledger_events(home)
        if row.get("event") in ("inbound", "dispatch")
        and (not subject or row.get("subject") == subject)
    )


def wait_for(fn, seconds, interval=1.0):
    deadline = time.time() + seconds
    while time.time() < deadline:
        try:
            value = fn()
        except Exception:
            value = None
        if value:
            return value
        time.sleep(interval)
    return None


def normalize_mid(value):
    return str(value or "").strip().strip("<>").strip()


def safe_mid(value):
    cleaned = "".join(ch if (ch.isalnum() or ch in "._-@") else "_" for ch in normalize_mid(value))
    trimmed = cleaned.strip(".")
    return trimmed or "unnamed"


def snapshot_for(home, mid):
    want = normalize_mid(mid)
    # The pull service's ServiceConfig carries no system_id today, so the kernel's records land at
    # systems/<address>/mail (one level); some hosts/older bindings also produce systems/<sid>/<address>/mail.
    patterns = (
        os.path.join(home, "systems", "*", "*", "mail", "*", "in-*.json"),
        os.path.join(home, "systems", "*", "mail", "*", "in-*.json"),
    )
    paths = []
    for pattern in patterns:
        paths.extend(sorted(glob.glob(pattern)))  # contract-allowed: in-container fixture glob
    for path in paths:
        doc = jload(path)
        if isinstance(doc, dict) and normalize_mid(doc.get("message_id")) == want:
            return doc, path
    return None


def clean_address(email):
    return re.sub(r"[^\w.\-]", "_", str(email or "").strip().lower())


def address_dirs(home, email):
    clean = clean_address(email)
    out = []
    out.extend(sorted(glob.glob(os.path.join(home, "systems", "*", clean))))  # contract-allowed: in-container fixture glob
    out.extend(sorted(glob.glob(os.path.join(home, "systems", clean))))  # contract-allowed: in-container fixture glob
    return out


def read_json_if(path):
    return jload(path) if path and os.path.isfile(path) else None


def scan_roots_for(roots, needle):
    """Find a byte string in the host's OWN stores (never the SDK's outbound snapshot).

    The mailbox tree (`.aimail`) is excluded on purpose: the sender-side outbound snapshot contains
    the plaintext this fixture just sent and would be a false positive. Finding it in the host's
    session/transcript store is the end-to-end fact this stage needs.
    """
    needle_b = needle.encode("utf-8")
    hits = []
    skip_parts = ("/.aimail/", "/node_modules/", "/.venv/", "/site-packages/", "/.git/", "/__pycache__/")
    for root in roots:
        if not root or not os.path.isdir(root):
            continue
        for dirpath, dirnames, filenames in os.walk(root):
            if any(part in dirpath for part in skip_parts) or dirpath.endswith("/.aimail"):
                dirnames[:] = []
                continue
            for name in filenames:
                path = os.path.join(dirpath, name)
                try:
                    size = os.path.getsize(path)
                except OSError:
                    continue
                if size > 40 * 1024 * 1024:
                    continue
                try:
                    with open(path, "rb") as handle:
                        blob = handle.read()
                except OSError:
                    continue
                found = needle_b in blob
                if not found and ".zstd" in name:
                    # dsh's session transcript is zstd-compressed (session.v4.jsonl.zstd). The image
                    # has no zstd CLI, but its Node 22 zlib can decode the frame — otherwise a
                    # correctly decrypted body would read as "never reached the host".
                    script = (
                        "const z=require('zlib');const c=[];"
                        "process.stdin.on('data',d=>c.push(d)).on('end',()=>{"
                        "try{process.stdout.write(z.zstdDecompressSync(Buffer.concat(c)))}"
                        "catch(e){process.exit(1)}})"
                    )
                    try:
                        proc = subprocess.run(
                            ["node", "-e", script], input=blob, capture_output=True, timeout=20
                        )
                        found = proc.returncode == 0 and needle_b in proc.stdout
                    except Exception:
                        found = False
                if found:
                    hits.append(path)
                    if len(hits) >= 5:
                        return hits
    return hits


def temp_files_with_sha(sha):
    hits = []
    for root in ("/tmp", "/var/tmp"):
        if not os.path.isdir(root):
            continue
        for dirpath, _dirnames, filenames in os.walk(root):
            for name in filenames:
                path = os.path.join(dirpath, name)
                try:
                    if os.path.getsize(path) > 40 * 1024 * 1024:
                        continue
                    with open(path, "rb") as handle:
                        digest = hashlib.sha256(handle.read()).hexdigest()
                except OSError:
                    continue
                if digest == sha:
                    hits.append(path)
    return hits


def probe_mail(home, email, mid, subject, body_canary, ack_baseline, host_roots,
               attachment_sha=None, attachment_canary=None, timeout=180, scan_host=True):
    found = find_binding(home, email)
    leaf = os.path.dirname(found[1]) if found else None
    wait_for(lambda: ack_count(home) > ack_baseline, timeout)
    snap = wait_for(lambda: snapshot_for(home, mid), 30)
    doc = snap[0] if snap else None
    path = snap[1] if snap else None
    status = None
    slots = None
    status_path = None
    slots_path = None
    for candidate in address_dirs(home, email):
        if status is None and os.path.isfile(os.path.join(candidate, "did", "gateway.json")):
            status = read_json_if(os.path.join(candidate, "did", "gateway.json"))
            status_path = os.path.join(candidate, "did", "gateway.json")
        if slots is None and os.path.isfile(os.path.join(candidate, "did", "slots.json")):
            slots = read_json_if(os.path.join(candidate, "did", "slots.json"))
            slots_path = os.path.join(candidate, "did", "slots.json")
    rejected_paths = [
        os.path.join(candidate, "did", "rejected", safe_mid(mid) + ".json")
        for candidate in address_dirs(home, email)
    ]
    rejected_paths = [p for p in rejected_paths if os.path.isfile(p)]
    rejected = bool(rejected_paths)
    body = str((doc or {}).get("body") or "")
    did = (doc or {}).get("did") if isinstance((doc or {}).get("did"), dict) else {}
    enc = did.get("enc") if isinstance(did.get("enc"), dict) else {}
    sealed_meta = {}
    if enc:
        try:
            envelope = json.loads(body)
            sealed_meta = {
                "level": envelope.get("level"),
                "slots": envelope.get("slots") or [],
            }
        except Exception:
            sealed_meta = {"parse": "failed"}
    binding_doc = found[0] if found else {}
    primary_keys = read_json_if(os.path.join(leaf, "did", "keys", "primary.json")) if leaf else None
    host_hits = scan_roots_for(host_roots, body_canary) if (body_canary and scan_host) else []
    if body_canary and scan_host and not host_hits:
        # The host writes its session transcript asynchronously (and dsh compresses/flushes it on
        # its own schedule), so a single read right after the ack can miss a body the host did
        # receive. Poll briefly before calling it missing.
        waited = wait_for(lambda: scan_roots_for(host_roots, body_canary), 20, 2.0)
        host_hits = waited or []
    temp_hits = temp_files_with_sha(attachment_sha) if attachment_sha else []
    attachment_host_hits = (
        scan_roots_for(host_roots, attachment_canary) if attachment_canary else []
    )
    snapshot_attachments = (doc or {}).get("attachments")
    # H-04 removed the old system-temp plaintext write, so the delivered attachment now lives
    # in the SDK's recipient store named by this inbound snapshot. Check those exact paths
    # (never the sender's outbound .aimail tree) for the sent hash/canary.
    inbound_attachment_hits = []
    for att_path in snapshot_attachments if isinstance(snapshot_attachments, list) else []:
        if not isinstance(att_path, str):
            continue
        try:
            if os.path.getsize(att_path) > 40 * 1024 * 1024:
                continue
            data = open(att_path, "rb").read()
        except OSError:
            continue
        if (
            (attachment_sha and hashlib.sha256(data).hexdigest() == attachment_sha)
            or (attachment_canary and attachment_canary.encode("utf-8") in data)
        ):
            inbound_attachment_hits.append(att_path)
    return {
        "inbound_snapshot": bool(doc),
        "snapshot_path": path,
        "snapshot_message_id": normalize_mid((doc or {}).get("message_id")),
        "snapshot_to": (doc or {}).get("to"),
        "snapshot_body_len": len(body),
        "snapshot_body_is_canary": bool(body_canary and body_canary in body),
        "snapshot_body_is_sealed": bool(enc),
        "snapshot_did_enc": enc,
        "snapshot_sealed": sealed_meta,
        "snapshot_from": (doc or {}).get("from"),
        "primary_keys": primary_keys,
        "snapshot_gateway_results": did.get("results"),
        "snapshot_attachments": snapshot_attachments if isinstance(snapshot_attachments, list) else [],
        "inbound_attachment_decrypted_hits": inbound_attachment_hits,
        "inbound_attachment_decrypted": bool(inbound_attachment_hits),
        "sdk_gateway_status": status,
        "sdk_gateway_status_path": status_path,
        "sdk_slots_status": slots,
        "sdk_slots_status_path": slots_path,
        "sdk_rejected_copy": rejected,
        "sdk_rejected_path": rejected_paths[0] if rejected else None,
        "host_body_canary_hits": host_hits,
        "host_body_canary_found": bool(host_hits),
        "temp_attachment_sha_hits": temp_hits,
        "temp_attachment_decrypted": bool(temp_hits),
        "host_attachment_canary_hits": attachment_host_hits,
        "attachment_decrypted": bool(temp_hits or attachment_host_hits or inbound_attachment_hits),
        "ack_count": ack_count(home),
        "inbound_count_for_subject": inbound_count(home, subject),
        "ledger_events": [
            row for row in ledger_events(home)
            if row.get("subject") == subject or row.get("event") == "ack"
        ][-20:],
    }


def drivers(args):
    if args.kind == "ts":
        return [args.node or "node", os.path.join(SCRIPT_DIR, "m3_direct.mjs")]
    return [args.py or "python3", os.path.join(SCRIPT_DIR, "m3_direct.py")]


def driver_env(args, home, extra=None):
    env = {"AIMAIL_HOME": home}
    if args.kind == "ts":
        env["TSSDK_DIST"] = args.dist or ""
    env.update(extra or {})
    return env


def call_driver(args, mode, payload, home=None, timeout=120, extra_env=None):
    target = home or args.home
    arg_path = os.path.join(args.out, "m3_args_%s_%d.json" % (mode, random.randint(0, 10**9)))
    write_json(arg_path, payload)
    cmd = drivers(args) + [mode, arg_path]
    result = run_json(cmd, env=driver_env(args, target, extra_env), timeout=timeout)
    os.unlink(arg_path)
    return result


def gateway_health(gateway):
    try:
        with urllib.request.urlopen(gateway.rstrip("/") + "/health", timeout=10) as reply:
            return json.loads(reply.read().decode("utf-8"))
    except Exception as exc:  # noqa: BLE001
        return {"error": str(exc)}


def gateway_db_facts(gateway_db, email):
    facts = {"available": bool(gateway_db and os.path.isfile(gateway_db))}
    if not facts["available"]:
        return facts
    try:
        con = sqlite3.connect("file:%s?mode=ro" % gateway_db, uri=True)
        rows = con.execute(
            "select domain_addr, scopes, category, is_active from api_keys where lower(domain_addr)=?",
            (email.lower(),),
        ).fetchall()
        facts["api_key_rows_for_address"] = [
            {"domain_addr": r[0], "scopes": r[1], "category": r[2], "is_active": r[3]} for r in rows
        ]
        facts["api_key_row_count_for_address"] = len(rows)
        con.close()
    except Exception as exc:  # noqa: BLE001
        facts["error"] = str(exc)
    return facts


def stage_s10(args):
    email = args.email
    token = "%08x" % random.getrandbits(32)
    subject = "L2 s10 sealed %s" % token
    body_canary = "s10-body-canary-%s" % token
    attachment_canary = "s10-attachment-canary-%s" % token
    # H-05: outbound attachments resolve only under the active binding's workspace (falling
    # back to the process cwd when the binding has none). The old fixture wrote the source
    # under /out, which is deliberately outside that boundary and now fails before send.
    host_cfg = (find_binding(args.home, args.email) or ({}, None))[0]
    workspace = str(host_cfg.get("workspace_path") or "").strip()
    workspace = os.path.abspath(workspace) if workspace else args.out
    os.makedirs(workspace, exist_ok=True)
    attachment_path = os.path.join(workspace, "s10_attachment_%s.txt" % token)
    with open(attachment_path, "w", encoding="utf-8") as handle:
        handle.write("attachment payload %s\n" % attachment_canary)
    attachment_sha = hashlib.sha256(open(attachment_path, "rb").read()).hexdigest()
    # S10 is a self-send driven by a helper process. On hosts whose gateway/agent runs as a
    # less-privileged user, the helper's root-owned outbound meta/attachment directories under
    # the shared home block the host from writing its own inbound copy (Hermes: EPERM on
    # mail/meta/99 and the inbound attachment stays metadata). The production sender and
    # receiver are separate homes/processes; isolate the sender home the same way. The helper
    # may run as the host's less-privileged user (OpenClaw does), so /var is not a writable
    # choice; /tmp is, and the sender home is removed before the probe scans /tmp.
    sender_home = "/tmp/aimail-s10-sender-%s" % token
    shutil.rmtree(sender_home, ignore_errors=True)
    os.makedirs(sender_home, mode=0o700)
    os.chmod(sender_home, 0o700)
    try:
        for name in os.listdir(args.home):
            if name in ("mail", "logs", "cache", "tmp"):
                continue
            src = os.path.join(args.home, name)
            dst = os.path.join(sender_home, name)
            if os.path.isdir(src) and not os.path.islink(src):
                shutil.copytree(src, dst)
            else:
                shutil.copy2(src, dst)
        baseline = ack_count(args.home)
        send = call_driver(args, "send", {
            "home": sender_home,
            "dist": args.dist,
            "email": email,
            "to": email,
            "subject": subject,
            "body": "sealed body %s" % body_canary,
            "attachment": attachment_path,
            "security_level": "restricted",
            "cwd": workspace,
        })
    finally:
        shutil.rmtree(sender_home, ignore_errors=True)
    # The source file lives in the host workspace (possibly inside a scanned host root). It is
    # known sender-side plaintext, not evidence of decryption; remove it before probing so the
    # host-store canary scan cannot count the attachment we ourselves just wrote.
    try:
        os.unlink(attachment_path)
    except OSError:
        pass
    result = (send.get("json") or {}).get("result") or {}
    mid = result.get("message_id")
    evidence = {
        "stage": "s10",
        "email": email,
        "subject": subject,
        "body_canary": body_canary,
        "attachment_canary": attachment_canary,
        "attachment_path": attachment_path,
        "attachment_sha256": attachment_sha,
        "send": {"ok": send.get("ok"), "result": result, "stdout": send.get("stdout"), "stderr": send.get("stderr")},
        "ack_baseline": baseline,
    }
    if not mid:
        evidence["probe"] = None
        return evidence
    evidence["probe"] = probe_mail(
        args.home, email, mid, subject, body_canary, baseline, args.host_roots,
        attachment_sha=attachment_sha, attachment_canary=attachment_canary,
    )
    evidence["message_id"] = normalize_mid(mid)
    return evidence


def stage_s11(args):
    out = args.out
    addr_file = os.path.join(out, "s11_addr")
    code_file = os.path.join(out, "s11_code")
    addr = open(addr_file, encoding="utf-8").read().strip() if os.path.isfile(addr_file) else ""
    code = open(code_file, encoding="utf-8").read().strip() if os.path.isfile(code_file) else ""
    evidence = {
        "stage": "s11",
        "new_address": addr,
        "code_issued": bool(code),
        "isolated_home": os.path.join(out, "s11home"),
    }
    if not addr or not code:
        evidence["error"] = "s11 address/code were not provisioned by the harness"
        return evidence
    iso = os.path.join(out, "s11home")
    if os.path.isdir(iso):
        shutil.rmtree(iso)
    os.makedirs(iso, exist_ok=True)
    host_cfg = (find_binding(args.home, args.email) or ({}, None))[0]
    workspace = host_cfg.get("workspace_path") or "/root/ws"
    bind = call_driver(args, "bind", {
        "home": iso,
        "dist": args.dist,
        "code": code,
        "email": addr,
        "gateway": args.gateway,
        "workspace": workspace,
        "address_model": "single",
        # A direct driver runs beside the live host process, which owns the did-sdk Host main
        # lock. Reuse the host's already-known identity instead of trying to open the main home.
        "host_did": host_cfg.get("host_did") or "",
        "host_id": host_cfg.get("host_id") or "",
    }, home=iso)
    evidence["bind"] = {
        "ok": bind.get("ok"),
        "result": (bind.get("json") or {}).get("result"),
        "stderr": bind.get("stderr"),
    }
    found = find_binding(iso, addr)
    binding = found[0] if found else None
    binding_path = found[1] if found else None
    if binding:
        keep = {
            key: binding.get(key)
            for key in (
                "email", "system_id", "host_did", "workspace_path", "did_mail",
                "key_agreement_public_key", "did_anchor_id", "did_issuer",
                "expires_at", "binding_source",
            )
        }
        keep["has_api_key"] = bool(binding.get("api_key"))
        keep["binding_path"] = binding_path
        evidence["binding"] = keep
        write_json(os.path.join(out, "s11_binding.json"), keep)
    else:
        evidence["binding"] = None
    did = call_driver(args, "did-request", {
        "home": iso,
        "dist": args.dist,
        "email": addr,
        "gateway": args.gateway,
        "method": "GET",
        "path": "/api/v1/whoami",
    }, home=iso)
    evidence["did_request"] = {
        "ok": did.get("ok"),
        "json": did.get("json"),
        "stderr": did.get("stderr"),
    }
    evidence["health"] = gateway_health(args.gateway)
    evidence["gateway_db"] = gateway_db_facts("/gw/storage/aimail.db", addr)
    return evidence


def spool_raw_for(spool, subject, timeout=90):
    deadline = time.time() + timeout
    while time.time() < deadline:
        try:
            text = open(spool, "rb").read().decode("utf-8", "replace")
        except OSError:
            text = ""
        for block in text.split("---AIMAIL-MESSAGE---"):
            if subject not in block:
                continue
            # The sink prefixes two envelope lines (From:/To:) before the raw MIME; drop them.
            lines = block.lstrip("\r\n").split("\r\n")
            if len(lines) < 3:
                continue
            raw = "\r\n".join(lines[2:]).rstrip("\r\n") + "\r\n"
            return raw
        time.sleep(1)
    return None


def spool_record_count(spool):
    try:
        return open(spool, "rb").read().count(b"---AIMAIL-MESSAGE---")
    except OSError:
        return 0


def gw_admin_call(gateway, method, path, body=None):
    key = os.environ.get("M3_GW_ADMIN", "")
    identity = os.environ.get("M3_GW_SID", "")
    if not key:
        return 0, {"error": "M3_GW_ADMIN not set"}
    data = b"" if body is None else json.dumps(body).encode()
    key_hash = hashlib.sha256(key.encode()).hexdigest()
    ts = str(int(time.time() * 1000))
    base = "%s\n%s\n%s\n%s" % (method.upper(), path, ts, hashlib.sha256(data).hexdigest())
    sig = hmac.new(key_hash.encode(), base.encode(), hashlib.sha256).hexdigest()
    headers = {
        "content-type": "application/json",
        "X-Api-Timestamp": ts,
        "X-Api-Signature": sig,
    }
    if identity:
        headers["X-Api-Identity"] = identity
    req = urllib.request.Request(
        gateway.rstrip("/") + path,
        data=data if method.upper() != "GET" else None,
        headers=headers,
        method=method.upper(),
    )
    try:
        with urllib.request.urlopen(req, timeout=30) as response:
            raw = response.read()
            return response.status, (json.loads(raw) if raw else {})
    except Exception as exc:  # noqa: BLE001 - evidence records the failure
        return 0, {"error": "%s: %s" % (type(exc).__name__, exc)}


def gw_system_domain_rows(db_path):
    rows = []
    try:
        con = sqlite3.connect("file:%s?mode=ro" % db_path, uri=True)
        try:
            for row in con.execute("SELECT id, system_id, domain_addr, is_active FROM system_domains"):
                rows.append({"id": row[0], "system_id": row[1], "domain_addr": row[2], "is_active": row[3]})
        finally:
            con.close()
    except Exception:
        pass
    return rows


def smtp_raw_exchange(email, smtp_port, mail_from, rcpt_to, message_text, timeout=60):
    """Drive one SMTP transaction and record every server reply (fixture diagnostics)."""
    import socket
    transcript = []
    code = 0
    reply = ""
    try:
        with socket.create_connection(("127.0.0.1", int(smtp_port)), timeout=timeout) as sock:
            sock.settimeout(timeout)
            reader = sock.makefile("rb")

            def read_reply():
                first = reader.readline()
                if not first:
                    return "", 0
                lines = [first]
                if len(first) >= 4 and first[3:4] == b"-":
                    while True:
                        nxt = reader.readline()
                        if not nxt:
                            break
                        lines.append(nxt)
                        if len(nxt) >= 4 and nxt[3:4] == b" ":
                            break
                text = b"".join(lines).decode("utf-8", "replace")
                digits = "".join(ch for ch in text[:3] if ch.isdigit())
                return text, int(digits) if len(digits) == 3 else 0

            def send(command, expect_code=None):
                nonlocal code, reply
                if isinstance(command, str):
                    command = command.encode()
                sock.sendall(command)
                text, code = read_reply()
                transcript.append({"command": command[:120].decode("utf-8", "replace").splitlines()[0] if command else "", "reply": text, "code": code})
                return code, text

            send("", None)  # greeting
            send("EHLO l2-fixture.local\r\n")
            send("MAIL FROM:<%s>\r\n" % mail_from)
            send("RCPT TO:<%s>\r\n" % rcpt_to)
            send("DATA\r\n")
            normalized = message_text.replace("\r\n", "\n").replace("\n", "\r\n")
            if not normalized.endswith("\r\n"):
                normalized += "\r\n"
            data = b""
            for line in normalized.encode("utf-8", "replace").splitlines(keepends=True):
                if line.startswith(b"."):
                    line = b"." + line
                data += line
            data += b".\r\n"
            data_code, data_reply = send(data)
            # The data_end error response leaves the mailin FSM in the DATA state (an error response
            # keeps the current state), so a following QUIT is read as more message data and never
            # answered. Only QUIT after a 2xx DATA; never overwrite the DATA verdict with QUIT.
            if data_code < 400:
                send("QUIT\r\n")
            code, reply = data_code, data_reply
    except Exception as exc:  # noqa: BLE001
        transcript.append({"error": "%s: %s" % (type(exc).__name__, exc)})
        reply = "%s: %s" % (type(exc).__name__, exc)
        code = 0
    return {"code": code, "reply": reply, "transcript": transcript}


def s12_recipient_binding_check(args, email, evidence):
    binding_mode = str((evidence.get("gateway_health") or {}).get("recipient_binding") or "off")
    if binding_mode == "off":
        return
    # A valid DID-signed sender on THIS single gateway is an internal domain; the SMTP inbound
    # anti-loop rule rejects it. The envelope-vs-header mismatch is therefore exercised with an
    # external SMTP sender (unsigned) so recipient_binding itself is observable; the signed
    # same-mail verdict matrix is the part tied to the SDK verdict. Recorded, not hidden.
    mismatch_token = "%08x" % random.getrandbits(32)
    mismatch_subject = "L2 s12 mismatch %s" % mismatch_token
    mismatch_body = "s12 mismatch body %s" % mismatch_token
    sink = args.sink or "l2-s12-sink@example.com"
    message = EmailMessage()
    message["From"] = "ext-sender@example.com"
    message["To"] = email
    message["Cc"] = sink
    message["Subject"] = mismatch_subject
    message["Message-ID"] = "<%s@example.com>" % mismatch_token
    message.set_content(mismatch_body)
    smtp = smtp_raw_exchange(email, args.smtp_port, "ext-sender@example.com", email, message.as_string(), timeout=120) if args.smtp_port else {"code": 0, "reply": "", "transcript": []}
    time.sleep(3)
    gateway_log = ""
    try:
        gateway_log = open("/gw/gateway.log", encoding="utf-8", errors="replace").read()
    except OSError:
        pass
    evidence["recipient_binding_check"] = {
        "sender": "ext-sender@example.com",
        "signed": False,
        "expected_header": {"to": [email], "cc": [sink]},
        "expected_envelope": [email],
        "mismatch_subject": mismatch_subject,
        "smtp": smtp,
        "gateway_log_envelope_mismatch": "envelope_mismatch" in gateway_log,
        "note": "single-gateway L2 cannot re-inject a valid internal DID-signed sender (SMTP anti-loop); recipient_binding is exercised with an external unsigned SMTP sender",
    }


def stage_s12_external(args, email, health):
    token = "%08x" % random.getrandbits(32)
    subject = "L2 s12 base %s" % token
    body = "s12 base body %s" % token
    evidence = {
        "stage": "s12",
        "email": email,
        "subject": subject,
        "body_canary": body,
        "gateway_health": health,
        "did_mode": health.get("did_mode"),
        "recipient_binding": health.get("recipient_binding"),
        "entry_path": "smtp",
        "external_smtp": True,
    }
    rows = gw_system_domain_rows("/gw/storage/aimail.db")
    host_row = next((row for row in rows if str(row.get("domain_addr", "")).lower() == email.lower()), None)
    domain = email.rsplit("@", 1)[-1].lower()
    domain_row = next((row for row in rows if str(row.get("domain_addr", "")).lower() == domain), None)
    evidence["fixture_rows"] = {"host": host_row, "domain": domain_row}
    if not host_row or not domain_row:
        evidence["error"] = "system_domains fixture rows not found"
        return evidence
    qhost = urllib.parse.quote(host_row["id"], safe="")
    qdomain = urllib.parse.quote(domain_row["id"], safe="")

    def restore_domain():
        sid = urllib.parse.quote(str(domain_row.get("system_id", "")), safe="")
        st, resp = gw_admin_call(
            args.gateway,
            "POST",
            "/api/v1/admin/systems/%s/domains" % sid,
            {"id": domain_row["id"], "domain": domain},
        )
        evidence["restore_domain"] = {"status": st, "body": resp}
    # Make the host address and its bare domain non-internal for the SDK send: the outbound copy
    # then goes to the external SMTP sink with its real To header and signed body, instead of an
    # internal API copy.
    st, resp = gw_admin_call(args.gateway, "PUT", "/api/v1/admin/system-domains/" + qhost, {"is_active": False})
    evidence["deactivate_host"] = {"status": st, "body": resp}
    # The outbound SMTP sender also skips recipients whose *bare domain* row exists
    # (loopback prevention), independent of is_active, so remove that row for the send.
    sd0, dr0 = gw_admin_call(args.gateway, "DELETE", "/api/v1/admin/system-domains/" + qdomain)
    evidence["delete_domain_before_send"] = {"status": sd0, "body": dr0, "id": domain_row["id"]}
    send = {}
    raw = None
    mid = None
    try:
        send = call_driver(args, "send", {
            "home": args.home,
            "dist": args.dist,
            "email": email,
            "to": email,
            "subject": subject,
            "body": body,
            "security_level": "plain",
        })
        result = (send.get("json") or {}).get("result") or {}
        mid = result.get("message_id")
        if mid:
            raw = spool_raw_for("/gw/mail.spool", subject, timeout=120)
    finally:
        st2, resp2 = gw_admin_call(args.gateway, "PUT", "/api/v1/admin/system-domains/" + qhost, {"is_active": True})
        evidence["reactivate_host"] = {"status": st2, "body": resp2}
    evidence["send"] = {"ok": send.get("ok"), "result": (send.get("json") or {}).get("result") or {}, "stderr": send.get("stderr")}
    if not mid or not raw:
        restore_domain()
        evidence["error"] = "no signed outbound MIME captured for SMTP injection"
        evidence["probe"] = None
        return evidence
    baseline = ack_count(args.home)
    smtp = {"code": 0, "reply": "", "sent": False}
    if args.smtp_port:
        try:
            client = smtplib.SMTP("127.0.0.1", int(args.smtp_port), timeout=120)
            client.ehlo()
            code, reply = client.mail(email)
            if code >= 400:
                raise RuntimeError("MAIL FROM refused: %s" % reply)
            code, reply = client.rcpt(email)
            if code >= 400:
                raise RuntimeError("RCPT TO refused: %s" % reply)
            code, reply = client.data(raw)
            client.quit()
            smtp = {"code": int(code), "reply": reply.decode("utf-8", "replace") if isinstance(reply, bytes) else str(reply), "sent": True}
        except Exception as exc:  # noqa: BLE001
            smtp = {"code": 0, "reply": "%s: %s" % (type(exc).__name__, exc), "sent": False}
    evidence["smtp_injection"] = smtp
    evidence["ack_baseline"] = baseline
    evidence["message_id"] = normalize_mid(mid)
    restore_domain()
    if smtp.get("code") == 250:
        evidence["probe"] = probe_mail(
            args.home, email, mid, subject, body, baseline, args.host_roots, scan_host=False
        )
    else:
        evidence["probe"] = None
    return evidence


def stage_s12(args):
    email = args.email
    health = gateway_health(args.gateway) or {}
    if os.environ.get("M3_S12_EXTERNAL", "0") == "1" and os.environ.get("M3_GW_ADMIN"):
        evidence = stage_s12_external(args, email, health)
    else:
        evidence = stage_s12_internal(args, email, health)
    s12_recipient_binding_check(args, email, evidence)
    return evidence

def stage_s12_internal(args, email, health):
    email = args.email
    token = "%08x" % random.getrandbits(32)
    subject = "L2 s12 base %s" % token
    body = "s12 base body %s" % token
    baseline = ack_count(args.home)
    send = call_driver(args, "send", {
        "home": args.home,
        "dist": args.dist,
        "email": email,
        "to": email,
        "subject": subject,
        "body": body,
        "security_level": "plain",
    })
    result = (send.get("json") or {}).get("result") or {}
    mid = result.get("message_id")
    evidence = {
        "stage": "s12",
        "email": email,
        "subject": subject,
        "body_canary": body,
        "gateway_health": health,
        "did_mode": health.get("did_mode"),
        "recipient_binding": health.get("recipient_binding"),
        "send": {"ok": send.get("ok"), "result": result, "stderr": send.get("stderr")},
        "ack_baseline": baseline,
    }
    if not mid:
        evidence["probe"] = None
        return evidence
    evidence["message_id"] = normalize_mid(mid)
    # s12 judges the SDK inbound payload's body (snapshot); the host's transcript encoding is
    # host-specific and can be huge/zstd'd, so do not scan it here.
    evidence["probe"] = probe_mail(
        args.home, email, mid, subject, body, baseline, args.host_roots, scan_host=False
    )
    return evidence



def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--out", default="/out")
    ap.add_argument("--home", required=True)
    ap.add_argument("--kind", choices=["ts", "py"], required=True)
    ap.add_argument("--dist", default="")
    ap.add_argument("--node", default="node")
    ap.add_argument("--py", default="python3")
    ap.add_argument("--email", required=True)
    ap.add_argument("--gateway", required=True)
    ap.add_argument("--stages", default="")
    ap.add_argument("--host-roots", default="")
    ap.add_argument("--smtp-port", default="")
    ap.add_argument("--sink", default="l2-s12-sink@example.com")
    args = ap.parse_args()
    args.host_roots = [part for part in args.host_roots.split(":") if part]
    os.makedirs(args.out, exist_ok=True)
    stages = args.stages.split()
    for stage in stages:
        target = os.path.join(args.out, "%s.json" % stage)
        try:
            if stage == "s10":
                value = stage_s10(args)
            elif stage == "s11":
                value = stage_s11(args)
            elif stage == "s12":
                value = stage_s12(args)
            else:
                value = {"stage": stage, "error": "unknown stage"}
        except Exception as exc:  # noqa: BLE001 - the case script classifies, not this helper
            value = {"stage": stage, "error": "%s: %s" % (type(exc).__name__, exc)}
        write_json(target, value)


if __name__ == "__main__":
    main()
