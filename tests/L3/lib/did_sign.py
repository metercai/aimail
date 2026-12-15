#!/usr/bin/env python3
"""L3: obtain AIMail-HttpSig-v1 headers from the installed Python SDK (no local HMAC)."""
from __future__ import annotations

import argparse
import json
import os
import sys
from pathlib import Path


def gap(message: str) -> "NoReturn":  # type: ignore[name-defined]
    print(f"GAP: {message}", file=sys.stderr)
    raise SystemExit(2)


def under(path: Path, root: Path) -> bool:
    try:
        path.relative_to(root)
        return True
    except ValueError:
        return False


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--sdk-root", required=True, help="directory containing the aimail package")
    ap.add_argument("--home", required=True, help="AIMAIL_HOME holding the DID binding")
    ap.add_argument("--identity", required=True)
    ap.add_argument("--method", required=True)
    ap.add_argument("--path", required=True)
    args = ap.parse_args()

    sdk_root = Path(args.sdk_root).expanduser().resolve()
    os.environ["AIMAIL_HOME"] = args.home
    sys.path.insert(0, str(sdk_root))
    try:
        import aimail  # type: ignore
        from aimail.com import _ffi  # type: ignore
    except Exception as exc:  # noqa: BLE001
        gap(f"cannot import the installed Python SDK from {sdk_root}: {exc}")

    pkg = Path(aimail.__file__).resolve()
    if not under(pkg, sdk_root):
        gap(f"imported aimail from {pkg}, outside the host SDK root {sdk_root}")

    body = sys.stdin.buffer.read()
    try:
        raw = _ffi.signed_headers_json(
            args.identity,
            "",
            args.method,
            args.path,
            body if body else None,
            "{}",
        )
        headers = json.loads(raw)
    except Exception as exc:  # noqa: BLE001
        gap(f"the installed SDK could not sign with the local DID: {exc}")
    if not isinstance(headers, dict) or not headers:
        gap("the installed SDK returned no DID signature headers (local api-access key unavailable?)")
    sys.stdout.write(json.dumps(headers, separators=(",", ":")))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
