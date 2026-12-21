"""The only module that imports the native extension (rule F5).

Everything in the Python package that needs the kernel goes through here, so ABI checking and
error mapping exist in exactly one place.

Why a wrapper instead of importing ``aimail._core`` where needed:

* a wheel built for another ABI major must fail **at import**, with an installation hint, rather
  than half-working until the first call (F5: "MUST NOT run while broken");
* a missing extension must produce one diagnosable message instead of an ``ImportError`` at a
  random call site;
* when the FFI surface grows (F4/F6 and beyond), call sites do not change — only this module does.

M1 surface: ``abi_version()`` and ``capabilities()``. Everything else still lives in Python.
"""

from __future__ import annotations

from typing import Any

#: ABI major this Python code was written against. Generated from `aimail-contract`
#: (see `cargo xtask gen`) so it cannot drift from the Rust constant by hand.
#
# Two import shapes, for the same reason `aimail_base` has two: the package (`aimail._ffi`) and, in a
# source checkout where `pysdk/aimail` is on sys.path, the flat module (`_ffi`). Both resolve to the
# same generated file, so there is still one constant table.
try:  # package context
    from ._contract_generated import ABI_MAJOR as EXPECTED_ABI_MAJOR
    from ._contract_generated import AUDIT_TEMPLATES_DID, CAPABILITY_BITS
except ImportError:  # checkout context
    from _contract_generated import ABI_MAJOR as EXPECTED_ABI_MAJOR
    from _contract_generated import AUDIT_TEMPLATES_DID, CAPABILITY_BITS

_INSTALL_HINT = (
    "This looks like a wheel built for a different ABI. Reinstall the published package "
    "(pip install --force-reinstall agent-aimail) or, in a source checkout, "
    "run `maturin develop` (or `pip install .`) so aimail/_core.<abi>.so is built."
)


class CoreUnavailable(RuntimeError):
    """The native extension is missing or was built for an incompatible ABI."""


try:  # pragma: no cover - the happy path is exercised by every other test
    from .. import _core  # type: ignore[attr-defined]  # aimail._core (package-level extension)
except ImportError as exc:  # pragma: no cover - depends on the build state
    raise CoreUnavailable(
        f"aimail._core is not available ({exc}). {_INSTALL_HINT}"
    ) from exc


def _assert_abi_version(version: tuple[int, int]) -> tuple[int, int]:
    """Refuse a native module whose ABI major differs from this package's code."""
    major, minor = version
    if major != EXPECTED_ABI_MAJOR:
        raise CoreUnavailable(
            f"aimail._core ABI major is {major} (ABI {major}.{minor}), this package expects "
            f"ABI {EXPECTED_ABI_MAJOR}.x. {_INSTALL_HINT}"
        )
    return (int(major), int(minor))


# Fail at import, before any caller can use an export that no longer exists in the other ABI.
_CORE_ABI = _assert_abi_version(tuple(_core.abi_version()))


# ── S7: the contract entry points the SDK calls instead of implementing ────────────────────────────
#
# Re-exported rather than wrapped: the kernel returns the shapes the callers already use (a header
# dict, a bare string, a tuple), so a wrapper here would be the place where a shape drifts back into
# two versions. `# type: ignore[attr-defined]` because `_core` is a runtime extension module and is
# invisible to the type checker — the ABI check above is what makes that safe.
workspace_binding_header = _core.workspace_binding_header
thread_root = _core.thread_root
chat_id = _core.chat_id
is_valid_system_id = _core.is_valid_system_id
is_valid_client_ref = _core.is_valid_client_ref
is_valid_email = _core.is_valid_email
address_dir_name = _core.address_dir_name
sanitize_message_id = _core.sanitize_message_id
sign_v1 = _core.sign_v1
derive_host_id = _core.derive_host_id
ensure_host_identity = _core.ensure_host_identity
rebind_client = _core.rebind_client
leave_client_member = _core.leave_client_member
write_binding_json = _core.write_binding_json
binding_verdict_json = _core.binding_verdict_json
write_private_text = _core.write_private_text
find_binding_by_agent_id = _core.find_binding_by_agent_id
scan_agent_scope_bindings = _core.scan_agent_scope_bindings
append_private_text = _core.append_private_text
ensure_private_dir = _core.ensure_private_dir
archived_binding_path = _core.archived_binding_path
write_binding_config_json = _core.write_binding_config_json
evidence_line = _core.evidence_line
tool_spec_json = _core.tool_spec_json
preprocess_enrich = _core.preprocess_enrich
fill_template = _core.fill_template
contacts_path = _core.contacts_path
PullService = _core.PullService
#: The shared pull-group registry (``aimail-transport::pull_registry``), when this build has it.
#: An older extension answers ``None`` so the Python supervisor can fall back to ``PullService``
#: instead of failing at import.
PullRegistry = getattr(_core, "PullRegistry", None)
http_request = _core.http_request
http_request_bytes = _core.http_request_bytes
ledger_line = _core.ledger_line
tool_manage_contacts = _core.tool_manage_contacts
tool_send_mail = _core.tool_send_mail
bind_address = _core.bind_address
signed_headers_json = _core.signed_headers_json
tool_aimail_address = _core.tool_aimail_address
tool_email_summary = _core.tool_email_summary
tool_set_email_summary = _core.tool_set_email_summary
pointer_read = _core.pointer_read
pointer_write_json = _core.pointer_write_json
board_creds_path = _core.board_creds_path
board_credential_token = _core.board_credential_token
board_upsert_credential = _core.board_upsert_credential
release_resource_dir = _core.release_resource_dir
did_status = _core.did_status
rotate_mail_signing = _core.rotate_mail_signing
rotate_api_access = _core.rotate_api_access
rotate_key_encryption = _core.rotate_key_encryption
revoke_key_encryption = _core.revoke_key_encryption
search_index_row = _core.search_index_row
search_mail_json = _core.search_mail_json
attachment_save_bytes = _core.attachment_save_bytes
attachment_copy_from = _core.attachment_copy_from


def abi_version() -> tuple[int, int]:
    """The extension's ABI ``(major, minor)``, asserted before use (rule F5)."""
    return _assert_abi_version(tuple(_core.abi_version()))


def capabilities() -> dict[str, Any]:
    """The four feature bits this build reports (rule F24). M1: all ``False``.

    The names are checked against the generated shim: a build whose Rust constants and Python
    mirror disagree is a build that would report a bit the other side cannot read.
    """
    caps = dict(_core.capabilities())
    if set(caps) != set(CAPABILITY_BITS):
        raise CoreUnavailable(
            f"capability bits disagree: extension reports {sorted(caps)}, "
            f"generated shim says {sorted(CAPABILITY_BITS)}. "
            "Run `cargo xtask gen` and rebuild."
        )
    return caps


def audit_templates() -> tuple[str, ...]:
    """The audit line templates the kernel reserved (F23).

    M1 registers the shapes; M2 onward fills the placeholders. Reading them from the shim means
    a frontend cannot invent a seventh template or spell one differently.
    """
    return tuple(AUDIT_TEMPLATES_DID)


def contract_surface() -> dict[str, Any]:
    """ABI + capabilities in one report (F24: the two are reported together).

    A frontend that logs one without the other cannot tell "old build" from "built without the
    feature", which is the confusion this pair exists to remove.
    """
    major, minor = abi_version()
    return {
        "abi": {"major": major, "minor": minor},
        "capabilities": capabilities(),
    }


def core_module() -> Any:
    """The extension module itself, for call sites that need it directly."""
    return _core


__all__ = [
    "EXPECTED_ABI_MAJOR",
    "audit_templates",
    "contract_surface",
    "CoreUnavailable",
    "abi_version",
    "capabilities",
    "core_module",
]
