//! `aimail-node` — the Node side of the kernel (S6c).
//!
//! Same rule as the Python binding: this crate adds no behaviour, it only *shows* what the kernel
//! already does. The surface it exposes is the subset the Node SDKs need first (ABI pair, the three
//! identity derivations, the v1 signature, the tool spec, the pull handle), because a binding added
//! before its case exists is a frozen surface nobody can change.
//!
//! Two things are deliberately different from the Python side, and both are napi realities:
//!
//! * **no `ThreadsafeFunction` yet.** One is needed only for a kernel thread that calls *back* into
//!   JS — the same GIL-shaped hazard the Python side avoids by making the loop host-driven. When a
//!   host genuinely needs it, the rule is: `ref()` while the loop runs (otherwise Node sees no
//!   pending handle and exits), `unref()` on the exit path, and a test that proves the process ends.
//! * **`PullSession` is synchronous.** `step()` returns the effects; the host's loop performs them.
//!   That keeps the binding honest for openclaw/pi, whose runtime is a single-threaded event loop.
//!
//! What is *not* here yet: the platform sub-packages (`@aimail/node-linux-x64-gnu`, …). The naming
//! decision is §10 D-1 (main package + platform sub-packages, plus a platform-specific tarball for
//! the offline L2/L3 fixtures), and inventing half of it now would bake the wrong names into CI.

#![deny(clippy::all)]

use napi_derive::napi;

/// The ABI version pair. Node callers compare the major and refuse on a mismatch (rule F5).
#[napi]
pub fn abi_version() -> Vec<u16> {
    let (major, minor) = aimail_contract::abi_version();
    vec![major, minor]
}

/// The feature bits this build reports (F24). All `false` for the whole of M1.
#[napi]
pub fn capabilities() -> Vec<String> {
    aimail_contract::CAPABILITY_BITS
        .iter()
        .map(|bit| format!("{bit}=false"))
        .collect()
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

/// The deterministic hermes `chat_id` for a thread root.
#[napi]
pub fn chat_id(root: String, anchor: String) -> String {
    aimail_ident::chat_id_for(&root, &anchor)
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

fn parse(text: &str, what: &str) -> napi::Result<serde_json::Value> {
    serde_json::from_str(text)
        .map_err(|error| napi::Error::from_reason(format!("{what} is not valid JSON: {error}")))
}

/// An incremental SSE frame reader as a host-held handle (S7-L3).
///
/// The parsing rules live in `aimail-transport::sse`; this class lets a host loop feed bytes without
/// reimplementing them. `feed` answers with JSON: `[{"kind":"mail","batches":[…]},{"kind":"ping"}]`.
#[napi]
pub struct SseReader {
    reader: aimail_transport::sse::SseReader,
}

impl Default for SseReader {
    fn default() -> Self {
        Self {
            reader: aimail_transport::sse::SseReader::new(),
        }
    }
}

#[napi]
impl SseReader {
    #[napi(constructor)]
    pub fn new() -> Self {
        Self::default()
    }

    /// Feed one chunk; the completed events, in order, as JSON.
    #[napi]
    pub fn feed(&mut self, chunk: napi::bindgen_prelude::Buffer) -> String {
        let events: Vec<serde_json::Value> = self
            .reader
            .feed(&chunk)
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
    #[napi]
    pub fn buffered(&self) -> u32 {
        u32::try_from(self.reader.buffered()).unwrap_or(u32::MAX)
    }
}

/// The inbound service: one object, five calls (S7-L3 final shape).
///
/// Transport, preprocessing, routing and pacing are inside; the host answers for one mail through
/// `feed`. `scripted` builds the same service over a scripted link — the only test seam.
#[napi]
pub struct PullService {
    inner: aimail_transport::service::PullService<aimail_transport::service::AnyLink>,
    last_route: Option<aimail_transport::service::DeliveryRoute>,
}

#[napi]
impl PullService {
    #[napi(constructor)]
    pub fn new(config_json: String) -> napi::Result<Self> {
        let config = aimail_transport::service::config_from_json(&config_json)
            .map_err(napi::Error::from_reason)?;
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
            last_route: None,
        })
    }

    /// The next thing to do, as JSON: `deliver` / `idle` / `stop`.
    #[napi]
    pub fn advance(&mut self) -> String {
        match self.inner.advance() {
            aimail_transport::service::Step::Deliver { delivery } => {
                let (envelope, route) = *delivery;
                self.last_route = Some(route.clone());
                serde_json::json!({
                    "step": "deliver",
                    "deliveryId": envelope.delivery_id,
                    "email": envelope.delivery_email,
                    "messageId": envelope.message_id,
                    "sessionId": route.session_id,
                    "resolution": route.resolution,
                    "threadRoot": route.thread_root,
                    "payload": envelope.payload,
                    "recipientsText": envelope.recipients_text,
                    "ctx": envelope.ctx,
                    "rolePrompt": envelope.role_prompt,
                    "attachments": envelope.attachments,
                    "attachmentsMd": envelope.attachments_md,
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
    #[napi]
    pub fn feed(&mut self, verdict_json: String) -> napi::Result<()> {
        let parsed = parse(&verdict_json, "verdict")?;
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
                return Err(napi::Error::from_reason(format!(
                    "unknown verdict status {other:?}"
                )))
            }
        };
        let session = text("sessionId");
        if let (Some(route), false) = (self.last_route.clone(), session.is_empty()) {
            self.inner.record_session(&route, &session);
        }
        self.inner.feed(&verdict);
        Ok(())
    }

    /// Stop at the next safe point.
    #[napi]
    pub fn stop(&mut self) {
        self.inner.stop();
    }

    /// Counters, as JSON.
    #[napi]
    pub fn stats(&self) -> String {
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

/// The pull loop as a host-driven handle (S6c): `step(eventJson)` → effects JSON, `stop()`, `state()`.
#[napi]
pub struct PullSession {
    machine: aimail_transport::pull_machine::PullMachine,
}

#[napi]
impl PullSession {
    #[napi(constructor)]
    pub fn new() -> Self {
        Self {
            machine: aimail_transport::pull_machine::PullMachine::new(20, 30_000),
        }
    }

    /// Feed one event, get the effects to perform as JSON.
    #[napi]
    pub fn step(&mut self, event_json: String) -> napi::Result<String> {
        let parsed = parse(&event_json, "event")?;
        let event = pull_event(&parsed)?;
        let at_ms = parsed
            .get("at_ms")
            .and_then(serde_json::Value::as_u64)
            .unwrap_or(0);
        let effects = self.machine.on(event, at_ms);
        Ok(effects_json(&effects))
    }

    /// Ask the loop to stop; the stop effect comes back as JSON.
    #[napi]
    pub fn stop(&mut self) -> String {
        let effects = self
            .machine
            .on(aimail_transport::pull_machine::Event::Stop, 0);
        effects_json(&effects)
    }

    /// The §8.4 status surface as JSON.
    #[napi]
    pub fn state(&self) -> String {
        use aimail_transport::pull_machine::Mode;
        serde_json::json!({
            "mode": match self.machine.state.mode {
                Mode::Auto => "auto",
                Mode::Stream => "stream",
                Mode::Poll => "poll",
            },
            "stopped": self.machine.state.stopped,
            "stop_reason": self.machine.state.stop_reason,
            "delivered": self.machine.state.delivered,
        })
        .to_string()
    }
}

impl Default for PullSession {
    fn default() -> Self {
        Self::new()
    }
}

/// One `pull_timing.json`-shaped event.
fn pull_event(parsed: &serde_json::Value) -> napi::Result<aimail_transport::pull_machine::Event> {
    use aimail_transport::pull_machine::Event;
    let text = |key: &str| {
        parsed
            .get(key)
            .and_then(|value| value.as_str())
            .unwrap_or("")
            .to_string()
    };
    let count = |key: &str| {
        parsed
            .get(key)
            .and_then(serde_json::Value::as_u64)
            .unwrap_or(0) as usize
    };
    Ok(match parsed.get("kind").and_then(|value| value.as_str()) {
        Some("start") => Event::Start,
        Some("probe_accepted") => Event::ProbeAccepted {
            content_type: text("content_type"),
        },
        Some("probe_rejected") => Event::ProbeRejected {
            reason: text("reason"),
        },
        Some("stream_accepted") => Event::StreamAccepted,
        Some("stream_frame") => Event::StreamFrame {
            mails: count("mails"),
        },
        Some("stream_dropped") => Event::StreamDropped {
            reason: text("reason"),
        },
        Some("ping_timeout") => Event::PingTimeout,
        Some("tick") => Event::Tick {
            monotonic_ms: parsed
                .get("at_ms")
                .and_then(serde_json::Value::as_u64)
                .unwrap_or(0),
        },
        Some("poll_empty") => Event::PollEmpty,
        Some("poll_delivered") => Event::PollDelivered {
            mails: count("mails"),
        },
        Some("poll_failed") => Event::PollFailed {
            reason: text("reason"),
            auth: parsed
                .get("auth")
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(false),
        },
        Some("stop") => Event::Stop,
        other => {
            return Err(napi::Error::from_reason(format!(
                "unknown pull event kind {other:?}"
            )))
        }
    })
}

/// Effects as the JSON the caller acts on.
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
            Effect::Ledger { .. } => serde_json::json!({"effect": "ledger"}),
            Effect::Stop { fatal, why } => {
                serde_json::json!({"effect": "stop", "fatal": fatal, "why": why})
            }
        })
        .collect();
    serde_json::Value::Array(rendered).to_string()
}
