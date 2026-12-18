"""Regression tests for the release-only H-03 compile-root helper."""
from __future__ import annotations

import importlib.util
import sys
from pathlib import Path

import pytest


ROOT = Path(__file__).resolve().parents[3]


def _load_tool():
    spec = importlib.util.spec_from_file_location("attestation_root_tool", ROOT / "attestation-root.py")
    assert spec and spec.loader
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


def _did_key(payload: bytes) -> str:
    alphabet = "123456789ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz"
    number = int.from_bytes(payload, "big")
    out = ""
    while number:
        number, remainder = divmod(number, 58)
        out = alphabet[remainder] + out
    return "did:key:z" + (out or alphabet[0])


def test_ed25519_did_key_validation_rejects_bad_material():
    tool = _load_tool()
    good = _did_key(b"\xed\x01" + bytes(range(32)))
    tool.validate_did_key(good)
    for bad in ("", "did:key:z", "did:key:z0", "did:key:zabc", "not-a-did"):
        with pytest.raises(ValueError):
            tool.validate_did_key(bad)


def test_set_production_replaces_only_the_compile_constant(tmp_path, monkeypatch):
    tool = _load_tool()
    source = tmp_path / "attestation.rs"
    source.write_text(
        'pub const PRODUCTION_ATTESTATION_TRUST_ROOT: &str = "";\n'
        'pub const DEVELOPMENT_ATTESTATION_TRUST_ROOT: &str =\n'
        '    "did:key:z6MktULudTtAsAhRegYPiZ6631RV3viv12qd4GQF8z1xB22S";\n',
        encoding="utf-8",
    )
    monkeypatch.setattr(tool, "SOURCE", source)
    production = _did_key(b"\xed\x01" + bytes([7]) * 32)
    tool._set_production(production)
    text = source.read_text(encoding="utf-8")
    assert production in text
    _text, current_production, development = tool._read()
    assert current_production == production
    assert development == "did:key:z6MktULudTtAsAhRegYPiZ6631RV3viv12qd4GQF8z1xB22S"


def test_set_production_refuses_the_development_key(tmp_path, monkeypatch):
    tool = _load_tool()
    source = tmp_path / "attestation.rs"
    source.write_text(tool.SOURCE.read_text(encoding="utf-8"), encoding="utf-8")
    monkeypatch.setattr(tool, "SOURCE", source)
    with pytest.raises(SystemExit):
        tool._set_production(tool._read()[2])


def test_check_release_warns_on_unset_and_strict_fails(tmp_path, monkeypatch, capsys):
    tool = _load_tool()
    source = tmp_path / "attestation.rs"
    source.write_text(
        'pub const PRODUCTION_ATTESTATION_TRUST_ROOT: &str = "";\n'
        'pub const DEVELOPMENT_ATTESTATION_TRUST_ROOT: &str =\n'
        '    "did:key:z6MktULudTtAsAhRegYPiZ6631RV3viv12qd4GQF8z1xB22S";\n',
        encoding="utf-8",
    )
    monkeypatch.setattr(tool, "SOURCE", source)
    monkeypatch.setattr(sys, "argv", ["attestation-root.py", "check-release"])
    assert tool.main() == 0
    warning = capsys.readouterr().out
    assert "WARNING" in warning
    assert "z6MktULudTtAsAhRegYPiZ6631RV3viv12qd4GQF8z1xB22S" in warning

    monkeypatch.setattr(sys, "argv", ["attestation-root.py", "check-release", "--strict"])
    with pytest.raises(SystemExit):
        tool.main()

    production = _did_key(b"\xed\x01" + bytes([9]) * 32)
    tool._set_production(production)
    monkeypatch.setattr(sys, "argv", ["attestation-root.py", "check-release"])
    assert tool.main() == 0
    assert "OK:" in capsys.readouterr().out
