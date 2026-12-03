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
    /// POST one JSON body to `path` and answer with the parsed reply.
    fn post(&self, path: &str, body: &[u8]) -> Reply;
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
    /// Attachment ids, already uploaded.
    pub attachments: &'a [String],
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
                .map(|id| serde_json::json!({ "id": id }))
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

/// Everything one send needs from its caller.
pub struct Send<'a> {
    /// The mailbox leaf (`<home>/systems/<sid>/<address>`): meta, aliases and threads live there.
    pub address_dir: &'a std::path::Path,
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
    /// Attachment ids, already uploaded by the caller.
    pub attachments: &'a [String],
    /// The host's clock, ISO-8601 (meta and summary documents carry it).
    pub now: &'a str,
    /// How long to wait before the next attempt, so a test does not.
    pub sleep: &'a dyn Fn(u64),
}

/// Send one mail and report what happened, in the shape the tool has always returned.
///
/// Order is the shipped one and it matters: resolve the thread from the local meta, mint the id,
/// write the meta **before** the request (a crash after sending still leaves a reply chain), then
/// attempt with backoff, then record the alias and bootstrap the thread summary only on success.
#[must_use]
pub fn send(sender: &dyn Sender, req: &Send) -> Value {
    let meta = req
        .reply_to
        .and_then(|mid| aimail_store::meta::read(req.address_dir, mid));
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
    let (in_reply_to, references) = threading(req.reply_to, req.subject, &stored_references);
    let message_id = new_message_id(req.domain);
    let payload = Envelope {
        to: req.to,
        cc: req.cc,
        subject: req.subject,
        body: req.body,
        sender: &from,
        message_id: &message_id,
        in_reply_to: in_reply_to.as_deref(),
        references: references.as_deref(),
        attachments: req.attachments,
        agent_header: req.agent_header,
    }
    .to_payload();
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
    let _ = aimail_store::meta::write(req.address_dir, &meta_payload);

    let mut attempt = 1u8;
    loop {
        let reply = sender.post(SEND_PATH, &bytes);
        match verdict(reply.status, &reply.body, attempt, MAX_ATTEMPTS) {
            Verdict::Done => {
                let root = thread_root(req, &message_id, &in_reply_to);
                bootstrapped(req, &message_id, &root);
                return accepted(
                    req,
                    &reply.body,
                    &message_id,
                    &from,
                    &in_reply_to,
                    &references,
                );
            }
            Verdict::Duplicate => {
                let root = thread_root(req, &message_id, &in_reply_to);
                bootstrapped(req, &message_id, &root);
                return serde_json::json!({
                    "success": true,
                    "duplicate": true,
                    "message_id": message_id,
                    "note": "An identical email was already sent (gateway dedup window). \
                             The content is already out — no further action needed.",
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
                });
            }
        }
    }
}

/// The thread root the alias records: the minted mail's own meta thread id, else what it answers,
/// else itself — the chase `v2.outbound` documents.
fn thread_root(req: &Send, message_id: &str, in_reply_to: &Option<String>) -> String {
    aimail_store::meta::read(req.address_dir, message_id)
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
/// still writes its own outbound snapshot, and a snapshot that has to guess the thread it belongs to
/// is a second, drifting answer to a question this function already answered.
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

/// The two records a successful (or deduplicated) send leaves behind: the outbound alias and the
/// thread summary the model updates as the conversation moves.
fn bootstrapped(req: &Send, message_id: &str, root: &str) {
    let store = aimail_store::Store::at(req.address_dir.to_path_buf());
    let _ = store.record_alias(message_id, root);
    let _ = crate::summary::write(
        req.address_dir,
        message_id,
        &Value::String(bootstrap_summary(req.subject)),
        req.now,
    );
}

#[cfg(test)]
mod tests {
    #![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

    use super::*;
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

    struct Script {
        answers: std::cell::RefCell<Vec<Reply>>,
        posts: std::cell::RefCell<Vec<(String, Value)>>,
    }

    impl Script {
        fn new(answers: Vec<Reply>) -> Self {
            Self {
                answers: std::cell::RefCell::new(answers),
                posts: std::cell::RefCell::new(Vec::new()),
            }
        }
    }

    impl Sender for Script {
        fn post(&self, path: &str, body: &[u8]) -> Reply {
            self.posts.borrow_mut().push((
                path.to_string(),
                serde_json::from_slice(body).expect("json body"),
            ));
            let mut answers = self.answers.borrow_mut();
            if answers.len() > 1 {
                answers.remove(0)
            } else {
                answers.first().cloned().expect("an answer")
            }
        }
    }

    fn temp_dir(tag: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "aimail-send-{tag}-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("dir");
        dir
    }

    fn quiet(_seconds: u64) {}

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
        for (attempt, delay) in [(1, 1), (2, 2), (3, 4), (4, 8), (5, 8)] {
            assert_eq!(verdict(500, &json!({}), attempt, 9), Verdict::Retry(delay));
        }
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
        let ids = vec!["att-1".to_string()];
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
        assert_eq!(payload["attachments"], json!([{"id": "att-1"}]));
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

    #[test]
    fn a_send_retries_then_succeeds_and_records_the_thread() {
        let dir = temp_dir("retry");
        let script = Script::new(vec![
            Reply {
                status: 500,
                body: json!({"error": "boom"}),
            },
            Reply {
                status: 502,
                body: json!({}),
            },
            Reply {
                status: 200,
                body: json!({"email_id": "e-1"}),
            },
        ]);
        let to = json!("a@x");
        let cc = json!(null);
        let out = send(
            &script,
            &Send {
                address_dir: &dir,
                base_email: "agent@test.local",
                domain: "test.local",
                persona: None,
                persona_approved: false,
                agent_header: "dsh/9.9.9",
                reply_to: None,
                to: &to,
                cc: &cc,
                subject: "budget",
                body: "hello",
                attachments: &[],
                now: "2026-12-03T10:00:00",
                sleep: &quiet,
            },
        );
        assert_eq!(out["success"], json!(true));
        assert_eq!(out["email_id"], json!("e-1"));
        let mid = out["message_id"].as_str().expect("message id").to_string();
        assert!(mid.starts_with('<') && mid.ends_with("@test.local>"));
        assert_eq!(out["sender"], json!("agent@test.local"));
        assert_eq!(script.posts.borrow().len(), 3);
        assert_eq!(script.posts.borrow()[0].0, SEND_PATH);

        let meta = aimail_store::meta::read(&dir, &mid).expect("meta written before the request");
        assert_eq!(meta["direction"], json!("outbound"));
        assert_eq!(meta["thread_id"], json!(mid));
        let alias = aimail_store::Store::at(dir.clone()).lookup_alias(&mid);
        assert_eq!(
            alias,
            mid.trim_matches(['<', '>']),
            "the alias names its own thread"
        );
        let summary = crate::summary::read(&dir, &mid);
        assert_eq!(
            summary["summary"],
            json!("Subject: budget\nStatus: awaiting response")
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_terminal_failure_tells_the_model_to_stop_and_leaves_no_alias() {
        let dir = temp_dir("terminal");
        let script = Script::new(vec![Reply {
            status: 422,
            body: json!({"error": "cc must be an array"}),
        }]);
        let to = json!("a@x");
        let cc = json!(null);
        let out = send(
            &script,
            &Send {
                address_dir: &dir,
                base_email: "agent@test.local",
                domain: "test.local",
                persona: None,
                persona_approved: false,
                agent_header: "",
                reply_to: None,
                to: &to,
                cc: &cc,
                subject: "s",
                body: "b",
                attachments: &[],
                now: "2026-12-03T10:00:00",
                sleep: &quiet,
            },
        );
        assert_eq!(out["success"], json!(false));
        assert_eq!(
            out["error"],
            json!("Send failed (terminal, HTTP 422): cc must be an array")
        );
        assert_eq!(out["instruction"], json!(GUARDRAIL));
        assert_eq!(script.posts.borrow().len(), 1, "a 422 is not retried");
        let mid = out["message_id"].as_str().expect("id");
        let aliases = aimail_store::Store::at(dir.clone()).load_aliases();
        assert_eq!(
            aliases.aliases.get(&aimail_store::alias::normalize(mid)),
            None
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_duplicate_is_reported_as_already_out() {
        let dir = temp_dir("dup");
        let script = Script::new(vec![Reply {
            status: 409,
            body: json!({"error": "duplicate_send"}),
        }]);
        let to = json!("a@x");
        let cc = json!(null);
        let out = send(
            &script,
            &Send {
                address_dir: &dir,
                base_email: "agent@test.local",
                domain: "test.local",
                persona: None,
                persona_approved: false,
                agent_header: "",
                reply_to: None,
                to: &to,
                cc: &cc,
                subject: "s",
                body: "b",
                attachments: &[],
                now: "2026-12-03T10:00:00",
                sleep: &quiet,
            },
        );
        assert_eq!(out["success"], json!(true));
        assert_eq!(out["duplicate"], json!(true));
        assert!(out["note"].as_str().unwrap().contains("already sent"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_reply_reads_its_thread_persona_and_answers_from_it() {
        let dir = temp_dir("reply");
        let parent = "<p@test.local>";
        let meta = aimail_store::meta::local_meta_payload(
            parent,
            &json!(["<root@test.local>"]),
            "agent.writer@test.local",
            "inbound",
            "2026-12-01T09:00:00",
        );
        aimail_store::meta::write(&dir, &meta).expect("meta");
        let script = Script::new(vec![Reply {
            status: 200,
            body: json!({}),
        }]);
        let to = json!("peer@x");
        let cc = json!(null);
        let out = send(
            &script,
            &Send {
                address_dir: &dir,
                base_email: "agent@test.local",
                domain: "test.local",
                persona: Some("seller"),
                persona_approved: true,
                agent_header: "",
                reply_to: Some(parent),
                to: &to,
                cc: &cc,
                subject: "Re: hello",
                body: "thanks",
                attachments: &[],
                now: "2026-12-03T10:00:00",
                sleep: &quiet,
            },
        );
        assert_eq!(out["sender"], json!("agent.writer@test.local"));
        let payload = script.posts.borrow()[0].1.clone();
        assert_eq!(payload["headers"]["In-Reply-To"], json!(parent));
        assert_eq!(
            payload["headers"]["References"],
            json!("<root@test.local> <p@test.local>")
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
