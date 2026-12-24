//! The gateway's HTTP surface: one client, one error envelope, one client id (R3-a).
//!
//! Today both SDKs build this themselves — `pysdk/aimail/aimail_tools.py::_GatewayClient._request`
//! and `tssdk/.../core/gateway.ts` — and the two agree on the *shape* only because an L0 test spawns
//! Python from TypeScript to diff them (`test/core/pull-stream-state-machine.test.ts`). That is the
//! cost of two implementations; this module is the one the loop will use.
//!
//! Three facts are contract, not preference:
//!
//! 1. **The error envelope is normalised, never raw.** Every answer becomes `{status, error, …body}`
//!    with the HTTP status authoritative (a body may not overwrite it), a JSON array becomes
//!    `{status, data: [...]}`, a non-JSON body becomes `{status, body: "<text>"}`, and a transport
//!    failure becomes `{status: 0, error: "<text>"}`. The SDKs return exactly these dicts, so the
//!    port has to as well or callers branch on which client they hold.
//! 2. **`X-Aimail-Client` is stable per process.** The gateway's single-slot mailbox compares it as
//!    an opaque string: the same id re-acquires its slot (rotation, reconnect), a different one gets
//!    `409`. Value format differs per client today (uuid4 hex / randomUUID / sha2), so only the
//!    *behaviour* is pinned: generated once, never regenerated per request.
//! 3. **Timeouts are two, not one.** A poll may hold 50 s and an SSE read may sit idle for 90 s with
//!    30 s pings in between, so "one 30 s timeout" would kill every stream. The caller states which
//!    budget it wants; this module only guarantees the header, the envelope and the clock.
//!
//! Async on purpose (plan D-5): a blocking client cannot be cancelled cleanly, and the loop's `stop()`
//! must not wait for a 50 s long-poll.

#![forbid(unsafe_code)]

use std::sync::OnceLock;
use std::time::Duration;

use crate::limits::MAX_HTTP_RESPONSE_BYTES;
use serde_json::{Map, Value};

/// The header the gateway compares to decide who owns the single slot.
pub const CLIENT_ID_HEADER: &str = "X-Aimail-Client";

/// Default request budget: the shipped `_GatewayClient(timeout=30)`.
pub const DEFAULT_TIMEOUT_MS: u64 = 30_000;

/// A held poll may take `PULL_HOLD_MAX_MS` (50 s) plus the request overhead.
pub const POLL_TIMEOUT_MS: u64 = 65_000;

/// An SSE read is idle-tolerated far longer than a request: pings arrive every 30 s.
pub const STREAM_READ_TIMEOUT_MS: u64 = 90_000;

/// How long one SSE connection may live, heartbeats included.
///
/// The gateway pushes a delivery onto an already-open aggregate stream (its `pending_notifier`
/// wakes `NotifyKey::AgentSystem`), so a long-lived connection sees new mail without reconnecting.
/// This bound therefore only outlives the gateway's own `life_s=300` as a safety net: the gateway
/// closes first, the read returns `End`, and the caller reconnects immediately — no client rotation.
pub const STREAM_LIFE_MS: u64 = 330_000;

/// One read from an open stream. `Expired` exists so a healthy rotation is not mistaken for a broken
/// link: the caller reconnects without counting a failure.
#[derive(Debug)]
pub enum ChunkOutcome {
    /// Bytes (possibly several SSE frames).
    Data(Vec<u8>),
    /// The server ended the body.
    End,
    /// This connection reached the life the client gave it.
    Expired,
    /// No data inside the idle budget (a dead or buffering link): a stall, not a rotation.
    Stalled,
}

/// How the client was configured.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HttpConfig {
    /// Gateway base URL, without a trailing slash (e.g. `https://gw.test`).
    pub base_url: String,
    /// Per-request budget in milliseconds.
    pub timeout_ms: u64,
    /// The process-stable slot identity.
    pub client_id: String,
}

impl HttpConfig {
    /// A config with the default budget and the process client id.
    #[must_use]
    pub fn new(base_url: impl Into<String>) -> Self {
        Self {
            base_url: trim_base(base_url.into()),
            timeout_ms: DEFAULT_TIMEOUT_MS,
            client_id: process_client_id().to_string(),
        }
    }

    /// Use a specific budget (a poll or a stream read, not the default).
    #[must_use]
    pub fn with_timeout_ms(mut self, ms: u64) -> Self {
        self.timeout_ms = if ms == 0 { DEFAULT_TIMEOUT_MS } else { ms };
        self
    }

    /// Use a specific client id (tests only — production must use the process one).
    #[must_use]
    pub fn with_client_id(mut self, id: impl Into<String>) -> Self {
        self.client_id = id.into();
        self
    }
}

/// The process-stable slot identity.
///
/// Generated once from the process id, a randomised hasher seed and a monotonic reading, then kept:
/// the gateway re-acquires the slot for an equal id, so regenerating it per request would turn every
/// rotation into `409 occupied`. 32 lowercase hex characters, the shape both SDKs already send.
#[must_use]
pub fn process_client_id() -> &'static str {
    static ID: OnceLock<String> = OnceLock::new();
    ID.get_or_init(|| {
        use std::collections::hash_map::RandomState;
        use std::hash::{BuildHasher as _, Hash as _, Hasher as _};
        let mut hasher = RandomState::new().build_hasher();
        std::process::id().hash(&mut hasher);
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
            .hash(&mut hasher);
        "aimail-http".hash(&mut hasher);
        // Two 64-bit halves so the id does not depend on usize width or default hasher output size.
        let first = hasher.finish();
        let mut second = RandomState::new().build_hasher();
        first.hash(&mut second);
        std::process::id().hash(&mut second);
        format!("{first:016x}{:016x}", second.finish())
    })
}

/// A normalised gateway answer — the dict the SDKs return, as a type.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reply {
    /// HTTP status, or `0` when the request never got an answer.
    pub status: u16,
    /// `Some` for a transport failure or an error envelope's message.
    pub error: Option<String>,
    /// The body's fields, with `status` removed (the HTTP status is authoritative).
    pub fields: Map<String, Value>,
    /// The raw body when it was not JSON.
    pub body_text: Option<String>,
}

impl Reply {
    /// A successful (2xx) answer.
    #[must_use]
    pub fn is_ok(&self) -> bool {
        (200..300).contains(&self.status)
    }

    /// A string field from the body.
    #[must_use]
    pub fn text(&self, key: &str) -> String {
        match self.fields.get(key) {
            Some(Value::String(text)) => text.clone(),
            Some(other) => other.to_string().trim_matches('"').to_string(),
            None => String::new(),
        }
    }

    /// The `{acked: N}` count, `0` when absent (the shipped "unauthorised ids are silently 0").
    #[must_use]
    pub fn acked(&self) -> u64 {
        self.fields
            .get("acked")
            .and_then(Value::as_u64)
            .unwrap_or(0)
    }

    /// Whole-body JSON view, for `cargo xtask vectors` and for the parity tests.
    #[must_use]
    pub fn as_object(&self) -> Value {
        Value::Object(self.fields.clone())
    }

    /// Whether this answer is an authentication rejection (401/403) — fatal for the whole group.
    #[must_use]
    pub fn is_auth_fatal(&self) -> bool {
        self.status == 401 || self.status == 403
    }

    /// Whether this answer is the single-slot refusal.
    #[must_use]
    pub fn is_slot_occupied(&self) -> bool {
        self.status == 409
    }

    /// Whether the gateway is rate limiting (retryable).
    #[must_use]
    pub fn is_rate_limited(&self) -> bool {
        self.status == 429
    }

    /// The payload facts the pull loop needs, without re-parsing the reply.
    #[must_use]
    pub fn mails(&self) -> Vec<Value> {
        match self.fields.get("data").or_else(|| self.fields.get("mails")) {
            Some(Value::Array(items)) => items.clone(),
            _ => Vec::new(),
        }
    }
}

/// Why a request produced no envelope at all.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HttpError {
    /// The configured base URL cannot be used.
    Config(String),
    /// The client could not be built (TLS init, bad header value).
    Client(String),
    /// The response body exceeded the caller's or kernel's byte limit.
    ResponseTooLarge {
        /// The enforced upper bound in bytes.
        limit: usize,
    },
}

impl std::fmt::Display for HttpError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Config(detail) | Self::Client(detail) => f.write_str(detail),
            Self::ResponseTooLarge { limit } => {
                write!(f, "HTTP response body exceeds the {limit} byte limit")
            }
        }
    }
}

impl std::error::Error for HttpError {}

/// The gateway client: base URL, budget, process client id.
#[derive(Debug, Clone)]
pub struct HttpClient {
    inner: reqwest::Client,
    config: HttpConfig,
}

impl HttpClient {
    /// Build a client with the given config.
    pub fn new(config: HttpConfig) -> Result<Self, HttpError> {
        let inner = reqwest::Client::builder()
            .timeout(Duration::from_millis(config.timeout_ms))
            // Redirects are a gateway concern; following one would silently change the signed path.
            .redirect(reqwest::redirect::Policy::none())
            .pool_idle_timeout(Duration::from_millis(500))
            .build()
            .map_err(|error| HttpError::Client(error.to_string()))?;
        Ok(Self { inner, config })
    }

    /// The config in use.
    #[must_use]
    pub fn config(&self) -> &HttpConfig {
        &self.config
    }

    /// The URL for a gateway path.
    #[must_use]
    pub fn url(&self, path: &str) -> String {
        if path.starts_with("http://") || path.starts_with("https://") {
            path.to_string()
        } else {
            format!("{}{}", self.config.base_url, ensure_leading_slash(path))
        }
    }

    /// One request, normalised into a [`Reply`].
    ///
    /// `headers` are the mailbox's own (`X-Api-*`, `X-Aimail-Anchor`, …); the client id is added
    /// here so a caller cannot forget it and cannot override it.
    pub async fn request(
        &self,
        method: reqwest::Method,
        path: &str,
        body: Option<&[u8]>,
        headers: &[(&str, &str)],
    ) -> Reply {
        match self.send_raw(method, path, body, headers).await {
            Ok((status, bytes)) => normalise(status, &String::from_utf8_lossy(&bytes)),
            // No answer at all: the shipped clients report status 0 with the reason in `error`.
            Err(error) => Reply {
                status: 0,
                error: Some(error.to_string()),
                fields: Map::new(),
                body_text: None,
            },
        }
    }

    /// One request answered as `(status, body bytes)` — for callers whose body is not JSON
    /// (attachment downloads), where decoding to a string would corrupt the payload.
    pub async fn request_bytes(
        &self,
        method: reqwest::Method,
        path: &str,
        body: Option<&[u8]>,
        headers: &[(&str, &str)],
    ) -> Result<(u16, Vec<u8>), HttpError> {
        self.send_raw(method, path, body, headers).await
    }

    /// One raw response with an explicit body limit (attachment downloads use the attachment cap).
    pub async fn request_bytes_with_limit(
        &self,
        method: reqwest::Method,
        path: &str,
        body: Option<&[u8]>,
        headers: &[(&str, &str)],
        limit: usize,
    ) -> Result<(u16, Vec<u8>), HttpError> {
        self.send_raw_with_limit(method, path, body, headers, limit)
            .await
    }

    /// The request itself: build, send, read the whole body.
    async fn send_raw(
        &self,
        method: reqwest::Method,
        path: &str,
        body: Option<&[u8]>,
        headers: &[(&str, &str)],
    ) -> Result<(u16, Vec<u8>), HttpError> {
        self.send_raw_with_limit(method, path, body, headers, MAX_HTTP_RESPONSE_BYTES)
            .await
    }

    async fn send_raw_with_limit(
        &self,
        method: reqwest::Method,
        path: &str,
        body: Option<&[u8]>,
        headers: &[(&str, &str)],
        limit: usize,
    ) -> Result<(u16, Vec<u8>), HttpError> {
        let mut builder = self
            .inner
            .request(method, self.url(path))
            .header(CLIENT_ID_HEADER, &self.config.client_id)
            .header(reqwest::header::ACCEPT, "application/json");
        for (name, value) in headers {
            builder = builder.header(*name, *value);
        }
        if let Some(bytes) = body {
            // A caller that brought its own content type keeps it: an upload is multipart, and a second
            // `content-type` on the wire makes the body unparseable. Everything else is JSON.
            let has_type = headers
                .iter()
                .any(|(name, _)| name.eq_ignore_ascii_case("content-type"));
            if !has_type {
                builder = builder.header(reqwest::header::CONTENT_TYPE, "application/json");
            }
            builder = builder.body(bytes.to_vec());
        }
        let mut response = builder
            .send()
            .await
            .map_err(|error| HttpError::Client(error.to_string()))?;
        let status = response.status().as_u16();
        if let Some(length) = response.content_length() {
            if length > limit as u64 {
                return Err(HttpError::ResponseTooLarge { limit });
            }
        }
        let mut bytes = Vec::new();
        while let Some(chunk) = response
            .chunk()
            .await
            .map_err(|error| HttpError::Client(error.to_string()))?
        {
            append_body_limited(&mut bytes, &chunk, limit)?;
        }
        Ok((status, bytes))
    }

    /// `GET`, no body.
    pub async fn get(&self, path: &str, headers: &[(&str, &str)]) -> Reply {
        self.request(reqwest::Method::GET, path, None, headers)
            .await
    }

    /// `POST` a JSON body.
    pub async fn post(&self, path: &str, body: &Value, headers: &[(&str, &str)]) -> Reply {
        let bytes = serde_json::to_vec(body).unwrap_or_else(|_| b"null".to_vec());
        self.request(reqwest::Method::POST, path, Some(&bytes), headers)
            .await
    }

    /// Open a streaming request (SSE) and hand back a chunk reader.
    ///
    /// The read timeout is the client's business, not the caller's: an SSE stream is idle for
    /// minutes between frames and alive the whole time, so a "request took too long" timer here
    /// would turn a healthy stream into a failure. The caller enforces ping/idle rules on the
    /// chunks it receives (that is the loop's `PullPacing`, not this module's).
    pub async fn open_stream(
        &self,
        path: &str,
        headers: &[(&str, &str)],
    ) -> Result<StreamResponse, HttpError> {
        self.open_stream_with_timeout(path, headers, STREAM_READ_TIMEOUT_MS, STREAM_LIFE_MS)
            .await
    }

    /// Open a stream with an explicit idle budget.
    ///
    /// The budget is a *stall detector*, not a request timer: a healthy stream yields a keepalive well
    /// inside it, and a caller that sees the budget expire treats the link as dead. It has to be the
    /// caller's number (the pull loop's ping timeout is 30 s, the default 90 s is the tolerant one), so
    /// the constant is only a default.
    pub async fn open_stream_with_timeout(
        &self,
        path: &str,
        headers: &[(&str, &str)],
        idle_ms: u64,
        life_ms: u64,
    ) -> Result<StreamResponse, HttpError> {
        let mut builder = self
            .inner
            .request(reqwest::Method::GET, self.url(path))
            .header(CLIENT_ID_HEADER, &self.config.client_id)
            .header(reqwest::header::ACCEPT, "text/event-stream")
            // The total request timer must be the CONNECTION LIFE, not the idle budget: a body timer
            // of `idle_ms` aborts every healthy SSE at that point (measured: a 30 s idle budget cut
            // the stream every 30 s, the client reconnected, and the slot was free between rounds).
            .timeout(Duration::from_millis(life_ms));
        for (name, value) in headers {
            builder = builder.header(*name, *value);
        }
        let response = builder
            .send()
            .await
            .map_err(|error| HttpError::Client(error.to_string()))?;
        Ok(StreamResponse {
            response,
            idle: Duration::from_millis(idle_ms),
            deadline: std::time::Instant::now() + Duration::from_millis(life_ms),
        })
    }
}

/// Append one response chunk, refusing a body that would cross `limit`.
fn append_body_limited(buffer: &mut Vec<u8>, chunk: &[u8], limit: usize) -> Result<(), HttpError> {
    let next = buffer
        .len()
        .checked_add(chunk.len())
        .ok_or(HttpError::ResponseTooLarge { limit })?;
    if next > limit {
        return Err(HttpError::ResponseTooLarge { limit });
    }
    buffer.extend_from_slice(chunk);
    Ok(())
}

/// An open SSE response: caller pulls chunks one at a time.
#[derive(Debug)]
pub struct StreamResponse {
    response: reqwest::Response,
    /// Per-read idle budget: the caller's ping window. A stall shorter than the life is `Stalled`.
    idle: std::time::Duration,
    /// Absolute end of this connection's life. A heartbeat resets every *idle* timer, so an absolute
    /// bound keeps a wedged connection from living forever; the gateway's own `life_s` is shorter, so
    /// this is only a safety net — the gateway closes first and the caller reconnects at once.
    deadline: std::time::Instant,
}

impl StreamResponse {
    /// The HTTP status of the opened stream.
    #[must_use]
    pub fn status(&self) -> u16 {
        self.response.status().as_u16()
    }

    /// The `Content-Type` the gateway answered with (the auto-probe reads it).
    #[must_use]
    pub fn content_type(&self) -> String {
        self.response
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .unwrap_or("")
            .to_string()
    }

    /// Whether this is a real event stream (`text/event-stream`), i.e. the probe succeeded.
    #[must_use]
    pub fn is_event_stream(&self) -> bool {
        self.status() == 200 && self.content_type().starts_with("text/event-stream")
    }

    /// The next chunk, or `None` at end of stream.
    pub async fn next_chunk(&mut self) -> Option<Vec<u8>> {
        match self.read_chunk().await {
            Ok(ChunkOutcome::Data(bytes)) => Some(bytes),
            _ => None,
        }
    }

    /// The next chunk with the reason when it does not arrive: `Ok(None)` is a close, `Err` is a stall
    /// (`is_timeout`) or a reset. The pull loop tells those three apart, so the reader does too.
    pub async fn read_chunk(&mut self) -> Result<ChunkOutcome, reqwest::Error> {
        let remaining = self
            .deadline
            .saturating_duration_since(std::time::Instant::now());
        if remaining.is_zero() {
            // Life over = ROTATION, not a failure (see `ChunkOutcome`).
            return Ok(ChunkOutcome::Expired);
        }
        // Bound the WAIT, not just the check: an SSE heartbeat does not necessarily surface as a
        // chunk (the transport may buffer it), so a loop that only notices the deadline between
        // chunks can sit here past its own life — measured: no reconnect 60 s after the last open
        // while the connection stayed alive on heartbeats.
        // The wait is the smaller of the remaining life and the idle budget: exhausting the idle
        // budget is a STALL (a dead/buffering link), not a rotation, so the loop takes its failure
        // path instead of silently reopening every `ping_timeout`.
        let wait = remaining.min(self.idle);
        match tokio::time::timeout(wait, self.response.chunk()).await {
            Err(_elapsed) if std::time::Instant::now() >= self.deadline => {
                Ok(ChunkOutcome::Expired)
            }
            Err(_elapsed) => Ok(ChunkOutcome::Stalled),
            Ok(Ok(Some(chunk))) => Ok(ChunkOutcome::Data(chunk.to_vec())),
            Ok(Ok(None)) => Ok(ChunkOutcome::End),
            Ok(Err(error)) => Err(error),
        }
    }
}

/// Turn one (status, body) pair into the normalised reply.
///
/// This is the whole envelope rule, in one place, so a Python-side change can be expressed as a
/// vector case instead of a hand-written parity test that shells out.
#[must_use]
pub fn normalise(status: u16, text: &str) -> Reply {
    let parsed = serde_json::from_str::<Value>(text);
    match parsed {
        Ok(Value::Object(mut fields)) => {
            // The HTTP status is authoritative: a body that carries its own never wins.
            fields.shift_remove("status");
            let error = fields
                .get("error")
                .and_then(Value::as_str)
                .map(str::to_string)
                .or_else(|| {
                    if (200..300).contains(&status) {
                        None
                    } else {
                        Some(format!("HTTP {status}"))
                    }
                });
            Reply {
                status,
                error,
                fields,
                body_text: None,
            }
        }
        Ok(Value::Array(items)) => {
            let mut fields = Map::new();
            fields.insert("data".to_string(), Value::Array(items));
            Reply {
                status,
                error: None,
                fields,
                body_text: None,
            }
        }
        Ok(_scalar) => Reply {
            status,
            error: None,
            fields: Map::new(),
            body_text: Some(text.to_string()),
        },
        Err(_) => Reply {
            status,
            error: if (200..300).contains(&status) {
                None
            } else {
                Some(text.to_string())
            },
            fields: Map::new(),
            body_text: Some(text.to_string()),
        },
    }
}

fn trim_base(base: String) -> String {
    base.trim().trim_end_matches('/').to_string()
}

/// Join a configured base URL with one gateway path for the broker link (H-07).
///
/// Mirrors what `HttpClient::url` builds for an `HttpConfig` created with
/// `HttpConfig::new(base_url)` (which trims the base): an absolute URL is kept as-is, and a
/// trailing slash cannot double the separator. Kept separate from `HttpClient::url` so the
/// existing HTTP link's behaviour is untouched.
pub(crate) fn join_url(base_url: &str, path: &str) -> String {
    if path.starts_with("http://") || path.starts_with("https://") {
        path.to_string()
    } else {
        format!(
            "{}{}",
            trim_base(base_url.to_string()),
            ensure_leading_slash(path)
        )
    }
}

fn ensure_leading_slash(path: &str) -> String {
    if path.starts_with('/') {
        path.to_string()
    } else {
        format!("/{path}")
    }
}

#[cfg(test)]
mod tests {
    // Test code may assert hard: a failed expectation is the point.
    #![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

    use super::*;

    #[test]
    fn a_json_object_envelope_keeps_the_http_status_authoritative() {
        let reply = normalise(200, r#"{"status": 500, "email": "a@test.local"}"#);
        assert_eq!(reply.status, 200, "a body may not rewrite the status");
        assert_eq!(reply.text("email"), "a@test.local");
        assert!(reply.is_ok());
        assert_eq!(reply.error, None);
    }

    #[test]
    fn an_error_envelope_carries_status_and_message() {
        let reply = normalise(401, r#"{"status": 401, "error": "invalid signature"}"#);
        assert_eq!(reply.status, 401);
        assert_eq!(reply.error.as_deref(), Some("invalid signature"));
        assert!(reply.is_auth_fatal());
        assert!(!reply.is_ok());
    }

    #[test]
    fn an_error_without_a_message_still_says_what_happened() {
        let reply = normalise(500, "{}");
        assert_eq!(reply.error.as_deref(), Some("HTTP 500"));
    }

    #[test]
    fn a_json_array_becomes_data() {
        let reply = normalise(200, r#"[{"id": 1}, {"id": 2}]"#);
        assert_eq!(reply.status, 200);
        assert_eq!(reply.mails().len(), 2);
        assert!(reply.body_text.is_none());
    }

    #[test]
    fn a_non_json_body_is_kept_verbatim() {
        let reply = normalise(502, "<html>bad gateway</html>");
        assert_eq!(reply.status, 502);
        assert_eq!(reply.body_text.as_deref(), Some("<html>bad gateway</html>"));
        assert_eq!(reply.error.as_deref(), Some("<html>bad gateway</html>"));
    }

    #[test]
    fn a_scalar_body_is_not_an_object() {
        let reply = normalise(200, "42");
        assert_eq!(reply.status, 200);
        assert_eq!(reply.body_text.as_deref(), Some("42"));
        assert!(reply.fields.is_empty());
    }

    #[test]
    fn the_ack_count_defaults_to_zero() {
        let reply = normalise(200, r#"{"acked": 7}"#);
        assert_eq!(reply.acked(), 7);
        let reply = normalise(200, "{}");
        assert_eq!(
            reply.acked(),
            0,
            "unauthorised ids come back as 0, not an error"
        );
    }

    #[test]
    fn slot_and_rate_limit_answers_are_recognisable() {
        assert!(normalise(409, "{}").is_slot_occupied());
        assert!(normalise(429, "{}").is_rate_limited());
    }

    #[test]
    fn the_client_id_is_stable_for_the_process_and_32_hex() {
        let first = process_client_id();
        let second = process_client_id();
        assert_eq!(first, second, "regenerating it would lose the gateway slot");
        assert_eq!(first.len(), 32);
        assert!(first.chars().all(|c| c.is_ascii_hexdigit()));
    }

    /// C1.8: the client id belongs to the PROCESS, not to a poll service. A host runs one service per
    /// gateway (design §6.0), so several clients coexist; different gateways are different
    /// destinations and do not contend, but every one of them — and every reconnect on the same
    /// gateway — must present the same id, or C1.2/C1.3 continuity turns into a 409.
    #[test]
    fn every_client_in_one_process_shares_the_same_id() {
        let a = HttpConfig::new("https://gw-a.test").client_id.clone();
        let b = HttpConfig::new("https://gw-b.test").client_id.clone();
        assert_eq!(
            a, b,
            "the client id is a process fact, not a per-service one"
        );
        assert_eq!(a, process_client_id());
    }

    #[test]
    fn urls_are_joined_without_doubling_slashes() {
        let client = HttpClient::new(HttpConfig::new("https://gw.test/").with_client_id("t"))
            .expect("client");
        assert_eq!(
            client.url("/api/v1/pending"),
            "https://gw.test/api/v1/pending"
        );
        assert_eq!(
            client.url("api/v1/pending"),
            "https://gw.test/api/v1/pending"
        );
        assert_eq!(client.url("https://other.test/x"), "https://other.test/x");
    }

    #[test]
    fn a_zero_timeout_falls_back_instead_of_never_timing_out() {
        let config = HttpConfig::new("https://gw.test").with_timeout_ms(0);
        assert_eq!(config.timeout_ms, DEFAULT_TIMEOUT_MS);
        let config = HttpConfig::new("https://gw.test").with_timeout_ms(POLL_TIMEOUT_MS);
        assert_eq!(config.timeout_ms, POLL_TIMEOUT_MS);
    }

    #[test]
    fn the_env_is_not_touched_and_no_secret_is_printed() {
        let config = HttpConfig::new("https://gw.test");
        let debug = format!("{config:?}");
        assert!(debug.contains("gw.test"));
        assert!(!debug.contains("api_key"));
    }

    #[test]
    fn response_chunks_cannot_cross_the_body_limit() {
        let mut body = Vec::new();
        append_body_limited(&mut body, b"12345", 5).expect("at the limit");
        let error = append_body_limited(&mut body, b"6", 5).expect_err("over the limit");
        assert_eq!(error, HttpError::ResponseTooLarge { limit: 5 });
        assert_eq!(body, b"12345");
    }
}
