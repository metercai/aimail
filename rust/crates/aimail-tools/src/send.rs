//! `send_mail`: who the mail says it is from, and who it goes to.
//!
//! Two normalisations carry real risk and used to differ between the SDKs:
//!
//! * **`cc`** — a model routinely passes `"a@x, b@y"` where the gateway wants a JSON array, and
//!   the gateway answers 422 for a string. The tool splits it, so the lenient form works;
//! * **the sender** — a reply must go out from the persona the *thread* was in, not from the
//!   current profile persona. Sending from the wrong address breaks the thread and, on this
//!   gateway, is refused as `Sender mismatch` after the mail has already been composed.

use serde_json::Value;

use aimail_host::Keystore as _;
use aimail_protocol::recipient_keys::choose_key_with_kid;
use aimail_protocol::sealed::{seal_message, SealAttachmentInput, SealRecipient, SealRequest};
use aimail_protocol::url::{encode_path_segment, encode_query_value};
use aimail_store::{AimailDid, FileKeystore, Store};
use aimail_types::{KeyPurpose, SecurityLevel};

/// Recipients as a list: split on commas, strip, drop empties.
///
/// This is the only place a recipient string is parsed. `to` arrives as a string, a list, or a
/// comma-separated string inside a list, and every downstream shape (the wire value, the
/// snapshot's `to_json`, the search index) is derived from this list.
#[must_use]
pub fn address_list(value: &Value) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    match value {
        Value::Array(entries) => {
            for entry in entries {
                for part in string_of(entry).split(',') {
                    let trimmed = part.trim();
                    if !trimmed.is_empty() {
                        out.push(trimmed.to_string());
                    }
                }
            }
        }
        other => {
            for part in string_of(other).split(',') {
                let trimmed = part.trim();
                if !trimmed.is_empty() {
                    out.push(trimmed.to_string());
                }
            }
        }
    }
    out
}

/// The `to` value actually sent: the addresses joined with a single comma.
///
/// No space after the comma — the gateway stores what it is given, and a changed separator
/// shows up as a different header the moment a mail is forwarded.
#[must_use]
pub fn wire_to(value: &Value) -> String {
    address_list(value).join(",")
}

/// `cc` as the gateway wants it: a list, or `None` when there is nothing to carbon-copy.
///
/// A string is split on commas and stripped; an array is stripped item by item. Empties are
/// dropped on both paths, and an empty result becomes `None` so the request omits the field
/// instead of sending `[]`.
#[must_use]
pub fn cc_list(value: &Value) -> Option<Vec<String>> {
    let collected: Vec<String> = match value {
        Value::Null => Vec::new(),
        Value::String(text) => text
            .split(',')
            .map(|part| part.trim().to_string())
            .filter(|part| !part.is_empty())
            .collect(),
        Value::Array(entries) => entries
            .iter()
            .map(|entry| string_of(entry).trim().to_string())
            .filter(|entry| !entry.is_empty())
            .collect(),
        other => vec![string_of(other).trim().to_string()]
            .into_iter()
            .filter(|entry| !entry.is_empty())
            .collect(),
    };
    if collected.is_empty() {
        None
    } else {
        Some(collected)
    }
}

/// Who the mail is sent as.
///
/// The reply path wins: when the thread's stored metadata carries an address, that address is
/// the sender (the reply stays in the thread's persona). For a new mail, the current persona is
/// used **only if it is an approved persona** — deriving one from the profile directory name
/// produced addresses the gateway refused as `Sender mismatch`.
#[must_use]
pub fn sender_of(
    base_email: &str,
    stored_persona: Option<&str>,
    current_persona: Option<&str>,
    persona_approved: bool,
) -> String {
    if let Some(stored) = stored_persona {
        if !stored.is_empty() && stored.contains('@') {
            return stored.to_string();
        }
    }
    if let Some(persona) = current_persona {
        if persona_approved {
            if let Some((local, domain)) = base_email.split_once('@') {
                return format!("{local}.{persona}@{domain}");
            }
        }
    }
    base_email.to_string()
}

fn string_of(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        other => other.to_string(),
    }
}

// ── the send itself ──────────────────────────────────────────────────────────────────────

/// The gateway's send endpoint.
pub const SEND_PATH: &str = "/api/v1/send";

/// How many times one send is attempted before it is reported as terminal.
pub const MAX_ATTEMPTS: u8 = 5;

/// Statuses worth another attempt: the network (0), rate limiting, and the gateway's own 5xx.
/// A 4xx is not here on purpose — a refused body cannot become acceptable by waiting.
pub const RETRYABLE: [i64; 6] = [0, 429, 500, 502, 503, 504];

/// What the model is told when a send fails for good.
///
/// The wording is a guardrail, not a description: the 2026-08-28 duplicate-reply storm began with a
/// 422 the model tried to "fix" out of band, three times. A terminal failure has to read as
/// finished, or the next thing the model does is write a script.
pub const GUARDRAIL: &str = "This is terminal. Do NOT retry by any other means \
(no terminal commands, curl, scripts, or direct gateway API calls). \
Report this failure in your reply to the sender.";

/// One gateway answer: the status, and the body the tool layer reads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reply {
    /// HTTP status; `0` when the gateway could not be reached at all.
    pub status: i64,
    /// The reply body, already parsed.
    pub body: Value,
}

/// The one network call a send needs.
///
/// A port rather than a client: this crate owns what the tool does and says, the caller owns how a
/// request leaves the process (signing, timeout, the process client id). A test's sender is a
/// script, which is the only way to assert the retry ladder without waiting eight seconds.
pub trait Sender {
    /// POST one body to `path` with `content_type` and answer with the parsed reply.
    ///
    /// The content type is a parameter because a send makes two kinds of request: the JSON mail
    /// itself, and a multipart upload for each attachment.
    fn post(&self, path: &str, content_type: &str, body: &[u8]) -> Reply;

    /// One authenticated GET (today: `/api/v1/whoami`, the only source of the agent signature).
    fn get(&self, path: &str) -> Reply;
}

/// A new `Message-ID` header value: `<32 hex>@domain`, the shape both SDKs have always minted.
///
/// The hex comes from the OS-seeded hasher rather than a new dependency: an id must be unique per
/// mailbox, not unguessable, and the value is recorded locally before it is sent.
#[must_use]
pub fn new_message_id(domain: &str) -> String {
    use std::hash::{BuildHasher, Hasher};
    let mut hex = String::with_capacity(32);
    while hex.len() < 32 {
        let mut hasher = std::collections::hash_map::RandomState::new().build_hasher();
        hasher.write_u128(
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|duration| duration.as_nanos())
                .unwrap_or_default(),
        );
        hasher.write_u32(std::process::id());
        hex.push_str(&format!("{:016x}", hasher.finish()));
    }
    hex.truncate(32);
    aimail_store::meta::message_id_header(&hex, domain)
}

/// `(In-Reply-To, References)` for a reply.
///
/// A forward (`Subject: fw: …`) keeps the reference chain but does not set `In-Reply-To`: the mail
/// starts a new exchange that merely quotes the old one. References are the stored chain plus the
/// mail being answered, de-duplicated in order — a chain that repeats itself makes a client draw
/// the thread twice.
#[must_use]
pub fn threading(
    reply_to: Option<&str>,
    subject: &str,
    stored_references: &[String],
) -> (Option<String>, Option<String>) {
    let Some(mid) = reply_to.map(str::trim).filter(|mid| !mid.is_empty()) else {
        return (None, None);
    };
    let forward = subject.to_lowercase().starts_with("fw:");
    let in_reply_to = if forward { None } else { Some(mid.to_string()) };
    let mut seen: Vec<&str> = Vec::new();
    for reference in stored_references
        .iter()
        .map(String::as_str)
        .chain(std::iter::once(mid))
    {
        let reference = reference.trim();
        if !reference.is_empty() && !seen.contains(&reference) {
            seen.push(reference);
        }
    }
    (in_reply_to, Some(seen.join(" ")))
}

/// The summary a brand-new thread starts with, so the model has something to update.
#[must_use]
pub fn bootstrap_summary(subject: &str) -> String {
    format!("Subject: {subject}\nStatus: awaiting response")
}

/// What one attempt means.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    /// Accepted: the mail is out.
    Done,
    /// The gateway's dedup window already has an identical mail — from the user's side it is out.
    Duplicate,
    /// Try again after this many seconds.
    Retry(u64),
    /// Finished: report and stop.
    Terminal {
        /// The status the attempt answered.
        status: i64,
        /// The gateway's own wording, or the one users have always seen.
        error: String,
    },
}

/// Classify one attempt. `attempt` is 1-based.
#[must_use]
pub fn verdict(status: i64, body: &Value, attempt: u8, max_attempts: u8) -> Verdict {
    if (200..300).contains(&status) {
        return Verdict::Done;
    }
    if status == 409 && text(body, "error").as_deref() == Some("duplicate_send") {
        return Verdict::Duplicate;
    }
    if !RETRYABLE.contains(&status) || attempt >= max_attempts {
        return Verdict::Terminal {
            status,
            error: failure_text(body, status),
        };
    }
    Verdict::Retry(u64::from(2u32.pow(u32::from(attempt.max(1) - 1)).min(8)))
}

/// One uploaded attachment, in the shape the gateway's `AttachmentRef` expects.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UploadedAttachment {
    /// Upload id.
    pub id: String,
    /// Original file name (the MIME part name and the extension source).
    pub filename: String,
    /// MIME type recorded with the upload.
    pub content_type: String,
}

/// The `/api/v1/send` body.
#[derive(Debug, Clone)]
pub struct Envelope<'a> {
    /// Recipients, in the caller's shape (`address_list` parses it).
    pub to: &'a Value,
    /// Carbon copies, in the caller's shape.
    pub cc: &'a Value,
    /// Subject; omitted from the body when empty.
    pub subject: &'a str,
    /// The mail body as markdown.
    pub body: &'a str,
    /// The address this mail is sent as.
    pub sender: &'a str,
    /// The `Message-ID` minted for this mail.
    pub message_id: &'a str,
    /// `In-Reply-To`, when this is a reply.
    pub in_reply_to: Option<&'a str>,
    /// `References`, when this is a reply.
    pub references: Option<&'a str>,
    /// Uploaded attachments (id + name + type).
    pub attachments: &'a [UploadedAttachment],
    /// The host's identity for `X-AIMail-Agent`.
    pub agent_header: &'a str,
}

impl Envelope<'_> {
    /// The request body, carrying only the fields the gateway should see.
    #[must_use]
    pub fn to_payload(&self) -> Value {
        let mut payload = serde_json::Map::new();
        payload.insert("to".to_string(), Value::String(wire_to(self.to)));
        payload.insert("markdown".to_string(), Value::String(self.body.to_string()));
        if !self.sender.is_empty() {
            payload.insert("sender".to_string(), Value::String(self.sender.to_string()));
        }
        if !self.subject.is_empty() {
            payload.insert(
                "subject".to_string(),
                Value::String(self.subject.to_string()),
            );
        }
        if let Some(cc) = cc_list(self.cc) {
            payload.insert("cc".to_string(), serde_json::json!(cc));
        }
        if !self.attachments.is_empty() {
            let ids: Vec<Value> = self
                .attachments
                .iter()
                .map(|item| {
                    serde_json::json!({
                        "attachment_id": item.id,
                        "filename": item.filename,
                        "content_type": item.content_type,
                    })
                })
                .collect();
            payload.insert("attachments".to_string(), Value::Array(ids));
        }
        let mut headers = serde_json::Map::new();
        headers.insert(
            "Message-ID".to_string(),
            Value::String(self.message_id.to_string()),
        );
        if let Some(in_reply_to) = self.in_reply_to {
            headers.insert(
                "In-Reply-To".to_string(),
                Value::String(in_reply_to.to_string()),
            );
        }
        if let Some(references) = self.references {
            headers.insert(
                "References".to_string(),
                Value::String(references.to_string()),
            );
        }
        if !self.agent_header.is_empty() {
            headers.insert(
                "X-AIMail-Agent".to_string(),
                Value::String(self.agent_header.to_string()),
            );
        }
        payload.insert("headers".to_string(), Value::Object(headers));
        Value::Object(payload)
    }
}

fn failure_text(body: &Value, status: i64) -> String {
    text(body, "error")
        .or_else(|| text(body, "detail"))
        .unwrap_or_else(|| format!("HTTP {status}"))
}

fn text(body: &Value, key: &str) -> Option<String> {
    body.get(key)
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
        .map(String::from)
}

// ── attachments: which file a name means, and how it gets there ─────────────────────────────

/// The upload endpoint.
pub const UPLOAD_PATH: &str = "/api/v1/upload";

/// The multipart boundary both SDKs have always sent. Any value works as long as the header agrees;
/// this one is kept so a gateway log from either SDK looks the same.
pub const UPLOAD_BOUNDARY: &str = "----HermesBoundary";

/// Largest attachment the tool accepts, in whole megabytes.
pub const ATTACH_MAX_SIZE_MB: u64 = 10;

/// Largest textual attachment whose text is inlined into the snapshot and the search index.
pub const ATTACH_TEXT_MAX: usize = 512 * 1024;

/// Extensions whose contents are inlined as markdown (`fenced` with the extension as the info
/// string) into the snapshot and therefore into local search.
pub const TEXT_ATTACH_EXTS: [&str; 20] = [
    ".txt",
    ".md",
    ".markdown",
    ".json",
    ".csv",
    ".eml",
    ".log",
    ".yaml",
    ".yml",
    ".toml",
    ".xml",
    ".html",
    ".py",
    ".js",
    ".ts",
    ".rs",
    ".sh",
    ".ini",
    ".conf",
    ".rst",
];

/// Directories a bare-filename search never enters.
pub const SKIP_DIRS: [&str; 13] = [
    ".git",
    "__pycache__",
    "node_modules",
    "venv",
    ".venv",
    ".hermes",
    "target",
    ".pytest_cache",
    ".mypy_cache",
    ".tox",
    ".eggs",
    "dist",
    "build",
];

/// How far and how wide a bare-filename search goes. `max_matches` is a stop, not a ranking: more
/// than one match is an ambiguity the caller has to resolve, and the answer names the candidates.
#[derive(Debug, Clone, Copy)]
pub struct SearchLimits {
    /// Deepest path (in components below the root) still considered.
    pub max_depth: usize,
    /// Candidates collected before the search stops.
    pub max_matches: usize,
}

impl Default for SearchLimits {
    fn default() -> Self {
        Self {
            max_depth: 5,
            max_matches: 50,
        }
    }
}

/// Resolve attachment references to verified absolute paths.
///
/// Every accepted path must canonicalize to a regular file inside one of the caller's workspace
/// roots. Absolute paths and `..` are therefore allowed only when they stay inside that boundary;
/// a symlink target outside the root (or a symlink itself) is refused. A bare filename is searched
/// for under the roots — one match resolves, none or several are errors the model can act on.
///
/// One implementation, because the two SDKs had grown different ones: different roots, different
/// "not found" wording, and — the one that mattered — different behaviour when several roots each
/// held a match.
#[must_use]
pub fn resolve_attachments(
    raw: &[String],
    cwd: &std::path::Path,
    roots: &[std::path::PathBuf],
    limits: &SearchLimits,
) -> (Vec<String>, Vec<String>) {
    let mut resolved: Vec<String> = Vec::new();
    let mut errors: Vec<String> = Vec::new();
    let canonical_roots: Vec<std::path::PathBuf> = roots
        .iter()
        .filter_map(|root| std::fs::canonicalize(root).ok())
        .collect();
    for reference in raw {
        let reference = reference.trim();
        if reference.is_empty() {
            continue;
        }
        let given = std::path::Path::new(reference);
        let candidate = if given.is_absolute() {
            given.to_path_buf()
        } else {
            cwd.join(given)
        };
        if candidate.exists() {
            match contained_regular_file(&candidate, &canonical_roots) {
                Some(path) => resolved.push(path),
                None => errors.push(format!(
                    "Attachment '{reference}' is outside the allowed workspace or is not a regular file"
                )),
            }
            continue;
        }
        if given.is_absolute() {
            errors.push(format!("Attachment not found: {reference}"));
            continue;
        }
        let Some(name) = given.file_name().and_then(|name| name.to_str()) else {
            errors.push(format!("Invalid attachment path: {reference}"));
            continue;
        };
        let mut matches: Vec<String> = Vec::new();
        for root in roots {
            collect_named(root, name, 1, limits, &mut matches);
            if matches.len() >= limits.max_matches {
                break;
            }
        }
        matches.dedup();
        match matches.len() {
            0 => errors.push(format!(
                "Attachment '{name}' not found in workspace. Provide an absolute or CWD-relative path."
            )),
            1 => resolved.push(matches.remove(0)),
            _ => {
                let listed: Vec<String> = matches.iter().take(5).cloned().collect();
                errors.push(format!(
                    "Ambiguous attachment '{name}' — found {} files:\n    {}\n  Use a more specific path.",
                    matches.len(),
                    listed.join("\n    ")
                ));
            }
        }
    }
    (resolved, errors)
}

/// Canonical path of a regular, non-symlink file that still lies under one of the roots.
fn contained_regular_file(
    path: &std::path::Path,
    canonical_roots: &[std::path::PathBuf],
) -> Option<String> {
    let meta = std::fs::symlink_metadata(path).ok()?;
    if !meta.file_type().is_file() {
        return None;
    }
    let canonical = std::fs::canonicalize(path).ok()?;
    canonical_roots
        .iter()
        .any(|root| canonical.starts_with(root))
        .then(|| canonical.to_string_lossy().to_string())
}

fn collect_named(
    dir: &std::path::Path,
    name: &str,
    depth: usize,
    limits: &SearchLimits,
    out: &mut Vec<String>,
) {
    if depth > limits.max_depth || out.len() >= limits.max_matches {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut children: Vec<std::path::PathBuf> = entries
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .collect();
    children.sort();
    for child in children {
        if out.len() >= limits.max_matches {
            return;
        }
        let Some(base) = child.file_name().and_then(|base| base.to_str()) else {
            continue;
        };
        let Ok(meta) = std::fs::symlink_metadata(&child) else {
            continue;
        };
        if meta.file_type().is_symlink() {
            continue;
        }
        if meta.file_type().is_dir() {
            if SKIP_DIRS.contains(&base) {
                continue;
            }
            collect_named(&child, name, depth + 1, limits, out);
        } else if base == name && meta.file_type().is_file() {
            let path = canonical(&child);
            if !out.contains(&path) {
                out.push(path);
            }
        }
    }
}

fn canonical(path: &std::path::Path) -> String {
    std::fs::canonicalize(path)
        .unwrap_or_else(|_| path.to_path_buf())
        .to_string_lossy()
        .to_string()
}

/// The size refusal, when a file is too large to attach.
#[must_use]
pub fn size_error(path: &std::path::Path) -> Option<String> {
    let bytes = std::fs::metadata(path).ok()?.len();
    let megabytes = bytes as f64 / (1024.0 * 1024.0);
    if megabytes > ATTACH_MAX_SIZE_MB as f64 {
        Some(format!(
            "Attachment '{}' is {megabytes:.1} MB — max allowed is {ATTACH_MAX_SIZE_MB} MB",
            path.file_name()
                .and_then(|name| name.to_str())
                .unwrap_or("")
        ))
    } else {
        None
    }
}

/// The multipart body for one upload, byte for byte the one both SDKs built by hand.
#[must_use]
pub fn upload_body(file_name: &str, content: &[u8]) -> Vec<u8> {
    let mut body = Vec::with_capacity(content.len() + 256);
    body.extend_from_slice(
        format!(
            "--{UPLOAD_BOUNDARY}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"{file_name}\"\r\nContent-Type: application/octet-stream\r\n\r\n"
        )
        .as_bytes(),
    );
    body.extend_from_slice(content);
    body.extend_from_slice(format!("\r\n--{UPLOAD_BOUNDARY}--\r\n").as_bytes());
    body
}

/// The id an upload answered, or `None` when it answered something unexpected.
#[must_use]
pub fn uploaded_id(body: &Value) -> Option<String> {
    text(body, "attachment_id")
        .or_else(|| text(body, "id"))
        .filter(|id| !id.is_empty())
}

/// Textual attachments, inlined as fenced markdown for the snapshot and the local index.
#[must_use]
pub fn attachments_md(paths: &[String]) -> Vec<Value> {
    let mut out: Vec<Value> = Vec::new();
    for path in paths {
        let file = std::path::Path::new(path);
        let Some(name) = file.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        let extension = file
            .extension()
            .and_then(|extension| extension.to_str())
            .map(|extension| format!(".{}", extension.to_lowercase()))
            .unwrap_or_default();
        if !TEXT_ATTACH_EXTS.contains(&extension.as_str()) {
            continue;
        }
        let Ok(bytes) = std::fs::read(file) else {
            continue;
        };
        if bytes.len() > ATTACH_TEXT_MAX {
            continue;
        }
        let text = String::from_utf8_lossy(&bytes);
        // A fence that occurs in the text would end the block early, so grow it until it cannot.
        let mut fence = String::from("```");
        while text.contains(&fence) {
            fence.push('`');
        }
        out.push(serde_json::json!({
            "name": name,
            "text": format!("{fence}{}\n{}\n{fence}", extension.trim_start_matches('.'), text.trim_end()),
        }));
    }
    out
}

/// `yyyymm` of an ISO-8601 timestamp, the snapshot's month directory.
#[must_use]
pub fn month_of(now: &str) -> String {
    let digits: String = now
        .chars()
        .take(7)
        .filter(|character| character.is_ascii_digit())
        .collect();
    if digits.len() >= 6 {
        digits[..6].to_string()
    } else {
        "000000".to_string()
    }
}

/// Everything one send needs from its caller.
/// The local identity a send signs with (D-3/D-5).
pub struct SigningIdentity {
    /// The `did:key` the mail is signed as.
    pub did: String,
    /// `chain:<anchor_id>` from the issuance response.
    pub vc: String,
    /// did-sdk signer bound to this address and mail-signing key.
    pub signer: AimailDid,
}

/// Resolve the local signing identity from one address leaf.
///
/// `did_anchor_id` lives in the binding's preserved extra map until M2.5 writes it from the
/// issuance response. Missing any of did/anchor/key means "no identity": a caller must not send,
/// because an unsigned mail would silently violate the M2 product rule.
pub fn resolve_signing(root: &std::path::Path) -> Result<Option<SigningIdentity>, String> {
    let store = Store::at(root);
    let Some(binding) = store.read_binding().map_err(|error| error.to_string())? else {
        return Ok(None);
    };
    let Some(did) = binding.did_mail.clone() else {
        return Ok(None);
    };
    let Some(anchor) = binding
        .extra
        .get("did_anchor_id")
        .and_then(|value| value.as_str())
        .map(str::to_string)
    else {
        return Ok(None);
    };
    let keystore = FileKeystore::new(root);
    let Some(key) = keystore
        .store()
        .primary(KeyPurpose::MailSigning)
        .map_err(|error| error.to_string())?
    else {
        return Ok(None);
    };
    let anchor_id = anchor.strip_prefix("chain:").unwrap_or(&anchor);
    let issuer = binding.gateway_url.trim().trim_end_matches('/');
    // `vc` is signed; the optional issuer lets a receiver find the anchor on THIS gateway when the
    // mail crosses gateways. Old `chain:<id>` remains valid for the local proxy.
    let vc = if issuer.is_empty() {
        format!("chain:{anchor_id}")
    } else {
        format!("chain:{anchor_id}@{issuer}")
    };
    let signer = AimailDid::for_address(root, &did, &key, Some("mail-signing".to_string()))
        .map_err(|error| error.detail)?;
    Ok(Some(SigningIdentity { did, vc, signer }))
}

/// The approved agent signature, from memory or a single authenticated whoami.
///
/// A failed fetch leaves the cache `Unfetched`, so the next send asks again; a successful
/// NULL/empty answer is cached and is not retried (D-3).
fn fetch_agent_signature(sender: &dyn Sender, email: &str) -> Option<String> {
    use aimail_host::signature_cache::{self, SignatureState};
    match signature_cache::get(email) {
        SignatureState::Fetched(value) => value,
        SignatureState::Unfetched => {
            let reply = sender.get(aimail_contract::endpoints::WHOAMI);
            if reply.status != 200 {
                return None;
            }
            let value = reply
                .body
                .get("agent_signature")
                .and_then(|value| value.as_str())
                .map(str::to_string);
            signature_cache::store(email, value.clone());
            value.filter(|text| !text.is_empty())
        }
    }
}

fn sealed_recipient(
    sender: &dyn Sender,
    address: &str,
    attestation_trust_root: Option<&str>,
) -> Result<SealRecipient, String> {
    let address = address.trim().to_ascii_lowercase();
    let Some(trust_root) = attestation_trust_root
        .map(str::trim)
        .filter(|root| !root.is_empty())
    else {
        return Err(
            "kem_no_key: attestation trust root is not pinned; refusing to encrypt to an \
             unverified recipient key"
                .to_string(),
        );
    };
    let path = keys_lookup_path(&address);
    let reply = sender.get(&path);
    if reply.status != 200 {
        return Err(format!(
            "kem_no_key: KeyEncryption lookup failed for {address} (status {})",
            reply.status
        ));
    }
    let (kid, bytes) = choose_key_with_kid(&address, &reply.body)
        .ok_or_else(|| format!("kem_no_key: no verified KeyEncryption key for {address}"))?;
    if kid.is_empty()
        || kid
            .chars()
            .any(|ch| matches!(ch, '/' | '\\' | '?' | '#' | '%' | ' ') || ch.is_control())
    {
        return Err(format!(
            "kem_no_key: unsafe KeyEncryption anchor id for {address}"
        ));
    }
    // The key list is self-consistent but still gateway-supplied. Fetch the chain-owner's
    // attestation with a fresh nonce and verify it against the pinned trust root before any
    // plaintext/attachment key is wrapped to this public key.
    let nonce = aimail_protocol::httpsig::fresh_nonce()
        .ok_or_else(|| "kem_no_key: fresh nonce generation failed".to_string())?;
    let anchor_path = anchor_lookup_path(&kid, &nonce);
    let proof_reply = sender.get(&anchor_path);
    if proof_reply.status != 200 {
        return Err(format!(
            "kem_no_key: KeyEncryption attestation lookup failed for {address} (status {})",
            proof_reply.status
        ));
    }
    let attested: aimail_types::AttestedAnchor = serde_json::from_value(proof_reply.body)
        .map_err(|_| format!("kem_no_key: malformed attestation for {address}"))?;
    let record =
        aimail_protocol::anchor::verify_attested_anchor(&attested, &kid, &nonce, trust_root)
            .map_err(|error| format!("kem_no_key: attestation failed for {address}: {error}"))?;
    if record.anchor_type != "KeyEncryption" || record.revoked {
        return Err(format!(
            "kem_no_key: KeyEncryption attestation for {address} is not active"
        ));
    }
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_secs() as i64)
        .unwrap_or(i64::MAX);
    if record
        .valid_until
        .is_some_and(|until| until > 0 && until < now)
    {
        return Err(format!(
            "kem_no_key: KeyEncryption attestation for {address} has expired"
        ));
    }
    let public_payload = record
        .extra
        .get("public_payload")
        .and_then(Value::as_object)
        .ok_or_else(|| format!("kem_no_key: attestation for {address} has no key payload"))?;
    let subject = record
        .extra
        .get("subject")
        .and_then(Value::as_object)
        .and_then(|subject| {
            let kind = subject.get("kind").and_then(Value::as_str)?;
            let value = subject.get("value").and_then(Value::as_str)?;
            (kind == "Email").then_some(value)
        })
        .ok_or_else(|| format!("kem_no_key: attestation for {address} has no email subject"))?;
    if !subject.eq_ignore_ascii_case(&address) {
        return Err(format!(
            "kem_no_key: attestation subject does not match {address}"
        ));
    }
    let did = public_payload
        .get("did")
        .and_then(Value::as_str)
        .ok_or_else(|| format!("kem_no_key: attestation for {address} has no DID"))?;
    let enc_pub = public_payload
        .get("enc_pub_b64")
        .and_then(Value::as_str)
        .ok_or_else(|| format!("kem_no_key: attestation for {address} has no public key"))?;
    let attested_key = aimail_protocol::mail::base64url_decode(enc_pub)
        .ok_or_else(|| format!("kem_no_key: invalid attested public key for {address}"))?;
    if attested_key != bytes {
        return Err(format!(
            "kem_no_key: attested public key for {address} differs from the key list"
        ));
    }
    let issuer = record
        .extra
        .get("issuer_did")
        .and_then(Value::as_str)
        .ok_or_else(|| format!("kem_no_key: attestation for {address} has no issuer"))?;
    let preimage = aimail_protocol::anchor::key_encryption_preimage(did, &address, issuer, enc_pub)
        .map_err(|error| format!("kem_no_key: invalid attested payload for {address}: {error}"))?;
    let expected_hash = aimail_protocol::anchor::payload_hash(&preimage);
    if record.payload_hash.as_deref() != Some(expected_hash.as_str()) {
        return Err(format!(
            "kem_no_key: attested payload hash mismatch for {address}"
        ));
    }
    let anchor_record = did_sdk::AnchorRecord {
        anchor_id: record.anchor_id.clone(),
        anchor_type: did_sdk::AnchorType::KeyEncryption,
        submitter_id: record
            .extra
            .get("submitter_id")
            .and_then(Value::as_u64)
            .and_then(|value| u32::try_from(value).ok())
            .unwrap_or_default(),
        issuer_did: issuer.to_string(),
        delegated_by_did: record
            .extra
            .get("delegated_by_did")
            .and_then(Value::as_str)
            .map(str::to_string),
        payload_hash: expected_hash,
        revoked: record.revoked,
        created_at: record
            .extra
            .get("created_at")
            .and_then(Value::as_u64)
            .unwrap_or_default(),
        valid_until: record
            .valid_until
            .and_then(|value| u64::try_from(value).ok())
            .unwrap_or_default(),
        subject: record
            .extra
            .get("subject")
            .and_then(|value| serde_json::from_value(value.clone()).ok()),
        public_payload: record.extra.get("public_payload").cloned(),
        service_id: record
            .extra
            .get("service_id")
            .and_then(Value::as_str)
            .map(str::to_string),
        profile: record
            .extra
            .get("profile")
            .and_then(Value::as_str)
            .map(str::to_string),
        issuer_host: record
            .extra
            .get("issuer_host")
            .and_then(|value| serde_json::from_value(value.clone()).ok()),
        issuer_host_proof: record
            .extra
            .get("issuer_host_proof")
            .and_then(|value| serde_json::from_value(value.clone()).ok()),
        subject_host: record
            .extra
            .get("subject_host")
            .and_then(Value::as_str)
            .map(str::to_string),
    };
    did_sdk::verify_hosted_anchor_claim(
        &anchor_record,
        &did_sdk::anchor_claim::AnchorClaimContext::KeyEncryption {
            did,
            email: &address,
            enc_pub_b64: enc_pub,
        },
    )
    .map_err(|error| {
        format!("kem_no_key: attested KeyEncryption host evidence is invalid: {error}")
    })?;
    let public_key: [u8; 32] = bytes
        .try_into()
        .map_err(|_| format!("kem_no_key: invalid X25519 public key for {address}"))?;
    Ok(SealRecipient {
        address,
        public_key,
        kid,
    })
}

/// The recipient's `KeyEncryption` key-list URL with the address as one encoded path segment.
fn keys_lookup_path(address: &str) -> String {
    format!(
        "/api/v1/did/keys/{}?purpose=key-encryption",
        encode_path_segment(address)
    )
}

/// The attested-anchor URL with the anchor id as one encoded path segment and the nonce encoded
/// as a query value.
fn anchor_lookup_path(anchor_id: &str, nonce: &str) -> String {
    format!(
        "/api/v1/did/anchor/{}?nonce={}",
        encode_path_segment(anchor_id),
        encode_query_value(nonce)
    )
}

fn local_sealed_recipient(
    binding_dir: &std::path::Path,
    from: &str,
) -> Result<SealRecipient, String> {
    let binding = Store::at(binding_dir)
        .read_binding()
        .map_err(|error| error.to_string())?
        .ok_or_else(|| "kem_no_key: local binding is missing".to_string())?;
    let address = binding.email.to_ascii_lowercase();
    if address != from.trim().to_ascii_lowercase() {
        return Err(format!(
            "kem_no_key: sender {from} has no local KeyEncryption key (binding is {address})"
        ));
    }
    let kid = binding
        .key_encryption_ref
        .clone()
        .filter(|value| !value.trim().is_empty())
        .ok_or_else(|| "kem_no_key: binding has no KeyEncryption anchor".to_string())?;
    let keystore = FileKeystore::new(binding_dir);
    let key = keystore
        .store()
        .primary(KeyPurpose::KeyEncryption)
        .map_err(|error| error.to_string())?
        .ok_or_else(|| "kem_no_key: sender has no local KeyEncryption key".to_string())?;
    let public = keystore.public(&key).map_err(|error| error.detail)?;
    let public_key: [u8; 32] = public
        .bytes
        .try_into()
        .map_err(|_| "kem_no_key: local KeyEncryption key is not X25519".to_string())?;
    Ok(SealRecipient {
        address,
        public_key,
        kid,
    })
}

fn signing_failure(detail: &str) -> Value {
    serde_json::json!({
        "success": false,
        "error": "Send failed (terminal, local): DID signing failed",
        "code": aimail_contract::codes::DID_UNAVAILABLE,
        "detail": detail,
        "instruction": GUARDRAIL,
    })
}

pub struct Send<'a> {
    /// The mail leaf (`…/<address>/mail`): meta, threads, snapshots and the index live there.
    pub mail_dir: &'a std::path::Path,
    /// The binding directory (`…/<address>`): the outbound-alias store lives there, and nowhere else.
    pub binding_dir: &'a std::path::Path,
    /// Whether the profile has an aimail config at all.
    pub configured: bool,
    /// The profile's address — the sender unless a persona overrides it.
    pub base_email: &'a str,
    /// The profile's domain, for the minted `Message-ID`.
    pub domain: &'a str,
    /// The current persona name, when the host has one.
    pub persona: Option<&'a str>,
    /// Whether that persona is in `agent.personalities` — an approved one may send as itself.
    pub persona_approved: bool,
    /// The host's identity for `X-AIMail-Agent`.
    pub agent_header: &'a str,
    /// The message this mail answers, if any.
    pub reply_to: Option<&'a str>,
    /// Recipients, in the caller's shape.
    pub to: &'a Value,
    /// Carbon copies, in the caller's shape.
    pub cc: &'a Value,
    /// Subject.
    pub subject: &'a str,
    /// Body (markdown).
    pub body: &'a str,
    /// Attachment references as the model wrote them.
    pub attachments: &'a [String],
    /// Where a bare filename is searched for, in the caller's order.
    pub roots: &'a [std::path::PathBuf],
    /// The process working directory (step 2 of the resolution).
    pub cwd: &'a std::path::Path,
    /// Write the outbound snapshot and index it for local search.
    pub save_snapshots: bool,
    /// The host's clock, ISO-8601 (meta, summary and snapshot documents carry it).
    pub now: &'a str,
    /// How long to wait before the next attempt, so a test does not.
    pub sleep: &'a dyn Fn(u64),
    /// The local DID identity. `None` means "no identity", and `send` refuses rather than
    /// silently emitting an unsigned mail (D-5).
    pub signing: Option<&'a SigningIdentity>,
    /// Unix seconds for the signature timestamp; the caller's clock, not a second one.
    pub now_unix: i64,
    /// Explicit content security level (`plain` default; no auto/downgrade).
    pub security_level: &'a str,
    /// Effective chain-owner attestation signer for recipient KeyEncryption anchors. The bindings
    /// resolve it from an explicit host pin, `AIMAIL_ATTESTATION_TRUST_ROOT`, or the compiled
    /// chain-owner default. Absent still means the send fails instead of trusting the gateway's
    /// key list.
    pub attestation_trust_root: Option<&'a str>,
}

/// Send one mail: resolve and upload the attachments, then compose, attempt, and record.
///
/// The order is the shipped one, and it is load-bearing at three points: the attachments are
/// resolved *before* any mail exists (a missing file must not produce an empty message), the local
/// meta is written before the request (a crash after sending still leaves a reply chain), and the
/// alias, the thread summary and the snapshot are written only after success (a summary for a mail
/// that never left is a ghost thread in the list).
#[must_use]
pub fn send(sender: &dyn Sender, req: &Send) -> Value {
    // The three refusals every host used to spell itself, in the order users have always seen them.
    if !req.configured {
        return serde_json::json!({
            "success": false,
            "error": "aimail not configured for this profile",
        });
    }
    if req.base_email.is_empty() {
        return serde_json::json!({
            "success": false,
            "error": "aimail email not configured for this profile — cannot send",
        });
    }
    let security_level = match req.security_level.trim() {
        "plain" => SecurityLevel::Plain,
        "restricted" => SecurityLevel::Restricted,
        "confidential" => SecurityLevel::Confidential,
        "secret" => SecurityLevel::Secret,
        other => {
            return serde_json::json!({
                "success": false,
                "error": format!("unsupported security_level: {other}"),
            });
        }
    };
    let sealed = security_level.is_sealed();

    let (resolved, resolve_errors) = resolve_attachments(
        req.attachments,
        req.cwd,
        req.roots,
        &SearchLimits::default(),
    );
    if !resolve_errors.is_empty() {
        return serde_json::json!({
            "success": false,
            "error": "Attachment resolution failed",
            "details": resolve_errors,
        });
    }

    let mut uploaded: Vec<UploadedAttachment> = Vec::new();
    let mut attachment_data: Vec<(String, Vec<u8>)> = Vec::new();
    let mut attachment_digests: Vec<aimail_protocol::mail::AttachmentDigest> = Vec::new();
    let mut attachment_errors: Vec<String> = Vec::new();
    for path in &resolved {
        if let Some(error) = size_error(std::path::Path::new(path)) {
            attachment_errors.push(error);
            continue;
        }
        let name = std::path::Path::new(path)
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("attachment")
            .to_string();
        let Ok(content) = std::fs::read(path) else {
            attachment_errors.push(format!("Upload failed for {name}: unreadable file"));
            continue;
        };
        attachment_digests.push(aimail_protocol::mail::AttachmentDigest::from_bytes(
            &name, &content,
        ));
        if sealed {
            attachment_data.push((name, content));
            continue;
        }
        let content_type = format!("multipart/form-data; boundary={UPLOAD_BOUNDARY}");
        let reply = sender.post(UPLOAD_PATH, &content_type, &upload_body(&name, &content));
        if reply.status == 201 {
            match uploaded_id(&reply.body) {
                Some(id) => {
                    uploaded.push(UploadedAttachment {
                        id,
                        filename: name.clone(),
                        content_type: "application/octet-stream".to_string(),
                    });
                }
                None => {
                    attachment_errors.push(format!("Upload failed for {name}: no attachment id"))
                }
            }
        } else {
            attachment_errors.push(format!(
                "Upload failed for {name}: {}",
                text(&reply.body, "error").unwrap_or_else(|| format!("HTTP {}", reply.status))
            ));
        }
    }
    if !attachment_errors.is_empty() && (uploaded.is_empty() || sealed) {
        return serde_json::json!({
            "success": false,
            "error": if sealed { "Sealed send requires every attachment to resolve" } else { "All attachments failed" },
            "details": attachment_errors,
        });
    }

    let meta = req
        .reply_to
        .and_then(|mid| aimail_store::meta::read(req.mail_dir, mid));
    let stored_persona = meta
        .as_ref()
        .and_then(|document| document.get("my_aimail_addr"))
        .and_then(Value::as_str);
    let stored_references = meta
        .as_ref()
        .and_then(|document| document.get("references"))
        .map(aimail_store::meta::references_of)
        .unwrap_or_default();
    let from = sender_of(
        req.base_email,
        stored_persona,
        req.persona,
        req.persona_approved,
    );

    // ── D-3/D-5: sign the final body, or refuse to send ────────────────────────────────────
    let Some(identity) = req.signing else {
        return signing_failure("no local DID identity (bind + issuance are required)");
    };
    let agent_signature = fetch_agent_signature(sender, req.base_email).unwrap_or_default();
    let signed_body = aimail_protocol::mail::append_tail(req.body, &agent_signature);
    let signing_from = match aimail_protocol::mail::canonical_from(&from) {
        Ok(value) => value,
        Err(error) => return signing_failure(&error.to_string()),
    };
    let mut signing_recipients: Vec<String> = Vec::new();
    for address in address_list(req.to)
        .into_iter()
        .chain(cc_list(req.cc).unwrap_or_default())
    {
        match aimail_protocol::mail::canonical_from(&address) {
            Ok(value) => signing_recipients.push(value),
            Err(error) => return signing_failure(&error.to_string()),
        }
    }
    let mut sealed_bundles: Vec<(String, Vec<u8>)> = Vec::new();
    let (did_header, wire_body, wire_attachments, wire_body_signed) = if sealed {
        let to_addresses = address_list(req.to);
        let cc_addresses = cc_list(req.cc).unwrap_or_default();
        let local = match local_sealed_recipient(req.binding_dir, &from) {
            Ok(recipient) => recipient,
            Err(error) => {
                return serde_json::json!({
                    "success": false,
                    "error": error,
                    "code": aimail_contract::codes::KEM_NO_KEY,
                    "instruction": GUARDRAIL,
                });
            }
        };
        let mut to_recipients = Vec::with_capacity(to_addresses.len());
        for address in &to_addresses {
            if address.eq_ignore_ascii_case(&local.address) {
                to_recipients.push(local.clone());
            } else {
                match sealed_recipient(sender, address, req.attestation_trust_root) {
                    Ok(recipient) => to_recipients.push(recipient),
                    Err(error) => {
                        return serde_json::json!({
                            "success": false,
                            "error": error,
                            "code": aimail_contract::codes::KEM_NO_KEY,
                            "instruction": GUARDRAIL,
                        });
                    }
                }
            }
        }
        let mut cc_recipients = Vec::with_capacity(cc_addresses.len());
        for address in &cc_addresses {
            if address.eq_ignore_ascii_case(&local.address) {
                cc_recipients.push(local.clone());
            } else {
                match sealed_recipient(sender, address, req.attestation_trust_root) {
                    Ok(recipient) => cc_recipients.push(recipient),
                    Err(error) => {
                        return serde_json::json!({
                            "success": false,
                            "error": error,
                            "code": aimail_contract::codes::KEM_NO_KEY,
                            "instruction": GUARDRAIL,
                        });
                    }
                }
            }
        }
        let seal_attachments: Vec<SealAttachmentInput> = attachment_data
            .iter()
            .map(|(name, bytes)| SealAttachmentInput {
                name: name.clone(),
                plaintext: bytes.clone(),
            })
            .collect();
        let built = match seal_message(&SealRequest {
            level: security_level,
            from: &from,
            did: &identity.did,
            vc: &identity.vc,
            t: req.now_unix,
            to: &to_recipients,
            cc: &cc_recipients,
            sender: &local,
            subject: req.subject,
            body: &signed_body,
            attachments: &seal_attachments,
            sign: &|preimage| {
                identity
                    .signer
                    .sign(preimage, "mail", "sealed mail signing", None)
                    .map_err(|error| error.detail)
            },
        }) {
            Ok(value) => value,
            Err(error) => {
                return serde_json::json!({
                    "success": false,
                    "error": format!("Sealed send failed: {error}"),
                    "instruction": GUARDRAIL,
                });
            }
        };
        sealed_bundles = built
            .envelope
            .attachments
            .iter()
            .zip(built.bundles.iter())
            .map(|(attachment, bundle)| (attachment.name.clone(), bundle.clone()))
            .collect();
        let mut sealed_uploaded = Vec::with_capacity(built.bundles.len());
        for (index, bundle) in built.bundles.iter().enumerate() {
            let name = built
                .envelope
                .attachments
                .get(index)
                .map(|attachment| attachment.name.clone())
                .unwrap_or_else(|| "attachment".to_string());
            let content_type = format!("multipart/form-data; boundary={UPLOAD_BOUNDARY}");
            let reply = sender.post(UPLOAD_PATH, &content_type, &upload_body(&name, bundle));
            match (reply.status, uploaded_id(&reply.body)) {
                (201, Some(id)) => sealed_uploaded.push(UploadedAttachment {
                    id,
                    filename: name,
                    content_type: "application/vnd.aimail.sealed-v1".to_string(),
                }),
                (_, Some(_)) => {
                    return serde_json::json!({
                        "success": false,
                        "error": "Sealed attachment upload failed",
                        "instruction": GUARDRAIL,
                    });
                }
                _ => {
                    return serde_json::json!({
                        "success": false,
                        "error": "Sealed attachment upload failed",
                        "instruction": GUARDRAIL,
                    });
                }
            }
        }
        let wire_body = match String::from_utf8(built.envelope_bytes.clone()) {
            Ok(value) => value,
            Err(_) => {
                return serde_json::json!({
                    "success": false,
                    "error": "Sealed envelope is not UTF-8",
                    "instruction": GUARDRAIL,
                });
            }
        };
        (
            built.outer_signature_header,
            wire_body,
            sealed_uploaded,
            None,
        )
    } else {
        let projection = aimail_protocol::mail::ContentProjection {
            subject: req.subject,
            body: &signed_body,
            attachments: &attachment_digests,
        };
        let bh = match aimail_protocol::mail::content_v1_hash(&projection) {
            Ok(value) => value,
            Err(error) => return signing_failure(&error.to_string()),
        };
        let rh = aimail_protocol::recipient_hash(
            signing_recipients.iter().map(String::as_str),
            std::iter::empty(),
        );
        let object = aimail_protocol::mail::SigningObject {
            did: &identity.did,
            from: &signing_from,
            t: req.now_unix,
            vc: &identity.vc,
            bh: &bh,
            rh: &rh,
        };
        let preimage = match aimail_protocol::mail::signing_preimage(&object) {
            Ok(value) => value,
            Err(error) => return signing_failure(&error.to_string()),
        };
        let signature = match identity
            .signer
            .sign(&preimage, "mail", "outbound mail signing", None)
        {
            Ok(value) => value,
            Err(error) => return signing_failure(&error.detail),
        };
        let did_header =
            match aimail_protocol::mail::render_header(&aimail_protocol::mail::DidSignature {
                v: 1,
                did: identity.did.clone(),
                t: req.now_unix,
                s: aimail_protocol::mail::base64url_encode(&signature),
                vc: identity.vc.clone(),
                bh: bh.clone(),
                rh: rh.clone(),
                extra: std::collections::BTreeMap::new(),
            }) {
                Ok(value) => value,
                Err(error) => return signing_failure(&error.to_string()),
            };
        (
            did_header,
            signed_body.clone(),
            uploaded.clone(),
            Some(signed_body.clone()),
        )
    };
    let uploaded = wire_attachments.clone();

    let (in_reply_to, references) = threading(req.reply_to, req.subject, &stored_references);
    let message_id = new_message_id(req.domain);
    let payload = Envelope {
        to: req.to,
        cc: req.cc,
        subject: req.subject,
        body: &wire_body,
        sender: &from,
        message_id: &message_id,
        in_reply_to: in_reply_to.as_deref(),
        references: references.as_deref(),
        attachments: &uploaded,
        agent_header: req.agent_header,
    }
    .to_payload();
    let mut payload = payload;
    if let Some(headers) = payload.get_mut("headers").and_then(Value::as_object_mut) {
        headers.insert("DID-Signature".to_string(), Value::String(did_header));
    }
    if let Some(body_signed) = wire_body_signed {
        if let Some(object) = payload.as_object_mut() {
            object.insert("body_signed".to_string(), Value::String(body_signed));
        }
    }
    let Ok(bytes) = serde_json::to_vec(&payload) else {
        return serde_json::json!({
            "success": false,
            "error": "Send failed (terminal, local): the request could not be encoded",
            "instruction": GUARDRAIL,
        });
    };

    let meta_payload = aimail_store::meta::local_meta_payload(
        &message_id,
        &serde_json::json!(references.clone().unwrap_or_default()),
        &from,
        "outbound",
        req.now,
    );
    let _ = aimail_store::meta::write(req.mail_dir, &meta_payload);

    let mut attempt = 1u8;
    loop {
        let reply = sender.post(SEND_PATH, "application/json", &bytes);
        match verdict(reply.status, &reply.body, attempt, MAX_ATTEMPTS) {
            Verdict::Done => {
                let root = thread_root(req, &message_id, &in_reply_to);
                recorded(req, &message_id, &root);
                record_api_success(req.binding_dir, "send");
                let out = accepted(
                    req,
                    &reply.body,
                    &message_id,
                    &from,
                    &in_reply_to,
                    &references,
                );
                if req.save_snapshots {
                    outbound_snapshot(
                        req,
                        Snapshot {
                            message_id: &message_id,
                            from: &from,
                            resolved: &resolved,
                            uploaded: &uploaded,
                            sealed,
                            sealed_body: &wire_body,
                            sealed_bundles: &sealed_bundles,
                            in_reply_to: in_reply_to.as_deref().unwrap_or(""),
                            references: references.as_deref().unwrap_or(""),
                        },
                    );
                }
                // Only a brand-new conversation gets a bootstrap summary; a reply joins an existing
                // thread, and its summary is the model's to update.
                let fresh = req.reply_to.is_none();
                return with_host_facts(out, &attachment_errors, &message_id, &from, req, fresh);
            }
            Verdict::Duplicate => {
                let root = thread_root(req, &message_id, &in_reply_to);
                recorded(req, &message_id, &root);
                return serde_json::json!({
                    "success": true,
                    "duplicate": true,
                    "message_id": message_id,
                    "sender": from,
                    "note": "An identical email was already sent (gateway dedup window). \
                             The content is already out — no further action needed.",
                    "log_line": String::new(),
                });
            }
            Verdict::Retry(delay) => {
                (req.sleep)(delay);
                attempt = attempt.saturating_add(1);
            }
            Verdict::Terminal { status, error } => {
                return serde_json::json!({
                    "success": false,
                    "error": format!("Send failed (terminal, HTTP {status}): {error}"),
                    "instruction": GUARDRAIL,
                    "message_id": message_id,
                    "attachment_errors": attachment_errors,
                })
            }
        }
    }
}

/// What the snapshot writer needs beyond the request itself.
struct Snapshot<'a> {
    message_id: &'a str,
    from: &'a str,
    resolved: &'a [String],
    uploaded: &'a [UploadedAttachment],
    sealed: bool,
    sealed_body: &'a str,
    sealed_bundles: &'a [(String, Vec<u8>)],
    in_reply_to: &'a str,
    references: &'a str,
}

/// The outbound snapshot document, its attachment copies and its search row.
///
/// Written by the kernel because the inbound side already is (`record_inbound` writes the same
/// family of documents): where a mail's body is filed is not a per-host decision.
fn outbound_snapshot(req: &Send, snapshot: Snapshot<'_>) {
    let mail_dir = req.mail_dir;
    let month = month_of(req.now);
    let safe = aimail_store::snapshot::safe_mid(snapshot.message_id);
    let sealed_store = snapshot.sealed
        && std::env::var("AIMAIL_STORE")
            .map(|value| value.eq_ignore_ascii_case("sealed"))
            .unwrap_or(false);
    let mut local: Vec<String> = Vec::new();
    if sealed_store {
        for (name, bytes) in snapshot.sealed_bundles {
            if let Ok(copied) =
                aimail_store::attachments::save(mail_dir, &month, snapshot.message_id, name, bytes)
            {
                local.push(copied.to_string_lossy().to_string());
            }
        }
    } else {
        for source in snapshot.resolved {
            let path = std::path::Path::new(source);
            let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
                continue;
            };
            if let Ok(copied) = aimail_store::attachments::copy_from(
                mail_dir,
                &month,
                snapshot.message_id,
                name,
                path,
            ) {
                local.push(copied.to_string_lossy().to_string());
            }
        }
    }
    let inline = if sealed_store {
        Vec::new()
    } else {
        attachments_md(&local)
    };
    let attachment_ids: Vec<Value> = snapshot
        .uploaded
        .iter()
        .map(|item| serde_json::json!({ "id": item.id }))
        .collect();
    let to_list = address_list(req.to);
    let cc = cc_list(req.cc).unwrap_or_default();
    let mut document = serde_json::Map::new();
    document.insert(
        "message_id".to_string(),
        Value::String(snapshot.message_id.to_string()),
    );
    document.insert(
        "direction".to_string(),
        Value::String("outbound".to_string()),
    );
    document.insert(
        "sender".to_string(),
        Value::String(snapshot.from.to_string()),
    );
    document.insert("to".to_string(), Value::String(to_list.join(",")));
    document.insert("cc".to_string(), Value::String(cc.join(", ")));
    document.insert(
        "subject".to_string(),
        Value::String(req.subject.to_string()),
    );
    document.insert(
        "body".to_string(),
        Value::String(if sealed_store {
            snapshot.sealed_body.to_string()
        } else {
            req.body.to_string()
        }),
    );
    document.insert(
        "store_mode".to_string(),
        Value::String(if sealed_store {
            "sealed".to_string()
        } else {
            "plain".to_string()
        }),
    );
    document.insert("attachments".to_string(), serde_json::json!(local));
    document.insert("attachment_ids".to_string(), Value::Array(attachment_ids));
    document.insert(
        "in_reply_to".to_string(),
        Value::String(snapshot.in_reply_to.to_string()),
    );
    document.insert(
        "references".to_string(),
        Value::String(snapshot.references.to_string()),
    );
    document.insert("sent_at".to_string(), Value::String(req.now.to_string()));
    if !inline.is_empty() {
        document.insert("attachments_md".to_string(), Value::Array(inline.clone()));
    }
    let Ok(bytes) = serde_json::to_vec_pretty(&Value::Object(document)) else {
        return;
    };
    let path = mail_dir.join(&month).join(format!("out-{safe}.json"));
    let _ = aimail_store::private::write_text(&path, &bytes);
    let text: String = inline
        .iter()
        .filter_map(|item| item.get("text").and_then(Value::as_str))
        .collect::<Vec<&str>>()
        .join("\n\n");
    if !sealed_store {
        let row = aimail_store::search::IndexRow {
            mid: aimail_store::alias::normalize(snapshot.message_id),
            direction: "outbound".to_string(),
            ts: req.now.to_string(),
            subject: req.subject.to_string(),
            from_addr: snapshot.from.to_string(),
            to_json: serde_json::json!(to_list
                .into_iter()
                .chain(cc.iter().cloned())
                .collect::<Vec<String>>())
            .to_string(),
            body: req.body.to_string(),
            att_text: text,
            thread_id: String::new(),
        };
        let _ = aimail_store::search::index_row(mail_dir, &row);
    }
}

/// Record a successful API operation for `did status` (`api_access.last_success`).
fn record_api_success(binding_dir: &std::path::Path, kind: &str) {
    let path = binding_dir.join("did").join("api_access.json");
    let mut document: Value = std::fs::read_to_string(&path)
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_else(|| serde_json::json!({}));
    if !document.is_object() {
        document = serde_json::json!({});
    }
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or_default();
    document[kind] = serde_json::json!(now);
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let _ = std::fs::write(&path, serde_json::to_vec(&document).unwrap_or_default());
}

/// The host still writes its own log line, so the kernel renders one: `agentmail.log`'s JSON entry.
#[must_use]
pub fn log_entry(now: &str, from: &str, to: &str, subject: &str, message_id: &str) -> String {
    serde_json::json!({
        "ts": now,
        "dir": "outbound",
        "from": from,
        "to": to,
        "subj": subject,
        "email_id": message_id,
    })
    .to_string()
}

fn with_host_facts(
    mut out: Value,
    attachment_errors: &[String],
    message_id: &str,
    from: &str,
    req: &Send,
    bootstrapped: bool,
) -> Value {
    if let Value::Object(fields) = &mut out {
        fields.insert(
            "attachment_errors".to_string(),
            serde_json::json!(attachment_errors),
        );
        fields.insert("thread_bootstrapped".to_string(), Value::Bool(bootstrapped));
        fields.insert(
            "log_line".to_string(),
            Value::String(log_entry(
                req.now,
                from,
                &address_list(req.to).join(","),
                req.subject,
                message_id,
            )),
        );
    }
    out
}

/// The thread root the alias records: the minted mail's own meta thread id, else what it answers,
/// else itself — the chase `v2.outbound` documents.
fn thread_root(req: &Send, message_id: &str, in_reply_to: &Option<String>) -> String {
    aimail_store::meta::read(req.mail_dir, message_id)
        .and_then(|document| {
            document
                .get("thread_id")
                .and_then(Value::as_str)
                .map(str::to_string)
        })
        .filter(|root| !root.is_empty())
        .or_else(|| in_reply_to.clone())
        .unwrap_or_else(|| message_id.to_string())
}

/// The tool result for an accepted mail.
///
/// The headers the kernel resolved are returned as well (`in_reply_to`, `references`, `cc`): a host
/// that needs to show a thread has to see the same answer the snapshot was written from.
fn accepted(
    req: &Send,
    body: &Value,
    message_id: &str,
    from: &str,
    in_reply_to: &Option<String>,
    references: &Option<String>,
) -> Value {
    let mut out = match body {
        Value::Object(fields) => fields.clone(),
        _ => serde_json::Map::new(),
    };
    out.insert("success".to_string(), Value::Bool(true));
    out.insert(
        "message_id".to_string(),
        Value::String(message_id.to_string()),
    );
    out.insert("sender".to_string(), Value::String(from.to_string()));
    out.insert(
        "in_reply_to".to_string(),
        Value::String(in_reply_to.clone().unwrap_or_default()),
    );
    out.insert(
        "references".to_string(),
        Value::String(references.clone().unwrap_or_default()),
    );
    out.insert(
        "cc".to_string(),
        serde_json::json!(cc_list(req.cc).unwrap_or_default()),
    );
    Value::Object(out)
}

/// The two records a successful (or deduplicated) send leaves behind: the outbound alias (in the
/// binding directory, where the inbound chase looks for it) and the thread summary.
fn recorded(req: &Send, message_id: &str, root: &str) {
    let store = aimail_store::Store::at(req.binding_dir.to_path_buf());
    let _ = store.record_alias(message_id, root);
    let _ = crate::summary::write(
        req.mail_dir,
        message_id,
        &Value::String(bootstrap_summary(req.subject)),
        req.now,
    );
}

#[cfg(test)]
mod tests {
    #![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

    use super::*;
    use aimail_host::Keystore;
    use serde_json::json;

    #[test]
    fn recipients_are_split_stripped_and_joined_for_the_wire() {
        assert_eq!(
            address_list(&json!(["a@x", "b@x"])),
            vec!["a@x".to_string(), "b@x".to_string()]
        );
        assert_eq!(
            address_list(&json!("a@x, b@x ,, c@x")),
            vec!["a@x".to_string(), "b@x".to_string(), "c@x".to_string()]
        );
        assert_eq!(address_list(&json!("")), Vec::<String>::new());
        assert_eq!(wire_to(&json!(["a@x", "b@x"])), "a@x,b@x");
        assert_eq!(wire_to(&json!(" a@x , b@x ")), "a@x,b@x");
    }

    #[test]
    fn cc_becomes_a_list_or_none() {
        assert_eq!(
            cc_list(&json!("a@x, b@y ,, ")),
            Some(vec!["a@x".to_string(), "b@y".to_string()])
        );
        assert_eq!(
            cc_list(&json!(["a@x", " b@y ", ""])),
            Some(vec!["a@x".to_string(), "b@y".to_string()])
        );
        assert_eq!(cc_list(&json!(null)), None);
        assert_eq!(cc_list(&json!("")), None);
        assert_eq!(cc_list(&json!("  ,  ")), None);
        assert_eq!(cc_list(&json!([])), None);
    }

    #[test]
    fn a_reply_keeps_the_thread_persona() {
        assert_eq!(
            sender_of(
                "agent@test.local",
                Some("agent.writer@test.local"),
                Some("seller"),
                true
            ),
            "agent.writer@test.local",
            "the thread's persona wins over the current one"
        );
    }

    #[test]
    fn a_new_mail_uses_a_persona_only_when_it_is_approved() {
        assert_eq!(
            sender_of("agent@test.local", None, Some("writer"), true),
            "agent.writer@test.local"
        );
        assert_eq!(
            sender_of("agent@test.local", None, Some("writer"), false),
            "agent@test.local",
            "an unapproved persona is how a send gets refused as Sender mismatch"
        );
        assert_eq!(
            sender_of("agent@test.local", None, None, false),
            "agent@test.local"
        );
    }

    #[test]
    fn a_stored_persona_without_an_at_sign_is_ignored() {
        assert_eq!(
            sender_of("agent@test.local", Some("writer"), None, false),
            "agent@test.local"
        );
        assert_eq!(
            sender_of("agent@test.local", Some(""), None, false),
            "agent@test.local"
        );
    }

    // ── the send ─────────────────────────────────────────────────────────────────────

    use std::cell::RefCell;
    use std::path::PathBuf;

    use aimail_host::signature_cache;

    /// A sender that answers from two queues (uploads and sends) and records what it was given.
    struct Script {
        uploads: RefCell<Vec<Reply>>,
        sends: RefCell<Vec<Reply>>,
        gets: RefCell<Vec<(String, Reply)>>,
        /// Test-only dynamic G8 response: (anchor id, exact anchor JSON, signer seed).
        anchor_attestation: RefCell<Option<(String, String, [u8; 32])>>,
        posts: RefCell<Vec<(String, String, Value)>>,
    }

    impl Script {
        fn new(uploads: Vec<Reply>, sends: Vec<Reply>) -> Self {
            Self {
                uploads: RefCell::new(uploads),
                sends: RefCell::new(sends),
                gets: RefCell::new(Vec::new()),
                anchor_attestation: RefCell::new(None),
                posts: RefCell::new(Vec::new()),
            }
        }

        fn with_get(&self, path: &str, reply: Reply) {
            self.gets.borrow_mut().push((path.to_string(), reply));
        }

        fn with_anchor_attestation(&self, anchor_id: &str, anchor_json: String, seed: [u8; 32]) {
            *self.anchor_attestation.borrow_mut() =
                Some((anchor_id.to_string(), anchor_json, seed));
        }

        fn next(queue: &RefCell<Vec<Reply>>) -> Reply {
            let mut queue = queue.borrow_mut();
            if queue.len() > 1 {
                queue.remove(0)
            } else {
                queue.first().cloned().expect("an answer")
            }
        }
    }

    impl Sender for Script {
        fn get(&self, path: &str) -> Reply {
            let mut gets = self.gets.borrow_mut();
            if let Some(position) = gets.iter().position(|(candidate, _)| candidate == path) {
                return gets.remove(position).1;
            }
            if let Some((anchor_id, anchor_json, seed)) = self.anchor_attestation.borrow().clone() {
                let prefix = format!(
                    "/api/v1/did/anchor/{}?nonce=",
                    encode_path_segment(&anchor_id)
                );
                if let Some(nonce) = path.strip_prefix(&prefix) {
                    let public = did_sdk::crypto::ed25519::public_key_from_seed(&seed);
                    let signer = did_sdk::crypto::encode_did_key(&public);
                    let input = format!("AnchorAttestation-v1\n{nonce}\n1700000000\n{anchor_json}");
                    let signature =
                        did_sdk::crypto::ed25519::sign_with_seed(&seed, input.as_bytes())
                            .iter()
                            .map(|byte| format!("{byte:02x}"))
                            .collect::<String>();
                    return Reply {
                        status: 200,
                        body: serde_json::json!({
                            "anchor_json": anchor_json,
                            "proof": {
                                "version": 1,
                                "nonce": nonce,
                                "attested_at": 1_700_000_000u64,
                                "signer": signer,
                                "signature": signature
                            }
                        }),
                    };
                }
            }
            Reply {
                status: 0,
                body: Value::Null,
            }
        }

        fn post(&self, path: &str, content_type: &str, body: &[u8]) -> Reply {
            let parsed = if content_type.starts_with("multipart/") {
                serde_json::json!({ "upload_bytes": body.len() })
            } else {
                serde_json::from_slice(body).unwrap_or(Value::Null)
            };
            self.posts
                .borrow_mut()
                .push((path.to_string(), content_type.to_string(), parsed));
            if path == UPLOAD_PATH {
                Self::next(&self.uploads)
            } else {
                Self::next(&self.sends)
            }
        }
    }

    struct Workspace {
        root: PathBuf,
        mail: PathBuf,
        binding: PathBuf,
        signing: SigningIdentity,
    }

    fn workspace(tag: &str) -> Workspace {
        let root = std::env::temp_dir().join(format!(
            "aimail-send-{tag}-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&root);
        let mail = root.join("mail");
        let binding = root.join("binding");
        std::fs::create_dir_all(&mail).expect("mail");
        std::fs::create_dir_all(&binding).expect("binding");
        let keystore = FileKeystore::new(&binding);
        let key = keystore.generate(KeyPurpose::MailSigning).expect("key");
        let did = keystore.key_did(&key).expect("did");
        let signer = AimailDid::for_address(&binding, &did, &key, Some("mail-signing".to_string()))
            .expect("signer");
        aimail_testkit::install_valid_email_binding_vc(&signer, "agent@test.local", "test-anchor")
            .expect("install valid EmailBindingVC fixture");
        let signing = SigningIdentity {
            did,
            vc: "chain:test".to_string(),
            signer,
        };
        Workspace {
            root,
            mail,
            binding,
            signing,
        }
    }

    /// The request every case starts from; each test overrides the field it is about.
    fn request<'a>(
        space: &'a Workspace,
        to: &'a Value,
        cc: &'a Value,
        attachments: &'a [String],
        sleep: &'a dyn Fn(u64),
    ) -> Send<'a> {
        Send {
            mail_dir: &space.mail,
            binding_dir: &space.binding,
            configured: true,
            base_email: "agent@test.local",
            domain: "test.local",
            persona: None,
            persona_approved: false,
            agent_header: "dsh/9.9.9",
            reply_to: None,
            to,
            cc,
            subject: "budget",
            body: "hello",
            attachments,
            roots: std::slice::from_ref(&space.root),
            cwd: &space.root,
            save_snapshots: true,
            now: "2026-12-03T10:00:00",
            sleep,
            signing: Some(&space.signing),
            now_unix: 1_765_144_656,
            security_level: "plain",
            attestation_trust_root: None,
        }
    }

    fn quiet(_seconds: u64) {}

    fn cleanup(space: &Workspace) {
        let _ = std::fs::remove_dir_all(&space.root);
    }

    #[test]
    fn the_minted_message_id_is_the_shape_both_sdks_minted() {
        let mid = new_message_id("test.local");
        assert!(
            mid.starts_with('<') && mid.ends_with("@test.local>"),
            "{mid}"
        );
        let hex = &mid[1..mid.len() - "@test.local>".len()];
        assert_eq!(hex.len(), 32);
        assert!(hex.chars().all(|c| c.is_ascii_hexdigit()));
        assert!(
            new_message_id("").ends_with("@aimail.local>"),
            "the empty domain falls back"
        );
        assert_ne!(new_message_id("test.local"), new_message_id("test.local"));
    }

    #[test]
    fn a_reply_sets_in_reply_to_and_appends_its_id_to_the_chain_once() {
        let chain = vec!["<root@x>".to_string(), "<a@x>".to_string()];
        assert_eq!(
            threading(Some("<a@x>"), "Re: budget", &chain),
            (
                Some("<a@x>".to_string()),
                Some("<root@x> <a@x>".to_string())
            ),
            "the id being answered is already in the chain: no duplicate"
        );
        assert_eq!(
            threading(Some("<b@x>"), "Re: budget", &chain),
            (
                Some("<b@x>".to_string()),
                Some("<root@x> <a@x> <b@x>".to_string())
            )
        );
        assert_eq!(threading(None, "new", &[]), (None, None));
        assert_eq!(threading(Some("  "), "new", &[]), (None, None));
    }

    #[test]
    fn a_forward_keeps_the_chain_but_starts_a_new_exchange() {
        let chain = vec!["<root@x>".to_string()];
        assert_eq!(
            threading(Some("<m@x>"), "FW: budget", &chain),
            (None, Some("<root@x> <m@x>".to_string()))
        );
        assert_eq!(
            threading(Some("<m@x>"), "  fw: budget", &chain).0,
            Some("<m@x>".to_string()),
            "the prefix is not trimmed: the shipped rule reads the subject as given"
        );
        assert_eq!(
            threading(Some("<m@x>"), "Fw: budget", &chain).0,
            None,
            "case does not matter"
        );
    }

    #[test]
    fn the_retry_ladder_is_one_two_four_eight_seconds() {
        let delays: Vec<u64> = (1..=5)
            .filter_map(|attempt| match verdict(503, &json!({}), attempt, 9) {
                Verdict::Retry(delay) => Some(delay),
                _ => None,
            })
            .collect();
        assert_eq!(delays, vec![1, 2, 4, 8, 8]);
    }

    #[test]
    fn a_four_xx_is_terminal_and_quotes_the_gateway() {
        assert_eq!(
            verdict(422, &json!({"error": "cc must be an array"}), 1, 5),
            Verdict::Terminal {
                status: 422,
                error: "cc must be an array".to_string()
            }
        );
        assert_eq!(
            verdict(403, &json!({"detail": "Sender mismatch"}), 1, 5),
            Verdict::Terminal {
                status: 403,
                error: "Sender mismatch".to_string()
            }
        );
        assert_eq!(
            verdict(400, &json!({}), 1, 5),
            Verdict::Terminal {
                status: 400,
                error: "HTTP 400".to_string()
            }
        );
    }

    #[test]
    fn a_five_xx_that_is_out_of_attempts_is_terminal() {
        assert_eq!(
            verdict(500, &json!({}), 5, 5),
            Verdict::Terminal {
                status: 500,
                error: "HTTP 500".to_string()
            }
        );
        assert_eq!(verdict(200, &json!({}), 1, 5), Verdict::Done);
        assert_eq!(verdict(202, &json!({}), 1, 5), Verdict::Done);
        assert_eq!(
            verdict(409, &json!({"error": "duplicate_send"}), 1, 5),
            Verdict::Duplicate
        );
        assert_eq!(
            verdict(409, &json!({"error": "conflict"}), 1, 5),
            Verdict::Terminal {
                status: 409,
                error: "conflict".to_string()
            }
        );
    }

    #[test]
    fn the_payload_carries_only_what_the_gateway_should_see() {
        let to = json!(["a@x", "b@x"]);
        let cc = json!("c@x, d@x");
        let ids = vec![UploadedAttachment {
            id: "att-1".to_string(),
            filename: "a.txt".to_string(),
            content_type: "text/plain".to_string(),
        }];
        let payload = Envelope {
            to: &to,
            cc: &cc,
            subject: "hi",
            body: "yo",
            sender: "agent@x",
            message_id: "<m@x>",
            in_reply_to: Some("<p@x>"),
            references: Some("<r@x> <p@x>"),
            attachments: &ids,
            agent_header: "dsh/9.9.9",
        }
        .to_payload();
        assert_eq!(payload["to"], json!("a@x,b@x"));
        assert_eq!(payload["markdown"], json!("yo"));
        assert_eq!(payload["subject"], json!("hi"));
        assert_eq!(payload["sender"], json!("agent@x"));
        assert_eq!(payload["cc"], json!(["c@x", "d@x"]));
        assert_eq!(
            payload["attachments"],
            json!([{
                "attachment_id": "att-1",
                "filename": "a.txt",
                "content_type": "text/plain",
            }])
        );
        assert_eq!(
            payload["headers"],
            json!({
                "Message-ID": "<m@x>",
                "In-Reply-To": "<p@x>",
                "References": "<r@x> <p@x>",
                "X-AIMail-Agent": "dsh/9.9.9",
            })
        );

        let bare = Envelope {
            to: &json!("a@x"),
            cc: &json!(null),
            subject: "",
            body: "",
            sender: "",
            message_id: "<m@x>",
            in_reply_to: None,
            references: None,
            attachments: &[],
            agent_header: "",
        }
        .to_payload();
        assert_eq!(bare["headers"], json!({"Message-ID": "<m@x>"}));
        assert!(bare.get("cc").is_none());
        assert!(bare.get("subject").is_none());
        assert!(bare.get("sender").is_none());
        assert!(bare.get("attachments").is_none());
    }

    // ── attachments: one resolution rule ────────────────────────────────────────────

    #[test]
    fn an_absolute_path_is_taken_as_given_and_a_missing_one_is_named() {
        let space = workspace("abs");
        let present = space.root.join("report.txt");
        std::fs::write(&present, b"hello").expect("write");
        let (resolved, errors) = resolve_attachments(
            &[
                present.to_string_lossy().to_string(),
                "/nope/missing.txt".to_string(),
            ],
            &space.root,
            std::slice::from_ref(&space.root),
            &SearchLimits::default(),
        );
        assert_eq!(
            resolved,
            vec![std::fs::canonicalize(&present)
                .expect("canonical")
                .to_string_lossy()
                .to_string()]
        );
        assert_eq!(
            errors,
            vec!["Attachment not found: /nope/missing.txt".to_string()]
        );
        cleanup(&space);
    }

    #[test]
    fn a_relative_path_resolves_against_the_working_directory() {
        let space = workspace("rel");
        std::fs::create_dir_all(space.root.join("docs")).expect("dir");
        std::fs::write(space.root.join("docs/q3.txt"), b"x").expect("write");
        let (resolved, errors) = resolve_attachments(
            &["docs/q3.txt".to_string()],
            &space.root,
            std::slice::from_ref(&space.root),
            &SearchLimits::default(),
        );
        assert!(errors.is_empty());
        assert_eq!(resolved.len(), 1);
        assert!(resolved[0].ends_with("docs/q3.txt"), "{}", resolved[0]);
        cleanup(&space);
    }

    #[test]
    fn an_absolute_path_outside_the_workspace_root_is_refused() {
        let space = workspace("outside-root");
        let outside = std::env::temp_dir().join(format!(
            "aimail-outside-{}-{}.txt",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .expect("time")
                .as_nanos()
        ));
        std::fs::write(&outside, b"secret").expect("write outside");
        let (resolved, errors) = resolve_attachments(
            &[outside.to_string_lossy().to_string()],
            &space.root,
            std::slice::from_ref(&space.root),
            &SearchLimits::default(),
        );
        assert!(resolved.is_empty());
        assert!(
            errors[0].contains("outside the allowed workspace"),
            "{}",
            errors[0]
        );
        std::fs::remove_file(&outside).ok();
        cleanup(&space);
    }

    #[cfg(unix)]
    #[test]
    fn a_symlink_inside_the_workspace_is_not_an_attachment() {
        use std::os::unix::fs::symlink;

        let space = workspace("symlink");
        let target = space.root.join("real.txt");
        std::fs::write(&target, b"real").expect("write target");
        let link = space.root.join("reported.txt");
        symlink(&target, &link).expect("symlink");
        let (resolved, errors) = resolve_attachments(
            &["reported.txt".to_string()],
            &space.root,
            std::slice::from_ref(&space.root),
            &SearchLimits::default(),
        );
        assert!(resolved.is_empty());
        assert!(
            errors[0].contains("outside the allowed workspace or is not a regular file"),
            "{}",
            errors[0]
        );
        cleanup(&space);
    }

    #[test]
    fn a_bare_filename_says_not_found_the_one_way_and_never_guesses() {
        let space = workspace("bare");
        let (resolved, errors) = resolve_attachments(
            &["nowhere.txt".to_string()],
            &space.root,
            std::slice::from_ref(&space.root),
            &SearchLimits::default(),
        );
        assert!(resolved.is_empty());
        assert_eq!(
            errors,
            vec![
                "Attachment 'nowhere.txt' not found in workspace. Provide an absolute or CWD-relative path."
                    .to_string()
            ]
        );
        cleanup(&space);
    }

    #[test]
    fn two_matches_are_ambiguous_and_the_answer_names_the_candidates() {
        let space = workspace("amb");
        for dir in ["a", "b"] {
            std::fs::create_dir_all(space.root.join(dir)).expect("dir");
            std::fs::write(space.root.join(dir).join("q3.txt"), b"x").expect("write");
        }
        let (resolved, errors) = resolve_attachments(
            &["q3.txt".to_string()],
            &space.root,
            std::slice::from_ref(&space.root),
            &SearchLimits::default(),
        );
        assert!(resolved.is_empty());
        assert!(
            errors[0].starts_with("Ambiguous attachment 'q3.txt' — found 2 files:"),
            "{}",
            errors[0]
        );
        assert!(errors[0].ends_with("Use a more specific path."));
        assert_eq!(
            errors[0].matches("q3.txt").count(),
            3,
            "header plus two candidates"
        );
        cleanup(&space);
    }

    #[test]
    fn one_match_in_a_skipped_or_too_deep_directory_is_not_found() {
        let space = workspace("skip");
        std::fs::create_dir_all(space.root.join("node_modules")).expect("dir");
        std::fs::write(space.root.join("node_modules/q3.txt"), b"x").expect("write");
        let mut deep = space.root.clone();
        for level in 0..7 {
            deep = deep.join(format!("d{level}"));
        }
        std::fs::create_dir_all(&deep).expect("dir");
        std::fs::write(deep.join("deep.txt"), b"x").expect("write");
        let (resolved, errors) = resolve_attachments(
            &["q3.txt".to_string(), "deep.txt".to_string()],
            &space.root,
            std::slice::from_ref(&space.root),
            &SearchLimits::default(),
        );
        assert!(resolved.is_empty());
        assert_eq!(errors.len(), 2);
        cleanup(&space);
    }

    #[test]
    fn the_upload_body_is_the_multipart_both_sdks_built() {
        let body = upload_body("report.txt", b"data");
        let text = String::from_utf8_lossy(&body).to_string();
        assert!(text.starts_with(&format!("--{UPLOAD_BOUNDARY}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"report.txt\"")));
        assert!(text.contains("Content-Type: application/octet-stream\r\n\r\ndata"));
        assert!(text.ends_with(&format!("\r\n--{UPLOAD_BOUNDARY}--\r\n")));
        assert_eq!(
            uploaded_id(&json!({"attachment_id": "a1"})),
            Some("a1".to_string())
        );
        assert_eq!(uploaded_id(&json!({"id": "a2"})), Some("a2".to_string()));
        assert_eq!(uploaded_id(&json!({})), None);
    }

    #[test]
    fn only_textual_attachments_are_inlined_and_the_fence_cannot_be_broken() {
        let space = workspace("md");
        let plain = space.root.join("notes.txt");
        std::fs::write(&plain, b"line one\nline two\n").expect("write");
        let binary = space.root.join("image.png");
        std::fs::write(&binary, b"\x89PNG").expect("write");
        let hostile = space.root.join("code.py");
        std::fs::write(&hostile, b"print('x')\n```\nmore\n").expect("write");
        let inline = attachments_md(&[
            plain.to_string_lossy().to_string(),
            binary.to_string_lossy().to_string(),
            hostile.to_string_lossy().to_string(),
        ]);
        assert_eq!(inline.len(), 2, "the png is not text");
        assert_eq!(inline[0]["name"], json!("notes.txt"));
        assert_eq!(inline[0]["text"], json!("```txt\nline one\nline two\n```"));
        assert_eq!(
            inline[1]["text"],
            json!("````py\nprint('x')\n```\nmore\n````")
        );
        cleanup(&space);
    }

    #[test]
    fn the_snapshot_month_comes_from_the_injected_clock() {
        assert_eq!(month_of("2026-12-03T10:00:00"), "202612");
        assert_eq!(month_of(""), "000000");
        assert_eq!(month_of("garbage"), "000000");
    }

    // ── one send, end to end ───────────────────────────────────────────────────────

    #[test]
    fn a_send_uploads_the_attachments_then_records_the_thread() {
        let space = workspace("flow");
        let attachment = space.root.join("report.txt");
        std::fs::write(&attachment, b"quarterly numbers").expect("write");
        let script = Script::new(
            vec![Reply {
                status: 201,
                body: json!({"attachment_id": "att-1"}),
            }],
            vec![Reply {
                status: 200,
                body: json!({"email_id": "e-1"}),
            }],
        );
        let to = json!(["a@x", "b@x"]);
        let cc = json!(null);
        let paths = vec![attachment.to_string_lossy().to_string()];
        let out = send(&script, &request(&space, &to, &cc, &paths, &quiet));

        assert_eq!(out["success"], json!(true));
        assert_eq!(out["email_id"], json!("e-1"));
        assert_eq!(out["thread_bootstrapped"], json!(true));
        let mid = out["message_id"].as_str().expect("id").to_string();
        assert!(String::from(out["log_line"].as_str().unwrap_or("")).contains(&mid));

        let posts = script.posts.borrow();
        assert_eq!(posts[0].0, UPLOAD_PATH);
        assert!(posts[0].1.starts_with("multipart/form-data; boundary="));
        let sent = posts.last().expect("send").2.clone();
        assert_eq!(
            sent["attachments"],
            json!([{
                "attachment_id": "att-1",
                "filename": "report.txt",
                "content_type": "application/octet-stream",
            }])
        );
        assert_eq!(sent["to"], json!("a@x,b@x"));
        drop(posts);

        // meta before the request, alias in the BINDING directory, summary in the mail directory
        let meta = aimail_store::meta::read(&space.mail, &mid).expect("meta");
        assert_eq!(meta["direction"], json!("outbound"));
        let alias = aimail_store::Store::at(space.binding.clone()).lookup_alias(&mid);
        assert_eq!(alias, aimail_store::alias::normalize(&mid));
        assert!(
            !space.mail.join("outbound-aliases.json").exists(),
            "not inside mail/"
        );
        assert_eq!(
            crate::summary::read(&space.mail, &mid)["summary"],
            json!("Subject: budget\nStatus: awaiting response")
        );

        // snapshot + index under the mail leaf
        let month = month_of("2026-12-03T10:00:00");
        let snapshot = space.mail.join(&month);
        assert!(snapshot.is_dir());
        let files: Vec<String> = std::fs::read_dir(&snapshot)
            .expect("read")
            .filter_map(Result::ok)
            .map(|entry| entry.file_name().to_string_lossy().to_string())
            .collect();
        assert!(
            files.iter().any(|name| name.starts_with("out-")),
            "{files:?}"
        );
        let found = aimail_store::search::search_json(
            &space.mail,
            &json!({"query": "quarterly", "scope": "all"}).to_string(),
        );
        let found: Value = serde_json::from_str(&found).expect("json");
        assert_eq!(found["count"], json!(1), "{found}");
        cleanup(&space);
    }

    #[test]
    fn the_three_profile_refusals_are_the_crates_wording() {
        let space = workspace("refusals");
        let script = Script::new(
            vec![Reply {
                status: 201,
                body: json!({}),
            }],
            vec![Reply {
                status: 200,
                body: json!({}),
            }],
        );
        let to = json!("a@x");
        let cc = json!(null);
        for (configured, email, expected) in [
            (
                false,
                "agent@test.local",
                "aimail not configured for this profile",
            ),
            (
                true,
                "",
                "aimail email not configured for this profile — cannot send",
            ),
        ] {
            let mut req = request(&space, &to, &cc, &[], &quiet);
            req.configured = configured;
            req.base_email = email;
            let out = send(&script, &req);
            assert_eq!(out["success"], json!(false));
            assert_eq!(out["error"], json!(expected));
        }
        assert!(
            script.posts.borrow().is_empty(),
            "a refusal never touches the network"
        );
        cleanup(&space);
    }

    #[test]
    fn a_missing_attachment_stops_before_any_request() {
        let space = workspace("missing");
        let script = Script::new(
            vec![Reply {
                status: 201,
                body: json!({}),
            }],
            vec![Reply {
                status: 200,
                body: json!({}),
            }],
        );
        let to = json!("a@x");
        let cc = json!(null);
        let paths = vec!["/nope/missing.txt".to_string()];
        let out = send(&script, &request(&space, &to, &cc, &paths, &quiet));
        assert_eq!(out["success"], json!(false));
        assert_eq!(out["error"], json!("Attachment resolution failed"));
        assert!(script.posts.borrow().is_empty());
        cleanup(&space);
    }

    #[test]
    fn an_upload_that_fails_while_another_succeeds_is_reported_and_the_mail_goes() {
        let space = workspace("uploadfail");
        for name in ["good.txt", "bad.txt"] {
            std::fs::write(space.root.join(name), b"x").expect("write");
        }
        let script = Script::new(
            vec![
                Reply {
                    status: 201,
                    body: json!({"attachment_id": "att-1"}),
                },
                Reply {
                    status: 500,
                    body: json!({"error": "boom"}),
                },
            ],
            vec![Reply {
                status: 200,
                body: json!({}),
            }],
        );
        let to = json!("a@x");
        let cc = json!(null);
        let paths = vec![
            space.root.join("good.txt").to_string_lossy().to_string(),
            space.root.join("bad.txt").to_string_lossy().to_string(),
        ];
        let out = send(&script, &request(&space, &to, &cc, &paths, &quiet));
        assert_eq!(out["success"], json!(true));
        assert_eq!(
            out["attachment_errors"],
            json!(["Upload failed for bad.txt: boom"])
        );
        let sent = script.posts.borrow().last().expect("send").2.clone();
        assert_eq!(
            sent["attachments"],
            json!([{
                "attachment_id": "att-1",
                "filename": "good.txt",
                "content_type": "application/octet-stream",
            }]),
            "the one that worked"
        );
        cleanup(&space);
    }

    #[test]
    fn all_uploads_failing_stops_before_the_mail() {
        let space = workspace("uploadall");
        std::fs::write(space.root.join("bad.txt"), b"x").expect("write");
        let script = Script::new(
            vec![Reply {
                status: 500,
                body: json!({"error": "boom"}),
            }],
            vec![Reply {
                status: 200,
                body: json!({}),
            }],
        );
        let to = json!("a@x");
        let cc = json!(null);
        let paths = vec![space.root.join("bad.txt").to_string_lossy().to_string()];
        let out = send(&script, &request(&space, &to, &cc, &paths, &quiet));
        assert_eq!(out["success"], json!(false));
        assert_eq!(out["error"], json!("All attachments failed"));
        let send_posts = script
            .posts
            .borrow()
            .iter()
            .filter(|post| post.0 == SEND_PATH)
            .count();
        assert_eq!(send_posts, 0);
        cleanup(&space);
    }

    #[test]
    fn a_terminal_failure_tells_the_model_to_stop_and_leaves_no_alias() {
        let space = workspace("terminal");
        let script = Script::new(
            vec![Reply {
                status: 201,
                body: json!({}),
            }],
            vec![Reply {
                status: 422,
                body: json!({"error": "cc must be an array"}),
            }],
        );
        let to = json!("a@x");
        let cc = json!(null);
        let out = send(&script, &request(&space, &to, &cc, &[], &quiet));
        assert_eq!(out["success"], json!(false));
        assert_eq!(
            out["error"],
            json!("Send failed (terminal, HTTP 422): cc must be an array")
        );
        assert_eq!(out["instruction"], json!(GUARDRAIL));
        assert_eq!(script.posts.borrow().len(), 1, "a 422 is not retried");
        let mid = out["message_id"].as_str().expect("id");
        let aliases = aimail_store::Store::at(space.binding.clone()).load_aliases();
        assert_eq!(
            aliases.aliases.get(&aimail_store::alias::normalize(mid)),
            None
        );
        assert!(
            !space.mail.join(month_of("2026-12-03T10:00:00")).exists(),
            "no snapshot"
        );
        cleanup(&space);
    }

    #[test]
    fn a_duplicate_is_reported_as_already_out() {
        let space = workspace("dup");
        let script = Script::new(
            vec![Reply {
                status: 201,
                body: json!({}),
            }],
            vec![Reply {
                status: 409,
                body: json!({"error": "duplicate_send"}),
            }],
        );
        let to = json!("a@x");
        let cc = json!(null);
        let out = send(&script, &request(&space, &to, &cc, &[], &quiet));
        assert_eq!(out["success"], json!(true));
        assert_eq!(out["duplicate"], json!(true));
        assert_eq!(
            out["log_line"],
            json!(""),
            "nothing to log: it was already out"
        );
        cleanup(&space);
    }

    #[test]
    fn a_reply_reads_its_thread_persona_and_answers_from_it() {
        let space = workspace("reply");
        let parent = "<p@test.local>";
        let meta = aimail_store::meta::local_meta_payload(
            parent,
            &json!(["<root@test.local>"]),
            "agent.writer@test.local",
            "inbound",
            "2026-12-01T09:00:00",
        );
        aimail_store::meta::write(&space.mail, &meta).expect("meta");
        let script = Script::new(
            vec![Reply {
                status: 201,
                body: json!({}),
            }],
            vec![Reply {
                status: 200,
                body: json!({}),
            }],
        );
        let to = json!("peer@x");
        let cc = json!(null);
        let mut req = request(&space, &to, &cc, &[], &quiet);
        req.reply_to = Some(parent);
        req.persona = Some("seller");
        req.persona_approved = true;
        req.subject = "Re: hello";
        let out = send(&script, &req);
        assert_eq!(out["sender"], json!("agent.writer@test.local"));
        assert_eq!(
            out["thread_bootstrapped"],
            json!(false),
            "a reply joins an existing thread"
        );
        let sent = script.posts.borrow().last().expect("send").2.clone();
        assert_eq!(sent["headers"]["In-Reply-To"], json!(parent));
        assert_eq!(
            sent["headers"]["References"],
            json!("<root@test.local> <p@test.local>")
        );
        cleanup(&space);
    }

    #[test]
    fn a_signed_mail_carries_the_header_body_signed_and_the_agent_tail() {
        let space = workspace("signed");
        let script = Script::new(
            vec![],
            vec![Reply {
                status: 200,
                body: json!({}),
            }],
        );
        let to = json!("a@x");
        let cc = json!("b@y");
        let mut req = request(&space, &to, &cc, &[], &quiet);
        req.base_email = "signer@test.local";
        signature_cache::store("signer@test.local", Some("-- A".into()));
        let out = send(&script, &req);
        assert_eq!(out["success"], json!(true), "{out}");

        let post = script
            .posts
            .borrow()
            .iter()
            .find(|post| post.0 == SEND_PATH)
            .cloned()
            .expect("the send post");
        let payload = &post.2;
        let markdown = payload["markdown"].as_str().expect("markdown");
        assert_eq!(markdown, "hello\n\n-- \n-- A");
        assert_eq!(payload["body_signed"], json!(markdown));
        let header = payload["headers"]["DID-Signature"]
            .as_str()
            .expect("DID-Signature header");
        let parsed = aimail_protocol::mail::parse_header(header).expect("parse header");
        let projection = aimail_protocol::mail::ContentProjection {
            subject: "budget",
            body: markdown,
            attachments: &[],
        };
        assert_eq!(
            parsed.bh,
            aimail_protocol::mail::content_v1_hash(&projection).unwrap(),
            "N6: the header echoes the projection hash"
        );
        assert_eq!(
            parsed.rh,
            aimail_protocol::recipient_hash(["a@x", "b@y"], std::iter::empty()),
            "rh covers To ∪ Cc"
        );
        let api_status: Value = serde_json::from_slice(
            &std::fs::read(space.binding.join("did").join("api_access.json")).unwrap(),
        )
        .unwrap();
        assert!(api_status["send"].as_u64().is_some());
        signature_cache::invalidate("signer@test.local");
        cleanup(&space);
    }

    #[test]
    fn sealed_store_mode_keeps_only_the_envelope() {
        let space = workspace("sealed-store");
        let to = json!("bob@test.local");
        let cc = json!(null);
        let req = request(&space, &to, &cc, &[], &quiet);
        std::env::set_var("AIMAIL_STORE", "sealed");
        outbound_snapshot(
            &req,
            Snapshot {
                message_id: "<store@test.local>",
                from: "agent@test.local",
                resolved: &[],
                uploaded: &[],
                sealed: true,
                sealed_body: "{\"v\":1,\"level\":\"restricted\"}",
                sealed_bundles: &[],
                in_reply_to: "",
                references: "",
            },
        );
        std::env::remove_var("AIMAIL_STORE");
        let path = space.mail.join("202612").join(format!(
            "out-{}.json",
            aimail_store::snapshot::safe_mid("<store@test.local>")
        ));
        let document: Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
        assert_eq!(document["store_mode"], "sealed");
        assert_eq!(document["body"], "{\"v\":1,\"level\":\"restricted\"}");
        assert!(document.get("attachments_md").is_none());
        cleanup(&space);
    }

    #[test]
    fn a_sealed_send_without_a_local_key_fails_without_sending() {
        let space = workspace("sealed-no-key");
        let script = Script::new(
            vec![],
            vec![Reply {
                status: 200,
                body: json!({}),
            }],
        );
        let to = json!("agent@test.local");
        let cc = json!(null);
        let mut req = request(&space, &to, &cc, &[], &quiet);
        req.security_level = "restricted";
        let out = send(&script, &req);
        assert_eq!(out["success"], json!(false));
        assert_eq!(out["code"], json!(aimail_contract::codes::KEM_NO_KEY));
        assert!(script.posts.borrow().is_empty());
        cleanup(&space);
    }

    #[test]
    fn an_unknown_security_level_is_refused() {
        let space = workspace("sealed-bad-level");
        let script = Script::new(
            vec![],
            vec![Reply {
                status: 200,
                body: json!({}),
            }],
        );
        let to = json!("a@x");
        let cc = json!(null);
        let mut req = request(&space, &to, &cc, &[], &quiet);
        req.security_level = "restricted-ish";
        let out = send(&script, &req);
        assert_eq!(out["success"], json!(false));
        assert!(out["error"].as_str().unwrap().contains("security_level"));
        assert!(script.posts.borrow().is_empty());
        cleanup(&space);
    }

    #[test]
    fn a_restricted_send_puts_a_signed_sealed_envelope_on_the_wire() {
        use aimail_types::Binding;

        let space = workspace("sealed-send");
        let keystore = FileKeystore::new(&space.binding);
        let encryption_key = keystore.generate(KeyPurpose::KeyEncryption).unwrap();
        let public = keystore.public(&encryption_key).unwrap();
        let binding = Binding {
            email: "agent@test.local".into(),
            gateway_url: "http://gw.test".into(),
            domain: "test.local".into(),
            system_id: "sys1".into(),
            host_did: "z6MkgBP4vw43KWg2aFubmxLMWojscZguXcyXXPxcD4f8FXv1".to_string(),
            agent_id: String::new(),
            expires_at: None,
            manager_address: None,
            paused: None,
            workspace_id: None,
            workspace_path: None,
            binding_source: None,
            activated_at: None,
            system_name: None,
            did_mail: Some(space.signing.did.clone()),
            did_api: None,
            did_mail_primary: None,
            key_encryption_ref: Some("anchor-self".into()),
            did_binding_id: None,
            host_id: None,
            workspace_binding: None,
            mapping_version: None,
            extra: aimail_types::JsonMap::new(),
        };
        Store::at(&space.binding).write_binding(&binding).unwrap();
        let script = Script::new(
            vec![],
            vec![Reply {
                status: 200,
                body: json!({}),
            }],
        );
        let to = json!("agent@test.local");
        let cc = json!(null);
        let mut req = request(&space, &to, &cc, &[], &quiet);
        req.security_level = "restricted";
        let out = send(&script, &req);
        assert_eq!(out["success"], json!(true), "{out}");
        assert_eq!(public.algorithm, "x25519");
        let posts = script.posts.borrow();
        assert_eq!(posts.len(), 1, "no plaintext upload may happen");
        assert_eq!(posts[0].0, SEND_PATH);
        let payload = &posts[0].2;
        assert!(payload.get("body_signed").is_none());
        let header = payload["headers"]["DID-Signature"].as_str().unwrap();
        assert!(header.contains("enc=\"sealed-v1\""), "{header}");
        let envelope = aimail_protocol::sealed::SealedEnvelope::parse(
            payload["markdown"].as_str().unwrap().as_bytes(),
        )
        .unwrap();
        assert_eq!(envelope.level, aimail_types::SecurityLevel::Restricted);
        assert!(envelope
            .slots
            .iter()
            .any(|slot| slot.to == "agent@test.local"));
        cleanup(&space);
    }

    #[test]
    fn a_sealed_send_uses_remote_recipient_key_and_opens_for_that_recipient() {
        use aimail_host::Keystore as _;
        use aimail_types::Binding;

        let space = workspace("sealed-remote");
        let keystore = FileKeystore::new(&space.binding);
        let encryption_key = keystore.generate(KeyPurpose::KeyEncryption).unwrap();
        let _local_public = keystore.public(&encryption_key).unwrap();
        let binding = Binding {
            email: "agent@test.local".into(),
            gateway_url: "http://gw.test".into(),
            domain: "test.local".into(),
            system_id: "sys1".into(),
            host_did: "z6MkgBP4vw43KWg2aFubmxLMWojscZguXcyXXPxcD4f8FXv1".to_string(),
            agent_id: String::new(),
            expires_at: None,
            manager_address: None,
            paused: None,
            workspace_id: None,
            workspace_path: None,
            binding_source: None,
            activated_at: None,
            system_name: None,
            did_mail: Some(space.signing.did.clone()),
            did_api: None,
            did_mail_primary: None,
            key_encryption_ref: Some("anchor-self".into()),
            did_binding_id: None,
            host_id: None,
            workspace_binding: None,
            mapping_version: None,
            extra: aimail_types::JsonMap::new(),
        };
        Store::at(&space.binding).write_binding(&binding).unwrap();

        let bob_seed = [0x2bu8; 32];
        let bob_public = aimail_protocol::sealed::x25519_public_from_seed(&bob_seed);
        let bob_secret = aimail_protocol::sealed::x25519_secret_from_seed(&bob_seed);
        let enc = aimail_protocol::mail::base64url_encode(&bob_public);
        let preimage = aimail_protocol::anchor::key_encryption_preimage(
            "did:key:z6MkBob",
            "bob@test.local",
            "did:web:gw.test",
            &enc,
        )
        .unwrap();
        let hash = aimail_protocol::anchor::payload_hash(&preimage);
        let mut key_list = json!({
            "keys": [{
                "anchor_id": "anchor-bob",
                "anchor_type": {"kind": "KeyEncryption"},
                "submitter_id": 1,
                "delegated_by_did": null,
                "issuer_did": "did:web:gw.test",
                "payload_hash": hash,
                "revoked": false,
                "valid_until": 0,
                "created_at": 1,
                "subject": {"kind": "Email", "value": "bob@test.local"},
                "public_payload": {"did": "did:key:z6MkBob", "enc_pub_b64": enc},
                "service_id": "service:test"
            }]
        });
        aimail_testkit::attach_anchor_host_evidence(
            &mut key_list["keys"][0],
            did_sdk::KEY_ENCRYPTION_PROFILE,
        )
        .expect("attach KeyEncryption host evidence");
        let anchor_json = key_list["keys"][0].to_string();
        let proof_seed = [0x5au8; 32];
        let trust_root = did_sdk::crypto::encode_did_key(
            &did_sdk::crypto::ed25519::public_key_from_seed(&proof_seed),
        );
        let anchor_json_for_script = anchor_json.clone();
        let script = Script::new(
            vec![],
            vec![Reply {
                status: 200,
                body: json!({}),
            }],
        );
        script.with_get(
            "/api/v1/did/keys/bob%40test.local?purpose=key-encryption",
            Reply {
                status: 200,
                body: key_list,
            },
        );
        script.with_anchor_attestation("anchor-bob", anchor_json_for_script, proof_seed);
        let to = json!("bob@test.local");
        let cc = json!(null);
        let mut req = request(&space, &to, &cc, &[], &quiet);
        req.security_level = "restricted";
        req.attestation_trust_root = Some(&trust_root);
        let out = send(&script, &req);
        assert_eq!(out["success"], json!(true), "{out}");
        let posts = script.posts.borrow();
        assert_eq!(posts.len(), 1);
        let payload = &posts[0].2;
        let envelope_text = payload["markdown"].as_str().unwrap();
        let header = payload["headers"]["DID-Signature"].as_str().unwrap();
        let opened = aimail_protocol::sealed::open_sealed_message(
            &aimail_protocol::sealed::OpenSealedRequest {
                subject: "budget",
                envelope_bytes: envelope_text.as_bytes(),
                bundles: &[],
                recipient: "bob@test.local",
                recipient_secret: &bob_secret,
                recipient_kid: "anchor-bob",
                outer_signature: header,
                from: "agent@test.local",
                rh: &aimail_protocol::recipient_hash(["bob@test.local"], std::iter::empty()),
            },
        )
        .unwrap();
        assert_eq!(opened.body, "hello");
        cleanup(&space);
    }

    #[test]
    fn a_remote_sealed_key_without_a_pinned_attestation_is_refused() {
        let script = Script::new(vec![], vec![]);
        let error = sealed_recipient(&script, "bob@test.local", None).unwrap_err();
        assert!(
            error.contains("attestation trust root is not pinned"),
            "{error}"
        );
    }

    #[test]
    fn lookup_paths_percent_encode_path_and_query_components() {
        assert_eq!(
            keys_lookup_path("bob@test.local"),
            "/api/v1/did/keys/bob%40test.local?purpose=key-encryption"
        );
        assert_eq!(
            keys_lookup_path("bob@test.local/../alice?x=1#frag"),
            "/api/v1/did/keys/bob%40test.local%2F..%2Falice%3Fx%3D1%23frag?purpose=key-encryption"
        );
        assert_eq!(
            keys_lookup_path("bob%40test.local"),
            "/api/v1/did/keys/bob%2540test.local?purpose=key-encryption"
        );
        assert_eq!(
            anchor_lookup_path("anchor-1", "nonce-_AbC123"),
            "/api/v1/did/anchor/anchor-1?nonce=nonce-_AbC123"
        );
        assert_eq!(
            anchor_lookup_path("anchor:test", "nonce-_AbC123"),
            "/api/v1/did/anchor/anchor%3Atest?nonce=nonce-_AbC123"
        );
        assert_eq!(
            anchor_lookup_path("anchor/../keys/x?x=1#frag\r\n", "n/once?x=1#y"),
            "/api/v1/did/anchor/anchor%2F..%2Fkeys%2Fx%3Fx%3D1%23frag%0D%0A?nonce=n%2Fonce%3Fx%3D1%23y"
        );
    }

    #[test]
    fn a_hostile_recipient_address_cannot_restructure_the_key_lookup() {
        let script = Script::new(vec![], vec![]);
        let hostile = "bob@test.local/../alice?purpose=anything#frag";
        script.with_get(
            "/api/v1/did/keys/bob%40test.local%2F..%2Falice%3Fpurpose%3Danything%23frag?purpose=key-encryption",
            Reply {
                status: 400,
                body: json!({}),
            },
        );
        let error = sealed_recipient(&script, hostile, Some("did:key:z6MkRoot")).unwrap_err();
        assert!(error.contains("status 400"), "{error}");
        assert!(
            script.gets.borrow().is_empty(),
            "the request used the encoded lookup path"
        );
    }

    #[test]
    fn a_sealed_recipient_anchor_lookup_encodes_the_anchor_id() {
        let bob_seed = [0x2bu8; 32];
        let bob_public = aimail_protocol::sealed::x25519_public_from_seed(&bob_seed);
        let enc = aimail_protocol::mail::base64url_encode(&bob_public);
        let anchor_id = "anchor:bob";
        let preimage = aimail_protocol::anchor::key_encryption_preimage(
            "did:key:z6MkBob",
            "bob@test.local",
            "did:web:gw.test",
            &enc,
        )
        .unwrap();
        let hash = aimail_protocol::anchor::payload_hash(&preimage);
        let mut key_list = json!({
            "keys": [{
                "anchor_id": anchor_id,
                "anchor_type": {"kind": "KeyEncryption"},
                "submitter_id": 1,
                "delegated_by_did": null,
                "issuer_did": "did:web:gw.test",
                "payload_hash": hash,
                "revoked": false,
                "valid_until": 0,
                "created_at": 1,
                "subject": {"kind": "Email", "value": "bob@test.local"},
                "public_payload": {"did": "did:key:z6MkBob", "enc_pub_b64": enc},
                "service_id": "service:test"
            }]
        });
        aimail_testkit::attach_anchor_host_evidence(
            &mut key_list["keys"][0],
            did_sdk::KEY_ENCRYPTION_PROFILE,
        )
        .expect("attach KeyEncryption host evidence");
        let anchor_json = key_list["keys"][0].to_string();
        let proof_seed = [0x5au8; 32];
        let trust_root = did_sdk::crypto::encode_did_key(
            &did_sdk::crypto::ed25519::public_key_from_seed(&proof_seed),
        );
        let script = Script::new(vec![], vec![]);
        script.with_get(
            "/api/v1/did/keys/bob%40test.local?purpose=key-encryption",
            Reply {
                status: 200,
                body: key_list,
            },
        );
        script.with_anchor_attestation(anchor_id, anchor_json, proof_seed);
        let recipient = sealed_recipient(&script, "bob@test.local", Some(&trust_root)).unwrap();
        assert_eq!(recipient.kid, anchor_id);
        assert!(
            script.gets.borrow().is_empty(),
            "the fake only answered the encoded anchor path"
        );
    }

    #[test]
    fn a_send_without_a_local_identity_is_refused_not_sent_unsigned() {
        let space = workspace("no-identity");
        let script = Script::new(
            vec![],
            vec![Reply {
                status: 200,
                body: json!({}),
            }],
        );
        let to = json!("a@x");
        let cc = json!(null);
        let mut req = request(&space, &to, &cc, &[], &quiet);
        req.signing = None;
        let out = send(&script, &req);
        assert_eq!(out["success"], json!(false));
        assert_eq!(out["code"], json!(aimail_contract::codes::DID_UNAVAILABLE));
        assert!(script.posts.borrow().is_empty(), "nothing was sent");
        cleanup(&space);
    }

    #[test]
    fn resolve_signing_reads_did_anchor_and_key_from_the_address_leaf() {
        let space = workspace("resolve");
        assert!(
            resolve_signing(&space.binding).unwrap().is_none(),
            "no binding"
        );

        let keystore = FileKeystore::new(&space.binding);
        let key = keystore.generate(KeyPurpose::MailSigning).unwrap();
        let did = keystore.key_did(&key).unwrap();
        let mut binding: aimail_types::Binding = serde_json::from_value(json!({
            "email": "agent@test.local",
            "gateway_url": "https://gw.test",
            "domain": "test.local",
            "system_id": "sys",
            "host_did": "z6Mkib6FoZ6kVqneVetYQQ3tzmQM3Q7YuAsyp319hrRNeKSh"
        }))
        .unwrap();
        binding.did_mail = Some(did.clone());
        binding
            .extra
            .insert("did_anchor_id".to_string(), json!("anchor-1"));
        Store::at(&space.binding).write_binding(&binding).unwrap();

        let resolved = resolve_signing(&space.binding).unwrap().expect("identity");
        assert_eq!(resolved.did, did);
        assert_eq!(resolved.vc, "chain:anchor-1@https://gw.test");
        cleanup(&space);
    }
}
