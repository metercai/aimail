"""Degradation contract for bare pysdk (no platform pointer injected).

Contract: when the gateway configuration cannot be located, inbound preprocessing must **degrade rather than fail entirely** —— email is processed as usual
processed (role prompt is still injected, continues to be delivered to the agent), only gateway-related enrichment is dropped (B1 contact
profile, attachment download). Real config issues are reported by adapter layer startup self-check check_profile_pointer(),
So degradation will not be silent.
"""
import json

from aimail.com import aimail_base as ab

AGENT_EMAIL = "agent1@token.tm"
SYSTEM_ID = "system-test"


def _bare(tmp_path, monkeypatch):
    """Sandbox: AIMAIL_HOME=tmp + inject agent config, but **do not** provide .agentmail pointer."""
    monkeypatch.setenv("AIMAIL_HOME", str(tmp_path))
    monkeypatch.setattr(ab, "_CONFIG_LOADER", lambda: {"email": AGENT_EMAIL, "system_id": SYSTEM_ID})
    monkeypatch.setattr(ab, "_PROFILE_DIR_RESOLVER", None)
    for key in (
        "AIMAIL_GATEWAY_URL",
    ):
        monkeypatch.delenv(key, raising=False)


def test_gateway_config_unresolvable_returns_none(tmp_path, monkeypatch):
    _bare(tmp_path, monkeypatch)

    assert ab._load_gateway_config() is None


def test_gateway_url_alone_is_a_usable_env_config(tmp_path, monkeypatch):
    """Current connection facts make the env config usable — no legacy credentials are needed,
    and legacy credential env vars are neither read nor returned."""
    _bare(tmp_path, monkeypatch)
    monkeypatch.setenv("AIMAIL_GATEWAY_URL", "http://gateway.test")
    monkeypatch.setenv("AIMAIL_ADMIN_KEY", "legacy-admin")
    monkeypatch.setenv("AIMAIL_PRODUCT_CODE", "legacy-product")
    monkeypatch.setenv("AIMAIL_BRIDGE_URL", "http://hook.test:1234/")

    cfg = ab._load_gateway_config()
    assert cfg["gateway_url"] == "http://gateway.test"
    for legacy in ("admin_key", "product_code", "webhook_host"):
        assert legacy not in cfg


def test_legacy_credential_fields_in_system_config_are_ignored(tmp_path, monkeypatch):
    """An old aimail_gateway.json loads through its gateway URL, but retired credential fields
    never reach the caller and cannot decide availability."""
    _bare(tmp_path, monkeypatch)
    sid = "system-legacy"
    gw_dir = tmp_path / "systems" / sid
    gw_dir.mkdir(parents=True)
    (gw_dir / "aimail_gateway.json").write_text(json.dumps({
        "gateway_url": "http://old.test",
        "system_id": sid,
        "did_mail": "did:key:current-mail",
        "admin_key": "legacy-admin",
        "api_key": "legacy-api-key",
        "product_code": "legacy-product",
        "system_key": "legacy-system",
        "webhook_url": "http://hook.test/inbound",
        "webhook_secret": "legacy-secret",
        "webhook_host": "hook.test:1234",
    }), encoding="utf-8")

    cfg = ab._load_gateway_config(sid)
    assert cfg["gateway_url"] == "http://old.test"
    assert cfg["did_mail"] == "did:key:current-mail"
    for legacy in ("admin_key", "api_key", "product_code", "system_key",
                   "webhook_url", "webhook_secret", "webhook_host"):
        assert legacy not in cfg


def test_legacy_credentials_alone_do_not_make_a_system_config_usable(tmp_path, monkeypatch):
    _bare(tmp_path, monkeypatch)
    sid = "system-no-connection"
    gw_dir = tmp_path / "systems" / sid
    gw_dir.mkdir(parents=True)
    (gw_dir / "aimail_gateway.json").write_text(
        json.dumps({"admin_key": "legacy-admin", "product_code": "legacy-product"}),
        encoding="utf-8",
    )

    assert ab._load_gateway_config(sid) is None


def test_check_profile_pointer_flags_missing_then_ok(tmp_path, monkeypatch):
    _bare(tmp_path, monkeypatch)
    assert ab.check_profile_pointer() is False

    profile_dir = tmp_path / "profile"
    profile_dir.mkdir()
    (profile_dir / ".agentmail").write_text(
        json.dumps({"system_id": SYSTEM_ID, "email": AGENT_EMAIL}), encoding="utf-8"
    )
    monkeypatch.setattr(ab, "_PROFILE_DIR_RESOLVER", lambda: str(profile_dir))

    assert ab.check_profile_pointer() is True


def test_check_profile_pointer_tolerates_broken_resolver(tmp_path, monkeypatch):
    """The self-check itself never raises: a parser exception / corrupt pointer is all treated as "not installed"."""
    _bare(tmp_path, monkeypatch)

    def _boom():
        raise OSError("no home")

    monkeypatch.setattr(ab, "_PROFILE_DIR_RESOLVER", _boom)
    assert ab.check_profile_pointer() is False

    profile_dir = tmp_path / "profile"
    profile_dir.mkdir()
    (profile_dir / ".agentmail").write_text("{not json", encoding="utf-8")
    monkeypatch.setattr(ab, "_PROFILE_DIR_RESOLVER", lambda: str(profile_dir))
    assert ab.check_profile_pointer() is False
