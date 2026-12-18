#!/usr/bin/env python3
"""Release helper for the compiled chain-owner attestation trust root.

The SDK source carries two compile-time constants in
rust/crates/aimail-transport/src/attestation.rs:

  * PRODUCTION_ATTESTATION_TRUST_ROOT — injected before a release;
  * DEVELOPMENT_ATTESTATION_TRUST_ROOT — fixture fallback for dev/test builds.

Publish workflow `version` runs:

    python3 attestation-root.py check-release

The chain-owner signer is not finalized yet, so an empty production constant is NOT a
release blocker: `check-release` warns and the build falls back to the current test-environment
signer (`DEVELOPMENT_ATTESTATION_TRUST_ROOT`). An explicit invalid did:key still fails. When the
production signer is finalized, set it (and optionally run `check-release --strict` as a
strict gate):

    python3 attestation-root.py set did:key:z...

(or `set --from-env AIMAIL_PRODUCTION_ATTESTATION_ROOT`), then commits the source constant.
"""
from __future__ import annotations

import argparse
import os
import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent
SOURCE = ROOT / "rust/crates/aimail-transport/src/attestation.rs"

PRODUCTION_RE = re.compile(
    r'(pub const PRODUCTION_ATTESTATION_TRUST_ROOT: &str =\s*")([^"]*)(";)'
)
DEVELOPMENT_RE = re.compile(
    r'(pub const DEVELOPMENT_ATTESTATION_TRUST_ROOT: &str =\s*")([^"]*)(";)'
)

BASE58 = "123456789ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz"


def _read() -> tuple[str, str, str]:
    text = SOURCE.read_text(encoding="utf-8")
    production = PRODUCTION_RE.findall(text)
    development = DEVELOPMENT_RE.findall(text)
    if len(production) != 1 or len(development) != 1:
        raise SystemExit(
            f"FAIL: expected one production/development constant in {SOURCE}; "
            f"found production={len(production)} development={len(development)}"
        )
    return text, production[0][1], development[0][1]


def _decode_did_key(value: str) -> bytes:
    if not value.startswith("did:key:z"):
        raise ValueError("not a base58btc did:key (must start with did:key:z)")
    encoded = value[len("did:key:z") :]
    number = 0
    for char in encoded:
        if char not in BASE58:
            raise ValueError("invalid base58btc character in did:key")
        number = number * 58 + BASE58.index(char)
    raw = number.to_bytes((number.bit_length() + 7) // 8, "big")
    # Leading '1's in base58 represent leading zero bytes; Ed25519 did:key bytes are 34 bytes
    # beginning with multicodec 0xed 0x01, so a normal key has no leading zeros.
    if len(raw) != 34 or raw[:2] != b"\xed\x01":
        raise ValueError("did:key is not an Ed25519 public key (expected ed01 + 32 bytes)")
    return raw[2:]


def validate_did_key(value: str) -> None:
    _decode_did_key(value)


def _set_production(value: str) -> None:
    validate_did_key(value)
    text, _production, development = _read()
    if value == development:
        raise SystemExit("FAIL: refusing to set the development fixture key as production")
    updated, count = PRODUCTION_RE.subn(
        lambda match: match.group(1) + value + match.group(3), text, count=1
    )
    if count != 1:
        raise SystemExit("FAIL: production constant was not replaced exactly once")
    SOURCE.write_text(updated, encoding="utf-8")


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    sub = parser.add_subparsers(dest="command", required=True)
    sub.add_parser("show")
    sub.add_parser("check", help="validate non-empty constants; empty production is allowed (dev)")
    check_release = sub.add_parser(
        "check-release",
        help="validate production root; empty/dev warns, --strict makes it fail",
    )
    check_release.add_argument(
        "--strict",
        action="store_true",
        help="fail when the production constant is empty or the development fixture",
    )
    set_parser = sub.add_parser("set")
    set_parser.add_argument("value", nargs="?")
    set_parser.add_argument(
        "--from-env",
        metavar="NAME",
        help="read the did:key from this environment variable instead of the argument",
    )
    args = parser.parse_args()

    if args.command == "show":
        _text, production, development = _read()
        print(f"production:   {production or '<empty> (development fallback)'}")
        print(f"development:  {development}")
        return 0

    if args.command == "set":
        value = args.value
        if args.from_env:
            value = os.environ.get(args.from_env, "")
        if not value:
            raise SystemExit("FAIL: pass a did:key or --from-env NAME with a non-empty value")
        _set_production(value)
        print(f"production attestation root set to {value}")
        print("Commit rust/crates/aimail-transport/src/attestation.rs before releasing.")
        return 0

    _text, production, development = _read()
    validate_did_key(development)
    if production:
        validate_did_key(production)
    if args.command == "check":
        if production == development:
            print(
                "WARNING: production constant equals the development/test root; "
                "this is allowed until chain-owner is finalized"
            )
        print(
            "OK: production constant is "
            + ("set" if production else "empty (development fallback)")
        )
        return 0

    if not production:
        message = (
            "WARNING: PRODUCTION_ATTESTATION_TRUST_ROOT is empty; using the current "
            f"test-environment chain-owner root {development}. "
            "Set it with `python3 attestation-root.py set <did:key>` once chain-owner is finalized."
        )
        if args.strict:
            raise SystemExit(f"FAIL (strict): {message}")
        print(message)
        return 0
    if production == development:
        message = (
            "WARNING: PRODUCTION_ATTESTATION_TRUST_ROOT is the development/test root; "
            "releasing with the current test-environment chain-owner signer."
        )
        if args.strict:
            raise SystemExit(f"FAIL (strict): {message}")
        print(message)
        return 0
    print(f"OK: release attestation root = {production}")
    return 0


if __name__ == "__main__":
    try:
        sys.exit(main())
    except ValueError as error:
        raise SystemExit(f"FAIL: {error}") from error
