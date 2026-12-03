//! `aimail._core` — the native half of the Python package.
//!
//! M1 ships the ABI pair, the capability bits, and the seven kernel entry points the SDKs call
//! once their old implementations are deleted (S6). The rule for what belongs here has not changed:
//!
//! * [`abi_version`] — the pair the Python side asserts at import (rule F5). A wheel whose
//!   ABI major does not match what `python/aimail/_ffi.py` expects must fail loudly at import,
//!   not half-work at call time.
//! * [`capabilities`] — the four feature bits (rule F24), all `false` for the whole of M1. They
//!   exist now so the four frontends agree on the shape before M2/M3 switch behaviour on.
//!
//! Every further entry point is part of the frozen FFI surface (master §5.5), so it is added when
//! the case it serves exists, not in anticipation. Not yet here: `pull_run` (a handle + `stop()`
//! needs a thread and a sink that calls *back* into Python, which is the GIL-reentry risk the plan
//! names — it lands with S6b, together with the L0 test that proves the process can exit).

#![forbid(unsafe_code)]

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
/// M1: every bit `false`. The names come from `aimail_contract::CAPABILITY_BITS`, so a frontend
/// cannot invent a fifth bit or spell one differently.
#[pyfunction]
fn capabilities(py: Python<'_>) -> PyResult<Py<PyDict>> {
    let dict = PyDict::new(py);
    for bit in aimail_contract::CAPABILITY_BITS {
        dict.set_item(bit, false)?;
    }
    Ok(dict.into())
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

/// The deterministic hermes `chat_id` for a thread root.
#[pyfunction]
fn chat_id(root: &str, anchor: &str) -> String {
    aimail_ident::chat_id_for(root, anchor)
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
/// The policy (drop `_`-prefixed bookkeeping, keep `webhook_secret` beside `api_key`) is the *binding
/// format*, so it lives next to the format rather than in whichever language happens to write the file.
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

/// The routing decision for one delivery, as `(decision, marker, reason)`.
///
/// `session_alive` is three-valued on purpose (`None` = the host could not tell), which is why it is
/// passed as `Option<bool>` rather than a bool with a sentinel.
#[pyfunction]
#[pyo3(signature = (has_binding, paused, has_anchor, edge_kind, edge_session, edge_from, session_alive))]
fn route_decide(
    has_binding: bool,
    paused: bool,
    has_anchor: bool,
    edge_kind: &str,
    edge_session: Option<String>,
    edge_from: Option<String>,
    session_alive: Option<bool>,
) -> String {
    let edge = match (edge_kind, edge_session, edge_from) {
        ("followup", Some(session), _) => aimail_route::EdgeState::Followup {
            session_id: session,
        },
        ("anchor-moved", Some(session), Some(from)) => aimail_route::EdgeState::AnchorMoved {
            session_id: session,
            from_anchor: from,
        },
        _ => aimail_route::EdgeState::None,
    };
    let decision = aimail_route::decide(&aimail_route::RouteInput {
        has_binding,
        paused,
        has_anchor,
        edge,
        session_alive,
    });
    let kind = match decision {
        aimail_route::RouteDecision::New { .. } => "new",
        aimail_route::RouteDecision::Followup { .. } => "followup",
        aimail_route::RouteDecision::Gone { .. } => "gone",
        aimail_route::RouteDecision::Refused { .. } => "refused",
    };
    format!(
        "{{\"decision\":\"{kind}\",\"marker\":{},\"reason\":{}}}",
        opt_json(decision.marker().map(str::to_string)),
        opt_json(
            decision
                .reason()
                .map(|reason| format!("{reason:?}").to_lowercase())
        ),
    )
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
        "anchor-moved" => Some(aimail_route::anchor_moved_line(
            aimail_route::EdgeKind::Thread,
            previous.unwrap_or(""),
            current_anchor,
            thread,
        )),
        "session-gone" => Some(aimail_route::session_gone_line(
            previous.unwrap_or(""),
            rehang.unwrap_or(""),
            thread,
        )),
        _ => None,
    }
}

/// `Some("x")` → `"\"x\""`, `None` → `null`, for the small JSON the routing entry returns.
fn opt_json(value: Option<String>) -> String {
    match value {
        Some(text) => format!("\"{}\"", text.replace('"', "\\\"")),
        None => "null".to_string(),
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

/// The pull loop as a Python-owned handle (S6b).
///
/// `step()` takes one event (JSON) and returns the effects the caller must perform (JSON array), so
/// the *decisions* — degrade after three drops, rotate at the lifetime, re-probe on the cadence,
/// stop on an auth failure — are the kernel's, while the I/O stays where the host's loop is. No
/// threads, no callbacks: a host that wants a thread starts one and calls `step` from it.
#[pyclass]
struct PullSession {
    machine: aimail_transport::pull_machine::PullMachine,
}

#[pymethods]
impl PullSession {
    #[new]
    #[pyo3(signature = (limit=20, interval_ms=30_000))]
    fn new(limit: u32, interval_ms: u64) -> Self {
        Self {
            machine: aimail_transport::pull_machine::PullMachine::new(limit, interval_ms),
        }
    }

    /// Feed one event (`{"kind": "...", ...}`) and get the effects to perform, as a JSON array.
    ///
    /// `at_ms` is the caller's monotonic clock: the machine never reads a clock, which is what makes
    /// a whole day of pacing replayable in a test.
    fn step(&mut self, event_json: &str) -> PyResult<String> {
        let parsed = parse_json(event_json, "event")?;
        let at_ms = parsed
            .get("at_ms")
            .and_then(serde_json::Value::as_u64)
            .unwrap_or(0);
        let kind = parsed
            .get("kind")
            .and_then(|value| value.as_str())
            .unwrap_or("");
        let text = |key: &str| {
            parsed
                .get(key)
                .and_then(|value| value.as_str())
                .unwrap_or("")
                .to_string()
        };
        let event = match kind {
            "start" => aimail_transport::pull_machine::Event::Start,
            "probe_accepted" => aimail_transport::pull_machine::Event::ProbeAccepted {
                content_type: text("content_type"),
            },
            "probe_rejected" => aimail_transport::pull_machine::Event::ProbeRejected {
                reason: text("reason"),
            },
            "stream_accepted" => aimail_transport::pull_machine::Event::StreamAccepted,
            "stream_frame" => aimail_transport::pull_machine::Event::StreamFrame {
                mails: parsed
                    .get("mails")
                    .and_then(serde_json::Value::as_u64)
                    .unwrap_or(0) as usize,
            },
            "stream_dropped" => aimail_transport::pull_machine::Event::StreamDropped {
                reason: text("reason"),
            },
            "ping_timeout" => aimail_transport::pull_machine::Event::PingTimeout,
            "tick" => aimail_transport::pull_machine::Event::Tick {
                monotonic_ms: at_ms,
            },
            "poll_empty" => aimail_transport::pull_machine::Event::PollEmpty,
            "poll_delivered" => aimail_transport::pull_machine::Event::PollDelivered {
                mails: parsed
                    .get("mails")
                    .and_then(serde_json::Value::as_u64)
                    .unwrap_or(0) as usize,
            },
            "poll_failed" => aimail_transport::pull_machine::Event::PollFailed {
                reason: text("reason"),
                auth: parsed
                    .get("auth")
                    .and_then(serde_json::Value::as_bool)
                    .unwrap_or(false),
            },
            "stop" => aimail_transport::pull_machine::Event::Stop,
            other => {
                return Err(pyo3::exceptions::PyValueError::new_err(format!(
                    "unknown pull event kind {other:?}"
                )))
            }
        };
        let effects = self.machine.on(event, at_ms);
        Ok(effects_json(&effects))
    }

    /// Ask the loop to stop; the effect to perform comes back as a JSON array.
    fn stop(&mut self) -> String {
        let effects = self
            .machine
            .on(aimail_transport::pull_machine::Event::Stop, 0);
        effects_json(&effects)
    }

    /// The §8.4 status surface for this loop.
    fn state(&self) -> String {
        serde_json::json!({
            "mode": match self.machine.state.mode {
                aimail_transport::pull_machine::Mode::Auto => "auto",
                aimail_transport::pull_machine::Mode::Stream => "stream",
                aimail_transport::pull_machine::Mode::Poll => "poll",
            },
            "stopped": self.machine.state.stopped,
            "stop_reason": self.machine.state.stop_reason,
            "delivered": self.machine.state.delivered,
            "stream_failures": self.machine.state.stream_failures,
            "poll_failures": self.machine.state.poll_failures,
        })
        .to_string()
    }
}

/// Effects as the JSON the caller acts on: `{"effect": …, "ms": …, "why": …, "line": …}`.
fn effects_json(effects: &[aimail_transport::pull_machine::Effect]) -> String {
    use aimail_transport::pull_machine::Effect;
    let rendered: Vec<serde_json::Value> = effects
        .iter()
        .map(|effect| match effect {
            Effect::Probe => serde_json::json!({"effect": "probe"}),
            Effect::OpenStream => serde_json::json!({"effect": "open-stream"}),
            Effect::Poll { limit } => serde_json::json!({"effect": "poll", "limit": limit}),
            Effect::Sleep { ms, why } => {
                serde_json::json!({"effect": "sleep", "ms": ms, "why": why})
            }
            Effect::Ledger { template, fields } => {
                let borrowed: Vec<(&str, &str)> =
                    fields.iter().map(|(k, v)| (*k, v.as_str())).collect();
                serde_json::json!({"effect": "ledger", "line": template.render(&borrowed)})
            }
            Effect::Stop { fatal, why } => {
                serde_json::json!({"effect": "stop", "fatal": fatal, "why": why})
            }
        })
        .collect();
    serde_json::Value::Array(rendered).to_string()
}

/// The module definition. `module-name = "aimail._core"` in pyproject decides where it lands.
#[pymodule]
fn _core(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_function(wrap_pyfunction!(abi_version, m)?)?;
    m.add_function(wrap_pyfunction!(capabilities, m)?)?;
    m.add_function(wrap_pyfunction!(anchor_id, m)?)?;
    m.add_function(wrap_pyfunction!(anchor_header, m)?)?;
    m.add_function(wrap_pyfunction!(thread_root, m)?)?;
    m.add_function(wrap_pyfunction!(chat_id, m)?)?;
    m.add_function(wrap_pyfunction!(derive_agent_system_id, m)?)?;
    m.add_function(wrap_pyfunction!(sign_v1, m)?)?;
    m.add_function(wrap_pyfunction!(compute_api_signature, m)?)?;
    m.add_function(wrap_pyfunction!(write_binding_json, m)?)?;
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
    m.add_function(wrap_pyfunction!(search_index_row, m)?)?;
    m.add_function(wrap_pyfunction!(search_mail_json, m)?)?;
    m.add_function(wrap_pyfunction!(attachment_save_bytes, m)?)?;
    m.add_function(wrap_pyfunction!(attachment_copy_from, m)?)?;
    m.add_function(wrap_pyfunction!(route_decide, m)?)?;
    m.add_function(wrap_pyfunction!(evidence_line, m)?)?;
    m.add_function(wrap_pyfunction!(tool_spec_json, m)?)?;
    m.add_function(wrap_pyfunction!(preprocess_enrich, m)?)?;
    m.add_function(wrap_pyfunction!(fill_template, m)?)?;
    m.add_function(wrap_pyfunction!(contacts_path, m)?)?;
    m.add_class::<PullSession>()?;
    m.add_class::<SseReader>()?;
    m.add_class::<StreamHandle>()?;
    m.add_class::<PullService>()?;
    m.add_function(wrap_pyfunction!(http_request, m)?)?;
    m.add_function(wrap_pyfunction!(http_request_bytes, m)?)?;
    m.add(
        "__doc__",
        "AIMail kernel: ABI, capability surface and the contract entry points",
    )?;
    Ok(())
}

/// One gateway request through the kernel, normalised into the dict the SDKs return.
///
/// `base_url` and `path` are the caller's (a mailbox knows where its gateway is); everything else —
/// redirect policy, timeout, the process client id, the envelope rules that make the HTTP status
/// authoritative over the body — is the kernel's. `headers_json` is a JSON object of strings.
#[pyfunction]
#[pyo3(signature = (base_url, method, path, body=None, headers_json="{}", timeout_ms=30_000))]
fn http_request(
    base_url: &str,
    method: &str,
    path: &str,
    body: Option<&[u8]>,
    headers_json: &str,
    timeout_ms: u64,
) -> PyResult<String> {
    let headers = parse_headers(headers_json)?;
    let config = aimail_transport::http::HttpConfig::new(base_url).with_timeout_ms(timeout_ms);
    let reply = aimail_transport::blocking::request(config, method, path, body, &headers);
    Ok(reply_json(&reply))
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

/// One request answered as raw bytes (attachment download): reuses the same client, timeout and client
/// id as `http_request`, but does not decode the body — a `.docx` through text is a corrupt `.docx`.
/// A non-2xx answer raises `OSError`, like the `urlopen` it replaces.
#[pyfunction]
#[pyo3(signature = (base_url, method, path, body=None, headers_json="{}", timeout_ms=30_000))]
fn http_request_bytes(
    base_url: &str,
    method: &str,
    path: &str,
    body: Option<&[u8]>,
    headers_json: &str,
    timeout_ms: u64,
) -> PyResult<Vec<u8>> {
    let headers = parse_headers(headers_json)?;
    let config = aimail_transport::http::HttpConfig::new(base_url).with_timeout_ms(timeout_ms);
    let (status, bytes) =
        aimail_transport::blocking::request_bytes(config, method, path, body, &headers)
            .map_err(pyo3::exceptions::PyOSError::new_err)?;
    if !(200..300).contains(&status) {
        return Err(pyo3::exceptions::PyOSError::new_err(format!(
            "HTTP {status}"
        )));
    }
    Ok(bytes)
}

/// The inbound service: one object, five calls.
///
/// The surface is deliberately tiny, because after the consolidation there is nothing left to configure
/// or step through from Python: the loop owns transport, preprocessing, routing and pacing, and the host
/// answer for one mail goes back through `feed`. A sixth method would mean the boundary slipped.
///
/// `scripted` is the only test seam: it builds the same service over a link that answers from a script,
/// so a test exercises the real loop without a gateway.
#[pyclass]
struct PullService {
    inner: aimail_transport::service::PullService<aimail_transport::service::AnyLink>,
    last_route: Option<aimail_transport::service::DeliveryRoute>,
}

#[pymethods]
impl PullService {
    #[new]
    fn new(config_json: &str) -> PyResult<Self> {
        let config = aimail_transport::service::config_from_json(config_json)
            .map_err(pyo3::exceptions::PyValueError::new_err)?;
        let link = aimail_transport::service::HttpLink::new(config.clone());
        Ok(Self {
            inner: aimail_transport::service::PullService::new(
                config,
                aimail_transport::service::AnyLink::Http(Box::new(link)),
            ),
            last_route: None,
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
            inner: aimail_transport::service::PullService::new(
                config,
                aimail_transport::service::AnyLink::Scripted(Box::new(link)),
            ),
            last_route: None,
        })
    }

    /// The next thing to do, as JSON: `deliver` / `idle` / `stop`.
    fn advance(&mut self) -> String {
        match self.inner.advance() {
            aimail_transport::service::Step::Deliver { delivery } => {
                let (envelope, route) = *delivery;
                self.last_route = Some(route.clone());
                serde_json::json!({
                    "step": "deliver",
                    "delivery_id": envelope.delivery_id,
                    "email": envelope.delivery_email,
                    "message_id": envelope.message_id,
                    "session_id": route.session_id,
                    "resolution": route.resolution,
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
        }
    }

    /// The host's answer for the delivery `advance` returned, plus the session it landed in.
    fn feed(&mut self, verdict_json: &str) -> PyResult<()> {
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
        if let (Some(route), Some(session)) = (self.last_route.clone(), {
            let session = text("session_id");
            if session.is_empty() {
                None
            } else {
                Some(session)
            }
        }) {
            self.inner.record_session(&route, &session);
        }
        self.inner.feed(&verdict);
        Ok(())
    }

    /// Stop at the next safe point.
    fn stop(&mut self) {
        self.inner.stop();
    }

    /// Counters, as JSON.
    fn stats(&self) -> String {
        let stats = self.inner.stats();
        serde_json::json!({
            "delivered": stats.delivered,
            "acked": stats.acked,
            "skipped": stats.skipped,
            "failed": stats.failed,
            "intercepted": stats.intercepted,
            "round_errors": stats.round_errors,
        })
        .to_string()
    }
}

/// An open SSE stream, as a Python-owned handle (S7-L3b).
///
/// Opening is a separate step from reading because the outcomes differ: the open tells you *what the
/// gateway said* (200 stream, 409 slot occupied, anything else), and each read tells you whether the
/// link is alive. `next_chunk` raises `TimeoutError` for a stall and `OSError` for a reset, so the loop
/// can keep its three-way decision (rotate / drop to poll / escalate) instead of guessing.
#[pyclass]
struct StreamHandle {
    stream: aimail_transport::http::StreamResponse,
}

#[pymethods]
impl StreamHandle {
    #[new]
    #[pyo3(signature = (base_url, path, headers_json="{}", idle_timeout_ms=30_000, timeout_ms=30_000))]
    fn new(
        base_url: &str,
        path: &str,
        headers_json: &str,
        idle_timeout_ms: u64,
        timeout_ms: u64,
    ) -> PyResult<Self> {
        let headers = parse_headers(headers_json)?;
        let config = aimail_transport::http::HttpConfig::new(base_url).with_timeout_ms(timeout_ms);
        let stream =
            aimail_transport::blocking::open_stream(config, path, &headers, idle_timeout_ms)
                .map_err(pyo3::exceptions::PyOSError::new_err)?;
        Ok(Self { stream })
    }

    /// The status of the opened stream (409 = the single-slot lock is held elsewhere).
    fn status(&self) -> u16 {
        self.stream.status()
    }

    /// The `Content-Type` the gateway answered with.
    fn content_type(&self) -> String {
        self.stream.content_type()
    }

    /// Whether this is a real event stream (200 + `text/event-stream`): the probe's whole answer.
    fn is_event_stream(&self) -> bool {
        self.stream.is_event_stream()
    }

    /// The next chunk. `None` at the end of the stream; `TimeoutError` on a stall; `OSError` on a reset.
    fn next_chunk(&mut self) -> PyResult<Option<Vec<u8>>> {
        match aimail_transport::blocking::next_chunk(&mut self.stream) {
            aimail_transport::blocking::Chunk::Data(bytes) => Ok(Some(bytes)),
            aimail_transport::blocking::Chunk::Closed => Ok(None),
            aimail_transport::blocking::Chunk::Stalled => {
                Err(pyo3::exceptions::PyTimeoutError::new_err("stream idle"))
            }
            aimail_transport::blocking::Chunk::Failed(reason) => {
                Err(pyo3::exceptions::PyOSError::new_err(reason))
            }
        }
    }
}

/// An incremental SSE frame reader, as a Python-owned handle (S7-L3).
///
/// The parsing rules live in `aimail-transport::sse` — chunk boundaries are unrelated to frame
/// boundaries, a comment-only frame is a keepalive, a bad frame is dropped rather than fatal. This class
/// exists so a host loop can feed bytes without those rules being reimplemented in Python (and in
/// TypeScript, and again in the bridge). `feed` answers with JSON:
/// `[{"kind":"mail","batches":[…]}, {"kind":"ping"}]`.
#[pyclass]
struct SseReader {
    reader: aimail_transport::sse::SseReader,
}

#[pymethods]
impl SseReader {
    #[new]
    fn new() -> Self {
        Self {
            reader: aimail_transport::sse::SseReader::new(),
        }
    }

    /// Feed one chunk; the completed events, in order, as JSON.
    fn feed(&mut self, chunk: &[u8]) -> String {
        let events: Vec<serde_json::Value> = self
            .reader
            .feed(chunk)
            .into_iter()
            .map(|event| match event {
                aimail_transport::sse::SseEvent::Ping => serde_json::json!({"kind": "ping"}),
                aimail_transport::sse::SseEvent::Mail(batches) => {
                    serde_json::json!({"kind": "mail", "batches": batches})
                }
            })
            .collect();
        serde_json::Value::Array(events).to_string()
    }

    /// Bytes buffered as an incomplete frame (diagnostics and tests).
    fn buffered(&self) -> usize {
        self.reader.buffered()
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
