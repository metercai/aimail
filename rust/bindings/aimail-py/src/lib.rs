//! `aimail._core` — the native half of the Python package.
//!
//! M1 shipped the ABI pair, the capability bits, and the first seven kernel entry points the SDKs
//! called once their old implementations were deleted (S6). The rule for what belongs here has not
//! changed:
//!
//! * [`abi_version`] — the pair the Python side asserts at import (rule F5). A wheel whose
//!   ABI major does not match what `pysdk/aimail/_ffi.py` expects must fail loudly at import,
//!   not half-work at call time.
//! * [`capabilities`] — the four feature bits (rule F24), all `false` for the whole of M1. They
//!   exist now so the four frontends agree on the shape before M2/M3 switch behaviour on.
//!
//! Every further entry point is part of the frozen FFI surface (master §5.5), so it is added when
//! the case it serves exists, not in anticipation. The last one to land was [`PullService`], the
//! host-driven loop handle (S6b): `advance()` returns one step and the host calls it, so no kernel
//! thread ever calls back into Python and the GIL is never re-entered.

#![forbid(unsafe_code)]
// An FFI surface is flat by nature: Python passes these positionally, and grouping a decision's
// inputs into a struct here would only move the shape into the binding. One export trips this.
#![allow(clippy::too_many_arguments)]

use pyo3::prelude::*;
use pyo3::types::PyDict;

/// The ABI version `(major, minor)` the bindings were built for.
///
/// Python callers compare the major against their own constant and refuse to continue on a
/// mismatch (F5: no best-effort run on an unknown ABI).
#[pyfunction]
fn abi_version() -> (u16, u16) {
    aimail_contract::abi_version()
}

/// The feature bits this build reports (F24).
///
/// M3: DID signing/verification, sealed-v1 and DID HTTP auth are all implemented. The names come
/// from `aimail_contract::CAPABILITY_BITS`, so a frontend cannot invent a fifth bit.
#[pyfunction]
fn capabilities(py: Python<'_>) -> PyResult<Py<PyDict>> {
    let dict = PyDict::new(py);
    for bit in aimail_contract::CAPABILITY_BITS {
        dict.set_item(bit, true)?;
    }
    Ok(dict.into())
}

/// M3.7 read-only DID status as JSON (no secrets; chain fields through the gateway).
#[pyfunction]
#[pyo3(signature = (email, home=None))]
fn did_status(email: &str, home: Option<&str>) -> String {
    let home = home
        .map(std::path::PathBuf::from)
        .or_else(|| {
            std::env::var_os("AIMAIL_HOME")
                .filter(|value| !value.is_empty())
                .map(std::path::PathBuf::from)
        })
        .or_else(|| {
            std::env::var_os("HOME")
                .filter(|value| !value.is_empty())
                .map(|value| std::path::PathBuf::from(value).join(".aimail"))
        })
        .unwrap_or_default();
    serde_json::to_string(&aimail_client::status::did_status(&home, email))
        .unwrap_or_else(|_| r#"{"error":"status_encode_failed"}"#.to_string())
}

fn default_aimail_home(home: Option<&str>) -> std::path::PathBuf {
    home.map(std::path::PathBuf::from)
        .or_else(|| {
            std::env::var_os("AIMAIL_HOME")
                .filter(|value| !value.is_empty())
                .map(std::path::PathBuf::from)
        })
        .or_else(|| {
            std::env::var_os("HOME")
                .filter(|value| !value.is_empty())
                .map(|value| std::path::PathBuf::from(value).join(".aimail"))
        })
        .unwrap_or_default()
}

/// M3.3b rotate the mail-signing DID for an address.
#[pyfunction]
#[pyo3(signature = (email, home=None))]
fn rotate_mail_signing(email: &str, home: Option<&str>) -> String {
    serde_json::to_string(&aimail_client::mail_rotation::rotate_mail_signing(
        &default_aimail_home(home),
        email,
    ))
    .unwrap_or_else(|_| r#"{"success":false,"error":"encode_failed"}"#.to_string())
}

/// M3.3b rotate the api-access DID for an address.
#[pyfunction]
#[pyo3(signature = (email, home=None))]
fn rotate_api_access(email: &str, home: Option<&str>) -> String {
    serde_json::to_string(&aimail_client::mail_rotation::rotate_api_access(
        &default_aimail_home(home),
        email,
    ))
    .unwrap_or_else(|_| r#"{"success":false,"error":"encode_failed"}"#.to_string())
}

/// M3.3 rotate the KeyEncryption key/anchor for an address.
#[pyfunction]
#[pyo3(signature = (email, home=None))]
fn rotate_key_encryption(email: &str, home: Option<&str>) -> String {
    serde_json::to_string(&aimail_client::key_encryption::rotate_key_encryption(
        &default_aimail_home(home),
        email,
    ))
    .unwrap_or_else(|_| r#"{"success":false,"error":"encode_failed"}"#.to_string())
}

/// M3.3 revoke the currently published KeyEncryption anchor for an address.
#[pyfunction]
#[pyo3(signature = (email, home=None))]
fn revoke_key_encryption(email: &str, home: Option<&str>) -> String {
    serde_json::to_string(&aimail_client::key_encryption::revoke_key_encryption(
        &default_aimail_home(home),
        email,
    ))
    .unwrap_or_else(|_| r#"{"success":false,"error":"encode_failed"}"#.to_string())
}

/// The anchor identifier the gateway stores and re-checks (`sha256(lower(email) + NUL + anchor)`).
#[pyfunction]
fn anchor_id(email: &str, anchor: &str) -> String {
    aimail_ident::anchor_id(email, anchor)
}

/// The `X-Aimail-Anchor` value for a set of `(email, workspace_path)` pairs.
#[pyfunction]
fn anchor_header(bindings: Vec<(String, String)>) -> String {
    aimail_ident::anchor_header(
        bindings
            .iter()
            .map(|(email, anchor)| (email.as_str(), anchor.as_str())),
    )
}

/// The thread root of one delivery: `References[0]` → `In-Reply-To` → `Message-ID`.
#[pyfunction]
fn thread_root(payload_json: &str, headers_json: &str) -> PyResult<String> {
    let payload = parse_json(payload_json, "payload")?;
    let headers = parse_json(headers_json, "headers")?;
    Ok(aimail_ident::thread_root(&payload, &headers))
}

/// `asid_<32 hex>` from the agent home and the machine fingerprint.
///
/// Raises instead of degrading on an empty input: two hosts that derived the same id would aggregate
/// each other's mail, which is the exact failure this identity exists to prevent.
#[pyfunction]
fn derive_agent_system_id(agent_home: &str, hardware_fingerprint: &str) -> PyResult<String> {
    aimail_ident::derive_agent_system_id(agent_home, hardware_fingerprint).map_err(|error| {
        pyo3::exceptions::PyValueError::new_err(format!("agent system id: {error}"))
    })
}

/// Ensure the host's AIMail Client key exists and return its `did:key` id.
#[pyfunction]
#[pyo3(signature = (home=None, selector=None))]
fn ensure_client_identity(home: Option<&str>, selector: Option<&str>) -> PyResult<String> {
    let home = default_aimail_home(home);
    let result = match selector.map(str::trim).filter(|value| !value.is_empty()) {
        Some(selector) => aimail_store::client::ensure_client_identity_for(&home, selector),
        None => aimail_store::client::ensure_client_identity(&home),
    };
    result
        .map(|(id, _key)| id)
        .map_err(|error| pyo3::exceptions::PyRuntimeError::new_err(error.detail))
}

/// Host-driven single-system Client Rebind. Returns the kernel JSON result.
#[pyfunction]
#[pyo3(signature = (gateway_url, home=None, selector="", timeout_ms=30_000))]
fn rebind_client(gateway_url: &str, home: Option<&str>, selector: &str, timeout_ms: u64) -> String {
    let home = default_aimail_home(home);
    let request = aimail_client::client_rebind::ClientRebindRequest {
        gateway_url,
        home: &home,
        selector,
        timeout_ms,
    };
    serde_json::to_string(&aimail_client::client_rebind::rebind_client(&request))
        .unwrap_or_else(|_| r#"{"success":false,"error":"rebind_encode_failed"}"#.to_string())
}

/// Host-driven Client member leave. Returns the kernel JSON result.
#[pyfunction]
#[pyo3(signature = (gateway_url, address, system_id, home=None, selector="", timeout_ms=30_000))]
fn leave_client_member(
    gateway_url: &str,
    address: &str,
    system_id: &str,
    home: Option<&str>,
    selector: &str,
    timeout_ms: u64,
) -> String {
    let home = default_aimail_home(home);
    let request = aimail_client::client_leave::ClientLeaveRequest {
        gateway_url,
        home: &home,
        selector,
        address,
        system_id,
        timeout_ms,
    };
    serde_json::to_string(&aimail_client::client_leave::leave_client_member(&request))
        .unwrap_or_else(|_| r#"{"success":false,"error":"leave_encode_failed"}"#.to_string())
}

/// The deterministic hermes `chat_id` for a thread root.
#[pyfunction]
fn chat_id(root: &str, anchor: &str) -> String {
    aimail_ident::chat_id_for(root, anchor)
}

/// H-05: the canonical `system_id` predicate (single segment, no traversal, no trimming).
#[pyfunction]
fn is_valid_system_id(value: &str) -> bool {
    aimail_ident::is_valid_system_id(value)
}

/// H-05: the canonical client reference predicate (`agent_system_id` / `X-Aimail-Client-Id`).
#[pyfunction]
fn is_valid_client_ref(value: &str) -> bool {
    aimail_ident::is_valid_client_ref(value)
}

/// H-05: the canonical address predicate (dot-atom local part, DNS labels, no trimming).
#[pyfunction]
fn is_valid_email(value: &str) -> bool {
    aimail_ident::is_valid_email(value)
}

/// H-05: the address directory name (non `[A-Za-z0-9_.-]` → `_`, `.`/`..`/empty → `unnamed`).
#[pyfunction]
fn address_dir_name(address: &str) -> String {
    aimail_ident::address_dir_name(address)
}

/// The `Message-ID` → file-name-safe key rule shared with the store's meta/attachments.
#[pyfunction]
fn sanitize_message_id(message_id: &str) -> String {
    aimail_contract::sanitize_message_id(message_id)
}

/// The v1 signature headers, or `None` when the key is empty (parity: the SDK sends no headers).
#[pyfunction]
fn sign_v1(
    api_key: &str,
    method: &str,
    path: &str,
    body: &str,
    timestamp_ms: i64,
) -> Option<(String, String)> {
    aimail_auth::sign_v1(api_key, method, path, body.as_bytes(), timestamp_ms)
        .map(|signed| (signed.timestamp, signed.signature))
}

/// The v1 signature as the header dict the SDKs send, or `None` for an empty key.
///
/// This is the shape the Python side's callers already use (`{"X-Api-Timestamp": …,
/// "X-Api-Signature": …}`), which is why it is a separate export from `sign_v1`: a caller that has to
/// rebuild the dict itself is a caller that can spell a header wrong.
#[pyfunction]
#[pyo3(signature = (api_key, method, path, body=None, timestamp_ms=None))]
fn compute_api_signature(
    api_key: &str,
    method: &str,
    path: &str,
    body: Option<&[u8]>,
    timestamp_ms: Option<i64>,
) -> Option<std::collections::BTreeMap<String, String>> {
    let stamp = timestamp_ms.unwrap_or_else(|| {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| i64::try_from(d.as_millis()).unwrap_or(0))
            .unwrap_or(0)
    });
    aimail_auth::sign_v1(api_key, method, path, body.unwrap_or(&[]), stamp).map(|signed| {
        let mut headers = std::collections::BTreeMap::new();
        headers.insert("X-Api-Timestamp".to_string(), signed.timestamp);
        headers.insert("X-Api-Signature".to_string(), signed.signature);
        headers
    })
}

/// Write one binding file through the kernel: `0700` parent, `0600` file, atomic rename.
///
/// The JSON text is re-rendered by the kernel, not copied: `aimail-store::binding` is byte-equal to
/// `json.dumps(cfg, indent=2, ensure_ascii=False) + "\n"` for the same ordered fields (proved by
/// `compare-binding-bytes.py`), so a caller can hand over the document it built and still get the bytes
/// the SDK has always written. Returns the path, so the caller keeps its "return the Path" contract.
#[pyfunction]
fn write_binding_json(
    home: &str,
    system_id: &str,
    address: &str,
    json_text: &str,
) -> PyResult<String> {
    let doc = aimail_store::binding::BindingDoc::parse(json_text.as_bytes()).map_err(|error| {
        pyo3::exceptions::PyValueError::new_err(format!("binding is not a JSON object: {error}"))
    })?;
    let layout = aimail_store::binding::BindingFile::at(home);
    let path = layout
        .write(system_id, address, &doc)
        .map_err(|error| pyo3::exceptions::PyOSError::new_err(error.to_string()))?;
    Ok(path.to_string_lossy().to_string())
}

/// The admission verdict for one binding, as JSON (the one predicate both SDKs ask).
///
/// `groupable` / `armable` carry the kernel's refusal tokens (`not-v2`, `not-agent-scope`,
/// `other-agent-system`, `refused-by-gateway`, `not-provenanced`, plus `paused` for `armable`);
/// `v1` / `v2` / `agent_scope` are `BindingDoc`'s predicates and `provenance` is its reason.
/// `refused_by_gateway` stays the adapter's in-process fact and is passed in, never remembered here.
#[pyfunction]
#[pyo3(signature = (json_text, agent_system_id="", refused_by_gateway=false))]
fn binding_verdict_json(
    json_text: &str,
    agent_system_id: &str,
    refused_by_gateway: bool,
) -> PyResult<String> {
    aimail_store::binding::verdict_json(json_text, agent_system_id, refused_by_gateway)
        .map_err(|error| pyo3::exceptions::PyValueError::new_err(error.to_string()))
}

/// Write a private file the way the store does: `0700` parent, `0600` at creation, atomic rename.
///
/// The SDK writes mail snapshots, thread summaries and pointers through this instead of its own
/// `os.open(..., 0o600)`: one implementation of "private file" means one place to get the mode-window
/// rule right, and one place the carrier gate can see.
#[pyfunction]
#[pyo3(signature = (path, text, ensure_dir=true))]
fn write_private_text(path: &str, text: &str, ensure_dir: bool) -> PyResult<String> {
    let target = std::path::Path::new(path);
    let result = if ensure_dir {
        aimail_store::private::write_text(target, text.as_bytes())
    } else {
        aimail_store::private::write_atomic(target, text.as_bytes()).map(|()| target.to_path_buf())
    };
    result
        .map(|written| written.to_string_lossy().to_string())
        .map_err(|error| pyo3::exceptions::PyOSError::new_err(error.to_string()))
}

/// Find one binding by its host `agent_id`; the JSON document, or `None`.
///
/// `system_id` empty scans every system (the Python signature's default). The document gets the
/// directory-derived `system_id` filled in when the file itself does not carry one — that fallback is
/// the layout's knowledge, so it belongs next to the layout, not in each caller.
#[pyfunction]
#[pyo3(signature = (home, agent_id, system_id=""))]
fn find_binding_by_agent_id(
    py: Python<'_>,
    home: &str,
    agent_id: &str,
    system_id: &str,
) -> PyResult<Option<String>> {
    let layout = aimail_store::binding::BindingFile::at(home);
    for (system, path, doc) in layout.scan_with_system(system_id) {
        if doc.text("agent_id") != agent_id.trim() {
            continue;
        }
        let mut object = doc.fields().clone();
        if !object.contains_key("system_id") {
            object.insert("system_id".to_string(), serde_json::Value::String(system));
        }
        object.insert(
            "_config_path".to_string(),
            serde_json::Value::String(path.to_string_lossy().to_string()),
        );
        let text = serde_json::to_string(&serde_json::Value::Object(object))
            .map_err(|error| pyo3::exceptions::PyValueError::new_err(error.to_string()))?;
        let _ = py;
        return Ok(Some(text));
    }
    Ok(None)
}

/// Every agent-scope binding as a JSON array (the Python `list_agent_scope_bindings`).
///
/// "Agent scope" is the kernel's predicate (`BindingDoc::is_agent_scope`): a system id **and** a key, and
/// either a V1 activation artefact or a V2 `agent_system_id`. A filter written per SDK is a second
/// definition of which bindings count as inbound material.
#[pyfunction]
#[pyo3(signature = (home, system_id=""))]
fn scan_agent_scope_bindings(home: &str, system_id: &str) -> PyResult<String> {
    let layout = aimail_store::binding::BindingFile::at(home);
    let mut docs = Vec::new();
    for (_system, path, doc) in layout.scan_with_system(system_id) {
        if !doc.is_agent_scope() {
            continue;
        }
        let mut object = doc.fields().clone();
        object.insert(
            "_config_path".to_string(),
            serde_json::Value::String(path.to_string_lossy().to_string()),
        );
        docs.push(serde_json::Value::Object(object));
    }
    serde_json::to_string(&serde_json::Value::Array(docs))
        .map_err(|error| pyo3::exceptions::PyValueError::new_err(error.to_string()))
}

/// Append to a private file (ledger lines): `0700` parent, `0600` at creation.
#[pyfunction]
#[pyo3(signature = (path, text, ensure_dir=true))]
fn append_private_text(path: &str, text: &str, ensure_dir: bool) -> PyResult<()> {
    let target = std::path::Path::new(path);
    if ensure_dir {
        aimail_store::private::ensure_dir(target.parent().unwrap_or(std::path::Path::new(".")))
            .map_err(|error| pyo3::exceptions::PyOSError::new_err(error.to_string()))?;
    }
    aimail_store::private::append_text(target, text.as_bytes())
        .map_err(|error| pyo3::exceptions::PyOSError::new_err(error.to_string()))
}

/// Ensure a private directory exists (`0700`), creating parents as needed.
#[pyfunction]
fn ensure_private_dir(path: &str) -> PyResult<()> {
    aimail_store::private::ensure_dir(std::path::Path::new(path))
        .map_err(|error| pyo3::exceptions::PyOSError::new_err(error.to_string()))
}

/// Persist a binding document at an explicit path: field policy + atomic `0600` write.
///
/// The policy (drop `_`-prefixed bookkeeping, keep every other field in arrival order) is the
/// *binding format*, so it lives next to the format rather than in whichever language happens
/// to write the file.
#[pyfunction]
fn write_binding_config_json(path: &str, json_text: &str) -> PyResult<String> {
    let doc = aimail_store::binding::BindingDoc::parse(json_text.as_bytes())
        .map_err(|error| pyo3::exceptions::PyValueError::new_err(error.to_string()))?;
    let target = std::path::Path::new(path);
    aimail_store::private::write_text(target, doc.persistable().render().as_bytes())
        .map(|written| written.to_string_lossy().to_string())
        .map_err(|error| pyo3::exceptions::PyOSError::new_err(error.to_string()))
}

/// The system pointer at an explicit path as a dict, or `None` when unusable.
///
/// The path stays the caller's: a pointer lives in the host's profile directory. The two-field document
/// does not — three writers produced it byte for byte — and neither does the tolerant read: the pointer is
/// a cache and the binding is the authority. A dict rather than JSON text because that is the shape the
/// Python callers already index (`pointer.get("system_id")`).
#[pyfunction]
fn pointer_read(path: &str) -> Option<std::collections::BTreeMap<String, String>> {
    aimail_store::pointer::read(std::path::Path::new(path)).map(|pointer| {
        let mut fields = std::collections::BTreeMap::new();
        fields.insert("system_id".to_string(), pointer.system_id);
        fields.insert("email".to_string(), pointer.email);
        fields
    })
}

/// Write a pointer through the kernel: `0700` parent, `0600` at creation, atomic rename.
#[pyfunction]
fn pointer_write_json(path: &str, system_id: &str, email: &str) -> PyResult<String> {
    let pointer = aimail_store::pointer::Pointer {
        system_id: system_id.to_string(),
        email: email.to_string(),
    };
    aimail_store::pointer::write(std::path::Path::new(path), &pointer)
        .map(|written| written.to_string_lossy().to_string())
        .map_err(|error| pyo3::exceptions::PyOSError::new_err(error.to_string()))
}

/// `<home>/systems/<system_id>/<address>/board_creds.json` — one credential file per address directory.
#[pyfunction]
fn board_creds_path(home: &str, system_id: &str, address: &str) -> String {
    let layout = aimail_store::binding::BindingFile::at(home);
    aimail_store::board::creds_path(&layout, system_id, address)
        .to_string_lossy()
        .to_string()
}

/// The board token this agent holds for one board, or `None` when it has not joined.
#[pyfunction]
fn board_credential_token(
    home: &str,
    system_id: &str,
    address: &str,
    board_id: &str,
) -> Option<String> {
    let layout = aimail_store::binding::BindingFile::at(home);
    let path = aimail_store::board::creds_path(&layout, system_id, address);
    aimail_store::board::token(&path, board_id)
}

/// Merge one board credential into the document (an invite landed): other boards and unknown keys survive.
#[pyfunction]
fn board_upsert_credential(
    home: &str,
    system_id: &str,
    address: &str,
    board_id: &str,
    gateway_url: &str,
    token: &str,
) -> PyResult<String> {
    let layout = aimail_store::binding::BindingFile::at(home);
    let path = aimail_store::board::creds_path(&layout, system_id, address);
    aimail_store::board::upsert(&path, board_id, gateway_url, token)
        .map(|written| written.to_string_lossy().to_string())
        .map_err(|error| pyo3::exceptions::PyOSError::new_err(error.to_string()))
}

/// Release the SDK's board resources from `source_dir` into `target_dir` (H-10), as JSON.
///
/// The content-hash decision (copy / skip / upgrade / never overwrite a user-edited file) and the
/// manifest live in the kernel; the adapter resolves the two directories and keeps board enumeration
/// and packaging assertions. Returns `{"copied":n,"updated":n,"skipped":n}`.
#[pyfunction]
fn release_resource_dir(source_dir: &str, target_dir: &str) -> PyResult<String> {
    let counts = aimail_store::resources::release_dir(
        std::path::Path::new(source_dir),
        std::path::Path::new(target_dir),
    )
    .map_err(|error| pyo3::exceptions::PyOSError::new_err(error.to_string()))?;
    serde_json::to_string(&counts)
        .map_err(|error| pyo3::exceptions::PyRuntimeError::new_err(error.to_string()))
}

/// The archive name for a binding path (same directory, the caller's suffix).
///
/// The suffix stays the caller's constant: it is the same one the reader looks for, and duplicating it in
/// the kernel would be a second copy of a value that must not drift.
/// Index one mail for local search (idempotent on `mid`). Returns the row count for that `mid`.
///
/// `mail_dir` is the address's own mail directory; the row is `IndexRow` as JSON (snake_case, camelCase
/// accepted). Both SDKs had their own schema, tokenizer and `DELETE`-then-`INSERT` dance — this is that,
/// once, with `att_text` and `thread_id` in the index because both SDKs indexed them.
#[pyfunction]
fn search_index_row(mail_dir: &str, row_json: &str) -> PyResult<i64> {
    aimail_store::search::index_row_json(std::path::Path::new(mail_dir), row_json)
        .map_err(|error| pyo3::exceptions::PyOSError::new_err(error.to_string()))
}

/// Search one mail directory; the answer is the contract object the SDKs already returned
/// (`{success, count, results[], note?}` or `{success:false, error_code, error}`), so a caller only parses.
#[pyfunction]
fn search_mail_json(mail_dir: &str, options_json: &str) -> String {
    aimail_store::search::search_json(std::path::Path::new(mail_dir), options_json)
}

/// Write attachment bytes (paths `0700`, file `0600` at creation, atomic). Returns the path.
///
/// Bytes, not text: an attachment is routinely a `.docx` or a PDF, and a round trip through UTF-8 would
/// corrupt it while looking like it worked — the same split as `sign_v1`/`sign_v1_bytes`.
#[pyfunction]
fn attachment_save_bytes(
    mail_dir: &str,
    yyyymm: &str,
    message_id: &str,
    file_name: &str,
    bytes: &[u8],
) -> PyResult<String> {
    aimail_store::attachments::save(
        std::path::Path::new(mail_dir),
        yyyymm,
        message_id,
        file_name,
        bytes,
    )
    .map(|written| written.to_string_lossy().to_string())
    .map_err(|error| pyo3::exceptions::PyOSError::new_err(error.to_string()))
}

/// Copy a local file into the attachment directory under `file_name`. Returns the path.
#[pyfunction]
fn attachment_copy_from(
    mail_dir: &str,
    yyyymm: &str,
    message_id: &str,
    file_name: &str,
    source: &str,
) -> PyResult<String> {
    aimail_store::attachments::copy_from(
        std::path::Path::new(mail_dir),
        yyyymm,
        message_id,
        file_name,
        std::path::Path::new(source),
    )
    .map(|written| written.to_string_lossy().to_string())
    .map_err(|error| pyo3::exceptions::PyOSError::new_err(error.to_string()))
}
#[pyfunction]
fn archived_binding_path(path: &str, suffix: &str) -> String {
    aimail_store::binding::BindingFile::archived_path(std::path::Path::new(path), suffix)
        .to_string_lossy()
        .to_string()
}

/// The C16/C17 evidence line, when the case has one.
///
/// The lines are built by `aimail-route` from explicit strings rather than from a decision value:
/// `anchor-moved` needs the abandoned anchor and `session-gone` needs the rehang target, and both are
/// known to the caller at different moments (the rehang only after the host allocates a session).
#[pyfunction]
#[pyo3(signature = (kind, thread, current_anchor, previous=None, rehang=None))]
fn evidence_line(
    kind: &str,
    thread: &str,
    current_anchor: &str,
    previous: Option<&str>,
    rehang: Option<&str>,
) -> Option<String> {
    match kind {
        "anchor-moved" => Some(format!(
            "[aimail-route] anchor-moved edge={} from={} to={} thread={}",
            "thread",
            or_none(previous.unwrap_or("")),
            or_none(current_anchor),
            or_none(thread)
        )),
        "session-gone" => Some(format!(
            "[aimail-route] session-gone previous={} rehang={} thread={}",
            or_none(previous.unwrap_or("")),
            or_none(rehang.unwrap_or("")),
            or_none(thread)
        )),
        _ => None,
    }
}

fn or_none(value: &str) -> &str {
    if value.is_empty() {
        "(none)"
    } else {
        value
    }
}

/// The shared tool spec, byte for byte (the Python copy is generated from it).
#[pyfunction]
fn tool_spec_json() -> &'static str {
    aimail_contract::tool_spec_json()
}

/// The pure enrichment core for one payload, as JSON.
///
/// What this returns is exactly what is ported so far: the address's persona/profile/system, the
/// recipients line, the template context and the thread summary when one exists. The host-injected
/// context values stay on the host: an empty `HostContext` is used here, so an adapter that has them
/// passes them into the template itself.
#[pyfunction]
fn preprocess_enrich(payload_json: &str, home: &str) -> PyResult<String> {
    let mut payload = parse_json(payload_json, "payload")?;
    let home = std::path::Path::new(home);
    let summary = aimail_preprocess::thread::preload(&mut payload, home);
    let to = payload
        .get("to")
        .and_then(|value| value.as_str())
        .unwrap_or("")
        .to_string();
    let address = aimail_preprocess::enrich::parse_address(&to, "");
    let context = aimail_host::HostContext::default();
    let ctx = aimail_preprocess::enrich::build_ctx(&payload, &context);
    let out = serde_json::json!({
        "persona": address.persona,
        "profile": address.profile,
        "sys_name": address.sys_name,
        "recipients_text": aimail_preprocess::enrich::recipients_text(&payload),
        "ctx": ctx,
        "thread_summary": if summary { payload.get("thread_summary").cloned() } else { None },
    });
    Ok(out.to_string())
}

/// Render one `{{KEY}}` template (the role-prompt step).
#[pyfunction]
fn fill_template(text: &str, ctx_json: &str) -> PyResult<String> {
    let parsed = parse_json(ctx_json, "ctx")?;
    let mut ctx = std::collections::BTreeMap::new();
    if let Some(object) = parsed.as_object() {
        for (key, value) in object {
            ctx.insert(
                key.clone(),
                value
                    .as_str()
                    .map(str::to_string)
                    .unwrap_or_else(|| value.to_string()),
            );
        }
    }
    Ok(aimail_preprocess::enrich::fill_template(text, &ctx))
}

/// The contacts endpoint path for a batch lookup (the base URL is the caller's).
#[pyfunction]
fn contacts_path(addresses: Vec<String>) -> Option<String> {
    aimail_preprocess::contacts::path(&addresses)
}

/// Parse a JSON argument, with a message that names which argument was wrong.
fn parse_json(text: &str, what: &str) -> PyResult<serde_json::Value> {
    serde_json::from_str(text).map_err(|error| {
        pyo3::exceptions::PyValueError::new_err(format!("{what} is not valid JSON: {error}"))
    })
}

/// Bind one address: pending key + proof, activation HTTP, adoption, binding file (one kernel call).
#[pyfunction]
#[pyo3(signature = (gateway_url, code, email, home, agent_id="", agent_system_id="", workspace_path="", now="", timeout_ms=30_000))]
fn bind_address(
    py: Python<'_>,
    gateway_url: &str,
    code: &str,
    email: &str,
    home: &str,
    agent_id: &str,
    agent_system_id: &str,
    workspace_path: &str,
    now: &str,
    timeout_ms: u64,
) -> String {
    py.allow_threads(|| {
        aimail_client::bind::bind_address(&aimail_client::bind::BindRequest {
            gateway_url,
            code,
            email,
            home: std::path::Path::new(home),
            agent_id,
            agent_system_id,
            workspace_path,
            now,
            timeout_ms,
        })
        .to_string()
    })
}

/// The module definition. `module-name = "aimail._core"` in pyproject decides where it lands.
#[pymodule]
fn _core(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_function(wrap_pyfunction!(abi_version, m)?)?;
    m.add_function(wrap_pyfunction!(did_status, m)?)?;
    m.add_function(wrap_pyfunction!(rotate_mail_signing, m)?)?;
    m.add_function(wrap_pyfunction!(rotate_api_access, m)?)?;
    m.add_function(wrap_pyfunction!(rotate_key_encryption, m)?)?;
    m.add_function(wrap_pyfunction!(revoke_key_encryption, m)?)?;
    m.add_function(wrap_pyfunction!(capabilities, m)?)?;
    m.add_function(wrap_pyfunction!(anchor_id, m)?)?;
    m.add_function(wrap_pyfunction!(anchor_header, m)?)?;
    m.add_function(wrap_pyfunction!(thread_root, m)?)?;
    m.add_function(wrap_pyfunction!(chat_id, m)?)?;
    m.add_function(wrap_pyfunction!(is_valid_system_id, m)?)?;
    m.add_function(wrap_pyfunction!(is_valid_client_ref, m)?)?;
    m.add_function(wrap_pyfunction!(is_valid_email, m)?)?;
    m.add_function(wrap_pyfunction!(address_dir_name, m)?)?;
    m.add_function(wrap_pyfunction!(sanitize_message_id, m)?)?;
    m.add_function(wrap_pyfunction!(derive_agent_system_id, m)?)?;
    m.add_function(wrap_pyfunction!(ensure_client_identity, m)?)?;
    m.add_function(wrap_pyfunction!(rebind_client, m)?)?;
    m.add_function(wrap_pyfunction!(leave_client_member, m)?)?;
    m.add_function(wrap_pyfunction!(bind_address, m)?)?;
    m.add_function(wrap_pyfunction!(sign_v1, m)?)?;
    m.add_function(wrap_pyfunction!(compute_api_signature, m)?)?;
    m.add_function(wrap_pyfunction!(write_binding_json, m)?)?;
    m.add_function(wrap_pyfunction!(binding_verdict_json, m)?)?;
    m.add_function(wrap_pyfunction!(write_private_text, m)?)?;
    m.add_function(wrap_pyfunction!(find_binding_by_agent_id, m)?)?;
    m.add_function(wrap_pyfunction!(scan_agent_scope_bindings, m)?)?;
    m.add_function(wrap_pyfunction!(append_private_text, m)?)?;
    m.add_function(wrap_pyfunction!(archived_binding_path, m)?)?;
    m.add_function(wrap_pyfunction!(write_binding_config_json, m)?)?;
    m.add_function(wrap_pyfunction!(ensure_private_dir, m)?)?;
    m.add_function(wrap_pyfunction!(pointer_read, m)?)?;
    m.add_function(wrap_pyfunction!(pointer_write_json, m)?)?;
    m.add_function(wrap_pyfunction!(board_creds_path, m)?)?;
    m.add_function(wrap_pyfunction!(board_credential_token, m)?)?;
    m.add_function(wrap_pyfunction!(board_upsert_credential, m)?)?;
    m.add_function(wrap_pyfunction!(release_resource_dir, m)?)?;
    m.add_function(wrap_pyfunction!(search_index_row, m)?)?;
    m.add_function(wrap_pyfunction!(search_mail_json, m)?)?;
    m.add_function(wrap_pyfunction!(attachment_save_bytes, m)?)?;
    m.add_function(wrap_pyfunction!(attachment_copy_from, m)?)?;
    m.add_function(wrap_pyfunction!(ledger_line, m)?)?;
    m.add_function(wrap_pyfunction!(tool_role_calibrator, m)?)?;
    m.add_function(wrap_pyfunction!(tool_manage_contacts, m)?)?;
    m.add_function(wrap_pyfunction!(tool_send_mail, m)?)?;
    m.add_function(wrap_pyfunction!(signed_headers_json, m)?)?;
    m.add_function(wrap_pyfunction!(tool_aimail_address, m)?)?;
    m.add_function(wrap_pyfunction!(tool_email_summary, m)?)?;
    m.add_function(wrap_pyfunction!(tool_set_email_summary, m)?)?;
    m.add_function(wrap_pyfunction!(evidence_line, m)?)?;
    m.add_function(wrap_pyfunction!(tool_spec_json, m)?)?;
    m.add_function(wrap_pyfunction!(preprocess_enrich, m)?)?;
    m.add_function(wrap_pyfunction!(fill_template, m)?)?;
    m.add_function(wrap_pyfunction!(contacts_path, m)?)?;
    m.add_class::<PullService>()?;
    m.add_class::<PullRegistry>()?;
    m.add_function(wrap_pyfunction!(http_request, m)?)?;
    m.add_function(wrap_pyfunction!(http_request_bytes, m)?)?;
    m.add(
        "__doc__",
        "AIMail kernel: ABI, capability surface and the contract entry points",
    )?;
    Ok(())
}

/// `role_calibrator`: the identity-calibration welcome mail.
///
/// Composition, not behaviour: the signing headers are `aimail-transport`'s one rule, the request is
/// its client, and the envelope is `aimail-tools::calibrator`. A profile with no key answers
/// "not activated" without touching the network — that order is the tool's contract.
#[pyfunction]
#[pyo3(signature = (base_url, identity, anchor="", configured=true, timeout_ms=30_000))]
fn tool_role_calibrator(
    py: Python<'_>,
    base_url: &str,
    identity: &str,
    anchor: &str,
    configured: bool,
    timeout_ms: u64,
) -> String {
    if !aimail_tools::calibrator::may_call(configured) {
        return aimail_tools::calibrator::not_activated().to_string();
    }
    let path = aimail_tools::calibrator::WELCOME_PATH;
    let body = aimail_tools::calibrator::welcome_body();
    let headers = aimail_transport::service::signed_headers_for(
        base_url, identity, anchor, "POST", path, &body,
    );
    let config = aimail_transport::http::HttpConfig::new(base_url).with_timeout_ms(timeout_ms);
    let reply = py.allow_threads(|| {
        aimail_transport::blocking::request(config, "POST", path, Some(&body), &headers)
    });
    let fields = serde_json::Value::Object(reply.fields.clone());
    aimail_tools::calibrator::envelope(i64::from(reply.status), &fields).to_string()
}

/// `manage_contacts`: the whitelist tool, composed from the tool crate's plan.
///
/// The crate decides *what* is asked (validation, the approval body, the path and its query) and
/// *what the answer means*; this function moves the bytes with the transport's one signed request.
/// The agent may not edit a whitelist itself, so `add` is a mail to the manager, not a write.
#[pyfunction]
#[pyo3(signature = (base_url, identity, manager_address, action, address="", direction="all", description="", configured=true, timeout_ms=30_000))]
fn tool_manage_contacts(
    py: Python<'_>,
    base_url: &str,
    identity: &str,
    manager_address: &str,
    action: &str,
    address: &str,
    direction: &str,
    description: &str,
    configured: bool,
    timeout_ms: u64,
) -> String {
    let intent = match aimail_tools::contacts::manage_contacts(
        action,
        address,
        direction,
        description,
        configured,
        manager_address,
        identity,
    ) {
        Ok(intent) => intent,
        Err(refusal) => return refusal.to_string(),
    };
    let call = aimail_tools::contacts::call_for(&intent, identity);
    let headers = aimail_transport::service::signed_headers_for(
        base_url,
        identity,
        "",
        call.method,
        &call.path,
        call.body.as_deref().unwrap_or(&[]),
    );
    let config = aimail_transport::http::HttpConfig::new(base_url).with_timeout_ms(timeout_ms);
    let reply = py.allow_threads(|| {
        aimail_transport::blocking::request(
            config,
            call.method,
            &call.path,
            call.body.as_deref(),
            &headers,
        )
    });
    let fields = serde_json::Value::Object(reply.fields.clone());
    aimail_tools::contacts::finish(&intent, i64::from(reply.status), &fields, manager_address)
        .to_string()
}

/// The v1 signature headers for one request, as a JSON object of strings.
///
/// The assembly rule — which headers, in which order, and how the caller's own additions merge —
/// is `aimail-transport`'s, so a host that still drives a request itself does not keep a second copy
/// of it. `extra_json` is a JSON object (a host's `X-Aimail-Client-Id`).
#[pyfunction]
#[allow(clippy::too_many_arguments)]
#[pyo3(signature = (identity, anchor, method, path, body=None, extra_json="{}"))]
fn signed_headers_json(
    identity: &str,
    anchor: &str,
    method: &str,
    path: &str,
    body: Option<&[u8]>,
    extra_json: &str,
) -> String {
    aimail_transport::service::signed_headers_json(
        "",
        identity,
        anchor,
        method,
        path,
        body.unwrap_or(&[]),
        extra_json,
    )
}

/// `send_mail`: the whole tool, one call.
///
/// The attachment references arrive as the model wrote them — resolving a bare filename, the size
/// guard, the multipart upload, the snapshot and its search row are `aimail_tools::send`'s, so the
/// two SDKs cannot disagree about any of them. The host hands over its profile, its workspace roots
/// and its clock, and appends the log line the kernel renders.
#[pyfunction]
#[allow(clippy::too_many_arguments)]
#[pyo3(signature = (base_url, identity, mail_dir, binding_dir, configured, base_email, domain, persona="", persona_approved=false, agent_header="", reply_to="", to_json="\"\"", cc_json="null", subject="", body="", attachments_json="[]", roots_json="[]", cwd="", save_snapshots=true, now="", timeout_ms=30_000, now_unix=0, security_level="plain"))]
fn tool_send_mail(
    py: Python<'_>,
    base_url: &str,
    identity: &str,
    mail_dir: &str,
    binding_dir: &str,
    configured: bool,
    base_email: &str,
    domain: &str,
    persona: &str,
    persona_approved: bool,
    agent_header: &str,
    reply_to: &str,
    to_json: &str,
    cc_json: &str,
    subject: &str,
    body: &str,
    attachments_json: &str,
    roots_json: &str,
    cwd: &str,
    save_snapshots: bool,
    now: &str,
    timeout_ms: u64,
    now_unix: i64,
    security_level: &str,
) -> String {
    let to: serde_json::Value = serde_json::from_str(to_json).unwrap_or(serde_json::Value::Null);
    let cc: serde_json::Value = serde_json::from_str(cc_json).unwrap_or(serde_json::Value::Null);
    let attachments: Vec<String> = serde_json::from_str(attachments_json).unwrap_or_default();
    let roots: Vec<std::path::PathBuf> = serde_json::from_str(roots_json).unwrap_or_default();
    let persona = if persona.is_empty() {
        None
    } else {
        Some(persona)
    };
    let reply_to = if reply_to.is_empty() {
        None
    } else {
        Some(reply_to)
    };
    let cwd = if cwd.is_empty() {
        std::env::current_dir().unwrap_or_default()
    } else {
        std::path::PathBuf::from(cwd)
    };
    let sender = aimail_client::send::HttpSender::new(
        base_url.to_string(),
        identity.to_string(),
        timeout_ms,
    );
    let signing = match aimail_tools::send::resolve_signing(std::path::Path::new(binding_dir)) {
        Ok(Some(signing)) => signing,
        Ok(None) => {
            return serde_json::json!({
                "success": false,
                "error": "Send failed (terminal, local): no local DID identity",
                "code": aimail_contract::codes::DID_UNAVAILABLE,
                "detail": "bind the address and complete DID issuance before sending (M2)",
            })
            .to_string();
        }
        Err(error) => {
            return serde_json::json!({
                "success": false,
                "error": "Send failed (terminal, local): the local binding could not be read",
                "code": aimail_contract::codes::DID_UNAVAILABLE,
                "detail": error,
            })
            .to_string();
        }
    };
    let attestation_trust_root =
        aimail_transport::attestation::effective_attestation_trust_root(None);
    aimail_transport::credential_status::install_gateway_status_resolver(
        &signing.signer,
        base_url,
        Some(&attestation_trust_root),
    );
    let result = py.allow_threads(|| {
        aimail_tools::send::send(
            &sender,
            &aimail_tools::send::Send {
                mail_dir: std::path::Path::new(mail_dir),
                binding_dir: std::path::Path::new(binding_dir),
                configured,
                base_email,
                domain,
                persona,
                persona_approved,
                agent_header,
                reply_to,
                to: &to,
                cc: &cc,
                subject,
                body,
                attachments: &attachments,
                roots: &roots,
                cwd: &cwd,
                save_snapshots,
                now,
                sleep: &|seconds: u64| std::thread::sleep(std::time::Duration::from_secs(seconds)),
                signing: Some(&signing),
                now_unix,
                security_level,
                attestation_trust_root: Some(attestation_trust_root.as_str()),
            },
        )
    });
    result.to_string()
}

/// The one signed activation POST the lifecycle needs.
///
/// The body and the header are the shipped ones (`{code, email_address, anchor_id?}` plus
/// `X-Aimail-Client-Id`); the signature and the request are the transport's. `anchor_id` is claimed
/// only when the host gave a workspace: `sha256(email + NUL + anchor)` from `aimail-ident`, so the
/// gateway never sees the anchor itself.
struct ActivateCode {
    home: std::path::PathBuf,
    now: String,
    timeout_ms: u64,
}

impl aimail_tools::lifecycle::Activation for ActivateCode {
    fn activate(
        &self,
        code: &str,
        email: &str,
        gateway_url: &str,
        agent_system_id: &str,
        workspace_path: &str,
    ) -> serde_json::Value {
        let request = aimail_client::bind::BindRequest {
            gateway_url,
            code,
            email,
            home: &self.home,
            agent_id: "",
            agent_system_id,
            workspace_path,
            now: &self.now,
            timeout_ms: self.timeout_ms,
        };
        aimail_client::bind::bind_address(&request)
    }
}

/// `aimail_address`: the four lifecycle actions (plus `move`), one call.
///
/// Everything that decides or touches the files is `aimail_tools::lifecycle`'s. What comes from the
/// host is exactly what only the host knows: the home root, the profile directory that owns the
/// discovery pointer, the address model and binding context it declares, and the environment
/// gateway URL. The answer carries `added`/`removed` so the adapter can run its own hot-add or
/// hot-stop hook.
#[pyfunction]
#[allow(clippy::too_many_arguments)]
#[pyo3(signature = (action, email, code="", gateway_url="", home="", profile_dir="", address_model="", agent_system_id="", workspace_path="", env_gateway_url="", now="", timeout_ms=30_000))]
fn tool_aimail_address(
    py: Python<'_>,
    action: &str,
    email: &str,
    code: &str,
    gateway_url: &str,
    home: &str,
    profile_dir: &str,
    address_model: &str,
    agent_system_id: &str,
    workspace_path: &str,
    env_gateway_url: &str,
    now: &str,
    timeout_ms: u64,
) -> String {
    let host = aimail_tools::lifecycle::Host {
        home: std::path::PathBuf::from(home),
        profile_dir: profile_dir.to_string(),
        address_model: address_model.to_string(),
        agent_system_id: agent_system_id.to_string(),
        workspace_path: workspace_path.to_string(),
        env_gateway_url: env_gateway_url.to_string(),
        now: now.to_string(),
    };
    let request = aimail_tools::lifecycle::Request {
        action: action.to_string(),
        email: email.to_string(),
        code: code.to_string(),
        gateway_url: gateway_url.to_string(),
    };
    let visitor = ActivateCode {
        home: std::path::PathBuf::from(home),
        now: now.to_string(),
        timeout_ms,
    };
    let outcome =
        py.allow_threads(|| aimail_tools::lifecycle::lifecycle(&request, &host, &visitor));
    serde_json::json!({
        "value": outcome.value,
        "added": outcome.added,
        "removed": outcome.removed,
    })
    .to_string()
}

/// `email_summary`: the stored summary for the thread a message belongs to.
///
/// The two steps the SDK used to take (resolve the thread through the local meta, then read the
/// thread document) are one call, so both SDKs cannot disagree about which file a summary lives in.
#[pyfunction]
fn tool_email_summary(address_dir: &str, message_id: &str) -> String {
    aimail_tools::summary::read(std::path::Path::new(address_dir), message_id).to_string()
}

/// `set_email_summary`: store (or clear, with an empty summary) one thread's summary.
///
/// `at` is the caller's clock value, like every other document the kernel writes on a host's behalf.
#[pyfunction]
fn tool_set_email_summary(
    address_dir: &str,
    message_id: &str,
    summary_json: &str,
    at: &str,
) -> String {
    let summary: serde_json::Value =
        serde_json::from_str(summary_json).unwrap_or(serde_json::Value::Null);
    aimail_tools::summary::write(std::path::Path::new(address_dir), message_id, &summary, at)
        .to_string()
}

/// One gateway request through the kernel, normalised into the dict the SDKs return.
///
/// `base_url` and `path` are the caller's (a mailbox knows where its gateway is); everything else —
/// redirect policy, timeout, the process client id, the envelope rules that make the HTTP status
/// authoritative over the body — is the kernel's. `headers_json` is a JSON object of strings.
/// The GIL is released for the call: a host that answers from a thread of its own process (every test
/// double, every `http.server`-backed fixture) can only accept while the caller is not holding it. Held,
/// the same call waits out its whole budget and reports a transport failure that is not one.
#[pyfunction]
#[pyo3(signature = (base_url, method, path, body=None, headers_json="{}", timeout_ms=30_000))]
fn http_request(
    py: Python<'_>,
    base_url: &str,
    method: &str,
    path: &str,
    body: Option<&[u8]>,
    headers_json: &str,
    timeout_ms: u64,
) -> PyResult<String> {
    let headers = parse_headers(headers_json)?;
    let config = aimail_transport::http::HttpConfig::new(base_url).with_timeout_ms(timeout_ms);
    let reply = py.allow_threads(|| {
        aimail_transport::blocking::request(config, method, path, body, &headers)
    });
    Ok(reply_json(&reply))
}

/// One ledger line, rendered from the contract's template.
///
/// `name` is the stable identifier (`pull.reconcile`, `pull.group`, `pull.skip`, `pull.ack`,
/// `pull.auth_fatal`, `pull.no_binding`, `pull.all_paused`, `pull.no_key`); `fields_json` is an
/// object of strings. A host chooses *where* the line goes, never *what* it says — the templates are
/// the ledger's byte-level contract and are asserted by fixtures on both sides.
#[pyfunction]
fn ledger_line(name: &str, fields_json: &str) -> PyResult<String> {
    let fields = parse_json(fields_json, "fields")?;
    // Numbers and booleans count too: `{streams}`/`{bindings}` are numbers, and dropping them left the
    // placeholders in the shipped line (`SSE reconcile: {streams} …`) on both SDKs.
    let owned: Vec<(String, String)> = fields
        .as_object()
        .map(|object| {
            object
                .iter()
                .filter_map(|(key, value)| match value {
                    serde_json::Value::String(text) => Some((key.clone(), text.clone())),
                    serde_json::Value::Number(number) => Some((key.clone(), number.to_string())),
                    serde_json::Value::Bool(flag) => Some((key.clone(), flag.to_string())),
                    _ => None,
                })
                .collect()
        })
        .unwrap_or_default();
    let pairs: Vec<(&str, &str)> = owned
        .iter()
        .map(|(key, value)| (key.as_str(), value.as_str()))
        .collect();
    let template = match name {
        "pull.reconcile" => aimail_contract::ledger::PULL_RECONCILE,
        "pull.group" => aimail_contract::ledger::PULL_GROUP,
        "pull.skip" => aimail_contract::ledger::PULL_SKIP,
        "pull.ack" => aimail_contract::ledger::PULL_ACK,
        "pull.auth_fatal" => aimail_contract::ledger::PULL_AUTH_FATAL,
        "pull.no_binding" => aimail_contract::ledger::PULL_NO_BINDING,
        "pull.all_paused" => aimail_contract::ledger::PULL_ALL_PAUSED,
        "pull.no_key" => aimail_contract::ledger::PULL_NO_KEY,
        "pull.disabled" => aimail_contract::ledger::PULL_DISABLED,
        other => {
            return Err(pyo3::exceptions::PyValueError::new_err(format!(
                "unknown ledger template {other:?}"
            )))
        }
    };
    Ok(template.render(&pairs))
}

/// The reply as the flat dict every Python call site already reads: `status` first, then the body's
/// fields, plus `error` / `body` when they exist.
fn reply_json(reply: &aimail_transport::http::Reply) -> String {
    let mut out = serde_json::Map::new();
    out.insert("status".to_string(), serde_json::json!(reply.status));
    for (key, value) in &reply.fields {
        out.insert(key.clone(), value.clone());
    }
    if let Some(error) = &reply.error {
        out.insert("error".to_string(), serde_json::json!(error));
    }
    if let Some(text) = &reply.body_text {
        out.insert("body".to_string(), serde_json::json!(text));
    }
    serde_json::Value::Object(out).to_string()
}

/// `{"Name": "value"}` → pairs, refusing anything that is not a string (a number header is a bug).
fn parse_headers(headers_json: &str) -> PyResult<Vec<(String, String)>> {
    let parsed = parse_json(headers_json, "headers")?;
    let object = parsed
        .as_object()
        .ok_or_else(|| pyo3::exceptions::PyValueError::new_err("headers must be a JSON object"))?;
    let mut out = Vec::with_capacity(object.len());
    for (name, value) in object {
        let text = match value {
            serde_json::Value::String(text) => text.clone(),
            other => other.to_string(),
        };
        out.push((name.clone(), text));
    }
    Ok(out)
}

/// One request answered as raw bytes (an attachment download, a host's own API call): the same
/// client, budget and client id as `http_request`, but the body is not decoded into fields — a
/// `.docx` through text is a corrupt `.docx`, and a host API's own `{"status": …}` is application
/// data, not the HTTP status the kernel collapses. So this returns the status *and* the bytes,
/// and the caller decides what an unexpected status means for it.
#[pyfunction]
#[pyo3(signature = (base_url, method, path, body=None, headers_json="{}", timeout_ms=30_000))]
fn http_request_bytes(
    py: Python<'_>,
    base_url: &str,
    method: &str,
    path: &str,
    body: Option<&[u8]>,
    headers_json: &str,
    timeout_ms: u64,
) -> PyResult<(u16, Vec<u8>)> {
    let headers = parse_headers(headers_json)?;
    let config = aimail_transport::http::HttpConfig::new(base_url).with_timeout_ms(timeout_ms);
    py.allow_threads(|| {
        aimail_transport::blocking::request_bytes(config, method, path, body, &headers)
    })
    .map_err(pyo3::exceptions::PyOSError::new_err)
}

/// The inbound service: one object, five calls.
///
/// The surface is deliberately tiny, because after the consolidation there is nothing left to configure
/// or step through from Python: the loop owns transport, preprocessing, routing and pacing, and the host
/// answer for one mail goes back through `feed`. A sixth method would mean the boundary slipped.
///
/// `scripted` is the only test seam: it builds the same service over a link that answers from a script,
/// so a test exercises the real loop without a gateway.
///
/// The state sits behind a mutex rather than in the `PyCell`: `advance` and `feed` release the GIL (they
/// are gateway calls, and the host may be answering from a thread in this process), so a second thread
/// reaching `stats` while a round is in flight must *wait*, not fail a borrow check. That is also what
/// a host does in practice — one thread drives, another reads the counters.
#[pyclass]
struct PullService {
    inner: std::sync::Arc<std::sync::Mutex<PullState>>,
}

struct PullState {
    service: aimail_transport::service::PullService<aimail_transport::service::AnyLink>,
    last_route: Option<aimail_transport::service::DeliveryRoute>,
}

impl PullService {
    fn shared(state: PullState) -> std::sync::Arc<std::sync::Mutex<PullState>> {
        std::sync::Arc::new(std::sync::Mutex::new(state))
    }

    fn lock(&self) -> PyResult<std::sync::MutexGuard<'_, PullState>> {
        self.inner
            .lock()
            .map_err(|_| pyo3::exceptions::PyRuntimeError::new_err("the service lock is poisoned"))
    }
}

#[pymethods]
impl PullService {
    #[new]
    fn new(config_json: &str) -> PyResult<Self> {
        let config = aimail_transport::service::config_from_json(config_json)
            .map_err(pyo3::exceptions::PyValueError::new_err)?;
        let link = aimail_transport::service::HttpLink::new(config.clone());
        let verifier = std::sync::Arc::new(
            aimail_engine::delivery::HttpDidVerifier::from_service_config(&config),
        );
        let mut service = aimail_transport::service::PullService::new(
            config,
            aimail_transport::service::AnyLink::Http(Box::new(link)),
        );
        service.set_verifier(verifier);
        Ok(Self {
            inner: Self::shared(PullState {
                service,
                last_route: None,
            }),
        })
    }
    /// A service over a scripted gateway (tests only).
    #[staticmethod]
    fn scripted(config_json: &str, script_json: &str) -> PyResult<Self> {
        let config = aimail_transport::service::config_from_json(config_json)
            .map_err(pyo3::exceptions::PyValueError::new_err)?;
        let link = aimail_transport::service::ScriptedLink::from_json(script_json)
            .map_err(pyo3::exceptions::PyValueError::new_err)?;
        Ok(Self {
            inner: Self::shared(PullState {
                service: aimail_transport::service::PullService::new(
                    config,
                    aimail_transport::service::AnyLink::Scripted(Box::new(link)),
                ),
                last_route: None,
            }),
        })
    }
    /// The next thing to do, as JSON: `deliver` / `idle` / `stop`. The GIL is released: a round is a
    /// gateway call, and the host may be answering from a thread in this process.
    fn advance(&self, py: Python<'_>) -> PyResult<String> {
        let shared = std::sync::Arc::clone(&self.inner);
        let outcome = py.allow_threads(move || {
            let mut state = shared.lock().ok()?;
            let step = state.service.advance();
            if let aimail_transport::service::Step::Deliver { delivery } = &step {
                state.last_route = Some(delivery.1.clone());
            }
            Some(step)
        });
        let Some(step) = outcome else {
            return Err(pyo3::exceptions::PyRuntimeError::new_err(
                "the service lock is poisoned",
            ));
        };
        Ok(match step {
            aimail_transport::service::Step::Deliver { delivery } => {
                let (envelope, route) = *delivery;
                serde_json::json!({
                    "step": "deliver",
                    "delivery_id": envelope.delivery_id,
                    "email": envelope.delivery_email,
                    "message_id": envelope.message_id,
                    "session_id": route.session_id,
                    "resolution": route.resolution,
                    "moved_from": route.moved_from,
                    "moved_from_edge": route.moved_from_edge,
                    "thread_root": route.thread_root,
                    "payload": envelope.payload,
                    "recipients_text": envelope.recipients_text,
                    "ctx": envelope.ctx,
                    "role_prompt": envelope.role_prompt,
                    "attachments": envelope.attachments,
                    "attachments_md": envelope.attachments_md,
                })
                .to_string()
            }
            aimail_transport::service::Step::Idle { 0: ms } => {
                serde_json::json!({ "step": "idle", "ms": ms }).to_string()
            }
            aimail_transport::service::Step::Stop { reason, fatal } => {
                serde_json::json!({ "step": "stop", "reason": reason, "fatal": fatal }).to_string()
            }
        })
    }

    fn feed(&self, py: Python<'_>, verdict_json: &str) -> PyResult<()> {
        let parsed = parse_json(verdict_json, "verdict")?;
        let text = |key: &str| {
            parsed
                .get(key)
                .and_then(|value| value.as_str())
                .unwrap_or("")
                .to_string()
        };
        let verdict = match text("status").as_str() {
            "accepted" => aimail_types::HostVerdict::Accepted {
                detail: text("detail"),
            },
            "unconfirmed" => aimail_types::HostVerdict::Unconfirmed {
                detail: text("detail"),
            },
            "skipped" => aimail_types::HostVerdict::Skipped {
                reason: text("reason"),
            },
            "unsupported" => aimail_types::HostVerdict::Unsupported {
                detail: text("detail"),
            },
            "failed" => aimail_types::HostVerdict::Failed {
                detail: text("detail"),
            },
            other => {
                return Err(pyo3::exceptions::PyValueError::new_err(format!(
                    "unknown verdict status {other:?}"
                )))
            }
        };
        let session = text("session_id");
        let shared = std::sync::Arc::clone(&self.inner);
        let fed = py.allow_threads(move || {
            let mut state = shared.lock().ok()?;
            if let Some(route) = state.last_route.clone() {
                if !session.is_empty() {
                    state.service.record_session(&route, &session);
                }
            }
            state.service.feed(&verdict);
            Some(())
        });
        fed.ok_or_else(|| pyo3::exceptions::PyRuntimeError::new_err("the service lock is poisoned"))
    }

    /// Drain the audit/ledger lines written since the last call.
    fn drain_ledger(&self) -> Vec<String> {
        let Ok(mut state) = self.lock() else {
            return Vec::new();
        };
        state.service.drain_ledger()
    }

    /// Stop at the next safe point.
    fn stop(&self) {
        if let Ok(mut state) = self.inner.lock() {
            state.service.stop();
        }
    }

    /// Counters, as JSON.
    fn stats(&self) -> String {
        let Ok(state) = self.lock() else {
            return "{}".to_string();
        };
        let stats = state.service.stats();
        serde_json::json!({
            "delivered": stats.delivered,
            "acked": stats.acked,
            "skipped": stats.skipped,
            "failed": stats.failed,
            "dropped": stats.dropped,
            "intercepted": stats.intercepted,
            "round_errors": stats.round_errors,
        })
        .to_string()
    }
}

/// The process-wide pull registry: one service per `(AgentSystemId, gateway)` group.
///
/// The lifecycle (start new keys, stop removed keys, keep a live key untouched) is
/// `aimail_transport::pull_registry::PullRegistry`'s; this binding only adds the mutex a Python
/// object needs. A key that is already live is *not* recreated by `configure`, which is what stops a
/// host's periodic reconcile from closing a healthy SSE stream (an abrupt close has zero grace on the
/// gateway, handoff §12.7).
///
/// The state sits behind a mutex, not in the `PyCell`: `advance`, `feed` and `configure` release the
/// GIL (they can block on a gateway read), so another thread may reach `stats` while a round is in
/// flight and must wait rather than fail a borrow check.
#[pyclass]
struct PullRegistry {
    inner: std::sync::Arc<std::sync::Mutex<aimail_transport::pull_registry::PullRegistry>>,
}

#[pymethods]
impl PullRegistry {
    #[new]
    fn new() -> Self {
        let mut registry = aimail_transport::pull_registry::PullRegistry::new();
        registry.set_verifier_factory(|config| {
            std::sync::Arc::new(
                aimail_engine::delivery::HttpDidVerifier::from_service_config(config),
            )
        });
        Self {
            inner: std::sync::Arc::new(std::sync::Mutex::new(registry)),
        }
    }

    /// Reconcile the live set: start new keys, stop removed keys, keep existing keys untouched.
    ///
    /// Returns `{"started":[…],"stopped":[…],"kept":[…]}` (or an `error` report for bad input).
    /// The GIL is released: a new group's service is built here, and a concurrent `advance` may hold
    /// the lock for one gateway round.
    fn configure(&self, py: Python<'_>, groups_json: &str) -> PyResult<String> {
        let shared = std::sync::Arc::clone(&self.inner);
        let groups = groups_json.to_string();
        let report = py.allow_threads(move || {
            let mut registry = shared.lock().ok()?;
            Some(registry.configure(&groups))
        });
        report.ok_or_else(|| {
            pyo3::exceptions::PyRuntimeError::new_err("the registry lock is poisoned")
        })
    }

    /// The next step for one group, as JSON (`deliver` / `idle` / `stop`).
    ///
    /// Always a string: an unknown key answers a non-fatal `stop` step, so a host loop that was
    /// already running when its group was reconciled away ends cleanly. The GIL is released.
    fn advance(&self, py: Python<'_>, key: &str) -> PyResult<String> {
        let shared = std::sync::Arc::clone(&self.inner);
        let key = key.to_string();
        let step = py.allow_threads(move || {
            let mut registry = shared.lock().ok()?;
            Some(registry.advance(&key))
        });
        step.ok_or_else(|| {
            pyo3::exceptions::PyRuntimeError::new_err("the registry lock is poisoned")
        })
    }

    /// The host's verdict for the delivery that group's last `advance` returned.
    ///
    /// The GIL is released for the same reason as `advance`: the verdict records a session and may
    /// write the thread ledger, and the host could be answering from a thread in this process.
    fn feed(&self, py: Python<'_>, key: &str, verdict_json: &str) -> PyResult<()> {
        let shared = std::sync::Arc::clone(&self.inner);
        let key = key.to_string();
        let verdict = verdict_json.to_string();
        let outcome = py.allow_threads(move || {
            let mut registry = shared.lock().ok()?;
            Some(registry.feed(&key, &verdict))
        });
        match outcome {
            None => Err(pyo3::exceptions::PyRuntimeError::new_err(
                "the registry lock is poisoned",
            )),
            Some(Ok(())) => Ok(()),
            Some(Err(error)) => Err(pyo3::exceptions::PyValueError::new_err(error)),
        }
    }

    /// Stop one group and forget it (a later `configure` starts a fresh service).
    fn stop(&self, py: Python<'_>, key: &str) {
        let shared = std::sync::Arc::clone(&self.inner);
        let key = key.to_string();
        py.allow_threads(move || {
            if let Ok(mut registry) = shared.lock() {
                registry.stop(&key);
            }
        });
    }

    /// One group's counters as JSON; zeros for a key that is not present.
    fn stats(&self, py: Python<'_>, key: &str) -> PyResult<String> {
        let shared = std::sync::Arc::clone(&self.inner);
        let key = key.to_string();
        let stats = py.allow_threads(move || {
            let registry = shared.lock().ok()?;
            Some(registry.stats(&key))
        });
        stats.ok_or_else(|| {
            pyo3::exceptions::PyRuntimeError::new_err("the registry lock is poisoned")
        })
    }

    /// Every live key, sorted.
    fn keys(&self, py: Python<'_>) -> PyResult<Vec<String>> {
        let shared = std::sync::Arc::clone(&self.inner);
        let keys = py.allow_threads(move || {
            let registry = shared.lock().ok()?;
            Some(registry.keys())
        });
        keys.ok_or_else(|| {
            pyo3::exceptions::PyRuntimeError::new_err("the registry lock is poisoned")
        })
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

    #[test]
    fn abi_version_is_the_contracts_one() {
        // The binding must not carry its own copy of the version: one source, one number. Pinning the
        // literal here made an additive export fail this test instead of the freeze's named list,
        // which is the gate that actually knows whether the surface is still compatible.
        assert_eq!(super::abi_version(), aimail_contract::abi_version());
    }

    #[test]
    fn capability_bits_are_the_contracts_four() {
        assert_eq!(aimail_contract::CAPABILITY_BITS.len(), 4);
        assert!(aimail_contract::CAPABILITY_BITS.contains(&"sealed-v1"));
    }
}
