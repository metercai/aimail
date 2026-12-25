#!/usr/bin/env python3
"""Deterministic M3 L2 host driver (Python SDK).

Same contract as lib/m3_direct.mjs: one operation per process, one JSON line on stdout, calling the
shipped handlers with the host HOME/profile context (no model turn):
  send        -> aimail.tools.aimail_tools.send_mail (security_level forwarded)
  bind        -> aimail.tools.aimail_tools.aimail_address (new address activation)
  did-request -> the SDK's DID HTTP headers for one request, then the request itself
"""
import glob
import json
import os
import sys


def find_binding(home, email):
    want = str(email or "").strip().lower()
    fallback = None
    for path in sorted(glob.glob(os.path.join(home, "systems", "*", "*", "agentmail.json"))):  # contract-allowed: in-container fixture glob
        try:
            with open(path, encoding="utf-8") as handle:
                doc = json.load(handle)
        except Exception:
            continue
        if want and str(doc.get("email") or "").strip().lower() == want:
            return doc, path
        if fallback is None:
            fallback = (doc, path)
    return None if want else fallback


def emit(value):
    print(json.dumps(value, default=str))


def main():
    mode = sys.argv[1]
    args = json.load(open(sys.argv[2], encoding="utf-8")) if len(sys.argv) > 2 else {}
    home = str(args.get("home") or os.environ.get("AIMAIL_HOME") or "")
    if home:
        os.environ["AIMAIL_HOME"] = home
    if args.get("host_home"):
        os.environ["AIMAIL_AGENT_HOME"] = str(args["host_home"])
    if args.get("address_model"):
        os.environ["AIMAIL_HOST_ADDRESS_MODEL"] = str(args["address_model"])
    if args.get("cwd"):
        os.chdir(str(args["cwd"]))

    from aimail.com import aimail_base as _base
    from aimail.tools import aimail_tools as _tools

    if mode == "send":
        found = find_binding(home, args.get("email"))
        if not found:
            raise RuntimeError("no binding for %s under %s" % (args.get("email"), home))
        cfg, _path = found
        # The host loaders stamp the binding's on-disk path as `_config_path`; send_mail derives the
        # binding directory (and therefore the DID signing key) from it. Without this the kernel
        # correctly refuses with "no local DID identity" even though the binding exists.
        cfg = dict(cfg)
        cfg.setdefault("_config_path", _path)
        _base.set_config_resolver(lambda: cfg)
        result = _tools.send_mail(
            to=args.get("to"),
            subject=args.get("subject") or "",
            body=args.get("body") or "",
            cc=args.get("cc"),
            attachments=[args["attachment"]] if args.get("attachment") else None,
            security_level=args.get("security_level") or "plain",
        )
        emit({"ok": True, "result": result})
    elif mode == "bind":
        cfg = {}
        for path in sorted(glob.glob(os.path.join(home, "systems", "*", "*", "agentmail.json"))):  # contract-allowed: in-container fixture glob
            try:
                cfg = json.load(open(path, encoding="utf-8"))
                break
            except Exception:
                continue
        asid = str(args.get("host_did") or cfg.get("host_did") or "")
        hostid = str(args.get("host_id") or cfg.get("host_id") or "")
        agent_home = str(os.environ.get("AIMAIL_AGENT_HOME") or "").strip()
        if agent_home:
            # Test fixture: this deterministic driver runs beside the live host main in a disposable
            # container. Drop the advisory main-lock file so the FFI can open the same Host home and
            # obtain the HostRuntime context needed for AddressHostBinding acceptance.
            try:
                os.unlink(os.path.join(agent_home, ".did_host", "home.lock"))
            except OSError:
                pass
        from aimail.com import host_identity as _asid
        identity = _asid.get_host_identity()
        asid = asid or str(identity.get("host_did") or "")
        hostid = hostid or str(identity.get("host_id") or "")
        _base.set_binding_context_provider(lambda: {
            "address_model": args.get("address_model") or "single",
            "host_did": asid,
            "host_id": hostid,
            "workspace_path": str(args.get("workspace") or cfg.get("workspace_path") or ""),
        })
        result = _tools.aimail_address(
            action="bind",
            code=args.get("code") or "",
            email=args.get("email") or "",
            gateway_url=args.get("gateway"),
        )
        found = find_binding(home, args.get("email"))
        emit({
            "ok": True,
            "result": result,
            "binding": found[0] if found else None,
            "binding_path": found[1] if found else None,
        })
    elif mode == "did-request":
        client = _tools._GatewayClient(args.get("gateway"), timeout=30, identity=args.get("email") or "")
        method = str(args.get("method") or "GET").upper()
        path = args.get("path")
        raw_body = None
        if args.get("body") is not None and method not in ("GET", "HEAD"):
            raw_body = json.dumps(args["body"]).encode("utf-8")
        headers = client.signed_headers(method, path, raw_body)
        result = client._request(method, path, body=args.get("body") if method not in ("GET", "HEAD") else None)
        summary = {}
        for key, value in (headers or {}).items():
            summary[key] = "<present>" if "signature" in key.lower() else value
        emit({"ok": True, "result": result, "headers": summary})
    else:
        raise RuntimeError("unknown mode %s" % mode)


try:
    main()
except Exception as exc:  # noqa: BLE001 - the harness reads one JSON line either way
    emit({"ok": False, "error": "%s: %s" % (type(exc).__name__, exc)})
