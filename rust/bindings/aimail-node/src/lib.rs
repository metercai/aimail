//! `aimail-node` — the Node side of the kernel (S6c).
//!
//! Same rule as the Python binding: this crate adds no behaviour, it only *shows* what the kernel
//! already does. The surface it exposes is the subset the Node SDKs need first (ABI pair, the three
//! identity derivations, the v1 signature, the tool spec, the pull handle), because a binding added
//! before its case exists is a frozen surface nobody can change.
//!
//! Two things are deliberately different from the Python side, and both are napi realities:
//!
//! * **one `ThreadsafeFunction`, on the broker service.** A kernel thread only calls back into JS
//!   for the host-transport broker (H-07 plan A): `BrokerPullService` moves one HTTP request to the
//!   host and waits for `resolve(id, …)`, while the loop/verification/routing/ack stay in the
//!   kernel. The callback stays referenced while the worker runs and is released when it exits, so
//!   the process can end after `stop()`.
//! * **`PullSession` is synchronous.** `step()` returns the effects; the host's loop performs them.
//!   That keeps the binding honest for openclaw/pi, whose runtime is a single-threaded event loop.
//!
//! What is *not* here yet: the platform sub-packages (`@aimail/node-linux-x64-gnu`, …). The naming
//! decision is §10 D-1 (main package + platform sub-packages, plus a platform-specific tarball for
//! the offline L2/L3 fixtures), and inventing half of it now would bake the wrong names into CI.

#![deny(clippy::all)]

use std::collections::HashMap;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{mpsc, Arc, Condvar, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use napi::bindgen_prelude::{AsyncTask, Buffer, Task};
use napi::threadsafe_function::{ErrorStrategy, ThreadsafeFunction, ThreadsafeFunctionCallMode};
use napi::Env;
use napi_derive::napi;

/// The ABI version pair. Node callers compare the major and refuse on a mismatch (rule F5).
#[napi]
pub fn abi_version() -> Vec<u16> {
    let (major, minor) = aimail_contract::abi_version();
    vec![major, minor]
}

/// The feature bits this build reports (F24). M3 implements all four.
#[napi]
pub fn capabilities() -> Vec<String> {
    aimail_contract::CAPABILITY_BITS
        .iter()
        .map(|bit| format!("{bit}=true"))
        .collect()
}

/// M3.7 read-only DID status as JSON (no secrets; chain fields through the gateway).
#[napi]
pub fn did_status(email: String, home: Option<String>) -> String {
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
    serde_json::to_string(&aimail_client::status::did_status(&home, &email))
        .unwrap_or_else(|_| r#"{"error":"status_encode_failed"}"#.to_string())
}

fn default_aimail_home(home: Option<String>) -> std::path::PathBuf {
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
#[napi]
pub fn rotate_mail_signing(email: String, home: Option<String>) -> String {
    serde_json::to_string(&aimail_client::mail_rotation::rotate_mail_signing(
        &default_aimail_home(home),
        &email,
    ))
    .unwrap_or_else(|_| r#"{"success":false,"error":"encode_failed"}"#.to_string())
}

/// M3.3b rotate the api-access DID for an address.
#[napi]
pub fn rotate_api_access(email: String, home: Option<String>) -> String {
    serde_json::to_string(&aimail_client::mail_rotation::rotate_api_access(
        &default_aimail_home(home),
        &email,
    ))
    .unwrap_or_else(|_| r#"{"success":false,"error":"encode_failed"}"#.to_string())
}

/// M3.3 rotate the KeyEncryption key/anchor for an address.
#[napi]
pub fn rotate_key_encryption(email: String, home: Option<String>) -> String {
    serde_json::to_string(&aimail_client::key_encryption::rotate_key_encryption(
        &default_aimail_home(home),
        &email,
    ))
    .unwrap_or_else(|_| r#"{"success":false,"error":"encode_failed"}"#.to_string())
}

/// M3.3 revoke the currently published KeyEncryption anchor for an address.
#[napi]
pub fn revoke_key_encryption(email: String, home: Option<String>) -> String {
    serde_json::to_string(&aimail_client::key_encryption::revoke_key_encryption(
        &default_aimail_home(home),
        &email,
    ))
    .unwrap_or_else(|_| r#"{"success":false,"error":"encode_failed"}"#.to_string())
}

/// `sha256(lower(email) + NUL + anchor)` — the token the gateway stores and re-checks.
#[napi]
pub fn anchor_id(email: String, anchor: String) -> String {
    aimail_ident::anchor_id(&email, &anchor)
}

/// The `X-Aimail-Anchor` value for `[[email, workspace_path], …]` pairs.
#[napi]
pub fn anchor_header(bindings: Vec<Vec<String>>) -> String {
    let pairs: Vec<(String, String)> = bindings
        .into_iter()
        .map(|pair| {
            let mut iter = pair.into_iter();
            (
                iter.next().unwrap_or_default(),
                iter.next().unwrap_or_default(),
            )
        })
        .collect();
    aimail_ident::anchor_header(
        pairs
            .iter()
            .map(|(email, anchor)| (email.as_str(), anchor.as_str())),
    )
}

/// The thread root of one delivery (JSON in, so the shape matches the Python side).
#[napi]
pub fn thread_root(payload_json: String, headers_json: String) -> napi::Result<String> {
    let payload = parse(&payload_json, "payload")?;
    let headers = parse(&headers_json, "headers")?;
    Ok(aimail_ident::thread_root(&payload, &headers))
}

/// `asid_<32 hex>` from the agent home and the machine fingerprint.
///
/// The host still supplies both inputs (its home, its fingerprint seam); the derivation — which is what
/// must never drift, because two hosts that derive the same id aggregate each other's mail — is here.
#[napi]
pub fn derive_agent_system_id(
    agent_home: String,
    hardware_fingerprint: String,
) -> napi::Result<String> {
    aimail_ident::derive_agent_system_id(&agent_home, &hardware_fingerprint)
        .map_err(|error| napi::Error::from_reason(format!("agent system id: {error}")))
}

/// Ensure the host's AIMail Client key exists and return its `did:key` id.
#[napi]
pub fn ensure_client_identity(
    home: Option<String>,
    selector: Option<String>,
) -> napi::Result<String> {
    let home = default_aimail_home(home);
    let result = match selector
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        Some(selector) => aimail_store::client::ensure_client_identity_for(&home, selector),
        None => aimail_store::client::ensure_client_identity(&home),
    };
    result
        .map(|(id, _key)| id)
        .map_err(|error| napi::Error::from_reason(error.detail))
}

/// Host-driven single-system Client Rebind. Returns the kernel JSON result.
#[napi]
pub fn rebind_client(
    gateway_url: String,
    home: Option<String>,
    selector: Option<String>,
    timeout_ms: Option<u32>,
) -> String {
    let home = default_aimail_home(home);
    let request = aimail_client::client_rebind::ClientRebindRequest {
        gateway_url: &gateway_url,
        home: &home,
        selector: selector.as_deref().unwrap_or(""),
        timeout_ms: u64::from(timeout_ms.unwrap_or(30_000)),
    };
    serde_json::to_string(&aimail_client::client_rebind::rebind_client(&request))
        .unwrap_or_else(|_| r#"{"success":false,"error":"rebind_encode_failed"}"#.to_string())
}

/// Host-driven Client member leave. Returns the kernel JSON result.
#[napi]
pub fn leave_client_member(
    gateway_url: String,
    address: String,
    system_id: String,
    home: Option<String>,
    selector: Option<String>,
    timeout_ms: Option<u32>,
) -> String {
    let home = default_aimail_home(home);
    let request = aimail_client::client_leave::ClientLeaveRequest {
        gateway_url: &gateway_url,
        home: &home,
        selector: selector.as_deref().unwrap_or(""),
        address: &address,
        system_id: &system_id,
        timeout_ms: u64::from(timeout_ms.unwrap_or(30_000)),
    };
    serde_json::to_string(&aimail_client::client_leave::leave_client_member(&request))
        .unwrap_or_else(|_| r#"{"success":false,"error":"leave_encode_failed"}"#.to_string())
}

/// The deterministic hermes `chat_id` for a thread root.
#[napi]
pub fn chat_id(root: String, anchor: String) -> String {
    aimail_ident::chat_id_for(&root, &anchor)
}

/// H-05: the canonical `system_id` predicate (single segment, no traversal, no trimming).
#[napi]
pub fn is_valid_system_id(value: String) -> bool {
    aimail_ident::is_valid_system_id(&value)
}

/// H-05: the canonical client reference predicate (`agent_system_id` / `X-Aimail-Client-Id`).
#[napi]
pub fn is_valid_client_ref(value: String) -> bool {
    aimail_ident::is_valid_client_ref(&value)
}

/// H-05: the canonical address predicate (dot-atom local part, DNS labels, no trimming).
#[napi]
pub fn is_valid_email(value: String) -> bool {
    aimail_ident::is_valid_email(&value)
}

/// H-05: the address directory name (non `[A-Za-z0-9_.-]` → `_`, `.`/`..`/empty → `unnamed`).
#[napi]
pub fn address_dir_name(address: String) -> String {
    aimail_ident::address_dir_name(&address)
}

/// The `Message-ID` → file-name-safe key rule shared with the store's meta/attachments.
#[napi]
pub fn sanitize_message_id(message_id: String) -> String {
    aimail_contract::sanitize_message_id(&message_id)
}

/// The v1 signature as `[timestamp, signature]`, or `null` when the key is empty.
#[napi]
pub fn sign_v1(
    api_key: String,
    method: String,
    path: String,
    body: String,
    timestamp_ms: i64,
) -> Option<Vec<String>> {
    aimail_auth::sign_v1(&api_key, &method, &path, body.as_bytes(), timestamp_ms)
        .map(|signed| vec![signed.timestamp, signed.signature])
}

/// The v1 signature over **raw bytes**, for callers whose body is a `Uint8Array`.
///
/// `signV1` takes a string; handing it a binary body would encode and re-decode it, and any byte that
/// is not valid UTF-8 comes back as a replacement character — a different hash, a signature the gateway
/// rejects, and no clue why. `Buffer` is the shape napi uses for "these are bytes".
#[napi]
pub fn sign_v1_bytes(
    api_key: String,
    method: String,
    path: String,
    body: napi::bindgen_prelude::Buffer,
    timestamp_ms: i64,
) -> Option<Vec<String>> {
    aimail_auth::sign_v1(&api_key, &method, &path, body.as_ref(), timestamp_ms)
        .map(|signed| vec![signed.timestamp, signed.signature])
}

/// Write one binding file through the kernel (`0700` parent, `0600` file, atomic rename).
///
/// Same shape as the Python export: the kernel re-renders the JSON, and the rendering is byte-equal to
/// what the TypeScript writer produces for the same ordered fields.
#[napi]
pub fn write_binding_json(
    home: String,
    system_id: String,
    address: String,
    json_text: String,
) -> napi::Result<String> {
    let doc = aimail_store::binding::BindingDoc::parse(json_text.as_bytes()).map_err(|error| {
        napi::Error::from_reason(format!("binding is not a JSON object: {error}"))
    })?;
    let layout = aimail_store::binding::BindingFile::at(home);
    layout
        .write(&system_id, &address, &doc)
        .map(|path| path.to_string_lossy().to_string())
        .map_err(|error| napi::Error::from_reason(error.to_string()))
}

/// The admission verdict for one binding, as JSON (the one predicate both SDKs ask).
///
/// `groupable` / `armable` carry the kernel's refusal tokens (`not-v2`, `not-agent-scope`,
/// `other-agent-system`, `refused-by-gateway`, `not-provenanced`, plus `paused` for `armable`);
/// `v1` / `v2` / `agent_scope` are `BindingDoc`'s predicates and `provenance` is its reason.
/// `refused_by_gateway` stays the adapter's in-process fact and is passed in, never remembered here.
#[napi]
pub fn binding_verdict_json(
    json_text: String,
    agent_system_id: String,
    refused_by_gateway: bool,
) -> napi::Result<String> {
    aimail_store::binding::verdict_json(&json_text, &agent_system_id, refused_by_gateway)
        .map_err(|error| napi::Error::from_reason(error.to_string()))
}

/// The binding file path for one address (`systems/<sid>/<cleaned address>/<binding file>`).
///
/// Exported because the *layout* decides it (the cleaned-name rule, the file name) and a caller that
/// builds the path itself is a second definition of where a user's credentials live.
#[napi]
pub fn binding_path(home: String, system_id: String, address: String) -> String {
    aimail_store::binding::BindingFile::at(home)
        .path_for(&system_id, &address)
        .to_string_lossy()
        .to_string()
}

/// One binding document by address, as JSON (`None` when absent).
///
/// Absent and corrupt are different answers and stay different: a missing file is `None`, a broken one
/// is an error — a caller that conflates them mints a key over an existing binding.
#[napi]
pub fn read_binding_json(
    home: String,
    system_id: String,
    address: String,
) -> napi::Result<Option<String>> {
    let layout = aimail_store::binding::BindingFile::at(home);
    match layout.read(&system_id, &address) {
        Ok(Some(doc)) => Ok(Some(doc.render())),
        Ok(None) => Ok(None),
        Err(error) => Err(napi::Error::from_reason(error.to_string())),
    }
}

/// Every binding under one system as a JSON array of documents, sorted by path.
///
/// Tolerant per file, like the shipped loop: one unreadable binding must not hide the others.
#[napi]
pub fn scan_bindings_json(home: String, system_id: String) -> String {
    let layout = aimail_store::binding::BindingFile::at(home);
    let docs: Vec<serde_json::Value> = layout
        .scan(&system_id)
        .into_iter()
        .map(|(_path, doc)| serde_json::Value::Object(doc.fields().clone()))
        .collect();
    serde_json::Value::Array(docs).to_string()
}

/// Write a private file the way the store does: `0700` parent, `0600` at creation, atomic rename.
#[napi]
pub fn write_private_text(path: String, text: String, ensure_dir: bool) -> napi::Result<()> {
    let target = std::path::PathBuf::from(path);
    let result = if ensure_dir {
        aimail_store::private::write_text(&target, text.as_bytes()).map(|_| ())
    } else {
        aimail_store::private::write_atomic(&target, text.as_bytes())
    };
    result.map_err(|error| napi::Error::from_reason(error.to_string()))
}

/// Ensure a private directory exists (`0700`), creating parents as needed.
///
/// Exported because "this directory holds credentials or mail" is the layout's judgement, and a caller
/// that passes `{ mode: 0o700 }` to `mkdir` can lose it in a refactor without anything failing.
#[napi]
pub fn ensure_private_dir(path: String) -> napi::Result<()> {
    aimail_store::private::ensure_dir(std::path::Path::new(&path))
        .map_err(|error| napi::Error::from_reason(error.to_string()))
}

/// The system pointer at an explicit path, re-rendered by the kernel, or `null` when unusable.
///
/// The path stays the caller's (a pointer lives in the host's profile directory); the two-field document
/// and its tolerant read do not — three writers produced the same bytes.
#[napi]
pub fn pointer_read_json(path: String) -> Option<String> {
    aimail_store::pointer::read(std::path::Path::new(&path)).map(|pointer| pointer.render())
}

/// Write a pointer through the kernel: `0700` parent, `0600` at creation, atomic rename.
#[napi]
pub fn pointer_write_json(path: String, system_id: String, email: String) -> napi::Result<String> {
    let pointer = aimail_store::pointer::Pointer { system_id, email };
    aimail_store::pointer::write(std::path::Path::new(&path), &pointer)
        .map(|written| written.to_string_lossy().to_string())
        .map_err(|error| napi::Error::from_reason(error.to_string()))
}

/// `<home>/systems/<system_id>/<address>/board_creds.json` — one credential file per address directory.
#[napi]
pub fn board_creds_path(home: String, system_id: String, address: String) -> String {
    let layout = aimail_store::binding::BindingFile::at(home);
    aimail_store::board::creds_path(&layout, &system_id, &address)
        .to_string_lossy()
        .to_string()
}

/// The board token this agent holds for one board, or `null` when it has not joined.
#[napi]
pub fn board_credential_token(
    home: String,
    system_id: String,
    address: String,
    board_id: String,
) -> Option<String> {
    let layout = aimail_store::binding::BindingFile::at(home);
    let path = aimail_store::board::creds_path(&layout, &system_id, &address);
    aimail_store::board::token(&path, &board_id)
}

/// Merge one board credential into the document (an invite landed): other boards and unknown keys survive.
#[napi]
pub fn board_upsert_credential(
    home: String,
    system_id: String,
    address: String,
    board_id: String,
    gateway_url: String,
    token: String,
) -> napi::Result<String> {
    let layout = aimail_store::binding::BindingFile::at(home);
    let path = aimail_store::board::creds_path(&layout, &system_id, &address);
    aimail_store::board::upsert(&path, &board_id, &gateway_url, &token)
        .map(|written| written.to_string_lossy().to_string())
        .map_err(|error| napi::Error::from_reason(error.to_string()))
}

/// Release the SDK's board resources from `source_dir` into `target_dir` (H-10), as JSON.
///
/// The content-hash decision (copy / skip / upgrade / never overwrite a user-edited file) and the
/// manifest live in the kernel; the adapter resolves the two directories and keeps board enumeration
/// and packaging assertions. Returns `{"copied":n,"updated":n,"skipped":n}`.
#[napi]
pub fn release_resource_dir(source_dir: String, target_dir: String) -> napi::Result<String> {
    let counts = aimail_store::resources::release_dir(
        std::path::Path::new(&source_dir),
        std::path::Path::new(&target_dir),
    )
    .map_err(|error| napi::Error::from_reason(error.to_string()))?;
    serde_json::to_string(&counts).map_err(|error| napi::Error::from_reason(error.to_string()))
}

/// Index one mail for local search (idempotent on `mid`). Returns the row count for that `mid`.
///
/// `mailDir` is the address's own mail directory; the row is `IndexRow` as JSON (camelCase accepted).
#[napi]
pub fn search_index_row(mail_dir: String, row_json: String) -> napi::Result<i64> {
    aimail_store::search::index_row_json(std::path::Path::new(&mail_dir), &row_json)
        .map_err(|error| napi::Error::from_reason(error.to_string()))
}

/// Search one mail directory; answers with the contract object the SDK already returned.
#[napi]
pub fn search_mail_json(mail_dir: String, options_json: String) -> String {
    aimail_store::search::search_json(std::path::Path::new(&mail_dir), &options_json)
}

/// Write attachment bytes (paths `0700`, file `0600` at creation, atomic). Returns the path.
#[napi]
pub fn attachment_save_bytes(
    mail_dir: String,
    yyyymm: String,
    message_id: String,
    file_name: String,
    bytes: napi::bindgen_prelude::Buffer,
) -> napi::Result<String> {
    aimail_store::attachments::save(
        std::path::Path::new(&mail_dir),
        &yyyymm,
        &message_id,
        &file_name,
        &bytes,
    )
    .map(|written| written.to_string_lossy().to_string())
    .map_err(|error| napi::Error::from_reason(error.to_string()))
}

/// Copy a local file into the attachment directory under `file_name`. Returns the path.
#[napi]
pub fn attachment_copy_from(
    mail_dir: String,
    yyyymm: String,
    message_id: String,
    file_name: String,
    source: String,
) -> napi::Result<String> {
    aimail_store::attachments::copy_from(
        std::path::Path::new(&mail_dir),
        &yyyymm,
        &message_id,
        &file_name,
        std::path::Path::new(&source),
    )
    .map(|written| written.to_string_lossy().to_string())
    .map_err(|error| napi::Error::from_reason(error.to_string()))
}
/// The sharded relative path of a message's local meta (`meta/<xx>/<key>.json`).
#[napi]
pub fn meta_rel_path(message_id: String) -> Option<String> {
    aimail_tools::ids::meta_rel_path(&message_id)
}

/// The shared tool spec, byte for byte.
#[napi]
pub fn tool_spec_json() -> String {
    aimail_contract::tool_spec_json().to_string()
}

/// The DID `AIMail-HttpSig-v1` headers for one request, as a JSON object of strings.
#[napi]
pub fn signed_headers_json(
    identity: String,
    anchor: String,
    method: String,
    path: String,
    body: Option<Buffer>,
    extra_json: Option<String>,
) -> String {
    let body = body.map(|bytes| bytes.to_vec()).unwrap_or_default();
    aimail_transport::service::signed_headers_json(
        "",
        &identity,
        &anchor,
        &method,
        &path,
        &body,
        extra_json.as_deref().unwrap_or("{}"),
    )
}

/// One gateway request, answered as the reply JSON `aimail._core.http_request` returns.
///
/// `AsyncTask`, not a plain call: the request blocks on the network, and a host that answers from a
/// server **in this process** (every test double, every fixture) can only answer while the event loop
/// keeps turning. A synchronous export would stand the loop still until the call's own timeout and
/// report a transport failure that never happened.
#[napi(ts_return_type = "Promise<string>")]
pub fn http_request(
    base_url: String,
    method: String,
    path: String,
    body: Option<Buffer>,
    headers_json: String,
    timeout_ms: u32,
) -> AsyncTask<HttpRequest> {
    AsyncTask::new(HttpRequest {
        base_url,
        method,
        path,
        body: body.map(|bytes| bytes.to_vec()),
        headers_json,
        timeout_ms: u64::from(timeout_ms),
    })
}

/// The same request, answered as `{status, body}`: an attachment is bytes, and a host API's own
/// `status` field is application data rather than the HTTP status.
#[napi(ts_return_type = "Promise<HttpBytes>")]
pub fn http_request_bytes(
    base_url: String,
    method: String,
    path: String,
    body: Option<Buffer>,
    headers_json: String,
    timeout_ms: u32,
) -> AsyncTask<HttpBytesRequest> {
    AsyncTask::new(HttpBytesRequest {
        base_url,
        method,
        path,
        body: body.map(|bytes| bytes.to_vec()),
        headers_json,
        timeout_ms: u64::from(timeout_ms),
    })
}

/// The request a [`http_request`] task performs.
pub struct HttpRequest {
    base_url: String,
    method: String,
    path: String,
    body: Option<Vec<u8>>,
    headers_json: String,
    timeout_ms: u64,
}

impl Task for HttpRequest {
    type Output = String;
    type JsValue = String;

    fn compute(&mut self) -> napi::Result<String> {
        let reply = aimail_transport::blocking::request(
            config(&self.base_url, self.timeout_ms),
            &self.method,
            &self.path,
            self.body.as_deref(),
            &headers(&self.headers_json)?,
        );
        Ok(reply_json(&reply))
    }

    fn resolve(&mut self, _env: Env, output: String) -> napi::Result<String> {
        Ok(output)
    }
}

/// The request a [`http_request_bytes`] task performs.
pub struct HttpBytesRequest {
    base_url: String,
    method: String,
    path: String,
    body: Option<Vec<u8>>,
    headers_json: String,
    timeout_ms: u64,
}

/// One request's status and raw body, as JS receives it.
#[napi(object)]
pub struct HttpBytes {
    /// The HTTP status; `0` when the request never reached the server.
    pub status: u32,
    /// The body, undecoded.
    pub body: Buffer,
}

impl Task for HttpBytesRequest {
    type Output = (u16, Vec<u8>);
    type JsValue = HttpBytes;

    fn compute(&mut self) -> napi::Result<(u16, Vec<u8>)> {
        aimail_transport::blocking::request_bytes(
            config(&self.base_url, self.timeout_ms),
            &self.method,
            &self.path,
            self.body.as_deref(),
            &headers(&self.headers_json)?,
        )
        .map_err(napi::Error::from_reason)
    }

    fn resolve(&mut self, _env: Env, output: (u16, Vec<u8>)) -> napi::Result<HttpBytes> {
        Ok(HttpBytes {
            status: u32::from(output.0),
            body: output.1.into(),
        })
    }
}

fn config(base_url: &str, timeout_ms: u64) -> aimail_transport::http::HttpConfig {
    aimail_transport::http::HttpConfig::new(base_url).with_timeout_ms(timeout_ms)
}

fn headers(json: &str) -> napi::Result<Vec<(String, String)>> {
    let parsed = parse(json, "headers")?;
    let object = parsed
        .as_object()
        .ok_or_else(|| napi::Error::from_reason("headers must be a JSON object"))?;
    object
        .iter()
        .map(|(name, value)| {
            value
                .as_str()
                .map(|value| (name.clone(), value.to_string()))
                .ok_or_else(|| napi::Error::from_reason(format!("header {name:?} is not a string")))
        })
        .collect()
}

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
/// `role_calibrator`: the identity-calibration welcome mail (see the Python binding's twin).
///
/// `AsyncTask` like `http_request`: the call blocks on the network, and a host that answers from a
/// server in this process can only answer while the event loop keeps turning.
#[napi(ts_return_type = "Promise<string>")]
pub fn tool_role_calibrator(
    base_url: String,
    identity: String,
    anchor: String,
    configured: bool,
    timeout_ms: u32,
) -> AsyncTask<RoleCalibrator> {
    AsyncTask::new(RoleCalibrator {
        base_url,
        identity,
        anchor,
        configured,
        timeout_ms: u64::from(timeout_ms),
    })
}

/// The work `tool_role_calibrator` hands to libuv's thread pool.
pub struct RoleCalibrator {
    base_url: String,
    identity: String,
    anchor: String,
    configured: bool,
    timeout_ms: u64,
}

impl Task for RoleCalibrator {
    type Output = String;
    type JsValue = String;

    fn compute(&mut self) -> napi::Result<String> {
        if !aimail_tools::calibrator::may_call(self.configured) {
            return Ok(aimail_tools::calibrator::not_activated().to_string());
        }
        let path = aimail_tools::calibrator::WELCOME_PATH;
        let body = aimail_tools::calibrator::welcome_body();
        let headers = aimail_transport::service::signed_headers_for(
            &self.base_url,
            &self.identity,
            &self.anchor,
            "POST",
            path,
            &body,
        );
        let reply = aimail_transport::blocking::request(
            config(&self.base_url, self.timeout_ms),
            "POST",
            path,
            Some(&body),
            &headers,
        );
        let fields = serde_json::Value::Object(reply.fields.clone());
        Ok(aimail_tools::calibrator::envelope(i64::from(reply.status), &fields).to_string())
    }

    fn resolve(&mut self, _env: Env, output: String) -> napi::Result<String> {
        Ok(output)
    }
}

/// `manage_contacts`: the whitelist tool (see the Python binding's twin).
///
/// Same plan, same envelopes — `contacts::{manage_contacts, call_for, finish}` — so the two SDKs
/// cannot send different queries to the same gateway. `AsyncTask` for the same reason as above.
#[napi(ts_return_type = "Promise<string>")]
#[allow(clippy::too_many_arguments)]
pub fn tool_manage_contacts(
    base_url: String,
    identity: String,
    manager_address: String,
    action: String,
    address: String,
    direction: String,
    description: String,
    configured: bool,
    timeout_ms: u32,
) -> AsyncTask<ManageContacts> {
    AsyncTask::new(ManageContacts {
        base_url,
        identity,
        manager_address,
        action,
        address,
        direction,
        description,
        configured,
        timeout_ms: u64::from(timeout_ms),
    })
}

/// The work `tool_manage_contacts` hands to libuv's thread pool.
pub struct ManageContacts {
    base_url: String,
    identity: String,
    manager_address: String,
    action: String,
    address: String,
    direction: String,
    description: String,
    configured: bool,
    timeout_ms: u64,
}

impl Task for ManageContacts {
    type Output = String;
    type JsValue = String;

    fn compute(&mut self) -> napi::Result<String> {
        let intent = match aimail_tools::contacts::manage_contacts(
            &self.action,
            &self.address,
            &self.direction,
            &self.description,
            self.configured,
            &self.manager_address,
            &self.identity,
        ) {
            Ok(intent) => intent,
            Err(refusal) => return Ok(refusal.to_string()),
        };
        let call = aimail_tools::contacts::call_for(&intent, &self.identity);
        let headers = aimail_transport::service::signed_headers_for(
            &self.base_url,
            &self.identity,
            "",
            call.method,
            &call.path,
            call.body.as_deref().unwrap_or(&[]),
        );
        let reply = aimail_transport::blocking::request(
            config(&self.base_url, self.timeout_ms),
            call.method,
            &call.path,
            call.body.as_deref(),
            &headers,
        );
        let fields = serde_json::Value::Object(reply.fields.clone());
        Ok(aimail_tools::contacts::finish(
            &intent,
            i64::from(reply.status),
            &fields,
            &self.manager_address,
        )
        .to_string())
    }

    fn resolve(&mut self, _env: Env, output: String) -> napi::Result<String> {
        Ok(output)
    }
}

/// Bind one address: key + proof + activation HTTP + adoption + binding (one kernel call).
#[napi]
#[allow(clippy::too_many_arguments)]
pub async fn bind_address(
    gateway_url: String,
    code: String,
    email: String,
    home: String,
    agent_id: String,
    agent_system_id: String,
    workspace_path: String,
    now: String,
    timeout_ms: u32,
) -> String {
    // The kernel HTTP stack is blocking; run it off the napi/tokio worker so the JS event loop
    // (and an in-process test gateway) can answer while the bind is in flight.
    let result = tokio::task::spawn_blocking(move || {
        aimail_client::bind::bind_address(&aimail_client::bind::BindRequest {
            gateway_url: &gateway_url,
            code: &code,
            email: &email,
            home: std::path::Path::new(&home),
            agent_id: &agent_id,
            agent_system_id: &agent_system_id,
            workspace_path: &workspace_path,
            now: &now,
            timeout_ms: u64::from(timeout_ms),
        })
        .to_string()
    })
    .await;
    result.unwrap_or_else(|error| {
        serde_json::json!({
            "success": false,
            "error": "the bind worker failed",
            "detail": error.to_string(),
        })
        .to_string()
    })
}
/// `send_mail`: the whole tool, one call (see the Python binding's twin).
///
/// `AsyncTask`, like every blocking export here: the retry ladder sleeps and the uploads read files,
/// and a synchronous export would hold the event loop for both.
#[napi(ts_return_type = "Promise<string>")]
#[allow(clippy::too_many_arguments)]
pub fn tool_send_mail(
    base_url: String,
    identity: String,
    mail_dir: String,
    binding_dir: String,
    configured: bool,
    base_email: String,
    domain: String,
    persona: String,
    persona_approved: bool,
    agent_header: String,
    reply_to: String,
    to_json: String,
    cc_json: String,
    subject: String,
    body: String,
    attachments_json: String,
    roots_json: String,
    cwd: String,
    save_snapshots: bool,
    now: String,
    now_unix: i64,
    timeout_ms: u32,
    security_level: Option<String>,
) -> AsyncTask<SendMail> {
    AsyncTask::new(SendMail {
        base_url,
        identity,
        mail_dir,
        binding_dir,
        configured,
        base_email,
        domain,
        persona,
        persona_approved,
        agent_header,
        reply_to,
        to_json,
        cc_json,
        subject,
        body,
        attachments_json,
        roots_json,
        cwd,
        save_snapshots,
        now,
        now_unix,
        timeout_ms: u64::from(timeout_ms),
        security_level: security_level.unwrap_or_else(|| "plain".to_string()),
    })
}

/// The work `tool_send_mail` hands to libuv's thread pool.
pub struct SendMail {
    base_url: String,
    identity: String,
    mail_dir: String,
    binding_dir: String,
    configured: bool,
    base_email: String,
    domain: String,
    persona: String,
    persona_approved: bool,
    agent_header: String,
    reply_to: String,
    to_json: String,
    cc_json: String,
    subject: String,
    body: String,
    attachments_json: String,
    roots_json: String,
    cwd: String,
    save_snapshots: bool,
    now: String,
    now_unix: i64,
    timeout_ms: u64,
    security_level: String,
}

impl Task for SendMail {
    type Output = String;
    type JsValue = String;

    fn compute(&mut self) -> napi::Result<String> {
        let to: serde_json::Value =
            serde_json::from_str(&self.to_json).unwrap_or(serde_json::Value::Null);
        let cc: serde_json::Value =
            serde_json::from_str(&self.cc_json).unwrap_or(serde_json::Value::Null);
        let attachments: Vec<String> =
            serde_json::from_str(&self.attachments_json).unwrap_or_default();
        let roots: Vec<std::path::PathBuf> =
            serde_json::from_str(&self.roots_json).unwrap_or_default();
        let cwd = if self.cwd.is_empty() {
            std::env::current_dir().unwrap_or_default()
        } else {
            std::path::PathBuf::from(&self.cwd)
        };
        let sender = aimail_client::send::HttpSender::new(
            self.base_url.clone(),
            self.identity.clone(),
            self.timeout_ms,
        );
        let signing =
            match aimail_tools::send::resolve_signing(std::path::Path::new(&self.binding_dir)) {
                Ok(Some(signing)) => signing,
                Ok(None) => {
                    return Ok(serde_json::json!({
                        "success": false,
                        "error": "Send failed (terminal, local): no local DID identity",
                        "code": aimail_contract::codes::DID_UNAVAILABLE,
                        "detail": "bind the address and complete DID issuance before sending (M2)",
                    })
                    .to_string());
                }
                Err(error) => {
                    return Ok(serde_json::json!({
                    "success": false,
                    "error": "Send failed (terminal, local): the local binding could not be read",
                    "code": aimail_contract::codes::DID_UNAVAILABLE,
                    "detail": error,
                })
                .to_string());
                }
            };
        let attestation_trust_root =
            aimail_transport::attestation::effective_attestation_trust_root(None);
        aimail_transport::credential_status::install_gateway_status_resolver(
            &signing.signer,
            &self.base_url,
            Some(&attestation_trust_root),
        );
        let result = aimail_tools::send::send(
            &sender,
            &aimail_tools::send::Send {
                mail_dir: std::path::Path::new(&self.mail_dir),
                binding_dir: std::path::Path::new(&self.binding_dir),
                configured: self.configured,
                base_email: &self.base_email,
                domain: &self.domain,
                persona: if self.persona.is_empty() {
                    None
                } else {
                    Some(self.persona.as_str())
                },
                persona_approved: self.persona_approved,
                agent_header: &self.agent_header,
                reply_to: if self.reply_to.is_empty() {
                    None
                } else {
                    Some(self.reply_to.as_str())
                },
                to: &to,
                cc: &cc,
                subject: &self.subject,
                body: &self.body,
                attachments: &attachments,
                roots: &roots,
                cwd: &cwd,
                save_snapshots: self.save_snapshots,
                now: &self.now,
                sleep: &|seconds: u64| std::thread::sleep(std::time::Duration::from_secs(seconds)),
                signing: Some(&signing),
                now_unix: self.now_unix,
                security_level: &self.security_level,
                attestation_trust_root: Some(attestation_trust_root.as_str()),
            },
        );
        Ok(result.to_string())
    }

    fn resolve(&mut self, _env: Env, output: String) -> napi::Result<String> {
        Ok(output)
    }
}

/// The one signed activation POST the lifecycle needs (see the Python binding's twin).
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

/// `aimail_address`: the lifecycle actions, one call (see the Python binding's twin).
#[napi(ts_return_type = "Promise<string>")]
#[allow(clippy::too_many_arguments)]
pub fn tool_aimail_address(
    action: String,
    email: String,
    code: String,
    gateway_url: String,
    home: String,
    profile_dir: String,
    address_model: String,
    agent_system_id: String,
    workspace_path: String,
    env_gateway_url: String,
    now: String,
    timeout_ms: u32,
) -> AsyncTask<AddressLifecycle> {
    AsyncTask::new(AddressLifecycle {
        action,
        email,
        code,
        gateway_url,
        home,
        profile_dir,
        address_model,
        agent_system_id,
        workspace_path,
        env_gateway_url,
        now,
        timeout_ms: u64::from(timeout_ms),
    })
}

/// The work `tool_aimail_address` hands to libuv's thread pool.
pub struct AddressLifecycle {
    action: String,
    email: String,
    code: String,
    gateway_url: String,
    home: String,
    profile_dir: String,
    address_model: String,
    agent_system_id: String,
    workspace_path: String,
    env_gateway_url: String,
    now: String,
    timeout_ms: u64,
}

impl Task for AddressLifecycle {
    type Output = String;
    type JsValue = String;

    fn compute(&mut self) -> napi::Result<String> {
        let host = aimail_tools::lifecycle::Host {
            home: std::path::PathBuf::from(&self.home),
            profile_dir: self.profile_dir.clone(),
            address_model: self.address_model.clone(),
            agent_system_id: self.agent_system_id.clone(),
            workspace_path: self.workspace_path.clone(),
            env_gateway_url: self.env_gateway_url.clone(),
            now: self.now.clone(),
        };
        let request = aimail_tools::lifecycle::Request {
            action: self.action.clone(),
            email: self.email.clone(),
            code: self.code.clone(),
            gateway_url: self.gateway_url.clone(),
        };
        let visitor = ActivateCode {
            home: std::path::PathBuf::from(&self.home),
            now: self.now.clone(),
            timeout_ms: self.timeout_ms,
        };
        let outcome = aimail_tools::lifecycle::lifecycle(&request, &host, &visitor);
        Ok(serde_json::json!({
            "value": outcome.value,
            "added": outcome.added,
            "removed": outcome.removed,
        })
        .to_string())
    }

    fn resolve(&mut self, _env: Env, output: String) -> napi::Result<String> {
        Ok(output)
    }
}

/// `email_summary`: the stored summary for the thread a message belongs to.
#[napi]
pub fn tool_email_summary(address_dir: String, message_id: String) -> String {
    aimail_tools::summary::read(std::path::Path::new(&address_dir), &message_id).to_string()
}

/// `set_email_summary`: store (or clear) one thread's summary. `at` is the caller's clock value.
#[napi]
pub fn tool_set_email_summary(
    address_dir: String,
    message_id: String,
    summary_json: String,
    at: String,
) -> String {
    let summary = serde_json::from_str(&summary_json).unwrap_or(serde_json::Value::Null);
    aimail_tools::summary::write(
        std::path::Path::new(&address_dir),
        &message_id,
        &summary,
        &at,
    )
    .to_string()
}

/// One ledger line, rendered from the contract's template — the same names the Python binding takes.
#[napi]
pub fn ledger_line(name: String, fields_json: String) -> napi::Result<String> {
    let fields = parse(&fields_json, "fields")?;
    // Numbers and booleans count: `{streams}`/`{bindings}` are numbers, and dropping them left the
    // placeholders in the shipped line (`SSE reconcile: {streams} gateway stream(s) …`) — visible in
    // the L2 dsh evidence as a reconcile line that never named a count.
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
    let template = match name.as_str() {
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
            return Err(napi::Error::from_reason(format!(
                "unknown ledger template {other:?}"
            )))
        }
    };
    Ok(template.render(&pairs))
}

fn parse(text: &str, what: &str) -> napi::Result<serde_json::Value> {
    serde_json::from_str(text)
        .map_err(|error| napi::Error::from_reason(format!("{what} is not valid JSON: {error}")))
}

/// The inbound service: one object, five calls (S7-L3 final shape).
///
/// The loop, its JSON document and its verdict vocabulary live in `aimail-transport` now (they are
/// shared with the pyo3 binding); this is a thin handle over one service, kept for compatibility and
/// for the `scripted` test seam.
#[napi]
pub struct PullService {
    inner: aimail_transport::service::PullService<aimail_transport::service::AnyLink>,
}

#[napi]
impl PullService {
    #[napi(constructor)]
    pub fn new(config_json: String) -> napi::Result<Self> {
        let config = aimail_transport::service::config_from_json(&config_json)
            .map_err(napi::Error::from_reason)?;
        let link = aimail_transport::service::HttpLink::new(config.clone());
        let verifier = std::sync::Arc::new(
            aimail_engine::delivery::HttpDidVerifier::from_service_config(&config),
        );
        let mut service = aimail_transport::service::PullService::new(
            config,
            aimail_transport::service::AnyLink::Http(Box::new(link)),
        );
        service.set_verifier(verifier);
        Ok(Self { inner: service })
    }

    /// A service over a scripted gateway (tests only).
    #[napi(factory)]
    pub fn scripted(config_json: String, script_json: String) -> napi::Result<Self> {
        let config = aimail_transport::service::config_from_json(&config_json)
            .map_err(napi::Error::from_reason)?;
        let link = aimail_transport::service::ScriptedLink::from_json(&script_json)
            .map_err(napi::Error::from_reason)?;
        Ok(Self {
            inner: aimail_transport::service::PullService::new(
                config,
                aimail_transport::service::AnyLink::Scripted(Box::new(link)),
            ),
        })
    }

    /// The next thing to do, as JSON: `deliver` / `idle` / `stop`.
    #[napi]
    pub fn advance(&mut self) -> String {
        self.inner.advance_json()
    }

    /// The host's answer for the delivery `advance` returned, plus the session it landed in.
    #[napi]
    pub fn feed(&mut self, verdict_json: String) -> napi::Result<()> {
        self.inner
            .feed_json(&verdict_json)
            .map_err(napi::Error::from_reason)
    }

    /// Drain the audit/ledger lines written since the last call.
    #[napi]
    pub fn drain_ledger(&mut self) -> Vec<String> {
        self.inner.drain_ledger()
    }

    /// Stop at the next safe point.
    #[napi]
    pub fn stop(&mut self) {
        self.inner.stop();
    }

    /// Counters, as JSON.
    #[napi]
    pub fn stats(&self) -> String {
        self.inner.stats_json()
    }
}

/// The shared group registry — a thin napi wrapper, not an implementation.
///
/// Diff (`start new` / `stop removed` / `keep unchanged`), group ownership and the per-group stop
/// live in `aimail_transport::pull_registry::PullRegistry`, which the pyo3 binding wraps too. Keeping
/// the logic out of the bindings is what makes the Python SDK and the TypeScript SDK isomorphic; the
/// API here is the transport's own JSON-in/JSON-out surface.
#[napi]
pub struct PullRegistry {
    inner: aimail_transport::pull_registry::PullRegistry,
}

impl Default for PullRegistry {
    fn default() -> Self {
        Self::new()
    }
}

#[napi]
impl PullRegistry {
    #[napi(constructor)]
    pub fn new() -> Self {
        let mut inner = aimail_transport::pull_registry::PullRegistry::new();
        inner.set_verifier_factory(|config| {
            std::sync::Arc::new(
                aimail_engine::delivery::HttpDidVerifier::from_service_config(config),
            )
        });
        Self { inner }
    }
    /// Reconcile the live groups against the desired set.
    ///
    /// `groups_json`: `[{"key": "<asid>|<gateway>", "config": "<ServiceConfig JSON>"}, …]`.
    /// Returns `{"started":[…],"stopped":[…],"kept":[…]}`, or the same with an `error` field when the
    /// input cannot be applied (nothing changes in that case).
    #[napi]
    pub fn configure(&mut self, groups_json: String) -> String {
        self.inner.configure(&groups_json)
    }

    /// The next step for one group, as JSON (unknown keys answer a non-fatal `stop`).
    #[napi]
    pub fn advance(&mut self, key: String) -> String {
        self.inner.advance(&key)
    }

    /// The host's verdict for one group's delivery.
    #[napi]
    pub fn feed(&mut self, key: String, verdict_json: String) -> napi::Result<()> {
        self.inner
            .feed(&key, &verdict_json)
            .map_err(napi::Error::from_reason)
    }

    /// Stop one group (and forget it, so a later `configure` starts it again).
    #[napi]
    pub fn stop(&mut self, key: String) {
        self.inner.stop(&key);
    }

    /// One group's counters, as JSON.
    #[napi]
    pub fn stats(&self, key: String) -> String {
        self.inner.stats(&key)
    }

    /// Every live group key, sorted.
    #[napi]
    pub fn keys(&self) -> Vec<String> {
        self.inner.keys()
    }
}

// ── the broker-backed pull service (H-07 plan A) ────────────────────────────────────────────────
//
// The message protocol between the kernel worker and the JS host (all one JSON object per callback
// invocation; `resolve(id, …)` answers exactly the request/delivery with that id):
//
//   HTTP request   {"kind":"http","id":N,"method":"POST","url":"https://…",
//                   "headers":{"X-Aimail-…":"…"},"body":"…"|null,"timeout_ms":65000}
//   HTTP answer    resolve(N, '{"status":200,"headers":{…},"body_base64":"…"}')
//                  transport failure: resolve(N, '{"error":"…"}')
//   Delivery       {"kind":"deliver","id":N,"event":<the advance JSON object>}
//   Delivery verdict resolve(N, '{"status":"accepted",…}') — the feed_json vocabulary
//   Log            {"kind":"log","line":"…"}                         (no resolve)
//   Stop           {"kind":"stop","event":<the advance stop JSON>}    (no resolve)
//
// Request bodies are UTF-8 text (the kernel's JSON legs); response bodies are standard base64 so
// binary attachments survive. Response headers are accepted and ignored. The kernel builds every
// signed header, parses every reply and decides every ack; JS only moves one request/response and
// later returns the host's delivery verdict. There is no probe or stream message: the constructor
// forces `mode: poll`.

type BrokerCallback = ThreadsafeFunction<String, ErrorStrategy::Fatal>;
type BrokerService = aimail_transport::service::PullService<aimail_transport::broker::BrokerLink>;

/// Lock a mutex, recovering the value after a panic rather than turning a poisoned lock into a
/// second panic (a worker must still be able to answer or fail closed).
fn lock_or_recover<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

#[derive(Default)]
struct BrokerState {
    stopped: bool,
    /// One sender per in-flight HTTP request or delivery verdict, keyed by its message id.
    waiters: HashMap<u32, mpsc::Sender<Result<String, String>>>,
}

/// The bridge between the kernel worker thread(s) and the JS callback.
///
/// `HostHttp::exchange` registers a waiter, sends the `http` message through the
/// ThreadsafeFunction and blocks that thread on its own channel. Attachment downloads run on
/// several threads, so several ids can be in flight; the JS side answers each with `resolve(id, …)`.
/// `stop()` fails every waiter, which is what lets `stop` return without waiting for a hung host.
struct BrokerChannel {
    callback: Mutex<Option<BrokerCallback>>,
    state: Mutex<BrokerState>,
    wake: Condvar,
    next_id: AtomicU32,
    stats: Mutex<String>,
}

impl BrokerChannel {
    fn new() -> Self {
        Self {
            callback: Mutex::new(None),
            state: Mutex::new(BrokerState::default()),
            wake: Condvar::new(),
            next_id: AtomicU32::new(0),
            stats: Mutex::new("{}".to_string()),
        }
    }

    fn is_stopped(&self) -> bool {
        lock_or_recover(&self.state).stopped
    }

    /// Idempotent stop: wake every HTTP/delivery wait and every idle sleep, fail-closed.
    fn stop(&self) {
        let mut state = lock_or_recover(&self.state);
        if state.stopped {
            return;
        }
        state.stopped = true;
        for (_, waiter) in state.waiters.drain() {
            let _ = waiter.send(Err("broker stopped".to_string()));
        }
        drop(state);
        self.wake.notify_all();
    }

    fn set_callback(&self, callback: BrokerCallback) -> Result<(), String> {
        let mut slot = lock_or_recover(&self.callback);
        if slot.is_some() {
            return Err("BrokerPullService is already started".to_string());
        }
        if lock_or_recover(&self.state).stopped {
            return Err("BrokerPullService is stopped".to_string());
        }
        *slot = Some(callback);
        Ok(())
    }

    fn release_callback(&self) {
        let mut slot = lock_or_recover(&self.callback);
        let _ = slot.take();
    }

    fn send_message(&self, message: String) -> Result<(), String> {
        let status = {
            let slot = lock_or_recover(&self.callback);
            let Some(callback) = slot.as_ref() else {
                return Err("broker callback is not started".to_string());
            };
            callback.call(message, ThreadsafeFunctionCallMode::NonBlocking)
        };
        if matches!(status, napi::Status::Ok) {
            return Ok(());
        }
        // The JS side is gone (environment teardown, aborted callback): fail closed. Waking every
        // waiter makes the worker exit without feeding a verdict or acking anything.
        self.stop();
        Err(format!("broker callback is unavailable ({status:?})"))
    }

    fn register_waiter(&self) -> Result<(u32, mpsc::Receiver<Result<String, String>>), String> {
        let mut state = lock_or_recover(&self.state);
        if state.stopped {
            return Err("broker transport stopped".to_string());
        }
        let id = loop {
            let candidate = self.next_id.fetch_add(1, Ordering::SeqCst).wrapping_add(1);
            if !state.waiters.contains_key(&candidate) {
                break candidate;
            }
        };
        let (sender, receiver) = mpsc::channel();
        state.waiters.insert(id, sender);
        Ok((id, receiver))
    }

    fn cancel_waiter(&self, id: u32) {
        let _ = lock_or_recover(&self.state).waiters.remove(&id);
    }

    /// Answer one waiter. An unknown/duplicate id has no waiter and is ignored: it cannot ack.
    fn resolve(&self, id: u32, response_json: String) {
        let waiter = lock_or_recover(&self.state).waiters.remove(&id);
        if let Some(waiter) = waiter {
            let _ = waiter.send(Ok(response_json));
        }
    }

    /// Sleep up to `ms`, returning early (true) when stop was requested.
    fn wait_idle(&self, ms: u64) -> bool {
        let deadline = Instant::now() + Duration::from_millis(ms);
        let mut state = lock_or_recover(&self.state);
        loop {
            if state.stopped {
                return true;
            }
            let now = Instant::now();
            if now >= deadline {
                return false;
            }
            let remaining = deadline - now;
            let (guard, _) = self
                .wake
                .wait_timeout(state, remaining)
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            state = guard;
        }
    }

    fn publish_stats(&self, stats: String) {
        *lock_or_recover(&self.stats) = stats;
    }

    fn stats(&self) -> String {
        lock_or_recover(&self.stats).clone()
    }
}

/// Decode standard base64 (padding optional; the url-safe alphabet is accepted too) so a response
/// body can carry binary attachments without passing through UTF-8.
fn base64_decode(text: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(text.len() * 3 / 4);
    let mut accumulator: u32 = 0;
    let mut bits: u32 = 0;
    for byte in text.bytes() {
        if matches!(byte, b'=' | b'\r' | b'\n') {
            continue;
        }
        let value = match byte {
            b'A'..=b'Z' => byte - b'A',
            b'a'..=b'z' => byte - b'a' + 26,
            b'0'..=b'9' => byte - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            _ => return None,
        };
        accumulator = ((accumulator << 6) | u32::from(value)) & 0xFFFF;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push(u8::try_from((accumulator >> bits) & 0xFF).ok()?);
        }
    }
    // A single leftover sextet, or non-zero padding bits, is not a valid encoding.
    if bits >= 6 || (bits > 0 && accumulator & ((1 << bits) - 1) != 0) {
        return None;
    }
    Some(out)
}

fn parse_http_response(text: &str) -> Result<aimail_transport::broker::HostReply, String> {
    let value: serde_json::Value = serde_json::from_str(text)
        .map_err(|error| format!("broker response is not valid JSON: {error}"))?;
    let Some(object) = value.as_object() else {
        return Err("broker response is not a JSON object".to_string());
    };
    if let Some(error) = object.get("error").and_then(serde_json::Value::as_str) {
        return Err(error.to_string());
    }
    let status = object
        .get("status")
        .and_then(serde_json::Value::as_u64)
        .ok_or_else(|| "broker response has no numeric status".to_string())?;
    let status =
        u16::try_from(status).map_err(|_| "broker response status is out of range".to_string())?;
    let body_text = match object.get("body_base64") {
        None | Some(serde_json::Value::Null) => "",
        Some(serde_json::Value::String(text)) => text.as_str(),
        Some(_) => return Err("broker response body_base64 is not a string".to_string()),
    };
    let body = base64_decode(body_text)
        .ok_or_else(|| "broker response body_base64 is not valid base64".to_string())?;
    if body.len() > aimail_transport::limits::MAX_HTTP_RESPONSE_BYTES {
        return Err(format!(
            "broker HTTP response body exceeds the {} byte limit",
            aimail_transport::limits::MAX_HTTP_RESPONSE_BYTES
        ));
    }
    Ok(aimail_transport::broker::HostReply { status, body })
}

impl aimail_transport::broker::HostHttp for BrokerChannel {
    fn exchange(
        &self,
        request: &aimail_transport::broker::HostRequest,
    ) -> Result<aimail_transport::broker::HostReply, String> {
        let (id, receiver) = self.register_waiter()?;
        let headers: serde_json::Map<String, serde_json::Value> = request
            .headers
            .iter()
            .map(|(name, value)| (name.clone(), serde_json::Value::String(value.clone())))
            .collect();
        let message = serde_json::json!({
            "kind": "http",
            "id": id,
            "method": request.method,
            "url": request.url,
            "headers": headers,
            "body": request.body,
            "timeout_ms": request.timeout_ms,
        })
        .to_string();
        if let Err(error) = self.send_message(message) {
            self.cancel_waiter(id);
            return Err(error);
        }
        match receiver.recv() {
            Ok(Ok(response)) => parse_http_response(&response),
            Ok(Err(error)) => Err(error),
            Err(_) => Err("broker response channel closed".to_string()),
        }
    }
}

fn emit_log(channel: &BrokerChannel, line: &str) {
    let message = serde_json::json!({"kind": "log", "line": line}).to_string();
    let _ = channel.send_message(message);
}

fn emit_stop(channel: &BrokerChannel, event: &serde_json::Value) {
    let message = serde_json::json!({"kind": "stop", "event": event}).to_string();
    let _ = channel.send_message(message);
}

fn drain_logs(service: &mut BrokerService, channel: &BrokerChannel) {
    for line in service.drain_ledger() {
        emit_log(channel, &line);
    }
}

/// End the loop fail-closed: ask the kernel for its stop step (no delivery is fed and no ack is
/// invented), flush its ledger, then answer with the stop event the protocol documents.
fn finish_stop(service: &mut BrokerService, channel: &BrokerChannel) {
    service.stop();
    let stop_json = service.advance_json();
    drain_logs(service, channel);
    channel.publish_stats(service.stats_json());
    let event = serde_json::from_str::<serde_json::Value>(&stop_json).unwrap_or_else(
        |_| serde_json::json!({"step": "stop", "reason": "broker-error", "fatal": false}),
    );
    emit_stop(channel, &event);
}

fn run_broker_worker(service: &mut BrokerService, channel: &BrokerChannel) {
    loop {
        if channel.is_stopped() {
            finish_stop(service, channel);
            break;
        }
        let step_json = service.advance_json();
        channel.publish_stats(service.stats_json());
        drain_logs(service, channel);
        let step: serde_json::Value = match serde_json::from_str(&step_json) {
            Ok(step) => step,
            Err(error) => {
                emit_log(
                    channel,
                    &format!("broker worker: kernel step is not JSON: {error}"),
                );
                finish_stop(service, channel);
                break;
            }
        };
        match step.get("step").and_then(serde_json::Value::as_str) {
            Some("deliver") => {
                let (id, receiver) = match channel.register_waiter() {
                    Ok(waiter) => waiter,
                    Err(error) => {
                        emit_log(channel, &format!("broker worker: {error}"));
                        finish_stop(service, channel);
                        break;
                    }
                };
                let message =
                    serde_json::json!({"kind": "deliver", "id": id, "event": step}).to_string();
                if let Err(error) = channel.send_message(message) {
                    channel.cancel_waiter(id);
                    emit_log(channel, &format!("broker worker: {error}"));
                    finish_stop(service, channel);
                    break;
                }
                match receiver.recv() {
                    Ok(Ok(verdict_json)) => {
                        if let Err(error) = service.feed_json(&verdict_json) {
                            // A malformed or unknown verdict is not an acceptance. Do not feed it
                            // (nothing is acked) and stop fail-closed.
                            emit_log(
                                channel,
                                &format!("broker worker: rejected delivery verdict: {error}"),
                            );
                            finish_stop(service, channel);
                            break;
                        }
                        channel.publish_stats(service.stats_json());
                        drain_logs(service, channel);
                    }
                    Ok(Err(error)) => {
                        // stop() or callback teardown: never turn a wake-up error into a verdict.
                        emit_log(
                            channel,
                            &format!("broker worker: delivery wait ended: {error}"),
                        );
                        finish_stop(service, channel);
                        break;
                    }
                    Err(_) => {
                        emit_log(channel, "broker worker: delivery verdict channel closed");
                        finish_stop(service, channel);
                        break;
                    }
                }
            }
            Some("idle") => {
                let ms = step
                    .get("ms")
                    .and_then(serde_json::Value::as_u64)
                    .unwrap_or(0);
                if channel.wait_idle(ms) {
                    finish_stop(service, channel);
                    break;
                }
            }
            Some("stop") => {
                emit_stop(channel, &step);
                break;
            }
            _ => {
                emit_log(channel, "broker worker: unknown kernel step");
                finish_stop(service, channel);
                break;
            }
        }
    }
    channel.release_callback();
}

/// The broker-backed inbound service (H-07 plan A).
///
/// Poll-only: the constructor forces `mode: poll`; every request goes through the host callback;
/// verification, routing and ack stay in the kernel. JS only carries one HTTP request/response and
/// later returns the host's delivery verdict.
#[napi]
pub struct BrokerPullService {
    channel: Arc<BrokerChannel>,
    service: Mutex<Option<BrokerService>>,
    worker: Mutex<Option<JoinHandle<()>>>,
}

#[napi]
impl BrokerPullService {
    /// Build the kernel service from the same `ServiceConfig` JSON the existing `PullService` takes.
    #[napi(constructor)]
    pub fn new(config_json: String) -> napi::Result<Self> {
        let mut config = aimail_transport::service::config_from_json(&config_json)
            .map_err(napi::Error::from_reason)?;
        // Hard constraint (owner 2026-12-18): this path is poll-only. Nothing the host passes can
        // re-enable the probe/stream path, which a whole-response broker cannot carry.
        config.mode = aimail_transport::pull_machine::Mode::Poll;
        let channel = Arc::new(BrokerChannel::new());
        let host: Arc<dyn aimail_transport::broker::HostHttp> = channel.clone();
        let verifier = std::sync::Arc::new(
            aimail_engine::delivery::HttpDidVerifier::from_service_config(&config)
                .with_host(host.clone()),
        );
        let mut service = aimail_transport::service::PullService::new(
            config.clone(),
            aimail_transport::broker::BrokerLink::new(config.clone(), host.clone()),
        );
        // The existing service only enables attachments/profiles when it has a home (the store
        // that decides where they live). Keep that rule, but route the enabled lookups through
        // the broker instead of the kernel's socket client.
        if config.home.is_some() {
            service = service
                .with_attachments(Box::new(aimail_transport::broker::BrokerAttachments::new(
                    config.clone(),
                    host.clone(),
                )))
                .with_profiles(Box::new(aimail_transport::broker::BrokerProfiles::new(
                    config, host,
                )));
        }
        service.set_verifier(verifier);
        channel.publish_stats(service.stats_json());
        Ok(Self {
            channel,
            service: Mutex::new(Some(service)),
            worker: Mutex::new(None),
        })
    }

    /// Start the kernel worker thread with the host callback.
    #[napi]
    pub fn start(&mut self, callback: BrokerCallback) -> napi::Result<()> {
        let mut worker = lock_or_recover(&self.worker);
        if worker.is_some() {
            return Err(napi::Error::from_reason(
                "BrokerPullService.start has already been called",
            ));
        }
        let service = lock_or_recover(&self.service)
            .take()
            .ok_or_else(|| napi::Error::from_reason("BrokerPullService has no service to start"))?;
        self.channel
            .set_callback(callback)
            .map_err(napi::Error::from_reason)?;
        let channel = Arc::clone(&self.channel);
        let handle = std::thread::Builder::new()
            .name("aimail-broker-pull".to_string())
            .spawn(move || {
                let mut service = service;
                let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    run_broker_worker(&mut service, &channel);
                }));
                if outcome.is_err() {
                    // A kernel panic must not turn into a silent ack. Report a stop-shaped event
                    // (best effort) and release the host callback.
                    let event = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        service.stop();
                        service.advance_json()
                    }))
                    .ok()
                    .and_then(|json| serde_json::from_str::<serde_json::Value>(&json).ok())
                    .unwrap_or_else(|| {
                        serde_json::json!({
                            "step": "stop",
                            "reason": "worker-panic",
                            "fatal": false,
                        })
                    });
                    let _ = channel.send_message(
                        serde_json::json!({"kind": "stop", "event": event}).to_string(),
                    );
                    channel.release_callback();
                }
            })
            .map_err(|error| {
                napi::Error::from_reason(format!("could not start the broker pull worker: {error}"))
            })?;
        *worker = Some(handle);
        Ok(())
    }

    /// Answer one pending HTTP request or delivery verdict, by the id in its callback message.
    ///
    /// A missing, unknown or duplicate id has no waiter and is ignored, so it can never ack. A
    /// malformed HTTP answer is handed to the waiting kernel thread as a transport failure; a
    /// malformed delivery verdict is rejected by `feed_json` and stops the loop without an ack.
    #[napi]
    pub fn resolve(&self, id: u32, response_json: String) {
        self.channel.resolve(id, response_json);
    }

    /// Idempotent stop: wakes every pending HTTP/delivery/idle wait and lets the worker exit
    /// without feeding a verdict or acking.
    #[napi]
    pub fn stop(&self) {
        self.channel.stop();
    }

    /// The latest kernel counters, as JSON (best effort while running or stopped).
    #[napi]
    pub fn stats(&self) -> String {
        self.channel.stats()
    }
}
