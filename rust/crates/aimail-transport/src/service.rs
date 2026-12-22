//! The SSE-poll closed loop, as one service (S7-L3b).
//!
//! Everything about "keep this mailbox fed" lives here: signing, transport, SSE parsing, the transport
//! state machine (probe → stream → poll), the backoff and re-probe cadence, ack grouping and the ledger.
//! A host supplies exactly three things, and no more:
//!
//! 1. **a delivery handler** — one mail in, one verdict out (`Accepted` / `Unconfirmed` / `Skipped` /
//!    `Failed` / `Unsupported`);
//! 2. **a clock** — `advance()` returns [`Step::Idle`] when the loop wants to wait, so a single-threaded
//!    host keeps control of its own thread and a stop request is honoured during the wait;
//! 3. **a stop switch** — [`PullService::stop`].
//!
//! Why not a thread that calls back into the host: two of the five hosts drive this loop on their only
//! thread, and a kernel thread calling into Python/JS needs the GIL/a queue per call. Returning a
//! delivery and taking the verdict back keeps the loop *resumable* without inverting the host's
//! execution model.
//!
//! What this replaced, and must not diverge from: the Python SDK's `_stream_round` /
//! `start_polling` loop (now itself a thin host entry over this kernel) and the TypeScript
//! `streamRound` / `startPolling` loop. Their behaviour is encoded in the scenario tests at the
//! bottom of this file, one per defect those files accumulated:
//!
//! * a healthy rotation (server max-life close) resets the drop streak;
//! * `409` is "another client holds the slot" — stay, back off, never downgrade;
//! * three consecutive stream drops demote to polling, but a mid-stream error is what counts, not a
//!   refused open;
//! * polling re-probes on a cadence (10 min), never on every round;
//! * an empty poll round sleeps the interval; a non-empty one does not throttle a busy mailbox;
//! * a skipped delivery is not acked and is re-delivered next round;
//! * a 401/403 stops the loop for the whole group (the key is dead until re-binding).

use std::collections::VecDeque;
use std::sync::Mutex;
use std::time::Instant;

use serde_json::{json, Value};

use crate::blocking::{self, Chunk};
use crate::http::{HttpConfig, Reply, StreamResponse};
use crate::limits::{MAX_ATTACHMENT_BYTES, MAX_SSE_FRAME_BYTES};
use sha2::{Digest, Sha256};

use crate::pull_machine::{Effect, Event, Mode, PullMachine};
use crate::pull_run::{Frame, Link, PollAnswer, ProbeAnswer, RawDelivery, StreamAnswer};
use crate::sse::{SseEvent, SseReader};

/// Where a pong goes: the ordinary send endpoint (the gateway's interception routes a
/// `__aimail_pong__:` subject back to the ping instead of out to a recipient).
pub const SEND_PATH: &str = "/api/v1/send";
/// The V2 aggregate endpoints: one stream per AgentSystemId, one batch per address.
///
/// These are the ONLY pull paths. The per-address / system-scope surface was retired on the gateway
/// (410 `pull_scope_retired`, owner ruling 2026-11-26) and is gone from here too: a binding without an
/// `AgentSystemId` has no pull surface, so the SDKs refuse it and tell the operator to re-activate
/// instead of arming a stream that would 410.
pub const AGENT_SYSTEM_PENDING_PATH: &str = "/api/v1/aimail-client/pending";
/// The aggregate ack endpoint.
pub const AGENT_SYSTEM_ACK_PATH: &str = "/api/v1/aimail-client/pending/ack";
/// The aggregate event-stream endpoint.
pub const AGENT_SYSTEM_STREAM_PATH: &str = "/api/v1/aimail-client/pending/stream";
/// How long the gateway may hold an empty long-poll (it answers earlier when mail arrives).
pub const PULL_HOLD_MAX_MS: u64 = 50_000;

/// Host-provided signer for `AIMail-HttpSig-v1` request headers (M3.5).
pub trait RequestSigner: Send + Sync {
    /// The api-access DID.
    fn did(&self) -> &str;
    /// Sign the canonical request input, returning Ed25519 signature bytes.
    fn sign(&self, input: &[u8]) -> Result<Vec<u8>, String>;
}

impl RequestSigner for aimail_store::AimailDid {
    fn did(&self) -> &str {
        self.did()
    }

    fn sign(&self, input: &[u8]) -> Result<Vec<u8>, String> {
        self.sign(input, "api-access", "HTTP request", None)
            .map_err(|error| format!("{}: {}", error.code, error.detail))
    }
}

/// Cloneable, debug-printable request signer handle.
#[derive(Clone)]
pub struct SharedRequestSigner(pub std::sync::Arc<dyn RequestSigner>);

impl std::fmt::Debug for SharedRequestSigner {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("SharedRequestSigner")
            .field(&self.0.did())
            .finish()
    }
}

/// Everything the loop needs that is not the host's business.
#[derive(Debug, Clone)]
pub struct ServiceConfig {
    /// Gateway base URL, without a trailing slash.
    pub base_url: String,
    /// Cross-gateway anchor sources that may be fetched from a `vc` issuer, as exact base URLs.
    pub anchor_sources: Vec<String>,
    /// Pinned chain-owner attestation signer per cross-gateway anchor source (base URL → did:key).
    /// Per-source pins have no compiled fallback: another gateway can belong to a different
    /// chain-owner.
    pub anchor_source_trust_roots: std::collections::BTreeMap<String, String>,
    /// `X-Api-Identity` value (the address).
    pub identity: String,
    /// `X-Aimail-Anchor` value, when the binding has an anchor.
    pub anchor: String,
    /// `X-Aimail-Client-Id`, when the binding is agent-scope. Non-empty selects the aggregate
    /// endpoints (the gateway's only pull surface since the retirement) and rides on every leg.
    pub agent_system_id: String,
    /// Batch limit per round.
    pub limit: u32,
    /// Poll interval in milliseconds.
    pub interval_ms: u64,
    /// Transport preference: `auto` (default), `stream`, `poll`.
    pub mode: Mode,
    /// Per-request budget.
    pub timeout_ms: u64,
    /// Long-poll hold budget (the gateway may answer earlier when mail arrives).
    pub hold_ms: u64,
    /// Stream idle budget (the stall detector, i.e. the ping window).
    pub ping_timeout_ms: u64,
    /// The aimail home (`~/.aimail`), when routing should be resolved against the local store.
    /// `None` skips routing (a host that routes by itself, or a test).
    pub home: Option<std::path::PathBuf>,
    /// The system id, for role/persona lookups that live under `systems/<sid>/`.
    pub system_id: String,
    /// The system's display name (used to derive the uniform address base).
    pub system_name: String,
    /// The host's own facts (model, skills, toolset, SOUL text). The only preprocessing input that is
    /// genuinely the host's; everything else is derived.
    pub host_context: aimail_host::HostContext,
    /// `YYYYMM` override for the attachment directory (tests); `None` = local clock.
    pub month: Option<String>,
    /// Inbound DID verdict policy (M3 default: enforce).
    pub verdict_policy: aimail_types::VerdictPolicy,
    /// Optional chain-owner attestation signer pin for G8 anchor reads. An explicit value wins;
    /// absent/empty falls back to `AIMAIL_ATTESTATION_TRUST_ROOT`, then the compiled chain-owner
    /// root.
    pub attestation_trust_root: Option<String>,
    /// Optional DID request signer; when set, requests use `AIMail-HttpSig-v1` instead of HMAC.
    pub request_signer: Option<SharedRequestSigner>,
}

impl ServiceConfig {
    /// A config for one address, with the shipped defaults.
    #[must_use]
    pub fn new(base_url: impl Into<String>) -> Self {
        Self {
            base_url: base_url.into(),
            anchor_sources: Vec::new(),
            anchor_source_trust_roots: std::collections::BTreeMap::new(),
            identity: String::new(),
            anchor: String::new(),
            agent_system_id: String::new(),
            limit: 20,
            interval_ms: 30_000,
            mode: Mode::Auto,
            timeout_ms: 65_000,
            hold_ms: PULL_HOLD_MAX_MS,
            ping_timeout_ms: 30_000,
            home: None,
            system_id: String::new(),
            system_name: String::new(),
            host_context: aimail_host::HostContext::empty(),
            month: None,
            verdict_policy: aimail_types::VerdictPolicy::Enforce,
            attestation_trust_root: None,
            request_signer: None,
        }
    }
}

/// Fetches attachment bytes for the preprocessing chain.
///
/// A port rather than a direct call so the chain is testable without a gateway, and so a host that keeps
/// its own store can supply its own fetch. The real one signs with the same headers as every other leg.
pub trait AttachmentSource: Send + Sync {
    /// The bytes of one attachment, or why they are not there.
    ///
    /// `&self` on purpose: the chain fetches several attachments at once, so the source is shared across
    /// worker threads. An implementation that needs state keeps it behind its own lock.
    fn fetch(&self, identity: &str, id: &str) -> Result<Vec<u8>, String>;
}

/// The real source: one signed `GET /api/v1/attachments/{id}` through the kernel's client.
pub struct HttpAttachments {
    config: ServiceConfig,
}

impl HttpAttachments {
    /// A source for one mailbox.
    #[must_use]
    pub fn new(config: ServiceConfig) -> Self {
        Self { config }
    }
}

impl AttachmentSource for HttpAttachments {
    fn fetch(&self, identity: &str, id: &str) -> Result<Vec<u8>, String> {
        let path = format!("/api/v1/attachments/{id}");
        let http =
            HttpConfig::new(self.config.base_url.clone()).with_timeout_ms(self.config.timeout_ms);
        // The pull service is one group (AgentSystemId, gateway), but a group can serve several
        // addresses. Gateway attachment permissions are per recipient address, so a multi-address
        // group cannot fetch every mailbox's bytes as its representative identity. Sign this leg as
        // the delivery's address: the signer and anchor are resolved from the bindings on disk by
        // the same helper every other DID-signed leg uses.
        let mut config = self.config.clone();
        config.identity = identity.to_string();
        config.request_signer = None;
        install_binding_request_signer(&mut config);
        let (status, bytes) = blocking::request_bytes_with_limit(
            http,
            "GET",
            &path,
            None,
            &signed_headers(&config, "GET", &path, b""),
            MAX_ATTACHMENT_BYTES,
        )?;
        if !(200..300).contains(&status) {
            return Err(format!("HTTP {status}"));
        }
        Ok(bytes)
    }
}

/// Fetches the batch contact profiles for one mail (step 10 of the chain).
///
/// A port for the same two reasons as [`AttachmentSource`]: the chain stays testable without a
/// gateway, and a host that keeps its own directory can answer itself. What is *not* a port is the
/// decision of who to ask about and in what order — that is `aimail_preprocess::contacts`, shared.
pub trait ProfileSource: Send + Sync {
    /// The profiles for these addresses (sender first), or why they could not be read.
    ///
    /// `Ok(None)` means "asked, nothing worth injecting" (an empty corner of the directory); `Err`
    /// means the lookup failed, which is non-fatal by contract — a mail without profiles is still a
    /// mail the model can answer, so the chain proceeds.
    fn fetch(
        &self,
        addresses: &[String],
    ) -> Result<Option<aimail_preprocess::contacts::Contacts>, String>;
}

/// The real source: one signed `GET /api/v1/contacts?addresses=…`.
pub struct HttpProfiles {
    config: ServiceConfig,
}

impl HttpProfiles {
    /// A source for one mailbox.
    #[must_use]
    pub fn new(config: ServiceConfig) -> Self {
        Self { config }
    }
}

impl ProfileSource for HttpProfiles {
    fn fetch(
        &self,
        addresses: &[String],
    ) -> Result<Option<aimail_preprocess::contacts::Contacts>, String> {
        let Some(path) = aimail_preprocess::contacts::path(addresses) else {
            return Ok(None);
        };
        let http =
            HttpConfig::new(self.config.base_url.clone()).with_timeout_ms(self.config.timeout_ms);
        let (status, bytes) = blocking::request_bytes(
            http,
            "GET",
            &path,
            None,
            &signed_headers(&self.config, "GET", &path, b""),
        )?;
        let text = String::from_utf8_lossy(&bytes);
        let fields = serde_json::from_str::<Value>(&text)
            .ok()
            .and_then(|value| value.as_object().cloned());
        Ok(fields.and_then(|fields| aimail_preprocess::contacts::parse(status, &fields)))
    }
}

/// A source that fetches nothing (a host without a directory, and the default in tests).
pub struct NoProfiles;

impl ProfileSource for NoProfiles {
    fn fetch(
        &self,
        _addresses: &[String],
    ) -> Result<Option<aimail_preprocess::contacts::Contacts>, String> {
        Ok(None)
    }
}

/// A source that fetches nothing (a host without attachments, and the default in tests).
pub struct NoAttachments;

impl AttachmentSource for NoAttachments {
    fn fetch(&self, _identity: &str, _id: &str) -> Result<Vec<u8>, String> {
        Err("attachments are not fetched by this service".to_string())
    }
}

/// What the CPU half of the chain produced (kept together so it can be computed ahead of the join).
#[derive(Debug, Default)]
struct ChainOut {
    address: aimail_preprocess::enrich::Address,
    recipients_text: String,
    ctx: std::collections::BTreeMap<String, String>,
    hit_token: &'static str,
    thread_id: String,
    thread_summary: Option<String>,
    role_prompt: String,
}

/// A mail after the preprocessing chain, ready for a session.
///
/// This is what the host receives instead of the gateway's raw envelope: the address/persona are
/// normalised, the thread's summary is loaded, the template context is built, and the role prompt is
/// resolved. The host no longer runs those steps — that is the point of them living here.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Envelope {
    /// The gateway's delivery id (the ack handle this mail travels under).
    pub delivery_id: u64,
    /// The address this delivery is *for*, as the gateway named it (not the mailbox identity: a hub
    /// can serve several addresses, and routing keys off this one).
    pub delivery_email: String,
    /// The enriched payload (the raw one plus the derived fields).
    pub payload: Value,
    /// `Message-ID` without brackets.
    pub message_id: String,
    /// The address this mailbox answers as (persona stripped when the host has none).
    pub address: String,
    /// The persona, when the host supports them.
    pub persona: String,
    /// The system's display name.
    pub sys_name: String,
    /// `"A <a@b>, C <c@d>"` — the recipients line the prompt shows.
    pub recipients_text: String,
    /// The template context (`{{KEY}}` values), including the host-injected three.
    pub ctx: std::collections::BTreeMap<String, String>,
    /// The thread this mail belongs to (may be empty).
    pub thread_id: String,
    /// The thread's recorded summary, when the thread is already known.
    pub thread_summary: Option<String>,
    /// Which prompt channel this mail belongs to (`whoami` / `role-calibrator` / `board` / …).
    pub prompt: &'static str,
    /// The role text, already template-filled.
    pub role_prompt: String,
    /// Where the attachments live (empty when the mail had none).
    pub attachment_dir: Option<std::path::PathBuf>,
    /// The saved files, in payload order.
    pub attachments: Vec<std::path::PathBuf>,
    /// The markdown twins that go into the prompt (`{name, text}`), textual attachments only.
    pub attachments_md: Vec<Value>,
    /// Attachment bytes in payload order.
    ///
    /// Filled before verification so the engine can hash/verify them without first writing
    /// untrusted content to disk. After successful verification the commit step moves them into
    /// the mailbox store (and clears this field).
    pub attachment_bytes: Vec<Option<Vec<u8>>>,
}

/// One delivery prepared in memory, before verification and before any mailbox write.
///
/// The verifier runs against this provisional envelope. Only after a successful verdict (and a
/// successful route) does [`PullService::commit`] save attachments and write meta/snapshot/index.
struct PreparedDelivery {
    envelope: Envelope,
    plan: Option<aimail_preprocess::attachments::AttachmentPlan>,
    target: Option<(std::path::PathBuf, String)>,
    headers: Value,
    identity: String,
}

/// A mail the loop consumes instead of delivering.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Intercepted {
    /// A keepalive ping: the agent must not run, and the loop answers it itself.
    Ping {
        /// The ping id the reply must carry.
        id: String,
        /// Who pinged us — the address the pong goes back to.
        reply_to: String,
    },
    /// A pong for a ping we sent: record it, do not run the agent.
    Pong {
        /// The pong id.
        id: String,
    },
}

impl Intercepted {
    /// The token used in the ledger.
    #[must_use]
    pub fn token(&self) -> &'static str {
        match self {
            Self::Ping { .. } => "ping",
            Self::Pong { .. } => "pong",
        }
    }
}

/// The ping/pong subject prefixes (contract: both sides must agree to the byte).
pub const PING_PREFIX: &str = "__aimail_ping__:";
/// See [`PING_PREFIX`].
pub const PONG_PREFIX: &str = "__aimail_pong__:";

/// Where one delivery goes, resolved before the host is asked anything.
///
/// The pieces were already in the kernel (`aimail-engine::arm::delivery_binding`,
/// `aimail_store::Store::resolve_thread`, `aimail-ident::thread_root`) but nothing on the SDK side called
/// them: both loops re-derived "is this address paused / which session owns this thread" in Python and in
/// TypeScript. Doing it here means a paused address costs no host round-trip at all, and the host receives
/// a session it does not have to compute.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeliveryRoute {
    /// The address the mail belongs to (lower-cased, from the binding).
    pub address: String,
    /// The binding document the decision came from (diagnostics, and what a re-read updates).
    pub binding_path: String,
    /// The thread this mail belongs to (empty when the mail carries no reference).
    pub thread_root: String,
    /// The session to deliver into.
    pub session_id: String,
    /// `new` / `followup` / `anchor-moved` — what the thread ledger said.
    pub resolution: &'static str,
    /// The abandoned anchor, when the session was re-hung.
    pub moved_from: Option<String>,
    /// The edge that was abandoned (`direct` / `thread`), so a host can label the re-hang: the
    /// evidence line names the edge, and without it a host can only say "anchor-moved" — which is
    /// what C16 refused (`edge='-'`).
    pub moved_from_edge: Option<&'static str>,
}

/// A delivery that must not be delivered, and why.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RouteSkip {
    /// Paused, or addressed to a mailbox this service does not feed.
    Unknown,
    /// The address is paused.
    Paused,
}

impl RouteSkip {
    /// The token the ledger and the host verdict use.
    #[must_use]
    pub fn token(self) -> &'static str {
        match self {
            Self::Unknown => "unknown",
            Self::Paused => "paused",
        }
    }
}

/// Resolves one delivery before the host sees it.
pub trait Router: Send + Sync {
    /// The route, or the reason not to deliver.
    fn route(
        &mut self,
        delivery: &RawDelivery,
        envelope: &Envelope,
        fresh_session: &mut dyn FnMut() -> String,
    ) -> Result<DeliveryRoute, RouteSkip>;
}

/// The real router: the local store is the authority (binding, pause flag, thread ledger).
pub struct LocalRouter {
    service: ServiceConfig,
}

impl LocalRouter {
    /// A router over the mailbox the service feeds.
    #[must_use]
    pub fn new(service: ServiceConfig) -> Self {
        Self { service }
    }
}

impl Router for LocalRouter {
    fn route(
        &mut self,
        delivery: &RawDelivery,
        envelope: &Envelope,
        fresh_session: &mut dyn FnMut() -> String,
    ) -> Result<DeliveryRoute, RouteSkip> {
        let Some(home) = self.service.home.clone() else {
            return Err(RouteSkip::Unknown);
        };
        let layout = aimail_store::binding::BindingFile::at(home.clone());
        let want = delivery.email.trim().to_lowercase();
        let mut found = None;
        for (system, path, doc) in layout.scan_with_system("") {
            if doc.email() != want {
                continue;
            }
            if !doc.addresses_gateway(&self.service.base_url) {
                continue;
            }
            found = Some((system, path, doc));
            break;
        }
        let Some((system, path, doc)) = found else {
            return Err(RouteSkip::Unknown);
        };
        if doc.paused() {
            return Err(RouteSkip::Paused);
        }
        let store = aimail_store::Store::at(
            home.join("systems")
                .join(&system)
                .join(aimail_store::binding::BindingFile::dir_name(&want)),
        );
        let root = envelope.thread_id.clone();
        // E1 first: a reply to one of our own mails belongs with the session that sent it. Checked
        // before the thread ledger and, when it answers, without touching it: the thread's recorded
        // session is not rewritten by a delivery that did not follow the thread edge (the TS shared
        // router has the same shape).
        if let Some(direct) = direct_edge(&address_dir_of(&path), &envelope.payload) {
            let foreign = !direct.anchor.is_empty()
                && !self.service.anchor.is_empty()
                && direct.anchor != self.service.anchor;
            if foreign {
                return Ok(DeliveryRoute {
                    address: want,
                    binding_path: path.to_string_lossy().to_string(),
                    thread_root: root,
                    session_id: fresh_session(),
                    resolution: "anchor-moved",
                    moved_from: Some(direct.anchor.clone()),
                    moved_from_edge: Some("direct"),
                });
            }
            return Ok(DeliveryRoute {
                address: want,
                binding_path: path.to_string_lossy().to_string(),
                thread_root: root,
                session_id: direct.session_id.clone(),
                resolution: "direct",
                moved_from: None,
                moved_from_edge: None,
            });
        }
        let choice = store.resolve_thread(&root, &self.service.anchor, fresh_session);
        let (resolution, moved_from) = match choice.resolution {
            aimail_store::thread_ledger::ThreadResolution::New => ("new", None),
            aimail_store::thread_ledger::ThreadResolution::Followup => ("followup", None),
            aimail_store::thread_ledger::ThreadResolution::AnchorMoved => {
                ("anchor-moved", choice.moved_from)
            }
        };
        Ok(DeliveryRoute {
            address: want,
            binding_path: path.to_string_lossy().to_string(),
            thread_root: root,
            session_id: choice.session_id,
            resolution,
            moved_from,
            moved_from_edge: matches!(resolution, "anchor-moved").then_some("thread"),
        })
    }
}

/// The mailbox leaf (`<home>/systems/<sid>/<address>`) a binding file lives in.
fn address_dir_of(binding_path: &std::path::Path) -> std::path::PathBuf {
    binding_path
        .parent()
        .map(std::path::Path::to_path_buf)
        .unwrap_or_else(|| std::path::PathBuf::from("."))
}

/// The E1 fact: the session that sent the mail this one answers.
#[derive(Debug, Clone)]
pub struct DirectEdge {
    pub session_id: String,
    pub anchor: String,
}

/// The E1 fact: the session that sent the mail this one answers.
///
/// Read from the local record of the parent message — `direction=outbound` plus the session (and the
/// anchor) it was stamped with when it was sent. Both shipped SDKs answer this from the same file;
/// the difference is that the kernel now does it once for every host.
///
/// The parent id comes from the payload's `in_reply_to`, else the last `references` entry. Headers
/// are not consulted here because by this point the payload has been through the gateway, which
/// copies both fields into it.
fn direct_edge(address_dir: &std::path::Path, payload: &Value) -> Option<DirectEdge> {
    let parent = aimail_preprocess::headers::parent_message_id(payload, &Value::Null);
    if parent.is_empty() {
        return None;
    }
    let meta = aimail_store::meta::read(address_dir, &parent)?;
    if meta.get("direction").and_then(Value::as_str) != Some("outbound") {
        return None;
    }
    let session_id = meta
        .get("session_id")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    if session_id.is_empty() {
        return None;
    }
    Some(DirectEdge {
        session_id,
        anchor: meta
            .get("workspace_path")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string(),
    })
}

/// A router for callers with no local store: everything goes to the configured identity.
struct AllowAll {
    address: String,
}

impl Router for AllowAll {
    fn route(
        &mut self,
        _delivery: &RawDelivery,
        envelope: &Envelope,
        _fresh_session: &mut dyn FnMut() -> String,
    ) -> Result<DeliveryRoute, RouteSkip> {
        Ok(DeliveryRoute {
            address: self.address.clone(),
            binding_path: String::new(),
            thread_root: envelope.thread_id.clone(),
            session_id: String::new(),
            resolution: "new",
            moved_from: None,
            moved_from_edge: None,
        })
    }
}

/// What the host must do next.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    /// Hand this mail to an agent, then call [`PullService::feed`] with the verdict.
    ///
    /// The route is already resolved (binding, pause flag, thread/session): the host places the mail in
    /// `route.session_id` and does not re-derive any of it.
    Deliver {
        /// The preprocessed mail and its route. Boxed because the shape is much larger than the
        /// others and every `Step` would otherwise carry its size.
        delivery: Box<(Envelope, DeliveryRoute)>,
    },
    /// Wait this long (interruptibly), then call [`PullService::advance`] again.
    Idle(u64),
    /// The loop is over. `fatal` = the key was rejected; re-bind with an activation code.
    Stop {
        /// Short stable reason (`stopped` / `auth-fatal` / `link-closed`).
        reason: &'static str,
        /// Whether this group must be re-armed from scratch.
        fatal: bool,
    },
}

/// Counters, for the host's own reporting.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ServiceStats {
    /// Deliveries the host landed (acked).
    pub delivered: u64,
    /// Deliveries the gateway acknowledged.
    pub acked: u64,
    /// Deliveries the host declined for now (not acked).
    pub skipped: u64,
    /// Deliveries the host failed (not acked).
    pub failed: u64,
    /// Deliveries the verifier rejected (acked, rejection copy only).
    pub dropped: u64,
    /// Control mail consumed without reaching an agent (pings, pongs).
    pub intercepted: u64,
    /// Rounds the gateway failed (transport errors, not host failures).
    pub round_errors: u64,
}

/// What a finished round owes the state machine.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Owed {
    /// A poll round with this many deliveries.
    Poll(usize),
    /// A stream frame with this many deliveries.
    Frame(usize),
}

/// The loop, driven by the host one delivery at a time.
/// What a delivery verifier says about one mail.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerifyDrop {
    /// Stable reason (`signature_invalid`, `anchor_not_found`, …).
    pub reason: String,
    /// Human-readable detail for the audit line.
    pub detail: String,
    /// Ledger lines the verifier wants written.
    pub audit: Vec<String>,
}

/// The verifier's answer for one delivery.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerifyReport {
    /// `Some` means "do not deliver": the mail is acked and only the rejection copy remains.
    pub drop: Option<VerifyDrop>,
    /// Audit lines for every verdict (`did verify …`, `anchor …`), accepted or rejected.
    pub audit: Vec<String>,
    /// Stable verdict token (`accept` / `accept_warn` / `accept_flag` / `reject` / `absent` /
    /// `off`), when a DID was present or the verifier made a policy decision. This is written to
    /// the delivered payload so a host can tell verified mail from degraded mail.
    pub verdict: Option<String>,
    /// Stable reason token (`signature_invalid`, `chain_unavailable`, …), when there is one.
    pub reason: Option<String>,
    /// The authoritative signed body, set only when the signature verified (`accept`). The
    /// service replaces `payload.body` with this value before enrichment/delivery so the host and
    /// the local index never see unverified gateway-processed text as verified content.
    pub signed_body: Option<String>,
}

/// Inbound trust verdict hook (the pure verdict lives in `aimail-engine`).
pub trait DeliveryVerifier: Send + Sync {
    /// Open a sealed payload in place when the SDK holds the recipient key. Returns an error
    /// string when the payload is sealed but cannot be opened (the service drops it).
    fn open_sealed(&self, _envelope: &mut Envelope) -> Option<String> {
        None
    }

    /// Judge one preprocessed envelope.
    fn verify(&self, envelope: &Envelope) -> VerifyReport;
}

pub struct PullService<L: Link> {
    config: ServiceConfig,
    machine: PullMachine,
    link: L,
    router: Box<dyn Router>,
    verifier: Option<std::sync::Arc<dyn DeliveryVerifier>>,
    attachments: Box<dyn AttachmentSource>,
    profiles: Box<dyn ProfileSource>,
    pending: Vec<Effect>,
    queue: VecDeque<RawDelivery>,
    owed: Option<Owed>,
    landed: Vec<u64>,
    in_flight: Option<u64>,
    /// The address the in-flight delivery is for (the ledger line's owner).
    in_flight_email: Option<String>,
    /// The route of the last delivery handed to the host.
    ///
    /// Kept here, not in a binding: `feed_json` records the session the host used through it, and
    /// both bindings (napi / pyo3) must do that from the same state or one of them silently records
    /// no edge. It is also why `advance_json` and `feed_json` belong to the kernel rather than to a
    /// host.
    last_route: Option<DeliveryRoute>,
    seen: std::collections::BTreeSet<u64>,
    started: bool,
    tick_after_idle: bool,
    stopped: Option<(&'static str, bool)>,
    stats: ServiceStats,
    lines: Vec<String>,
    epoch: Instant,
}

impl<L: Link> PullService<L> {
    /// A service over one link.
    #[must_use]
    pub fn new(config: ServiceConfig, link: L) -> Self {
        let machine = PullMachine::new(config.limit, config.interval_ms).with_mode(config.mode);
        let router: Box<dyn Router> = if config.home.is_some() {
            Box::new(LocalRouter::new(config.clone()))
        } else {
            Box::new(AllowAll {
                address: config.identity.clone(),
            })
        };
        let attachments: Box<dyn AttachmentSource> = if config.home.is_some() {
            Box::new(HttpAttachments::new(config.clone()))
        } else {
            Box::new(NoAttachments)
        };
        let profiles: Box<dyn ProfileSource> = if config.home.is_some() {
            Box::new(HttpProfiles::new(config.clone()))
        } else {
            Box::new(NoProfiles)
        };
        Self {
            config,
            machine,
            link,
            router,
            verifier: None,
            attachments,
            profiles,
            pending: Vec::new(),
            queue: VecDeque::new(),
            owed: None,
            landed: Vec::new(),
            in_flight: None,
            in_flight_email: None,
            last_route: None,
            seen: std::collections::BTreeSet::new(),
            started: false,
            tick_after_idle: false,
            stopped: None,
            stats: ServiceStats::default(),
            lines: Vec::new(),
            epoch: Instant::now(),
        }
    }

    /// Install the inbound verifier (M2.4b). Without one the service delivers every mail.
    pub fn set_verifier(&mut self, verifier: std::sync::Arc<dyn DeliveryVerifier>) {
        self.verifier = Some(verifier);
    }

    /// Replace the attachment source (a host with its own store, and tests).
    #[must_use]
    pub fn with_attachments(mut self, source: Box<dyn AttachmentSource>) -> Self {
        self.attachments = source;
        self
    }

    /// Replace the profile source (a host with its own directory, and tests).
    #[must_use]
    pub fn with_profiles(mut self, source: Box<dyn ProfileSource>) -> Self {
        self.profiles = source;
        self
    }

    /// What this service sent through the link (tests read the scripted log).
    #[must_use]
    pub fn link_sends(&self) -> Vec<(String, String, String)> {
        self.link.sends()
    }

    /// The counters so far.
    #[must_use]
    pub fn stats(&self) -> ServiceStats {
        self.stats.clone()
    }

    /// Drain the ledger lines written so far (the host appends them or ignores them).
    pub fn drain_ledger(&mut self) -> Vec<String> {
        std::mem::take(&mut self.lines)
    }

    /// Ask the loop to stop at its next safe point.
    pub fn stop(&mut self) {
        self.stopped = Some(("stopped", false));
    }

    /// The next thing to do.
    ///
    /// Runs the loop until it needs the host (a delivery), a wait, or the end. Transport, decisions and
    /// bookkeeping all happen inside this call.
    pub fn advance(&mut self) -> Step {
        loop {
            if let Some((reason, fatal)) = self.stopped {
                return Step::Stop { reason, fatal };
            }
            // Tick on EVERY step, not only after a Sleep: while a stream is open there is no Sleep
            // effect, so an idle-driven tick never fired and the stream was never rotated. A delivery
            // inserted after the stream opened was then invisible until the gateway's own life ran
            // out (5 min) — the dsh "pending forever, no ack" shape. `tick()` is idempotent: rotating
            // once per STREAM_LIFE_SECS is all it can do.
            self.tick_after_idle = false;
            let tick_now = self.now_ms();
            self.pending.extend(self.machine.on(
                Event::Tick {
                    monotonic_ms: tick_now,
                },
                tick_now,
            ));
            while let Some(delivery) = self.queue.pop_front() {
                if self.in_flight.is_some() {
                    // One delivery at a time. Offering a second before the host has answered the
                    // first would overwrite `in_flight`; return it to the queue before `seen` or
                    // any preparation/fetch side effect happens.
                    self.queue.push_front(delivery);
                    return Step::Idle(1);
                }
                if !self.seen.insert(delivery.handle()) {
                    continue; // already offered in this run and not declined
                }
                // Routing happens before the host sees anything: a paused address or a foreign mailbox
                // is answered here, with no round-trip. The session id for a *new* thread is the host's
                // to create, so `fresh_session` hands back an empty one and `record_session` stores the
                // real id once the host has it.
                let mut prepared = match self.prepare(&delivery) {
                    Ok(prepared) => prepared,
                    Err(intercepted) => {
                        // Control mail: consumed (acked) but never handed to an agent. A ping is
                        // answered HERE, because there is no host in the loop for it any more — the
                        // gateway's keepalive expects a pong and would report the agent dead without
                        // one. A pong is simply recorded.
                        self.stats.intercepted = self.stats.intercepted.saturating_add(1);
                        self.landed.push(delivery.handle());
                        if let Intercepted::Ping { id, reply_to } = &intercepted {
                            let subject = format!("{PONG_PREFIX}{id}");
                            match self.link.send(reply_to, &subject, "") {
                                Ok(()) => self.lines.push("intercept ping (pong sent)".to_string()),
                                Err(error) => self
                                    .lines
                                    .push(format!("intercept ping (pong failed: {error})")),
                            }
                        } else {
                            self.lines
                                .push(format!("intercept {}", intercepted.token()));
                        }
                        continue;
                    }
                };
                let mut fresh = || String::new();
                if let Some(verifier) = &self.verifier {
                    if let Some(reason) = verifier.open_sealed(&mut prepared.envelope) {
                        self.landed.push(delivery.handle());
                        self.stats.dropped = self.stats.dropped.saturating_add(1);
                        self.lines.push(format!(
                            "sealed dropped {} reason={}",
                            prepared.envelope.message_id, reason
                        ));
                        continue;
                    }
                    let report = verifier.verify(&prepared.envelope);
                    self.lines.extend(report.audit.clone());
                    if let Some(drop) = report.drop {
                        // N33: a rejected mail is still landed (acked); only the audit copy and
                        // the ledger retain it.
                        self.landed.push(delivery.handle());
                        self.stats.dropped = self.stats.dropped.saturating_add(1);
                        self.lines.push(format!(
                            "did dropped {} reason={} detail={}",
                            prepared.envelope.message_id, drop.reason, drop.detail
                        ));
                        continue;
                    }
                    Self::apply_verification(&mut prepared.envelope, &report);
                }
                // H-01: enrichment must see the verified body, not an unverified gateway
                // rendition. H-02: nothing is written to the mailbox before this point.
                self.enrich(&mut prepared);
                match self.router.route(&delivery, &prepared.envelope, &mut fresh) {
                    Ok(route) => {
                        self.commit(&mut prepared);
                        let envelope = prepared.envelope;
                        self.in_flight = Some(delivery.handle());
                        self.in_flight_email = Some(envelope.delivery_email.clone());
                        // Remember where this mail went: `feed_json` records the session the host
                        // actually used against this route, and it must be the route this delivery
                        // was offered with (not one re-derived later).
                        self.last_route = Some(route.clone());
                        // Evidence that this mail entered the host's chain. The host-side
                        // preprocessing chain wrote it until S7 removed that chain; the kernel hands
                        // the delivery over, so the kernel writes the line that says so.
                        let payload = &envelope.payload;
                        let text = |key: &str| {
                            payload
                                .get(key)
                                .and_then(serde_json::Value::as_str)
                                .unwrap_or_default()
                                .to_string()
                        };
                        append_ledger(
                            &self.config,
                            &envelope.delivery_email,
                            serde_json::json!({
                                "ts": iso_now(),
                                "event": "inbound",
                                "from": text("from"),
                                "to": text("to"),
                                "subject": text("subject"),
                            }),
                        );
                        return Step::Deliver {
                            delivery: Box::new((envelope, route)),
                        };
                    }
                    Err(skip) => {
                        self.seen.remove(&delivery.handle());
                        self.stats.skipped = self.stats.skipped.saturating_add(1);
                        self.lines.push(format!("skip {}", skip.token()));
                        // The mail stays pending server-side (a skip is never acked, §8.3) and the
                        // link re-offers it on the next frame or poll — that is "next round".
                        // Re-offering it inside THIS call made `advance()` spin on the same row
                        // forever: the host never got a step back, so it could not pace, log or stop,
                        // and every later mail stayed invisible behind the skipped one (measured
                        // 2026-12-04: an address the router could not resolve hung the whole pull for
                        // 15 min while the gateway re-sent that mail on every stream rotation). One
                        // Idle per skipped delivery hands the round back to the host, which owns the
                        // clock; `seen` was cleared above, so the re-offer is not suppressed.
                        return Step::Idle(self.config.interval_ms.max(1_000));
                    }
                }
            }
            if let Some(owed) = self.owed.take() {
                self.finish_round(owed);
                continue;
            }
            if !self.started {
                self.started = true;
                let now = self.now_ms();
                self.pending.extend(self.machine.on(Event::Start, now));
                continue;
            }
            if self.pending.is_empty() {
                // Nothing pending: in stream mode that means "read the next frame"; otherwise the loop
                // has nothing to do until the interval elapses.
                if self.machine.state.mode == Mode::Stream
                    && self.machine.state.stream_opened_at.is_some()
                {
                    let event = match self.link.next_frame() {
                        Frame::Mail { deliveries } => {
                            if deliveries.is_empty() {
                                Event::StreamFrame { mails: 0 }
                            } else {
                                self.queue.extend(deliveries.iter().cloned());
                                self.owed = Some(Owed::Frame(deliveries.len()));
                                continue;
                            }
                        }
                        Frame::Ping => Event::StreamFrame { mails: 0 },
                        Frame::Closed { reason } => Event::StreamDropped { reason },
                        Frame::Rotated => Event::StreamRotated,
                        Frame::PingTimeout => Event::PingTimeout,
                    };
                    let now = self.now_ms();
                    self.pending.extend(self.machine.on(event, now));
                    continue;
                }
                return Step::Idle(self.config.interval_ms);
            }
            let effect = self.pending.remove(0);
            if let Some(step) = self.apply(effect) {
                return step;
            }
        }
    }

    /// Record which session a delivery landed in (the host created it, the ledger keeps it).
    ///
    /// The thread root and the anchor come from the route, so a caller cannot record an edge under a
    /// different anchor than the one it was routed with.
    pub fn record_session(&self, route: &DeliveryRoute, session_id: &str) -> bool {
        let (false, false) = (route.thread_root.is_empty(), route.binding_path.is_empty()) else {
            return false;
        };
        // Same base the router reads from (`systems/<sid>/<addr>`): writing under `home` put the edge
        // at `<home>/anchor/…`, so every later delivery read None and no re-rank could be recorded
        // (measured 2026-12-04: the S8 probe found 0 `anchor/*/*.json` while deliveries were acked).
        let store =
            aimail_store::Store::at(address_dir_of(std::path::Path::new(&route.binding_path)));
        let edge = aimail_store::thread_ledger::ThreadEdge {
            root: route.thread_root.clone(),
            anchor: self.config.anchor.clone(),
            workspace_path: String::new(),
            session_id: session_id.to_string(),
            updated_at: String::new(),
        };
        store.write_thread_edge(&edge)
    }

    /// Take the host's verdict for the delivery [`Step::Deliver`] just returned.
    pub fn feed(&mut self, verdict: &aimail_types::HostVerdict) {
        if verdict.requires_ack() {
            if let Some(id) = self.in_flight.take() {
                // The ack's evidence line is written here, not by the host: the ledger is the SDK's
                // record and L2 reads it as the verdict, so its wording cannot live in two loops.
                if let Some(email) = self.in_flight_email.clone() {
                    append_ledger(
                        &self.config,
                        &email,
                        serde_json::json!({
                            "ts": iso_now(),
                            "event": "ack",
                            "delivery_id": id,
                            "acked": 1,
                        }),
                    );
                }
                self.landed.push(id);
            }
            self.stats.delivered = self.stats.delivered.saturating_add(1);
        } else if matches!(verdict, aimail_types::HostVerdict::Skipped { .. }) {
            // Deliberate decline (paused / unknown target): the mail stays pending server-side and is
            // offered again next round — never acked, or it would be lost.
            self.stats.skipped = self.stats.skipped.saturating_add(1);
            if let Some(id) = self.in_flight.take() {
                self.seen.remove(&id);
            }
        } else {
            self.stats.failed = self.stats.failed.saturating_add(1);
            if let Some(id) = self.in_flight.take() {
                self.seen.remove(&id);
            }
        }
    }

    /// The next step, as the JSON every binding prints.
    ///
    /// The shape lives in the kernel, not in each binding: napi and pyo3 must answer the same bytes
    /// for the same event, or a host that was written against one binding misreads the other. The
    /// route of a delivery is already remembered by [`Self::advance`], so [`Self::feed_json`] can
    /// record the session the host reports.
    #[must_use]
    pub fn advance_json(&mut self) -> String {
        match self.advance() {
            Step::Deliver { delivery } => {
                let (envelope, route) = *delivery;
                serde_json::json!({
                    "step": "deliver",
                    // The same keys the Python binding prints: one JSON shape for one event, so a
                    // host cannot read `deliveryId` here and `delivery_id` there.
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
            Step::Idle(ms) => serde_json::json!({ "step": "idle", "ms": ms }).to_string(),
            Step::Stop { reason, fatal } => {
                serde_json::json!({ "step": "stop", "reason": reason, "fatal": fatal }).to_string()
            }
        }
    }

    /// The host's answer for the delivery `advance_json` returned, from its JSON form.
    ///
    /// Accepts exactly what [`Self::feed`] accepts plus the `session_id` the host chose, and records
    /// that session on the route of the last delivery. Parsing belongs here so both bindings accept
    /// the same vocabulary (and reject the same unknown status).
    pub fn feed_json(&mut self, verdict_json: &str) -> Result<(), String> {
        let parsed: Value = serde_json::from_str(verdict_json)
            .map_err(|error| format!("verdict is not valid JSON: {error}"))?;
        let text = |key: &str| {
            parsed
                .get(key)
                .and_then(Value::as_str)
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
            other => return Err(format!("unknown verdict status {other:?}")),
        };
        let session = text("session_id");
        if let (Some(route), false) = (self.last_route.clone(), session.is_empty()) {
            self.record_session(&route, &session);
        }
        self.feed(&verdict);
        Ok(())
    }

    /// The counters, as the JSON every binding prints.
    #[must_use]
    pub fn stats_json(&self) -> String {
        let stats = self.stats();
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

    /// Parse a delivery and fetch its attachment bytes into memory without writing the mailbox.
    ///
    /// This is deliberately I/O-light: no attachment is saved, no meta/snapshot is written and no
    /// search row is inserted. Verification and routing run on this provisional form; only an
    /// accepted delivery reaches [`Self::commit`], the first function allowed to write mailbox
    /// content.
    fn prepare(&mut self, delivery: &RawDelivery) -> Result<PreparedDelivery, Intercepted> {
        let text = |value: &Value, key: &str| -> String {
            value
                .get(key)
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string()
        };
        let mut payload = match &delivery.body {
            Value::Object(_) => delivery.body.clone(),
            Value::String(raw) => match serde_json::from_str::<Value>(raw) {
                Ok(Value::Object(object)) => Value::Object(object),
                _ => json!({ "body": raw }),
            },
            other => json!({ "body": other }),
        };
        let subject = text(&payload, "subject");
        // The group service has one representative identity, but a delivery belongs to a specific
        // address. Every per-mail operation (store, payload identity, attachment permissions) must
        // use the delivery's address; the representative is only the group's pull credential.
        let identity = if delivery.email.trim().is_empty() {
            self.config.identity.clone()
        } else {
            delivery.email.clone()
        };
        // D-3: a new approval invalidates the in-memory agent signature. The value itself is
        // fetched lazily from whoami on the next send; nothing is parsed out of this mail.
        if subject.trim() == "[AIMail] Persona applied" {
            aimail_host::signature_cache::invalidate(&identity);
        }
        // 1. control mail terminates here: the agent must not run for a keepalive.
        if let Some(id) = subject.trim().strip_prefix(PING_PREFIX) {
            return Err(Intercepted::Ping {
                id: id.trim().to_string(),
                reply_to: text(&payload, "from"),
            });
        }
        if let Some(id) = subject.trim().strip_prefix(PONG_PREFIX) {
            return Err(Intercepted::Pong {
                id: id.trim().to_string(),
            });
        }

        // The headers the gateway attached ride along with the payload (step 4–6).
        let headers = delivery.headers.clone();
        let header_text = |key: &str| -> String {
            headers
                .as_object()
                .and_then(|object| {
                    object
                        .iter()
                        .find(|(name, _)| name.eq_ignore_ascii_case(key))
                        .and_then(|(_, value)| value.as_str())
                })
                .unwrap_or("")
                .to_string()
        };
        // The mail's id, without the angle brackets a header carries. The *file-name* form
        // (`sanitize_message_id`) is derived where a path is built, not here: a payload that carried
        // `a_b` instead of `a@b` would stop matching the message it belongs to.
        let message_id = {
            let from_payload = text(&payload, "message_id");
            let chosen = if from_payload.is_empty() {
                header_text("message-id")
            } else {
                from_payload
            };
            let bare = chosen.trim().trim_start_matches('<').trim_end_matches('>');
            bare.trim().to_string()
        };
        if let Some(object) = payload.as_object_mut() {
            // The id is normalised *here*, once: a `References` header keeps its brackets, a file
            // name cannot, and two SDKs used to disagree about which form the payload carried.
            object.insert("message_id".to_string(), json!(message_id.clone()));
            object.insert("my_aimail_addr".to_string(), json!(identity.clone()));
        }

        // Attachments are the slow half (downloads) and the chain is the fast half. At this stage
        // only the bytes are fetched, into memory; they are hashed/verified before any of them can
        // reach the mailbox store.
        let target = self.config.home.clone().map(|home| {
            let mail_dir = self.mail_dir(&home, &identity);
            let month = self.config.month.clone().unwrap_or_else(local_month);
            (mail_dir, month)
        });
        let plan = target.as_ref().map(|(mail_dir, month)| {
            aimail_preprocess::attachments::plan(mail_dir, month, &payload)
        });
        let fetched: Vec<Option<Vec<u8>>> = match plan.as_ref() {
            Some(plan) if !plan.items.is_empty() => {
                let source = &*self.attachments;
                let fetch_identity = identity.clone();
                let items = &plan.items;
                let workers = items.len().min(4);
                std::thread::scope(|scope| {
                    let handles: Vec<_> = (0..workers)
                        .map(|worker| {
                            let worker_identity = fetch_identity.clone();
                            scope.spawn(move || {
                                items
                                    .iter()
                                    .enumerate()
                                    .skip(worker)
                                    .step_by(workers)
                                    .map(|(index, item)| {
                                        (
                                            index,
                                            source.fetch(&worker_identity, &item.id).ok().filter(
                                                |bytes| bytes.len() <= MAX_ATTACHMENT_BYTES,
                                            ),
                                        )
                                    })
                                    .collect::<Vec<_>>()
                            })
                        })
                        .collect();
                    let mut out: Vec<Option<Vec<u8>>> = vec![None; items.len()];
                    for handle in handles {
                        if let Ok(chunk) = handle.join() {
                            for (index, result) in chunk {
                                out[index] = result;
                            }
                        }
                    }
                    out
                })
            }
            _ => Vec::new(),
        };

        Ok(PreparedDelivery {
            envelope: Envelope {
                delivery_id: delivery.handle(),
                delivery_email: delivery.email.clone(),
                payload,
                message_id,
                address: String::new(),
                persona: String::new(),
                sys_name: String::new(),
                recipients_text: String::new(),
                ctx: std::collections::BTreeMap::new(),
                thread_id: String::new(),
                thread_summary: None,
                prompt: "",
                role_prompt: String::new(),
                attachment_dir: None,
                attachments: Vec::new(),
                attachments_md: Vec::new(),
                attachment_bytes: fetched,
            },
            plan,
            target,
            headers,
            identity,
        })
    }

    /// Enrich a verified delivery without writing mailbox content.
    ///
    /// This runs after the service has applied the verifier's body choice, so every derived field
    /// (`mentioned`, prompt channel, role prompt) is computed from the authoritative signed body.
    fn enrich(&self, prepared: &mut PreparedDelivery) {
        let identity = prepared.identity.clone();
        let headers = prepared.headers.clone();

        // Step 10: the batch contact lookup, before the attachment commit — the shipped order.
        // A failure here is non-fatal by contract (a mail without profiles is still answerable), so
        // the chain keeps going and simply injects nothing.
        let addresses = aimail_preprocess::contacts::batch_addresses(&prepared.envelope.payload);
        if !addresses.is_empty() {
            if let Ok(Some(contacts)) = self.profiles.fetch(&addresses) {
                aimail_preprocess::contacts::inject(&mut prepared.envelope.payload, &contacts);
            }
        }

        let mail_dir = prepared.target.as_ref().map(|(dir, _)| dir.clone());
        let chain = self.chain(
            &mut prepared.envelope.payload,
            &headers,
            mail_dir.as_deref(),
            &identity,
        );
        prepared.envelope.address = chain.address.profile;
        prepared.envelope.persona = chain.address.persona;
        prepared.envelope.sys_name = chain.address.sys_name;
        prepared.envelope.recipients_text = chain.recipients_text;
        prepared.envelope.ctx = chain.ctx;
        prepared.envelope.thread_id = chain.thread_id;
        prepared.envelope.thread_summary = chain.thread_summary;
        prepared.envelope.prompt = chain.hit_token;
        prepared.envelope.role_prompt = chain.role_prompt;
    }

    /// Persist a verified, routable delivery: attachments, meta, snapshot and FTS row.
    ///
    /// This is the only point after verification that may write mail content. Rejected verifier
    /// verdicts and skipped routes never reach this function.
    fn commit(&mut self, prepared: &mut PreparedDelivery) {
        let identity = prepared.identity.clone();
        let message_id = prepared.envelope.message_id.clone();
        if let (Some((mail_dir, month)), Some(plan)) =
            (prepared.target.clone(), prepared.plan.clone())
        {
            if !plan.is_empty() {
                prepared.envelope.attachment_dir = Some(plan.directory.clone());
            }
            let mut attachments: Vec<std::path::PathBuf> = Vec::new();
            let mut attachments_md: Vec<Value> = Vec::new();
            // Saving and markdown twins are serial on purpose: they are local, and they must keep
            // the payload's order. Only the downloads were worth overlapping.
            for (index, item) in plan.items.iter().enumerate() {
                let Some(bytes) = prepared
                    .envelope
                    .attachment_bytes
                    .get(index)
                    .and_then(|bytes| bytes.as_deref())
                else {
                    self.lines
                        .push(format!("attachment {} not fetched", item.filename));
                    continue;
                };
                let path = match aimail_store::attachments::save(
                    &mail_dir,
                    &month,
                    &message_id,
                    &item.filename,
                    bytes,
                ) {
                    Ok(path) => path,
                    Err(error) => {
                        self.lines
                            .push(format!("attachment {} not saved: {error}", item.filename));
                        continue;
                    }
                };
                // Textual files are inlined from their final (post-seal) bytes; a document goes
                // through the kernel's converter — either way the host never converts anything.
                let twin =
                    aimail_preprocess::attachments::markdown_twin_text(&item.filename, bytes)
                        .or_else(|| {
                            aimail_preprocess::attachments::converted_markdown(
                                &item.filename,
                                bytes,
                            )
                        });
                if let Some(twin) = twin {
                    attachments_md.push(twin);
                }
                attachments.push(path);
            }
            if let Some(object) = prepared.envelope.payload.as_object_mut() {
                if !attachments_md.is_empty() {
                    object.insert(
                        "attachments_md".to_string(),
                        Value::Array(attachments_md.clone()),
                    );
                }
                if !attachments.is_empty() {
                    object.insert(
                        "attachments".to_string(),
                        Value::Array(
                            attachments
                                .iter()
                                .map(|path| json!(path.to_string_lossy()))
                                .collect(),
                        ),
                    );
                }
            }
            prepared.envelope.attachments = attachments;
            prepared.envelope.attachments_md = attachments_md;
        }

        if let Some(home) = self.config.home.clone() {
            self.record_inbound(
                &home,
                &identity,
                &prepared.envelope.payload,
                &message_id,
                &prepared.envelope.thread_id,
            );
        }
        prepared.envelope.attachment_bytes.clear();
    }

    /// Put the verifier's decision and the authoritative signed body into the delivered payload.
    ///
    /// H-01: the body the host reads (and the body the FTS index stores) is the signed bytes, not
    /// the gateway's possibly transformed rendition. M-02: the verdict/reason travel with the
    /// payload so a host can tell `verified` from `degraded`/`facilitated` mail.
    fn apply_verification(envelope: &mut Envelope, report: &VerifyReport) {
        let Some(object) = envelope.payload.as_object_mut() else {
            return;
        };
        if let Some(verdict) = &report.verdict {
            object.insert("did_verdict".to_string(), Value::String(verdict.clone()));
        }
        if let Some(reason) = &report.reason {
            object.insert("did_reason".to_string(), Value::String(reason.clone()));
        }
        if let Some(body) = &report.signed_body {
            object.insert("body".to_string(), Value::String(body.clone()));
        }
    }

    /// The CPU half of the chain: persona, recipients, thread, context, role prompt.
    ///
    /// Split out so it can run while the attachment downloads are in flight — it touches only the
    /// payload, the headers and the store, never the network.
    fn chain(
        &self,
        payload: &mut Value,
        headers: &Value,
        mail_dir: Option<&std::path::Path>,
        identity: &str,
    ) -> ChainOut {
        let text = |payload: &Value, key: &str| -> String {
            payload
                .get(key)
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string()
        };
        let to = text(payload, "to");
        let mut address = aimail_preprocess::enrich::parse_address(&to, &self.config.system_name);
        if !self.config.host_context.personas_supported {
            address.persona.clear();
        }
        if let Some(object) = payload.as_object_mut() {
            object.insert("persona".to_string(), json!(address.persona));
            object.insert("sys_name".to_string(), json!(address.sys_name));
        }
        // Steps 4–9: the recipients in display form (the headers carry the names), the `sender` line,
        // and the two "aimed at us" facts. They land in the payload because that is the document the
        // model reads — a host that forwards only `payload` must not lose them.
        let me = identity.to_string();
        let _ = aimail_preprocess::headers::apply(
            payload,
            headers,
            &me,
            &address.profile,
            &self.config.system_name,
        );
        let recipients_text = aimail_preprocess::enrich::recipients_text(payload);

        let mut thread_summary = None;
        let mut thread_id = String::new();
        if let Some(dir) = mail_dir {
            aimail_preprocess::thread::preload(payload, dir);
            thread_summary = payload
                .get("thread_summary")
                .and_then(Value::as_str)
                .map(str::to_string);
            thread_id = aimail_ident::thread_root(payload, headers);
            if thread_id.is_empty() {
                thread_id = aimail_preprocess::thread::thread_id(payload);
            }
        }

        let ctx = aimail_preprocess::enrich::build_ctx(payload, &self.config.host_context);
        let hit = aimail_preprocess::prompt_chain::classify(payload, headers);
        // The MAILBOX, not the persona: the address-level override lives at
        // `systems/<sid>/<dir_name(address)>/role_prompt`, so a persona there searched a directory that
        // is never a mailbox and the override was silently ignored.
        let mailbox = {
            let resolved = text(payload, "my_aimail_addr");
            if resolved.is_empty() {
                identity.to_string()
            } else {
                resolved
            }
        };
        let role_prompt = if let Some(home) = self.config.home.clone() {
            let lookup = aimail_preprocess::roles::read_role(
                &home,
                &self.config.system_id,
                &mailbox,
                // The FILE name, not the ledger token: the tokens are `role-calibrator`/`board`/
                // `gateway-header` while the files are `role_calibrator.md`/`<board_role>.md`/
                // `<role>.md`, so passing the token silently loaded nothing (a miss is deliberately
                // empty), which is why a persona calibration turn never saw its prompt.
                hit.role_file().unwrap_or(""),
                hit.allows_common(),
            );
            aimail_preprocess::enrich::fill_template(&lookup.text, &ctx)
        } else {
            String::new()
        };
        // The role prompt is part of the document the model reads, under the name the shipped
        // implementations use. The envelope carries it too (a host may want it on its own), but a
        // host that forwards only `payload` must not lose it.
        if !role_prompt.is_empty() {
            if let Some(object) = payload.as_object_mut() {
                object.insert("_role_prompt".to_string(), json!(role_prompt.clone()));
            }
        }
        ChainOut {
            address,
            recipients_text,
            ctx,
            hit_token: hit.token(),
            thread_id,
            thread_summary,
            role_prompt,
        }
    }

    /// Step 14c: the inbound record — local meta (always), then the agent-visible snapshot and its
    /// search row (both gated by the binding's `save_raw_snapshots`, default on).
    ///
    /// Parity with `store_inbound_message`: the meta write is a **reply-chain dependency**, so it
    /// happens even when snapshots are off; a failure in any part is logged to the ledger lines and
    /// never fails the delivery (an unsearchable mail is still a mail).
    fn record_inbound(
        &mut self,
        home: &std::path::Path,
        identity: &str,
        payload: &Value,
        message_id: &str,
        thread_id: &str,
    ) {
        if message_id.is_empty() {
            return;
        }
        let mail_dir = self.mail_dir(home, identity);
        let Some(address_dir) = mail_dir.parent().map(std::path::Path::to_path_buf) else {
            return;
        };
        let store = aimail_store::Store::at(address_dir.clone());
        let now = iso_now();

        // 1) meta — always.
        if let Some(relative) = aimail_store::meta::rel_path(message_id) {
            let references = payload.get("references").cloned().unwrap_or(Value::Null);
            let document = aimail_store::meta::local_meta_payload(
                message_id,
                &references,
                identity,
                "inbound",
                &now,
            );
            match serde_json::to_vec_pretty(&document) {
                Ok(bytes) => {
                    if let Err(error) =
                        aimail_store::private::write_text(&address_dir.join(relative), &bytes)
                    {
                        self.lines
                            .push(format!("inbound meta not written: {error}"));
                    }
                }
                Err(error) => self
                    .lines
                    .push(format!("inbound meta not encoded: {error}")),
            }
        }

        // 2) the snapshot, then 3) its row — both gated, in that order (the index describes a file
        // that is already on disk, which is what search's scanner fallback assumes).
        if !self.save_raw_snapshots(home, identity) {
            return;
        }
        let month = self.config.month.clone().unwrap_or_else(local_month);
        let path = store.snapshot_path(
            &month,
            aimail_store::snapshot::Direction::Inbound,
            message_id,
        );
        let sealed_store = std::env::var("AIMAIL_STORE")
            .map(|value| value.eq_ignore_ascii_case("sealed"))
            .unwrap_or(false)
            && payload.get("sealed_storage").is_some();
        let stored_payload = if sealed_store {
            let mut stored = payload.clone();
            if let Some(object) = stored.as_object_mut() {
                if let Some(envelope) = object
                    .get("sealed_storage")
                    .and_then(|sealed| sealed.get("envelope"))
                    .and_then(Value::as_str)
                    .map(str::to_string)
                {
                    object.insert("body".to_string(), Value::String(envelope));
                }
                if let Some(did) = object
                    .get_mut("did")
                    .and_then(serde_json::Value::as_object_mut)
                {
                    did.remove("body_signed");
                }
                object.remove("signature");
                object.insert(
                    "store_mode".to_string(),
                    Value::String("sealed".to_string()),
                );
            }
            Some(stored)
        } else {
            None
        };
        let written = path
            .parent()
            .ok_or_else(|| "the snapshot has no directory".to_string())
            .and_then(|parent| {
                aimail_store::create_private_dirs(parent).map_err(|error| error.to_string())
            })
            .and_then(|()| {
                serde_json::to_vec_pretty(stored_payload.as_ref().unwrap_or(payload))
                    .map_err(|error| error.to_string())
            })
            .and_then(|bytes| {
                aimail_store::write_private(&path, &bytes).map_err(|error| error.to_string())
            });
        if let Err(error) = written {
            self.lines
                .push(format!("inbound snapshot not written: {error}"));
            return;
        }
        if sealed_store {
            return;
        }
        let text = |key: &str| -> String {
            payload
                .get(key)
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string()
        };
        let row = aimail_store::search::IndexRow {
            mid: message_id.to_string(),
            direction: "inbound".to_string(),
            ts: {
                let stamp = text("ts");
                if stamp.is_empty() {
                    text("date")
                } else {
                    stamp
                }
            },
            subject: text("subject"),
            from_addr: {
                let sender = text("sender");
                if sender.is_empty() {
                    text("from")
                } else {
                    sender
                }
            },
            to_json: payload.get("to").map(normalise_to).unwrap_or_default(),
            body: text("body"),
            att_text: attachment_text(payload),
            // Empty on purpose: the shipped inbound row carries no thread id at index time
            // (`store_inbound_message` passes `thread_id=""`), and search reads the thread from the
            // record it fetches. Writing `thread_id` here would change existing search results.
            thread_id: String::new(),
        };
        if let Err(error) = aimail_store::search::index_row(&store.mail_dir(), &row) {
            self.lines.push(format!("inbound row not indexed: {error}"));
        }
        let _ = thread_id;
    }

    /// Whether this mailbox keeps raw snapshots: the binding's own switch, default on.
    fn save_raw_snapshots(&self, home: &std::path::Path, identity: &str) -> bool {
        let layout = aimail_store::binding::BindingFile::at(home.to_path_buf());
        let path = layout.path_for(&self.config.system_id, identity);
        let Ok(bytes) = std::fs::read(&path) else {
            return true;
        };
        let Ok(document) = aimail_store::binding::BindingDoc::parse(&bytes) else {
            return true;
        };
        !matches!(
            document
                .text("save_raw_snapshots")
                .trim()
                .to_ascii_lowercase()
                .as_str(),
            "false" | "0" | "off" | "no"
        )
    }

    /// Record a successful pull/ack for `did status` (`api_access.last_success`).
    fn record_api_success(&self, kind: &str) {
        let Some(home) = self.config.home.as_deref() else {
            return;
        };
        let leaf = home.join("systems").join(&self.config.system_id).join(
            aimail_store::binding::BindingFile::dir_name(&self.config.identity),
        );
        let path = leaf.join("did").join("api_access.json");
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

    /// The address's mail directory inside the aimail home.
    fn mail_dir(&self, home: &std::path::Path, identity: &str) -> std::path::PathBuf {
        // Multi-address pull groups deliberately run without a pinned system id. Resolve it from
        // the address binding instead of writing under `systems/<empty>/…`; the delivery address,
        // not the group representative, owns the mail leaf.
        let system_id = if self.config.system_id.trim().is_empty() {
            aimail_store::binding::BindingFile::at(home)
                .scan_with_system("")
                .into_iter()
                .find(|(_, _, doc)| doc.email() == identity.trim().to_ascii_lowercase())
                .map(|(system, _, _)| system)
                .unwrap_or_else(|| "_unassigned".to_string())
        } else {
            self.config.system_id.clone()
        };
        home.join("systems")
            .join(aimail_store::binding::BindingFile::system_dir_name(
                &system_id,
            ))
            .join(aimail_store::binding::BindingFile::dir_name(identity))
            .join("mail")
    }

    fn apply(&mut self, effect: Effect) -> Option<Step> {
        match effect {
            Effect::Probe => {
                let event = match self.link.probe() {
                    ProbeAnswer::Stream { content_type } => Event::ProbeAccepted { content_type },
                    ProbeAnswer::Refused { reason, status } => {
                        if matches!(status, Some(401 | 403)) {
                            self.lines.push(format!("probe auth refused: {reason}"));
                            Event::ProbeAuthFailed { reason }
                        } else {
                            Event::ProbeRejected { reason }
                        }
                    }
                };
                let now = self.now_ms();
                self.pending.extend(self.machine.on(event, now));
                None
            }
            Effect::OpenStream => {
                let event = match self.link.open_stream() {
                    StreamAnswer::Opened => Event::StreamAccepted,
                    StreamAnswer::Refused { reason, status } => {
                        if matches!(status, Some(401 | 403)) {
                            self.lines.push(format!("stream auth refused: {reason}"));
                            Event::StreamAuthFailed { reason }
                        } else {
                            Event::StreamDropped { reason }
                        }
                    }
                };
                let now = self.now_ms();
                self.pending.extend(self.machine.on(event, now));
                None
            }
            Effect::Poll { limit } => {
                match self.link.poll(limit) {
                    PollAnswer::Mail { deliveries } => {
                        self.queue.extend(deliveries.iter().cloned());
                        self.owed = Some(Owed::Poll(deliveries.len()));
                        self.record_api_success("did_pull");
                    }
                    PollAnswer::Empty => {
                        self.record_api_success("did_pull");
                        let now = self.now_ms();
                        self.pending.extend(self.machine.on(Event::PollEmpty, now));
                    }
                    PollAnswer::Occupied { wait_ms } => {
                        let now = self.now_ms();
                        self.pending
                            .extend(self.machine.on(Event::SlotOccupied { wait_ms }, now));
                    }
                    PollAnswer::Failed { reason, auth } => {
                        if !auth {
                            self.stats.round_errors = self.stats.round_errors.saturating_add(1);
                        }
                        let now = self.now_ms();
                        self.pending
                            .extend(self.machine.on(Event::PollFailed { reason, auth }, now));
                    }
                }
                None
            }
            Effect::Sleep { ms, .. } => {
                self.tick_after_idle = true;
                Some(Step::Idle(ms))
            }
            Effect::Ledger { template, fields } => {
                let borrowed: Vec<(&str, &str)> =
                    fields.iter().map(|(k, v)| (*k, v.as_str())).collect();
                let line = template.render(&borrowed);
                // The ledger is the address's own file: written here, so a host cannot drop it and a
                // test can still read what happened. The in-memory copy is for callers without a home.
                if let Some(home) = self.config.home.clone() {
                    let store = aimail_store::Store::at(
                        home.join("systems").join(&self.config.system_id).join(
                            aimail_store::binding::BindingFile::dir_name(&self.config.identity),
                        ),
                    );
                    let _ = store.append_ledger(&serde_json::json!({
                        "ts": wall_clock_ms(),
                        "line": line,
                    }));
                }
                self.lines.push(line);
                None
            }
            Effect::Stop { fatal, why } => {
                self.stopped = Some((why, fatal));
                Some(Step::Stop { reason: why, fatal })
            }
        }
    }

    /// Close a round: ack what landed, then tell the machine how it went.
    fn finish_round(&mut self, owed: Owed) {
        // What the machine must hear is what LANDED, not what was offered. A round whose deliveries
        // were all skipped (paused/foreign address) offered mail but landed none; reporting it as
        // "busy" makes the machine skip its own interval and re-poll at network speed forever (§8.2
        // requires an interval on the poll leg, §8.3 keeps the mail pending for the next round).
        let landed = u32::try_from(self.landed.len()).unwrap_or(u32::MAX) as usize;
        if !self.landed.is_empty() {
            let ids = std::mem::take(&mut self.landed);
            for chunk in ids.chunks(500) {
                match self.link.ack(chunk) {
                    Ok(count) => {
                        self.stats.acked = self.stats.acked.saturating_add(count);
                        self.lines.push(format!("ack {count} id(s)"));
                        self.record_api_success("ack");
                        // The gateway may acknowledge fewer rows than asked (§8.3: out-of-scope ids
                        // are silently 0). The un-acked tail must be re-offered, not forgotten.
                        for id in chunk
                            .iter()
                            .skip(usize::try_from(count).unwrap_or(usize::MAX))
                        {
                            self.forget(*id);
                        }
                    }
                    Err(detail) => {
                        self.lines.push(format!("ack failed: {detail}"));
                        // A failed ack leg (403 anchor_*, timeout) leaves the mail pending on the
                        // gateway. Keeping these ids in `seen` ghosted the delivery for the life of
                        // the process — the delivery was never acked, never re-offered, and the
                        // gateway kept it forever. At-least-once is the contract (§8.3, idempotency
                        // §9.1), so the next round must offer them again.
                        for id in chunk {
                            self.forget(*id);
                        }
                    }
                }
            }
        }
        let event = match owed {
            Owed::Poll(_) => Event::PollDelivered { mails: landed },
            Owed::Frame(_) => Event::StreamFrame { mails: landed },
        };
        let now = self.now_ms();
        self.pending.extend(self.machine.on(event, now));
    }

    /// Forget an offered delivery so the next round may offer it again (an ack that did not land).
    fn forget(&mut self, id: u64) {
        self.seen.remove(&id);
    }

    fn now_ms(&self) -> u64 {
        u64::try_from(self.epoch.elapsed().as_millis()).unwrap_or(u64::MAX)
    }
}

/// The real link: HTTP + SSE, with signing, through the kernel's own client.
///
/// The host never sees a socket, a header or a frame — which is the point of the boundary: an adapter that
/// still signs or parses is an adapter that can disagree with this one.
pub struct HttpLink {
    config: ServiceConfig,
    stream: Mutex<Option<StreamResponse>>,
    reader: Mutex<SseReader>,
    /// Events already parsed from one TCP chunk but not yet consumed. `next_frame` returns one at
    /// a time; dropping the rest of a chunk (ping followed by mail(s)) is not allowed.
    events: Mutex<VecDeque<SseEvent>>,
}

impl HttpLink {
    /// A link for one address.
    #[must_use]
    pub fn new(config: ServiceConfig) -> Self {
        Self {
            config,
            stream: Mutex::new(None),
            reader: Mutex::new(SseReader::new()),
            events: Mutex::new(VecDeque::new()),
        }
    }

    fn http(&self) -> HttpConfig {
        HttpConfig::new(self.config.base_url.clone()).with_timeout_ms(self.config.timeout_ms)
    }

    /// The v1 signature plus the identity and anchor headers (the free function, for one rule).
    fn headers(&self, method: &str, path: &str, body: &[u8]) -> Vec<(String, String)> {
        signed_headers(&self.config, method, path, body)
    }
}

/// The v1 signature plus the identity and anchor headers, for a caller outside this module.
///
/// The rule is one rule: a leg that assembles its own headers would drift from this one, and a
/// signature that disagrees with the gateway's is a 401 nobody can debug. Exposed so the bindings
/// can compose a tool call (the welcome mail, a send) without re-deriving it.
/// The same headers, with the caller's own additions merged last (a host's `X-Aimail-Client-Id`).
///
/// `extra` is a JSON object of strings; a non-object is ignored rather than fatal — the headers are
/// a convenience over a request that is already signed by the key.
#[must_use]
#[allow(clippy::too_many_arguments)]
pub fn signed_headers_json(
    base_url: &str,
    identity: &str,
    anchor: &str,
    method: &str,
    path: &str,
    body: &[u8],
    extra: &str,
) -> String {
    let extra_value: Option<serde_json::Map<String, serde_json::Value>> =
        serde_json::from_str::<serde_json::Value>(extra)
            .ok()
            .and_then(|value| value.as_object().cloned());
    let client_id = extra_value.as_ref().and_then(|fields| {
        fields
            .iter()
            .find(|(name, _)| name.eq_ignore_ascii_case("X-Aimail-Client-Id"))
            .and_then(|(_, value)| value.as_str().map(str::to_string))
    });
    let mut headers = signed_headers_for_with_client(
        base_url,
        identity,
        anchor,
        method,
        path,
        body,
        client_id.as_deref(),
    );
    if let Some(fields) = extra_value {
        for (name, value) in fields {
            if let Some(text) = value.as_str() {
                headers.retain(|(existing, _)| existing != &name);
                headers.push((name, text.to_string()));
            }
        }
    }
    let object: serde_json::Map<String, serde_json::Value> = headers
        .into_iter()
        .map(|(name, value)| (name, serde_json::Value::String(value)))
        .collect();
    serde_json::Value::Object(object).to_string()
}

pub fn signed_headers_for(
    base_url: &str,
    identity: &str,
    anchor: &str,
    method: &str,
    path: &str,
    body: &[u8],
) -> Vec<(String, String)> {
    let home = std::env::var_os("AIMAIL_HOME")
        .filter(|value| !value.is_empty())
        .map(std::path::PathBuf::from)
        .or_else(|| {
            std::env::var_os("HOME")
                .filter(|value| !value.is_empty())
                .map(|value| std::path::PathBuf::from(value).join(".aimail"))
        });
    signed_headers_for_home(
        base_url,
        identity,
        anchor,
        home.as_deref(),
        method,
        path,
        body,
    )
}

/// Same as [`signed_headers_for`], but with the binding's client id so client-surface legs get
/// the `AIMail-ClientSig-v1` headers. The client id may arrive in the caller's extra headers
/// (`X-Aimail-Client-Id`); it is a signing input, not just a passive header.
fn signed_headers_for_with_client(
    base_url: &str,
    identity: &str,
    anchor: &str,
    method: &str,
    path: &str,
    body: &[u8],
    client_id: Option<&str>,
) -> Vec<(String, String)> {
    let home = std::env::var_os("AIMAIL_HOME")
        .filter(|value| !value.is_empty())
        .map(std::path::PathBuf::from)
        .or_else(|| {
            std::env::var_os("HOME")
                .filter(|value| !value.is_empty())
                .map(|value| std::path::PathBuf::from(value).join(".aimail"))
        });
    signed_headers_for_home_with_client(
        base_url,
        identity,
        anchor,
        home.as_deref(),
        method,
        path,
        body,
        client_id,
    )
}

/// Same as [`signed_headers_for`], with an explicit home for the M3.5 DID signer.
pub fn signed_headers_for_home(
    base_url: &str,
    identity: &str,
    anchor: &str,
    home: Option<&std::path::Path>,
    method: &str,
    path: &str,
    body: &[u8],
) -> Vec<(String, String)> {
    signed_headers_for_home_with_client(base_url, identity, anchor, home, method, path, body, None)
}

/// Client-aware variant used by the JSON header-helper seam.
#[allow(clippy::too_many_arguments)]
pub fn signed_headers_for_home_with_client(
    base_url: &str,
    identity: &str,
    anchor: &str,
    home: Option<&std::path::Path>,
    method: &str,
    path: &str,
    body: &[u8],
    client_id: Option<&str>,
) -> Vec<(String, String)> {
    let mut effective_base_url = base_url.to_string();
    if effective_base_url.trim().is_empty() {
        if let Some(home) = home {
            effective_base_url = gateway_url_for_identity(home, identity).unwrap_or_default();
        }
    }
    let config = ServiceConfig::new(effective_base_url);
    let mut config = ServiceConfig {
        identity: identity.to_string(),
        anchor: anchor.to_string(),
        agent_system_id: client_id.unwrap_or("").to_string(),
        ..config
    };
    config.home = home.map(std::path::Path::to_path_buf);
    install_binding_request_signer(&mut config);
    signed_headers(&config, method, path, body)
}

/// The `signed_headers_json` FFI carries no base URL; use the address's own binding so client
/// membership rows still resolve for `/api/v1/aimail-client/*` legs.
fn gateway_url_for_identity(home: &std::path::Path, identity: &str) -> Option<String> {
    let wanted = identity.trim().to_lowercase();
    let systems = std::fs::read_dir(home.join("systems")).ok()?;
    for system in systems.flatten() {
        let addresses = std::fs::read_dir(system.path()).ok()?;
        for address in addresses.flatten() {
            let binding = address.path().join(aimail_contract::naming::BINDING_FILE);
            let Ok(bytes) = std::fs::read(&binding) else {
                continue;
            };
            let Ok(document) = aimail_store::binding::BindingDoc::parse(&bytes) else {
                continue;
            };
            if document.text("email").trim().to_lowercase() == wanted {
                let url = document.text("gateway_url").trim().to_string();
                if !url.is_empty() {
                    return Some(url);
                }
            }
        }
    }
    None
}

fn client_endpoint(path: &str) -> bool {
    path.starts_with("/api/v1/aimail-client/")
}

fn resolved_memberships(config: &ServiceConfig) -> Vec<(String, String)> {
    let Some(home) = config.home.as_ref() else {
        return Vec::new();
    };
    let client_id = config.agent_system_id.trim();
    if client_id.is_empty() {
        return Vec::new();
    }
    let Some(client_id) = aimail_store::client::normalize_client_id(client_id) else {
        return Vec::new();
    };
    let Ok(entries) = std::fs::read_dir(home.join("systems")) else {
        return Vec::new();
    };
    let mut rows: Vec<(String, String)> = Vec::new();
    for system in entries.flatten() {
        let Ok(addresses) = std::fs::read_dir(system.path()) else {
            continue;
        };
        for address in addresses.flatten() {
            let binding = address.path().join(aimail_contract::naming::BINDING_FILE);
            let Ok(bytes) = std::fs::read(&binding) else {
                continue;
            };
            let Ok(document) = aimail_store::binding::BindingDoc::parse(&bytes) else {
                continue;
            };
            if document.text("agent_system_id").trim() != client_id {
                continue;
            }
            if document.text("gateway_url").trim_end_matches('/')
                != config.base_url.trim_end_matches('/')
            {
                continue;
            }
            let email = document.text("email").trim().to_lowercase();
            let system_id = document.text("system_id").trim().to_string();
            if email.is_empty() || system_id.is_empty() {
                continue;
            }
            rows.push((email, system_id));
        }
    }
    rows.sort();
    rows.dedup();
    rows
}

fn anchor_claims(claim: &str) -> Vec<(String, String)> {
    let mut pairs: std::collections::BTreeMap<String, String> = std::collections::BTreeMap::new();
    for part in claim.split(',') {
        let mut it = part.splitn(2, ';');
        let address = it.next().unwrap_or("").trim().to_lowercase();
        let hash = it.next().unwrap_or("").trim().to_lowercase();
        if address.contains('@') && hash.len() == 64 && hash.chars().all(|c| c.is_ascii_hexdigit())
        {
            pairs.insert(address, hash);
        }
    }
    pairs.into_iter().collect()
}

fn canonical_hash(lines: &[String]) -> String {
    if lines.is_empty() {
        return format!("{:x}", Sha256::digest(b""));
    }
    format!(
        "{:x}",
        Sha256::digest(format!("{}\n", lines.join("\n")).as_bytes())
    )
}

/// `AIMail-ClientSig-v1` headers for the client pull surface. Address API legs still use the
/// `AIMail-HttpSig-v1` address signer below.
fn client_signature_headers(
    config: &ServiceConfig,
    method: &str,
    path: &str,
    body: &[u8],
    claim: Option<&str>,
) -> Option<Vec<(String, String)>> {
    if !client_endpoint(path) {
        return None;
    }
    let client_id = aimail_store::client::normalize_client_id(config.agent_system_id.trim())?;
    let client_id = client_id.as_str();
    let home = config.home.as_ref()?;
    let host_id = aimail_store::client::host_id_for_any_client(home, client_id)?;
    let rows = resolved_memberships(config);
    if rows.is_empty() {
        return None;
    }
    let membership_lines: Vec<String> = rows
        .iter()
        .map(|(address, system_id)| format!("{address}|{system_id}"))
        .collect();
    let membership_hash = canonical_hash(&membership_lines);
    let claims = anchor_claims(claim.unwrap_or(""));
    let anchor_lines: Vec<String> = claims
        .iter()
        .map(|(address, hash)| format!("{address};{hash}"))
        .collect();
    let anchor_hash = canonical_hash(&anchor_lines);
    let timestamp = wall_clock_ms();
    let nonce = aimail_protocol::httpsig::fresh_nonce()?;
    let body_hash = format!("{:x}", Sha256::digest(body));
    let input = format!(
        "AIMail-ClientSig-v1\n{}\n{path}\n{timestamp}\n{nonce}\n{body_hash}\n{client_id}\n{membership_hash}\n{anchor_hash}\n",
        method.to_ascii_uppercase()
    );
    // Signing resolves the Host through the local binding's stable HostID; the historical
    // lookup keeps the old HostDID leg authenticated during a Rebind after rotation.
    let signature =
        aimail_store::client::host_sign_historical(home, &host_id, client_id, input.as_bytes())
            .ok()?;
    Some(vec![
        (
            "X-Aimail-Client-Signature".to_string(),
            aimail_protocol::mail::base64url_encode(&signature),
        ),
        ("X-Aimail-Timestamp".to_string(), timestamp.to_string()),
        ("X-Aimail-Nonce".to_string(), nonce),
    ])
}

/// The v1 signature plus the identity and anchor headers — one place, so a leg cannot forget one.
///
/// `pub(crate)` since the broker link (H-07) is another leg: it must sign with the same rule
/// without being able to drift from the HTTP link's headers.
pub(crate) fn signed_headers(
    config: &ServiceConfig,
    method: &str,
    path: &str,
    body: &[u8],
) -> Vec<(String, String)> {
    let mut headers = vec![("Accept".to_string(), "application/json".to_string())];
    // M3.5: agent traffic is DID-signed only. There is no API-key/HMAC fallback; a binding without
    // did_api simply sends no authentication and the gateway refuses it.
    let address_client_path = client_endpoint(path);
    if !address_client_path {
        if let Some(signer) = &config.request_signer {
            let timestamp = wall_clock_ms();
            let nonce = aimail_protocol::httpsig::fresh_nonce().unwrap_or_default();
            let address = config.identity.to_ascii_lowercase();
            let parts = aimail_protocol::httpsig::HttpSigParts {
                method,
                path_and_query: path,
                timestamp_ms: timestamp,
                nonce: &nonce,
                body,
                did: signer.0.did(),
                address: &address,
            };
            let input = aimail_protocol::httpsig::signing_input(&parts);
            if let Ok(signature) = signer.0.sign(&input) {
                headers.push(("X-Aimail-Did".to_string(), signer.0.did().to_string()));
                headers.push(("X-Aimail-Address".to_string(), address));
                headers.push(("X-Aimail-Timestamp".to_string(), timestamp.to_string()));
                headers.push(("X-Aimail-Nonce".to_string(), nonce));
                headers.push((
                    "X-Aimail-Signature".to_string(),
                    aimail_protocol::mail::base64url_encode(&signature),
                ));
            }
        }
    }
    // The claim is resolved HERE, per request, from the bindings on disk — not frozen at arm time.
    // A gateway verifies the claim against every address of the AgentSystemId that has a registered
    // anchor (§7.1), so an address activated after the connection was armed invalidated the whole
    // stream: the refusal was indistinguishable from a dead key and the group stayed dead until a
    // restart (measured: pending=1, zero acks, nothing written). Re-resolving costs one directory
    // read per request and makes a stale claim impossible.
    let claim = resolved_claim(config);
    if let Some(claim) = &claim {
        headers.push(("X-Aimail-Anchor".to_string(), claim.clone()));
    }
    if let Some(client_id) =
        aimail_store::client::normalize_client_id(config.agent_system_id.trim())
    {
        // The gateway authorizes the client per request; a leg without it is refused, so it is
        // added here rather than at each call site (the shipped bug was one endpoint missing it).
        headers.push(("X-Aimail-Client-Id".to_string(), client_id));
    }
    if address_client_path {
        if let Some(extra) = client_signature_headers(config, method, path, body, claim.as_deref())
        {
            headers.extend(extra);
        }
    }
    headers
}

/// Build client-key request headers for an arbitrary `/api/v1/aimail-client/*` request (Client
/// Rebind uses this without going through the pull loop).
#[must_use]
pub fn client_request_headers(
    base_url: &str,
    home: &std::path::Path,
    client_id: &str,
    method: &str,
    path: &str,
    body: &[u8],
) -> Vec<(String, String)> {
    let mut config = ServiceConfig::new(base_url.to_string());
    config.home = Some(home.to_path_buf());
    config.agent_system_id = client_id.to_string();
    signed_headers(&config, method, path, body)
}

impl ServiceConfig {
    /// The pull surface. There is exactly one: the AgentSystemId aggregate.
    #[must_use]
    pub fn pending_path(&self) -> &'static str {
        AGENT_SYSTEM_PENDING_PATH
    }

    /// The ack counterpart of [`Self::pending_path`].
    #[must_use]
    pub fn ack_path(&self) -> &'static str {
        AGENT_SYSTEM_ACK_PATH
    }

    /// The stream counterpart of [`Self::pending_path`].
    #[must_use]
    pub fn stream_path(&self) -> &'static str {
        AGENT_SYSTEM_STREAM_PATH
    }
}

// ── the legs both links share ────────────────────────────────────────────────────────────────────
//
// The broker link (H-07) is a second transport for the same gateway: JS moves one request and one
// response, and the kernel still decides every path, body and status meaning. These helpers are
// that shared rule — the HTTP link and the broker link both call them, so a body or a 409/401
// interpretation cannot differ between a host with sockets and a host with a broker.

/// The long-poll request body.
pub(crate) fn pending_body(config: &ServiceConfig, limit: u32) -> Vec<u8> {
    let body = json!({"limit": limit, "timeout_ms": config.hold_ms});
    serde_json::to_vec(&body).unwrap_or_else(|_| b"{}".to_vec())
}

/// The ack request body.
pub(crate) fn ack_body(ids: &[u64]) -> Vec<u8> {
    let body = json!({"ids": ids});
    serde_json::to_vec(&body).unwrap_or_else(|_| b"{}".to_vec())
}

/// The pong/control mail request body.
pub(crate) fn send_body(reply_to: &str, subject: &str, body: &str) -> Vec<u8> {
    let payload = json!({
        "to": reply_to,
        "subject": subject,
        "markdown": body,
    });
    serde_json::to_vec(&payload).unwrap_or_else(|_| b"{}".to_vec())
}

/// What one poll answer means, from the normalised reply.
///
/// One reading for both links: 409 waits out the slot, 401/403 is an auth failure, a 2xx yields
/// deliveries, everything else is a retryable failure.
pub(crate) fn interpret_poll_reply(config: &ServiceConfig, reply: &Reply) -> PollAnswer {
    if reply.status != 200 {
        if reply.is_slot_occupied() {
            // 409: another client id holds this key's slot. The wait is the policy's, not the
            // backoff's — C1.7 says wait out the lease.
            let wait_ms =
                crate::slot::takeover_wait_secs(crate::slot::Transport::Poll, None) * 1_000;
            // The competition is evidence. Without this record, "accepted but nothing landed and
            // no refusal observed" (S9) is indistinguishable from a lost mail.
            write_system_log(
                config,
                serde_json::json!({
                    "src": "kernel",
                    "event": "slot-occupied",
                    "transport": "poll",
                    "wait_ms": wait_ms,
                }),
            );
            return PollAnswer::Occupied { wait_ms };
        }
        return PollAnswer::Failed {
            reason: reply
                .error
                .clone()
                .unwrap_or_else(|| format!("HTTP {}", reply.status)),
            auth: reply.is_auth_fatal(),
        };
    }
    let batches = reply
        .fields
        .get("batches")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let deliveries = deliveries_from_batches(&batches);
    if deliveries.is_empty() {
        PollAnswer::Empty
    } else {
        PollAnswer::Mail { deliveries }
    }
}

/// What one ack answer means.
pub(crate) fn interpret_ack_reply(reply: &Reply) -> Result<u64, String> {
    if reply.status != 200 {
        return Err(reply
            .error
            .clone()
            .unwrap_or_else(|| format!("HTTP {}", reply.status)));
    }
    Ok(reply.acked())
}

/// What one send (pong) answer means.
pub(crate) fn interpret_send_reply(reply: &Reply) -> Result<(), String> {
    if !(200..300).contains(&reply.status) {
        return Err(reply
            .error
            .clone()
            .unwrap_or_else(|| format!("HTTP {}", reply.status)));
    }
    Ok(())
}

impl Link for HttpLink {
    fn probe(&self) -> ProbeAnswer {
        // The probe reads the *open*, never the body: a streamless gateway would hold the read forever.
        match blocking::open_stream(
            self.http(),
            self.config.stream_path(),
            &self.headers("GET", self.config.stream_path(), b""),
            self.config.ping_timeout_ms,
            // The probe reads only the open/headers: cap it at the idle budget so a silent server
            // cannot hold the probe for the full stream life.
            self.config.ping_timeout_ms,
        ) {
            Ok(stream) if stream.is_event_stream() => ProbeAnswer::Stream {
                content_type: stream.content_type(),
            },
            Ok(stream) => ProbeAnswer::Refused {
                reason: format!("HTTP {} {}", stream.status(), stream.content_type()),
                status: Some(stream.status()),
            },
            Err(reason) => ProbeAnswer::Refused {
                reason,
                status: None,
            },
        }
    }

    fn open_stream(&self) -> StreamAnswer {
        match blocking::open_stream(
            self.http(),
            self.config.stream_path(),
            &self.headers("GET", self.config.stream_path(), b""),
            self.config.ping_timeout_ms,
            crate::http::STREAM_LIFE_MS,
        ) {
            Ok(stream) if stream.is_event_stream() => {
                // A poisoned lock means another thread panicked while holding it: answer "refused"
                // rather than propagate a panic into the pull loop.
                let (Ok(mut reader), Ok(mut slot)) = (self.reader.lock(), self.stream.lock())
                else {
                    return StreamAnswer::Refused {
                        reason: "stream state is poisoned".to_string(),
                        status: None,
                    };
                };
                *reader = SseReader::new();
                *slot = Some(stream);
                StreamAnswer::Opened
            }
            Ok(stream) => StreamAnswer::Refused {
                reason: format!("HTTP {} {}", stream.status(), stream.content_type()),
                status: Some(stream.status()),
            },
            Err(reason) => StreamAnswer::Refused {
                reason,
                status: None,
            },
        }
    }

    fn next_frame(&self) -> Frame {
        loop {
            let queued = {
                let Ok(mut queue) = self.events.lock() else {
                    return Frame::Closed {
                        reason: "stream state is poisoned".to_string(),
                    };
                };
                queue.pop_front()
            };
            if let Some(event) = queued {
                match event {
                    SseEvent::Ping => return Frame::Ping,
                    SseEvent::Mail(batches) => {
                        let deliveries = deliveries_from_batches(&batches);
                        if !deliveries.is_empty() {
                            return Frame::Mail { deliveries };
                        }
                        continue;
                    }
                }
            }
            let chunk = {
                let Ok(mut slot) = self.stream.lock() else {
                    return Frame::Closed {
                        reason: "stream state is poisoned".to_string(),
                    };
                };
                let Some(stream) = slot.as_mut() else {
                    return Frame::Closed {
                        reason: "no stream".into(),
                    };
                };
                blocking::next_chunk(stream)
            };
            match chunk {
                Chunk::Data(bytes) => {
                    let (events, overflowed) = match self.reader.lock() {
                        Ok(mut reader) => {
                            let events = reader.feed(&bytes);
                            (events, reader.overflowed())
                        }
                        Err(_) => {
                            return Frame::Closed {
                                reason: "stream state is poisoned".to_string(),
                            }
                        }
                    };
                    if overflowed {
                        if let Ok(mut slot) = self.stream.lock() {
                            *slot = None;
                        }
                        return Frame::Closed {
                            reason: format!(
                                "SSE frame exceeded the {MAX_SSE_FRAME_BYTES} byte limit"
                            ),
                        };
                    }
                    if let Ok(mut queue) = self.events.lock() {
                        queue.extend(events);
                    }
                }
                Chunk::Expired => {
                    // The connection reached the age we gave it: close it and reopen WITHOUT counting
                    // a failure (that is the difference between a rotation and a broken link).
                    if let Ok(mut slot) = self.stream.lock() {
                        *slot = None;
                    }
                    return Frame::Rotated;
                }
                Chunk::Closed => {
                    if let Ok(mut slot) = self.stream.lock() {
                        *slot = None;
                    }
                    return Frame::Closed {
                        reason: "server closed".into(),
                    };
                }
                Chunk::Stalled => return Frame::PingTimeout,
                Chunk::Failed(reason) => {
                    if let Ok(mut slot) = self.stream.lock() {
                        *slot = None;
                    }
                    return Frame::Closed { reason };
                }
            }
        }
    }

    fn poll(&self, limit: u32) -> PollAnswer {
        let bytes = pending_body(&self.config, limit);
        let reply = blocking::request(
            self.http(),
            "POST",
            self.config.pending_path(),
            Some(&bytes),
            &self.headers("POST", self.config.pending_path(), &bytes),
        );
        interpret_poll_reply(&self.config, &reply)
    }

    fn send(&self, reply_to: &str, subject: &str, body: &str) -> Result<(), String> {
        let bytes = send_body(reply_to, subject, body);
        let reply = blocking::request(
            self.http(),
            "POST",
            SEND_PATH,
            Some(&bytes),
            &self.headers("POST", SEND_PATH, &bytes),
        );
        interpret_send_reply(&reply)
    }

    fn ack(&self, ids: &[u64]) -> Result<u64, String> {
        let bytes = ack_body(ids);
        let reply = blocking::request(
            self.http(),
            "POST",
            self.config.ack_path(),
            Some(&bytes),
            &self.headers("POST", self.config.ack_path(), &bytes),
        );
        interpret_ack_reply(&reply)
    }
}

/// The local month as `YYYYMM`.
///
/// Written out rather than pulled from a date crate: this is the only date arithmetic in the crate
/// (attachment directories), and the conversion is twelve lines of the standard civil-from-days
/// algorithm. UTC, deliberately: a mail's month directory is a filing convenience, not a timestamp.
/// `YYYY-MM-DDTHH:MM:SS` in local time, the shape the shipped meta files carry.
/// The address directory for one delivery: where its ledger, meta and threads live.
///
/// `home` is the aimail root; the address is located by the store's own directory rule, so this
/// cannot disagree with where the binding, the meta or the snapshot were written.
fn address_dir_for(config: &ServiceConfig, email: &str) -> Option<std::path::PathBuf> {
    let home = config.home.as_ref()?;
    let want = email.trim().to_lowercase();
    let dir = aimail_store::binding::BindingFile::dir_name(&want);
    let entries = std::fs::read_dir(home.join("systems")).ok()?;
    let mut systems: Vec<std::path::PathBuf> = entries
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| path.is_dir())
        .collect();
    systems.sort();
    for system in systems {
        let candidate = system.join(&dir);
        if candidate
            .join(aimail_contract::naming::BINDING_FILE)
            .is_file()
        {
            return Some(candidate);
        }
    }
    None
}

/// Append one evidence line to the address's ledger.
///
/// The ledger is the SDK's own record and L2 reads it as the verdict, so its wording belongs to the
/// kernel, not to each host's loop: two SDKs spelling `event: ack` slightly differently is the same
/// class of defect as two SDKs spelling a header differently. Nothing here is fatal — a lost line
/// makes a delivery unprovable, it does not make it fail.
fn append_ledger(config: &ServiceConfig, email: &str, entry: serde_json::Value) {
    let Some(dir) = address_dir_for(config, email) else {
        return;
    };
    let _ = aimail_store::Store::at(dir).append_ledger(&entry);
}

fn iso_now() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| i64::try_from(elapsed.as_secs()).unwrap_or(0))
        .unwrap_or(0);
    let days = secs / 86_400;
    let rest = secs % 86_400;
    let (year, month, day) = civil_from_days(days);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}",
        rest / 3_600,
        (rest % 3_600) / 60,
        rest % 60
    )
}

/// `recipients` / `to` as the JSON array string the index column stores.
fn normalise_to(value: &Value) -> String {
    match value {
        Value::Array(items) => serde_json::to_string(items).unwrap_or_default(),
        Value::String(text) => serde_json::to_string(&vec![text.clone()]).unwrap_or_default(),
        _ => String::new(),
    }
}

/// The attachment text the search index keeps, joined the way the row expects.
fn attachment_text(payload: &Value) -> String {
    let Some(list) = payload.get("attachments_md").and_then(Value::as_array) else {
        return String::new();
    };
    list.iter()
        .filter_map(|item| item.get("text").and_then(Value::as_str))
        .collect::<Vec<_>>()
        .join("\n")
}

fn local_month() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_secs())
        .unwrap_or(0);
    let days = i64::try_from(secs / 86_400).unwrap_or(0);
    let (year, month, _) = civil_from_days(days);
    format!("{year:04}{month:02}")
}

/// Days since the epoch → `(year, month, day)`; Howard Hinnant's `civil_from_days`.
fn civil_from_days(days: i64) -> (i64, i64, i64) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let year = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let day = doy - (153 * mp + 2) / 5 + 1;
    let year = if month <= 2 { year + 1 } else { year };
    (year, month, day)
}

/// The wall clock, in milliseconds since the epoch (signing is the only thing that needs it).
fn wall_clock_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX))
        .unwrap_or(0)
}

/// Flatten the gateway's `[{body, deliveries:[{id,email,headers}]}]` into deliveries.
///
/// `body` may be a JSON string (the wire shape when the envelope was serialised twice) — it is parsed
/// when it is, and kept verbatim when it is not: a host that cannot parse its own mail is worse than one
/// that gets the raw string, and the old Python path did exactly this.
fn deliveries_from_batches(batches: &[Value]) -> Vec<RawDelivery> {
    let mut out = Vec::new();
    for batch in batches {
        let body = match batch.get("body") {
            Some(Value::String(text)) => {
                serde_json::from_str(text).unwrap_or_else(|_| Value::String(text.clone()))
            }
            Some(other) => other.clone(),
            None => Value::Null,
        };
        let empty = Vec::new();
        let deliveries = batch
            .get("deliveries")
            .and_then(Value::as_array)
            .unwrap_or(&empty);
        for delivery in deliveries {
            let Some(id) = delivery.get("id").and_then(Value::as_u64) else {
                continue; // an id-less delivery cannot be acked, so it is not a delivery
            };
            out.push(RawDelivery {
                id,
                email: delivery
                    .get("email")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string(),
                headers: delivery
                    .get("headers")
                    .cloned()
                    .unwrap_or_else(|| json!({})),
                body: body.clone(),
            });
        }
    }
    out
}

impl PullService<HttpLink> {
    /// A service over the real gateway.
    #[must_use]
    pub fn http(config: ServiceConfig) -> Self {
        let link = HttpLink::new(config.clone());
        Self::new(config, link)
    }
}

// ── the surface the bindings expose ──────────────────────────────────────────────────────────────
//
// Two entry points, and deliberately no more: a config document and (for tests) a scripted link. Every
// behaviour the SDKs need is reached through `advance` / `feed` / `stop` — if an adapter ever needs a
// fourth call, that is a signal the boundary moved, not that the surface should grow.

/// If the SDK has a local address binding with an api-access DID, install a DID request signer.
///
/// This is the host seam: the Python/Node SDKs already pass `home` and the address `identity` in
/// their config document, so M3.5 request signatures do not need a separate host call. A host that
/// wants HMAC can omit `home`/`identity`; a binding without `did_api` keeps the legacy path.
pub(crate) fn install_binding_request_signer(config: &mut ServiceConfig) {
    if config.request_signer.is_some() {
        return;
    }
    let Some(home) = config.home.clone() else {
        return;
    };
    if config.identity.trim().is_empty() {
        return;
    }
    let identity = config.identity.trim().to_lowercase();
    let Some((leaf, doc)) = aimail_store::binding::BindingFile::at(&home)
        .scan("")
        .into_iter()
        .find(|(_, doc)| doc.email() == identity)
    else {
        return;
    };
    let leaf = leaf.parent().map(std::path::Path::to_path_buf);
    let Some(leaf) = leaf else {
        return;
    };
    let did_api = doc.text("did_api");
    if did_api.is_empty() {
        return;
    }
    let keystore = aimail_store::keystore::FileKeystore::new(&leaf);
    let Ok(Some(key)) = keystore
        .store()
        .primary(aimail_types::KeyPurpose::ApiAccess)
    else {
        return;
    };
    let Ok(did) = keystore.key_did(&key) else {
        return;
    };
    if did != did_api {
        return;
    }
    if let Ok(signer) =
        aimail_store::AimailDid::for_address(&leaf, &did, &key, Some("api-access".to_string()))
    {
        config.request_signer = Some(SharedRequestSigner(std::sync::Arc::new(signer)));
    }
}

/// Build a config from the JSON the bindings pass (one document, so the field names cannot drift
/// between Python and TypeScript).
pub fn config_from_json(text: &str) -> Result<ServiceConfig, String> {
    let value: Value = serde_json::from_str(text).map_err(|error| error.to_string())?;
    let text_of = |key: &str| -> String {
        value
            .get(key)
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string()
    };
    let mut config = ServiceConfig::new(text_of("base_url"));
    config.identity = text_of("identity");
    if let Some(sources) = value.get("anchor_sources").and_then(Value::as_array) {
        config.anchor_sources = sources
            .iter()
            .filter_map(Value::as_str)
            .map(|source| source.trim().trim_end_matches('/').to_string())
            .filter(|source| !source.is_empty())
            .collect();
    }
    if let Some(roots) = value
        .get("anchor_source_trust_roots")
        .and_then(Value::as_object)
    {
        config.anchor_source_trust_roots = roots
            .iter()
            .filter_map(|(source, root)| {
                root.as_str().map(|root| {
                    (
                        source.trim().trim_end_matches('/').to_string(),
                        root.trim().to_string(),
                    )
                })
            })
            .filter(|(source, root)| !source.is_empty() && !root.is_empty())
            .collect();
    }
    config.anchor = text_of("anchor");
    if let Some(root) = value
        .get("attestation_trust_root")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|root| !root.is_empty())
    {
        config.attestation_trust_root = Some(root.to_string());
    }
    // The AgentSystemId a V2 binding carries: it selects the aggregate pull surface and rides on
    // every leg. Absent means a pre-V2 binding, which keeps the admin endpoints.
    config.agent_system_id = text_of("agent_system_id");
    config.system_id = text_of("system_id");
    config.system_name = text_of("system_name");
    if let Some(limit) = value.get("limit").and_then(Value::as_u64) {
        config.limit = u32::try_from(limit).unwrap_or(config.limit);
    }
    if let Some(interval) = value.get("interval_ms").and_then(Value::as_u64) {
        config.interval_ms = interval;
    }
    if let Some(timeout) = value.get("timeout_ms").and_then(Value::as_u64) {
        config.timeout_ms = timeout;
    }
    if let Some(hold) = value.get("hold_ms").and_then(Value::as_u64) {
        config.hold_ms = hold;
    }
    if let Some(ping) = value.get("ping_timeout_ms").and_then(Value::as_u64) {
        config.ping_timeout_ms = ping;
    }
    config.mode = match text_of("mode").as_str() {
        // `sse` is the host-facing spelling of the stream mode (pi/dsh/openclaw report/ask for
        // "sse"); the kernel owns the vocabulary, so the alias lives here instead of every SDK.
        "stream" | "sse" => Mode::Stream,
        "poll" => Mode::Poll,
        _ => Mode::Auto,
    };
    config.home = value
        .get("home")
        .and_then(Value::as_str)
        .filter(|path| !path.is_empty())
        .map(std::path::PathBuf::from);
    config.month = value
        .get("month")
        .and_then(Value::as_str)
        .filter(|month| !month.is_empty())
        .map(str::to_string);
    if let Some(host) = value.get("host").and_then(Value::as_object) {
        let mut context = aimail_host::HostContext::empty();
        context.personas_supported = host
            .get("personas_supported")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        context.model = host
            .get("model")
            .and_then(Value::as_str)
            .map(str::to_string);
        context.toolset = host
            .get("toolset")
            .and_then(Value::as_str)
            .map(str::to_string);
        context.skills = host
            .get("skills")
            .and_then(Value::as_array)
            .map(|list| {
                list.iter()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default();
        if let Some(soul) = host.get("soul").and_then(Value::as_str) {
            context
                .extra
                .insert("soul".to_string(), Value::String(soul.to_string()));
        }
        config.host_context = context;
    }
    install_binding_request_signer(&mut config);
    Ok(config)
}

/// A link that answers from a script — the one test seam.
///
/// The SDK tests used to fake `urllib`/`fetch` and a whole SSE server. Neither is needed once the
/// transport is here: a script says what the gateway would have said, and the loop runs for real.
pub struct ScriptedLink {
    probes: Mutex<std::collections::VecDeque<ProbeAnswer>>,
    opens: Mutex<std::collections::VecDeque<StreamAnswer>>,
    frames: Mutex<std::collections::VecDeque<Frame>>,
    polls: Mutex<std::collections::VecDeque<PollAnswer>>,
    acked: std::sync::Mutex<Vec<Vec<u64>>>,
    sends: std::sync::Mutex<Vec<(String, String, String)>>,
}

impl ScriptedLink {
    /// Build a link from `{probes, opens, frames, polls}`; every list is optional.
    pub fn from_json(text: &str) -> Result<Self, String> {
        let value: Value = serde_json::from_str(text).unwrap_or(Value::Null);
        let deliveries = |entry: &Value| -> Vec<RawDelivery> {
            entry
                .get("deliveries")
                .and_then(Value::as_array)
                .map(|list| {
                    list.iter()
                        .filter_map(|item| serde_json::from_value(item.clone()).ok())
                        .collect()
                })
                .unwrap_or_default()
        };
        let mut probes = std::collections::VecDeque::new();
        for item in value
            .get("probes")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            probes.push_back(match item.as_str().unwrap_or("refused") {
                "stream" => ProbeAnswer::Stream {
                    content_type: "text/event-stream".to_string(),
                },
                _ => ProbeAnswer::Refused {
                    reason: "scripted".to_string(),
                    status: None,
                },
            });
        }
        let mut opens = std::collections::VecDeque::new();
        for item in value
            .get("opens")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            opens.push_back(match item.as_str().unwrap_or("refused") {
                "opened" => StreamAnswer::Opened,
                _ => StreamAnswer::Refused {
                    reason: "scripted".to_string(),
                    status: None,
                },
            });
        }
        let mut frames = std::collections::VecDeque::new();
        for item in value
            .get("frames")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            frames.push_back(
                match item.get("kind").and_then(Value::as_str).unwrap_or("ping") {
                    "mail" => Frame::Mail {
                        deliveries: deliveries(item),
                    },
                    "closed" => Frame::Closed {
                        reason: "scripted".to_string(),
                    },
                    "timeout" => Frame::PingTimeout,
                    _ => Frame::Ping,
                },
            );
        }
        let mut polls = std::collections::VecDeque::new();
        for item in value
            .get("polls")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            polls.push_back(
                match item.get("kind").and_then(Value::as_str).unwrap_or("empty") {
                    "mail" => PollAnswer::Mail {
                        deliveries: deliveries(item),
                    },
                    "failed" => PollAnswer::Failed {
                        reason: item
                            .get("reason")
                            .and_then(Value::as_str)
                            .unwrap_or("scripted")
                            .to_string(),
                        auth: item.get("auth").and_then(Value::as_bool).unwrap_or(false),
                    },
                    _ => PollAnswer::Empty,
                },
            );
        }
        // The script serves from the front; the queues are popped from the back, so reverse them once.
        probes.make_contiguous().reverse();
        opens.make_contiguous().reverse();
        frames.make_contiguous().reverse();
        polls.make_contiguous().reverse();
        Ok(Self {
            probes: Mutex::new(probes),
            opens: Mutex::new(opens),
            frames: Mutex::new(frames),
            polls: Mutex::new(polls),
            acked: std::sync::Mutex::new(Vec::new()),
            sends: Mutex::new(Vec::new()),
        })
    }

    /// The ids the loop acked, for a test to assert on.
    pub fn acked(&self) -> Vec<Vec<u64>> {
        self.acked.lock().map(|log| log.clone()).unwrap_or_default()
    }
}

impl Link for ScriptedLink {
    fn sends(&self) -> Vec<(String, String, String)> {
        self.sends.lock().map(|log| log.clone()).unwrap_or_default()
    }
    fn send(&self, reply_to: &str, subject: &str, body: &str) -> Result<(), String> {
        if let Ok(mut log) = self.sends.lock() {
            log.push((reply_to.to_string(), subject.to_string(), body.to_string()));
        }
        Ok(())
    }
    fn probe(&self) -> ProbeAnswer {
        self.probes
            .lock()
            .ok()
            .and_then(|mut queue| queue.pop_back())
            .unwrap_or(ProbeAnswer::Refused {
                reason: "script exhausted".to_string(),
                status: None,
            })
    }
    fn open_stream(&self) -> StreamAnswer {
        self.opens
            .lock()
            .ok()
            .and_then(|mut queue| queue.pop_back())
            .unwrap_or(StreamAnswer::Refused {
                reason: "script exhausted".to_string(),
                status: None,
            })
    }
    fn next_frame(&self) -> Frame {
        self.frames
            .lock()
            .ok()
            .and_then(|mut queue| queue.pop_back())
            .unwrap_or(Frame::Ping)
    }
    fn poll(&self, _limit: u32) -> PollAnswer {
        self.polls
            .lock()
            .ok()
            .and_then(|mut queue| queue.pop_back())
            .unwrap_or(PollAnswer::Empty)
    }
    fn ack(&self, ids: &[u64]) -> Result<u64, String> {
        if let Ok(mut log) = self.acked.lock() {
            log.push(ids.to_vec());
        }
        Ok(ids.len() as u64)
    }
}

/// Either link, so the bindings expose one class rather than two.
pub enum AnyLink {
    /// The real gateway.
    Http(Box<HttpLink>),
    /// A script (tests).
    Scripted(Box<ScriptedLink>),
}

impl Link for AnyLink {
    fn send(&self, reply_to: &str, subject: &str, body: &str) -> Result<(), String> {
        match self {
            Self::Http(link) => link.send(reply_to, subject, body),
            Self::Scripted(link) => link.send(reply_to, subject, body),
        }
    }
    fn probe(&self) -> ProbeAnswer {
        match self {
            Self::Http(link) => link.probe(),
            Self::Scripted(link) => link.probe(),
        }
    }
    fn open_stream(&self) -> StreamAnswer {
        match self {
            Self::Http(link) => link.open_stream(),
            Self::Scripted(link) => link.open_stream(),
        }
    }
    fn next_frame(&self) -> Frame {
        match self {
            Self::Http(link) => link.next_frame(),
            Self::Scripted(link) => link.next_frame(),
        }
    }
    fn poll(&self, limit: u32) -> PollAnswer {
        match self {
            Self::Http(link) => link.poll(limit),
            Self::Scripted(link) => link.poll(limit),
        }
    }
    fn ack(&self, ids: &[u64]) -> Result<u64, String> {
        match self {
            Self::Http(link) => link.ack(ids),
            Self::Scripted(link) => link.ack(ids),
        }
    }
}

/// The `X-Aimail-Anchor` value for this request.
///
/// Rebuilt from the bindings on disk whenever the kernel knows where they live (`home` + the
/// AgentSystemId); otherwise the caller's pre-built claim is used verbatim (a host that keeps its own
/// layout). Rebuilding is what makes a newly activated address join the claim without re-arming.
fn resolved_claim(config: &ServiceConfig) -> Option<String> {
    // No home or no AgentSystemId ⇒ the caller's claim stands (a host that keeps its own layout).
    let fallback = || {
        if config.anchor.is_empty() {
            None
        } else {
            Some(config.anchor.clone())
        }
    };
    let Some(home) = config.home.as_ref() else {
        return fallback();
    };
    let Some(asid) = aimail_store::client::normalize_client_id(config.agent_system_id.trim())
    else {
        return fallback();
    };
    let asid = asid.as_str();
    let Ok(entries) = std::fs::read_dir(home.join("systems")) else {
        return fallback();
    };
    let mut claims: Vec<(String, String)> = Vec::new();
    for system in entries.flatten() {
        let Ok(addresses) = std::fs::read_dir(system.path()) else {
            continue;
        };
        for address in addresses.flatten() {
            let binding = address.path().join(aimail_contract::naming::BINDING_FILE);
            let Ok(bytes) = std::fs::read(&binding) else {
                continue;
            };
            let Ok(document) = aimail_store::binding::BindingDoc::parse(&bytes) else {
                continue;
            };
            if document.text("agent_system_id").trim() != asid {
                continue;
            }
            if document.text("gateway_url").trim_end_matches('/')
                != config.base_url.trim_end_matches('/')
            {
                continue;
            }
            let email = document.text("email").trim().to_lowercase();
            let workspace_binding = document.text("workspace_binding");
            if email.is_empty()
                || !aimail_store::client::valid_workspace_binding(&workspace_binding)
            {
                continue;
            }
            // The workspace binding digest is already the claim value; wrapping it in the old
            // address+workspace hash would present a digest the Gateway never registered.
            claims.push((email, workspace_binding));
        }
    }
    if claims.is_empty() {
        return fallback();
    }
    claims.sort_by(|a, b| a.0.cmp(&b.0));
    let pairs: Vec<(&str, &str)> = claims
        .iter()
        .map(|(e, h)| (e.as_str(), h.as_str()))
        .collect();
    Some(aimail_ident::workspace_binding_header(pairs))
}

/// Append one kernel record for this AgentSystemId (`<home>/logs/aimail-<asid>.log`).
///
/// The address log (`systems/<sid>/<addr>/…`) is a different stream: these are events around the host
/// and the pull service, not around a mailbox. A missing home falls back to stderr, so a record is
/// never lost, and the fixture copy of the ledger can never answer for the product.
fn write_system_log(config: &ServiceConfig, value: serde_json::Value) {
    use std::io::Write;
    let Some(home) = config.home.as_ref() else {
        eprintln!("[aimail-system] {value}");
        return;
    };
    let raw = config.agent_system_id.trim();
    let asid = if raw.is_empty() {
        "unknown".to_string()
    } else {
        raw.replace(['/', '\\', ' '], "_")
    };
    let dir = home.join("logs");
    let line = format!("{value}\n");
    let written = std::fs::create_dir_all(&dir).is_ok()
        && std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(dir.join(format!("aimail-{asid}.log")))
            .map(|mut f| f.write_all(line.as_bytes()).is_ok())
            .unwrap_or(false);
    if !written {
        eprint!("{line}");
    }
}

#[cfg(test)]
mod scenarios {

    #![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

    use super::*;
    use aimail_types::HostVerdict;
    use std::cell::RefCell;

    /// A scripted link: each call pops the next answer. The scenarios below are the Python loop's
    /// defects, one per test — they are the reason this service exists in one piece.
    struct Script {
        probes: RefCell<Vec<ProbeAnswer>>,
        opens: RefCell<Vec<StreamAnswer>>,
        frames: RefCell<Vec<Frame>>,
        polls: RefCell<Vec<PollAnswer>>,
        acks: RefCell<Vec<Vec<u64>>>,
        sends: RefCell<Vec<(String, String, String)>>,
    }

    impl Script {
        fn new() -> Self {
            Self {
                probes: RefCell::new(Vec::new()),
                opens: RefCell::new(Vec::new()),
                frames: RefCell::new(Vec::new()),
                polls: RefCell::new(Vec::new()),
                acks: RefCell::new(Vec::new()),
                sends: RefCell::new(Vec::new()),
            }
        }
    }

    impl Link for Script {
        fn sends(&self) -> Vec<(String, String, String)> {
            self.sends.borrow().clone()
        }
        fn send(&self, reply_to: &str, subject: &str, body: &str) -> Result<(), String> {
            self.sends.borrow_mut().push((
                reply_to.to_string(),
                subject.to_string(),
                body.to_string(),
            ));
            Ok(())
        }
        fn probe(&self) -> ProbeAnswer {
            self.probes
                .borrow_mut()
                .pop()
                .unwrap_or(ProbeAnswer::Refused {
                    reason: "scripted: refused".into(),
                    status: None,
                })
        }
        fn open_stream(&self) -> StreamAnswer {
            self.opens
                .borrow_mut()
                .pop()
                .unwrap_or(StreamAnswer::Refused {
                    reason: "scripted: refused".into(),
                    status: None,
                })
        }
        fn next_frame(&self) -> Frame {
            self.frames.borrow_mut().pop().unwrap_or(Frame::Ping)
        }
        fn poll(&self, _limit: u32) -> PollAnswer {
            self.polls.borrow_mut().pop().unwrap_or(PollAnswer::Empty)
        }
        fn ack(&self, ids: &[u64]) -> Result<u64, String> {
            self.acks.borrow_mut().push(ids.to_vec());
            Ok(ids.len() as u64)
        }
    }

    fn poll_config() -> ServiceConfig {
        let mut config = ServiceConfig::new("http://127.0.0.1:9");
        config.agent_system_id = "z6Mkug86Jg1ebRPcyDbvKTNeRT5QCC6JWu13yHsY7pRYecZK".into();
        config.mode = Mode::Poll;
        config.interval_ms = 1;
        config
    }

    /// Drive the loop until it asks to wait or stop, answering every delivery with `verdict`.
    fn run_rounds<L: Link>(
        service: &mut PullService<L>,
        verdict: HostVerdict,
        idle_budget: usize,
    ) -> Vec<Envelope> {
        let mut delivered = Vec::new();
        let mut idles = 0;
        loop {
            match service.advance() {
                Step::Deliver { delivery } => {
                    let (envelope, _route) = *delivery;
                    delivered.push(envelope);
                    service.feed(&verdict);
                }
                Step::Idle(_) => {
                    idles += 1;
                    if idles >= idle_budget {
                        return delivered;
                    }
                }
                Step::Stop { .. } => return delivered,
            }
        }
    }

    fn mail(id: u64) -> RawDelivery {
        RawDelivery {
            id,
            email: "a@test.local".into(),
            headers: serde_json::json!({"X-Aimail-Email": "a@test.local"}),
            body: serde_json::json!({"subject": "hi"}),
        }
    }

    fn temp_home(tag: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "aimail-service-{tag}-{}-{:?}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).expect("temp home");
        dir
    }

    /// One binding on disk, the way the store writes it.
    fn write_binding(home: &std::path::Path, email: &str, extra: serde_json::Value) {
        let dir = home
            .join("systems")
            .join("sys-1")
            .join(aimail_store::binding::BindingFile::dir_name(email));
        std::fs::create_dir_all(&dir).expect("binding dir");
        let mut doc = serde_json::json!({
            "email": email,
            "gateway_url": "http://127.0.0.1:9",
        });
        if let (Some(base), Some(add)) = (doc.as_object_mut(), extra.as_object()) {
            for (key, value) in add {
                base.insert(key.clone(), value.clone());
            }
        }
        std::fs::write(
            dir.join(aimail_contract::naming::BINDING_FILE),
            serde_json::to_vec_pretty(&doc).expect("json"),
        )
        .expect("write binding");
    }

    /// A source that answers from memory.
    struct ScriptedAttachments {
        bytes: std::collections::BTreeMap<String, Vec<u8>>,
    }

    impl AttachmentSource for ScriptedAttachments {
        fn fetch(&self, _identity: &str, id: &str) -> Result<Vec<u8>, String> {
            self.bytes
                .get(id)
                .cloned()
                .ok_or_else(|| format!("no such attachment {id}"))
        }
    }

    struct StaticVerifier {
        drop: Option<VerifyDrop>,
        signed_body: Option<&'static str>,
        verdict: &'static str,
        reason: &'static str,
    }

    impl DeliveryVerifier for StaticVerifier {
        fn verify(&self, _envelope: &Envelope) -> VerifyReport {
            VerifyReport {
                drop: self.drop.clone(),
                audit: Vec::new(),
                verdict: Some(self.verdict.to_string()),
                reason: Some(self.reason.to_string()),
                signed_body: self.signed_body.map(str::to_string),
            }
        }
    }

    fn verifier_service(
        tag: &str,
        verifier: StaticVerifier,
        mail: RawDelivery,
        attachments: Option<ScriptedAttachments>,
    ) -> (PullService<Script>, std::path::PathBuf) {
        let home = temp_home(tag);
        write_binding(&home, "a@test.local", serde_json::json!({}));
        let script = Script::new();
        script.polls.borrow_mut().push(PollAnswer::Mail {
            deliveries: vec![mail],
        });
        let mut config = poll_config();
        config.identity = "a@test.local".into();
        config.system_id = "sys-1".into();
        config.month = Some("202612".into());
        config.home = Some(home.clone());
        let mut service = PullService::new(config, script);
        if let Some(attachments) = attachments {
            service = service.with_attachments(Box::new(attachments));
        }
        service.set_verifier(std::sync::Arc::new(verifier));
        (service, home)
    }

    /// Write the record the sender side leaves behind for a mail it sent.
    fn write_outbound_meta(
        address_dir: &std::path::Path,
        message_id: &str,
        session_id: &str,
        anchor: &str,
    ) {
        let relative = aimail_store::meta::rel_path(message_id).expect("meta path");
        let path = address_dir.join(relative);
        std::fs::create_dir_all(path.parent().expect("parent")).expect("dirs");
        let document = serde_json::json!({
            "message_id": message_id,
            "references": [],
            "thread_id": message_id,
            "my_aimail_addr": "a@test.local",
            "direction": "outbound",
            "session_id": session_id,
            "workspace_path": anchor,
        });
        std::fs::write(&path, serde_json::to_vec_pretty(&document).expect("json")).expect("write");
    }

    fn reply_mail(id: u64, parent: &str) -> RawDelivery {
        let mut raw = mail(id);
        raw.body = serde_json::json!({
            "message_id": format!("<m-{id}@test.local>"),
            "subject": "re: hello",
            "from": "boss@corp.test",
            "to": "a@test.local",
            "in_reply_to": parent,
            "body": "the answer",
        });
        raw
    }

    fn e1_service(
        tag: &str,
        anchor: &str,
        session: &str,
        record_anchor: &str,
        id: u64,
    ) -> PullService<Script> {
        let home = temp_home(tag);
        write_binding(&home, "a@test.local", serde_json::json!({}));
        let address_dir = home
            .join("systems")
            .join("sys-1")
            .join(aimail_store::binding::BindingFile::dir_name("a@test.local"));
        write_outbound_meta(
            &address_dir,
            &format!("out-{id}@test.local"),
            session,
            record_anchor,
        );
        let script = Script::new();
        script.polls.borrow_mut().push(PollAnswer::Mail {
            deliveries: vec![reply_mail(id, &format!("<out-{id}@test.local>"))],
        });
        let mut config = poll_config();
        config.identity = "a@test.local".into();
        config.system_id = "sys-1".into();
        config.anchor = anchor.to_string();
        config.home = Some(home);
        PullService::new(config, script)
    }

    #[test]
    fn a_reply_to_our_own_mail_is_routed_to_the_session_that_sent_it() {
        let mut service = e1_service("e1-direct", "ws-a", "sess-sent", "ws-a", 81);
        match service.advance() {
            Step::Deliver { delivery } => {
                let (_envelope, route) = *delivery;
                assert_eq!(route.resolution, "direct");
                assert_eq!(route.session_id, "sess-sent");
                assert_eq!(route.moved_from, None);
            }
            other => panic!("expected a delivery, got {other:?}"),
        }
    }

    #[test]
    fn a_direct_reply_whose_record_lives_in_another_anchor_is_abandoned() {
        let mut service = e1_service("e1-foreign", "ws-a", "sess-other", "ws-b", 82);
        match service.advance() {
            Step::Deliver { delivery } => {
                let (_envelope, route) = *delivery;
                assert_eq!(
                    route.resolution, "anchor-moved",
                    "C16 outranks E1: a session in another workspace never receives this mail"
                );
                assert_eq!(route.moved_from.as_deref(), Some("ws-b"));
                assert_ne!(route.session_id, "sess-other");
            }
            other => panic!("expected a delivery, got {other:?}"),
        }
    }

    #[test]
    fn a_ping_is_answered_by_the_loop_because_no_host_sees_it() {
        let home = temp_home("ping");
        write_binding(&home, "a@test.local", serde_json::json!({}));
        let script = Script::new();
        let mut raw = mail(91);
        raw.body = serde_json::json!({
            "message_id": "<ping-91@test.local>",
            "subject": "__aimail_ping__:keepalive-91",
            "from": "probe@aimail.test",
            "to": "a@test.local",
            "body": "",
        });
        script.polls.borrow_mut().push(PollAnswer::Mail {
            deliveries: vec![raw],
        });

        let mut config = poll_config();
        config.identity = "a@test.local".into();
        config.system_id = "sys-1".into();
        config.home = Some(home);
        let mut service = PullService::new(config, script);

        // The ping is consumed, never delivered. The loop paces itself, so step until it has polled.
        for _ in 0..8 {
            match service.advance() {
                Step::Deliver { .. } => panic!("a keepalive must not reach a host"),
                Step::Idle(_) => {
                    if service.stats().intercepted > 0 {
                        break;
                    }
                }
                Step::Stop { .. } => break,
            }
        }
        assert_eq!(service.stats().intercepted, 1);
        // …and the pong went out from the loop itself, addressed to the prober.
        let sends = service.link_sends();
        assert_eq!(sends.len(), 1, "one ping ⇒ one pong");
        assert_eq!(sends[0].0, "probe@aimail.test");
        assert_eq!(sends[0].1, "__aimail_pong__:keepalive-91");
        assert!(
            service
                .drain_ledger()
                .iter()
                .any(|line| line.contains("pong sent")),
            "the ledger says the pong left"
        );
    }

    fn record_mail(id: u64) -> RawDelivery {
        let mut raw = mail(id);
        raw.body = serde_json::json!({
            "message_id": format!("<m-{id}@test.local>"),
            "subject": "record me",
            "from": "boss@corp.test",
            "to": "a@test.local",
            "references": [format!("<root-{id}@test.local>")],
            "body": "the body",
        });
        raw
    }

    #[test]
    fn step_fourteen_c_writes_meta_snapshot_and_index_row() {
        let home = temp_home("record");
        write_binding(&home, "a@test.local", serde_json::json!({}));
        let script = Script::new();
        script.polls.borrow_mut().push(PollAnswer::Mail {
            deliveries: vec![record_mail(71)],
        });

        let mut config = poll_config();
        config.identity = "a@test.local".into();
        config.system_id = "sys-1".into();
        config.month = Some("202612".into());
        config.home = Some(home.clone());
        let mut service = PullService::new(config, script);
        match service.advance() {
            Step::Deliver { .. } => {}
            other => panic!("expected a delivery, got {other:?}"),
        }

        let address_dir = home
            .join("systems")
            .join("sys-1")
            .join(aimail_store::binding::BindingFile::dir_name("a@test.local"));
        // 1) meta: always, in the sharded place, with the shipped field set.
        let meta_path =
            address_dir.join(aimail_store::meta::rel_path("m-71@test.local").expect("meta path"));
        let meta: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&meta_path).expect("meta written"))
                .expect("meta json");
        assert_eq!(meta["message_id"], serde_json::json!("m-71@test.local"));
        // Brackets stay, exactly as the shipped `_save_local_meta` leaves them: the id is normalised
        // where a path or a comparison needs it, not in the record.
        assert_eq!(meta["thread_id"], serde_json::json!("<root-71@test.local>"));
        assert_eq!(meta["direction"], serde_json::json!("inbound"));
        assert_eq!(meta["my_aimail_addr"], serde_json::json!("a@test.local"));

        // 2) snapshot: the agent-visible payload, under the month directory.
        let snapshot = address_dir
            .join("mail")
            .join("202612")
            .join("in-m-71@test.local.json");
        let saved: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&snapshot).expect("snapshot written"))
                .expect("snapshot json");
        assert_eq!(saved["subject"], serde_json::json!("record me"));
        assert_eq!(
            saved["recipients"]["to"],
            serde_json::json!(["a@test.local"]),
            "the snapshot is the preprocessed payload, not the raw one"
        );

        // 3) and the row search reads.
        let count = aimail_store::search::index_count(&address_dir.join("mail")).expect("index");
        assert_eq!(count, 1);
    }

    #[test]
    fn sealed_store_writes_only_ciphertext_and_no_fts_row() {
        let home = temp_home("record-sealed");
        write_binding(&home, "a@test.local", serde_json::json!({}));
        let script = Script::new();
        let mut raw = record_mail(72);
        raw.body["body"] = serde_json::json!("plaintext must not be stored");
        raw.body["sealed_storage"] = serde_json::json!({
            "envelope": "{\"v\":1,\"level\":\"restricted\"}",
            "bundles_b64": [],
            "level": "restricted"
        });
        raw.body["did"] = serde_json::json!({"body_signed": "plaintext must not be stored"});
        script.polls.borrow_mut().push(PollAnswer::Mail {
            deliveries: vec![raw],
        });
        let mut config = poll_config();
        config.identity = "a@test.local".into();
        config.system_id = "sys-1".into();
        config.month = Some("202612".into());
        config.home = Some(home.clone());
        std::env::set_var("AIMAIL_STORE", "sealed");
        let mut service = PullService::new(config, script);
        let _ = service.advance();
        std::env::remove_var("AIMAIL_STORE");
        let address_dir = home
            .join("systems")
            .join("sys-1")
            .join(aimail_store::binding::BindingFile::dir_name("a@test.local"));
        let snapshot = address_dir
            .join("mail")
            .join("202612")
            .join("in-m-72@test.local.json");
        let saved: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&snapshot).expect("snapshot written"))
                .expect("snapshot json");
        assert_eq!(saved["store_mode"], "sealed");
        assert_eq!(saved["body"], "{\"v\":1,\"level\":\"restricted\"}");
        assert_eq!(saved["sealed_storage"]["level"], "restricted");
        assert!(saved["did"].get("body_signed").is_none());
        assert_eq!(
            aimail_store::search::index_count(&address_dir.join("mail")).expect("index"),
            0
        );
    }

    #[test]
    fn snapshots_off_still_writes_meta_and_writes_no_snapshot() {
        let home = temp_home("record-off");
        write_binding(
            &home,
            "a@test.local",
            serde_json::json!({"save_raw_snapshots": false}),
        );
        let script = Script::new();
        script.polls.borrow_mut().push(PollAnswer::Mail {
            deliveries: vec![record_mail(72)],
        });

        let mut config = poll_config();
        config.identity = "a@test.local".into();
        config.system_id = "sys-1".into();
        config.month = Some("202612".into());
        config.home = Some(home.clone());
        let mut service = PullService::new(config, script);
        match service.advance() {
            Step::Deliver { .. } => {}
            other => panic!("expected a delivery, got {other:?}"),
        }

        let address_dir = home
            .join("systems")
            .join("sys-1")
            .join(aimail_store::binding::BindingFile::dir_name("a@test.local"));
        assert!(
            address_dir
                .join(aimail_store::meta::rel_path("m-72@test.local").expect("meta path"))
                .is_file(),
            "meta is the reply-chain dependency: the switch does not cover it"
        );
        assert!(
            !address_dir.join("mail").join("202612").exists(),
            "no snapshot directory when the mailbox turned snapshots off"
        );
        assert_eq!(
            aimail_store::search::index_count(&address_dir.join("mail")).unwrap_or(0),
            0,
            "no row either: the index describes a snapshot that is on disk"
        );
    }

    /// A source that answers from memory and remembers what it was asked.
    struct ScriptedProfiles {
        contacts: aimail_preprocess::contacts::Contacts,
        asked: std::sync::Mutex<Vec<Vec<String>>>,
        fails: bool,
    }

    impl ProfileSource for ScriptedProfiles {
        fn fetch(
            &self,
            addresses: &[String],
        ) -> Result<Option<aimail_preprocess::contacts::Contacts>, String> {
            self.asked.lock().expect("asked").push(addresses.to_vec());
            if self.fails {
                return Err("HTTP 500".to_string());
            }
            Ok(Some(self.contacts.clone()))
        }
    }

    fn contacts_fixture() -> aimail_preprocess::contacts::Contacts {
        let mut contacts = aimail_preprocess::contacts::Contacts {
            my_profile: Some("reviewer".to_string()),
            ..Default::default()
        };
        contacts
            .sender_profile
            .insert("boss@corp.test".to_string(), "manager".to_string());
        contacts
            .recipients_profile
            .insert("a@test.local".to_string(), "reviewer".to_string());
        contacts
    }

    fn profile_mail(id: u64) -> RawDelivery {
        let mut raw = mail(id);
        raw.body = serde_json::json!({
            "message_id": format!("<m-{id}@test.local>"),
            "subject": "who am I",
            "from": "boss@corp.test",
            "to": "a@test.local",
            "cc": "peer@corp.test",
            "body": "hello",
        });
        raw
    }

    #[test]
    fn step_ten_injects_the_three_profiles_and_asks_sender_first() {
        let home = temp_home("profiles");
        write_binding(&home, "a@test.local", serde_json::json!({}));
        let script = Script::new();
        script.polls.borrow_mut().push(PollAnswer::Mail {
            deliveries: vec![profile_mail(61)],
        });

        let mut config = poll_config();
        config.identity = "a@test.local".into();
        config.system_id = "sys-1".into();
        config.home = Some(home);
        let source = std::sync::Arc::new(ScriptedProfiles {
            contacts: contacts_fixture(),
            asked: std::sync::Mutex::new(Vec::new()),
            fails: false,
        });
        struct Shared(std::sync::Arc<ScriptedProfiles>);
        impl ProfileSource for Shared {
            fn fetch(
                &self,
                addresses: &[String],
            ) -> Result<Option<aimail_preprocess::contacts::Contacts>, String> {
                self.0.fetch(addresses)
            }
        }
        let mut service =
            PullService::new(config, script).with_profiles(Box::new(Shared(source.clone())));

        match service.advance() {
            Step::Deliver { delivery } => {
                let (envelope, _route) = *delivery;
                assert_eq!(
                    envelope.payload["my_profile"],
                    serde_json::json!("reviewer")
                );
                assert_eq!(
                    envelope.payload["sender_profile"]["boss@corp.test"],
                    serde_json::json!("manager")
                );
                assert_eq!(
                    envelope.payload["recipients_profile"]["a@test.local"],
                    serde_json::json!("reviewer")
                );
            }
            other => panic!("expected a delivery, got {other:?}"),
        }
        let asked = source.asked.lock().expect("asked").clone();
        assert_eq!(
            asked[0],
            vec![
                "boss@corp.test".to_string(),
                "a@test.local".to_string(),
                "peer@corp.test".to_string()
            ],
            "the sender is first: the endpoint answers my_profile for the first address"
        );
    }

    #[test]
    fn a_failed_profile_lookup_costs_the_profiles_and_nothing_else() {
        let home = temp_home("profiles-fail");
        write_binding(&home, "a@test.local", serde_json::json!({}));
        let script = Script::new();
        script.polls.borrow_mut().push(PollAnswer::Mail {
            deliveries: vec![profile_mail(62)],
        });

        let mut config = poll_config();
        config.identity = "a@test.local".into();
        config.system_id = "sys-1".into();
        config.home = Some(home);
        let mut service =
            PullService::new(config, script).with_profiles(Box::new(ScriptedProfiles {
                contacts: contacts_fixture(),
                asked: std::sync::Mutex::new(Vec::new()),
                fails: true,
            }));

        match service.advance() {
            Step::Deliver { delivery } => {
                let (envelope, _route) = *delivery;
                assert!(
                    envelope.payload.get("my_profile").is_none(),
                    "a lookup failure injects nothing, it does not fake a profile"
                );
                assert_eq!(envelope.payload["subject"], serde_json::json!("who am I"));
            }
            other => panic!("the mail is still delivered, got {other:?}"),
        }
    }

    #[test]
    fn attachments_are_fetched_saved_and_inlined_by_the_chain() {
        use std::os::unix::fs::PermissionsExt as _;
        let home = temp_home("attachments");
        write_binding(&home, "a@test.local", serde_json::json!({}));
        let script = Script::new();
        let mut raw = mail(51);
        raw.body = serde_json::json!({
            "message_id": "<m-51@test.local>",
            "subject": "with a note",
            "to": "a@test.local",
            "body": "see attached",
            "attachments": [
                {"attachment_id": "a1", "filename": "note.md"},
                {"attachment_id": "missing", "filename": "gone.txt"}
            ],
        });
        script.polls.borrow_mut().push(PollAnswer::Mail {
            deliveries: vec![raw],
        });

        let mut source = ScriptedAttachments {
            bytes: std::collections::BTreeMap::new(),
        };
        source
            .bytes
            .insert("a1".to_string(), b"# note\nbody".to_vec());

        let mut config = poll_config();
        config.identity = "a@test.local".into();
        config.system_id = "sys-1".into();
        config.month = Some("202612".into());
        config.home = Some(home.clone());
        let mut service = PullService::new(config, script).with_attachments(Box::new(source));

        match service.advance() {
            Step::Deliver { delivery } => {
                let (envelope, _route) = *delivery;
                assert_eq!(
                    envelope.attachments.len(),
                    1,
                    "the missing one is skipped, not fatal"
                );
                assert_eq!(envelope.attachments_md.len(), 1);
                assert_eq!(envelope.attachments_md[0]["name"], "note.md");
                assert!(envelope.attachments_md[0]["text"]
                    .as_str()
                    .expect("text")
                    .starts_with("```md"));
                assert_eq!(envelope.payload["attachments_md"][0]["name"], "note.md");
                let saved = &envelope.attachments[0];
                assert_eq!(
                    saved,
                    &home.join(
                        "systems/sys-1/a_test.local/mail/202612/attch/m-51_test.local/note.md"
                    )
                );
                assert_eq!(std::fs::read(saved).expect("read"), b"# note\nbody");
                let mode = std::fs::metadata(saved).expect("stat").permissions().mode() & 0o777;
                assert_eq!(mode, 0o600, "an attachment is mail content");
                assert!(service
                    .drain_ledger()
                    .iter()
                    .any(|line| line.contains("attachment gone.txt not fetched")));
            }
            other => panic!("expected a delivery, got {other:?}"),
        }
    }

    #[test]
    fn a_verifier_drop_never_persists_attachments_or_mail_index() {
        let mut raw = mail(71);
        raw.body = serde_json::json!({
            "message_id": "<m-71@test.local>",
            "subject": "reject me",
            "to": "a@test.local",
            "body": "should never be indexed",
            "attachments": [{"attachment_id": "a1", "filename": "secret.txt"}]
        });
        let mut source = ScriptedAttachments {
            bytes: std::collections::BTreeMap::new(),
        };
        source
            .bytes
            .insert("a1".to_string(), b"not persisted".to_vec());
        let (mut service, home) = verifier_service(
            "verifier-drop",
            StaticVerifier {
                drop: Some(VerifyDrop {
                    reason: "signature_invalid".to_string(),
                    detail: "reject".to_string(),
                    audit: Vec::new(),
                }),
                signed_body: None,
                verdict: "reject",
                reason: "signature_invalid",
            },
            raw,
            Some(source),
        );
        let mut delivered = false;
        for _ in 0..8 {
            match service.advance() {
                Step::Deliver { .. } => delivered = true,
                Step::Idle(_) => break,
                Step::Stop { .. } => break,
            }
        }
        assert!(!delivered, "a dropped delivery must never reach the host");
        assert_eq!(service.stats().dropped, 1);
        let address = home
            .join("systems")
            .join("sys-1")
            .join(aimail_store::binding::BindingFile::dir_name("a@test.local"));
        assert!(
            !address.join("mail").exists(),
            "no attachment/meta/snapshot tree for a rejected mail"
        );
        assert!(
            !address.join("mail").join("202612").exists(),
            "no month bucket for a rejected mail"
        );
    }

    #[test]
    fn a_verified_delivery_uses_the_signed_body_for_payload_and_index() {
        let mut raw = mail(72);
        raw.body = serde_json::json!({
            "message_id": "<m-72@test.local>",
            "subject": "signed content",
            "to": "a@test.local",
            "body": "UNSIGNED gateway rendition"
        });
        let (mut service, home) = verifier_service(
            "signed-body",
            StaticVerifier {
                drop: None,
                signed_body: Some("SIGNED BODY\n"),
                verdict: "accept",
                reason: "accept",
            },
            raw,
            None,
        );
        let envelope = match service.advance() {
            Step::Deliver { delivery } => {
                let (envelope, _route) = *delivery;
                envelope
            }
            other => panic!("expected a delivery, got {other:?}"),
        };
        assert_eq!(envelope.payload["body"], "SIGNED BODY\n");
        assert_eq!(envelope.payload["did_verdict"], "accept");
        assert_eq!(envelope.payload["did_reason"], "accept");

        let snapshot = home.join("systems/sys-1/a_test.local/mail/202612/in-m-72@test.local.json");
        let saved: serde_json::Value =
            serde_json::from_slice(&std::fs::read(snapshot).expect("snapshot"))
                .expect("snapshot json");
        assert_eq!(saved["body"], "SIGNED BODY\n");
        assert_eq!(saved["did_verdict"], "accept");
    }

    #[test]
    fn ping_and_mail_in_one_chunk_both_survive_the_read() {
        let link = HttpLink::new(ServiceConfig::new("http://127.0.0.1:9"));
        {
            let mut events = link.events.lock().expect("events lock");
            events.push_back(SseEvent::Ping);
            events.push_back(SseEvent::Mail(vec![serde_json::json!({
                "deliveries": [{"id": 42, "email": "a@test.local"}],
                "body": {"message_id": "<m-42@test.local>"}
            })]));
        }
        assert_eq!(link.next_frame(), Frame::Ping);
        match link.next_frame() {
            Frame::Mail { deliveries } => {
                assert_eq!(deliveries.len(), 1);
                assert_eq!(deliveries[0].id, 42);
            }
            other => panic!("the mail after the ping must not be dropped: {other:?}"),
        }
    }

    /// A source that remembers which threads served it.
    struct ThreadedAttachments {
        threads: std::sync::Mutex<Vec<std::thread::ThreadId>>,
    }

    impl AttachmentSource for ThreadedAttachments {
        fn fetch(&self, _identity: &str, _id: &str) -> Result<Vec<u8>, String> {
            self.threads
                .lock()
                .expect("lock")
                .push(std::thread::current().id());
            Ok(b"x".to_vec())
        }
    }

    #[test]
    fn multi_address_group_uses_the_delivery_identity_for_attachments_and_payload() {
        let home = temp_home("multi-identity");
        write_binding(&home, "a@test.local", serde_json::json!({}));
        write_binding(&home, "rep@test.local", serde_json::json!({}));
        let script = Script::new();
        let mut raw = mail(52);
        raw.body = serde_json::json!({
            "message_id": "<m-52@test.local>",
            "subject": "for the member",
            "to": "a@test.local",
            "attachments": [{"attachment_id": "a1", "filename": "note.txt"}],
        });
        script.polls.borrow_mut().push(PollAnswer::Mail {
            deliveries: vec![raw],
        });

        struct Spy(std::sync::Arc<std::sync::Mutex<Vec<String>>>);
        impl AttachmentSource for Spy {
            fn fetch(&self, identity: &str, _id: &str) -> Result<Vec<u8>, String> {
                self.0.lock().expect("lock").push(identity.to_string());
                Ok(b"payload".to_vec())
            }
        }
        let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));

        let mut config = poll_config();
        // The group representative is a different mailbox, exactly the multi-address case.
        config.identity = "rep@test.local".into();
        config.system_id = "sys-1".into();
        config.month = Some("202612".into());
        config.home = Some(home);
        let mut service =
            PullService::new(config, script).with_attachments(Box::new(Spy(seen.clone())));
        match service.advance() {
            Step::Deliver { delivery } => {
                let (envelope, _route) = *delivery;
                assert_eq!(envelope.delivery_email, "a@test.local");
                assert_eq!(
                    envelope.payload["my_aimail_addr"],
                    serde_json::json!("a@test.local"),
                    "the payload answers as the delivery address, not the group representative"
                );
            }
            other => panic!("expected a delivery, got {other:?}"),
        }
        assert_eq!(
            seen.lock().expect("lock").as_slice(),
            ["a@test.local"],
            "the attachment permission must be fetched as the recipient address"
        );
    }

    #[test]
    fn attachment_downloads_run_on_worker_threads() {
        let home = temp_home("parallel");
        write_binding(&home, "a@test.local", serde_json::json!({}));
        let script = Script::new();
        let mut raw = mail(61);
        raw.body = serde_json::json!({
            "message_id": "m-61",
            "subject": "two attachments",
            "to": "a@test.local",
            "attachments": [
                {"attachment_id": "a1", "filename": "one.txt"},
                {"attachment_id": "a2", "filename": "two.txt"}
            ],
        });
        script.polls.borrow_mut().push(PollAnswer::Mail {
            deliveries: vec![raw],
        });

        let source = std::sync::Arc::new(ThreadedAttachments {
            threads: std::sync::Mutex::new(Vec::new()),
        });
        struct Shared(std::sync::Arc<ThreadedAttachments>);
        impl AttachmentSource for Shared {
            fn fetch(&self, identity: &str, id: &str) -> Result<Vec<u8>, String> {
                self.0.fetch(identity, id)
            }
        }

        let mut config = poll_config();
        config.identity = "a@test.local".into();
        config.system_id = "sys-1".into();
        config.month = Some("202612".into());
        config.home = Some(home);
        let mut service =
            PullService::new(config, script).with_attachments(Box::new(Shared(source.clone())));

        let delivered = run_rounds(
            &mut service,
            HostVerdict::Accepted {
                detail: String::new(),
            },
            2,
        );
        assert_eq!(delivered.len(), 1);
        let threads = source.threads.lock().expect("lock").clone();
        assert_eq!(threads.len(), 2, "both attachments were fetched");
        assert_ne!(
            threads[0], threads[1],
            "the downloads must overlap, not queue behind each other"
        );
    }

    #[test]
    fn an_id_already_offered_is_not_offered_twice_but_a_declined_one_comes_back() {
        let script = Script::new();
        // The script serves its polls last-pushed first: push them in reverse.
        script.polls.borrow_mut().push(PollAnswer::Mail {
            deliveries: vec![mail(2), mail(2)],
        });
        script.polls.borrow_mut().push(PollAnswer::Mail {
            deliveries: vec![mail(1), mail(1)],
        });
        let mut service = PullService::new(poll_config(), script);

        // First offer lands, the duplicate is dropped, the second mail is skipped, and the skipped id
        // comes back on the next round (the shipped `seen` semantics).
        let first = match service.advance() {
            Step::Deliver { delivery } => delivery.0.delivery_id,
            other => panic!("expected a delivery, got {other:?}"),
        };
        assert_eq!(first, 1);
        service.feed(&HostVerdict::Accepted {
            detail: String::new(),
        });

        let second = match service.advance() {
            Step::Deliver { delivery } => delivery.0.delivery_id,
            other => panic!("expected a delivery, got {other:?}"),
        };
        assert_eq!(second, 2, "the duplicate id 1 was not offered again");
        service.feed(&HostVerdict::Skipped {
            reason: "paused".into(),
        });

        let third = match service.advance() {
            Step::Deliver { delivery } => delivery.0.delivery_id,
            other => panic!("expected the skipped id to come back, got {other:?}"),
        };
        assert_eq!(third, 2);
    }

    #[test]
    fn a_ping_is_consumed_without_an_agent_run() {
        let script = Script::new();
        let mut ping = mail(31);
        ping.body = serde_json::json!({"subject": "__aimail_ping__:p-9", "body": "hi"});
        script.polls.borrow_mut().push(PollAnswer::Mail {
            deliveries: vec![ping],
        });
        let mut service = PullService::new(poll_config(), script);

        let delivered = run_rounds(
            &mut service,
            HostVerdict::Accepted {
                detail: String::new(),
            },
            2,
        );
        assert!(
            delivered.is_empty(),
            "a keepalive must never reach an agent"
        );
        assert_eq!(service.stats().intercepted, 1);
        assert_eq!(
            service.link.acks.borrow().as_slice(),
            &[vec![31]],
            "the ping is consumed: acked, so it is not offered again"
        );
        assert!(service
            .drain_ledger()
            .iter()
            .any(|line| line.contains("intercept ping")));
    }

    #[test]
    fn a_delivered_mail_arrives_preprocessed() {
        let home = temp_home("envelope");
        write_binding(
            &home,
            "a@test.local",
            serde_json::json!({"system_name": "agent"}),
        );
        let script = Script::new();
        let mut raw = mail(41);
        raw.body = serde_json::json!({
            "message_id": "<m-41@test.local>",
            "subject": "hello",
            "from": "boss@corp.com",
            "to": "support.alice.agent@test.local",
            "body": "please review",
            "references": "<root@test.local>",
        });
        script.polls.borrow_mut().push(PollAnswer::Mail {
            deliveries: vec![raw],
        });
        let mut config = poll_config();
        config.identity = "a@test.local".into();
        config.system_id = "sys-1".into();
        config.system_name = "agent".into();
        config.host_context.personas_supported = true;
        config.home = Some(home);
        let mut service = PullService::new(config, script);

        match service.advance() {
            Step::Deliver { delivery } => {
                let (envelope, route) = *delivery;
                // The chain ran: persona parsed, recipients rendered, context built, thread resolved.
                assert_eq!(envelope.persona, "support");
                assert_eq!(envelope.sys_name, "agent");
                assert!(!envelope.recipients_text.is_empty());
                assert_eq!(envelope.thread_id, "root@test.local");
                assert_eq!(
                    envelope.ctx.get("INQUIRY_SENDER").map(String::as_str),
                    Some("boss@corp.com")
                );
                assert_eq!(
                    envelope.payload["message_id"], "m-41@test.local",
                    "the id is normalised once, here"
                );
                assert_eq!(route.thread_root, envelope.thread_id);
            }
            other => panic!("expected a preprocessed delivery, got {other:?}"),
        }
    }

    #[test]
    fn a_paused_address_is_skipped_without_asking_the_host() {
        let home = temp_home("paused");
        write_binding(&home, "a@test.local", serde_json::json!({"paused": true}));

        let script = Script::new();
        script.polls.borrow_mut().push(PollAnswer::Mail {
            deliveries: vec![mail(5)],
        });
        let mut config = poll_config();
        config.identity = "a@test.local".into();
        config.home = Some(home);
        let mut service = PullService::new(config, script);

        // Never a Deliver: the kernel answered "paused" itself.
        let delivered = run_rounds(
            &mut service,
            HostVerdict::Accepted {
                detail: String::new(),
            },
            2,
        );
        assert!(
            delivered.is_empty(),
            "a paused address must not reach the host"
        );
        assert_eq!(service.stats().skipped, 1);
        assert!(
            service.link.acks.borrow().is_empty(),
            "a skipped mail is not acked"
        );
        assert!(
            service
                .drain_ledger()
                .iter()
                .any(|line| line.contains("paused")),
            "the skip must be on the record"
        );
    }

    #[test]
    fn a_known_thread_is_routed_to_its_recorded_session() {
        let home = temp_home("followup");
        write_binding(&home, "a@test.local", serde_json::json!({}));
        let store = aimail_store::Store::at(
            home.join("systems")
                .join("sys-1")
                .join(aimail_store::binding::BindingFile::dir_name("a@test.local")),
        );
        store.write_thread_edge(&aimail_store::thread_ledger::ThreadEdge {
            root: "root@test.local".into(),
            anchor: String::new(),
            workspace_path: String::new(),
            session_id: "s-42".into(),
            updated_at: String::new(),
        });

        let script = Script::new();
        let mut delivery = mail(6);
        delivery.body = serde_json::json!({"references": "<root@test.local>"});
        script.polls.borrow_mut().push(PollAnswer::Mail {
            deliveries: vec![delivery],
        });
        let mut config = poll_config();
        config.identity = "a@test.local".into();
        config.home = Some(home);
        let mut service = PullService::new(config, script);

        match service.advance() {
            Step::Deliver { delivery } => {
                let (_delivery, route) = *delivery;
                assert_eq!(route.resolution, "followup");
                assert_eq!(
                    route.session_id, "s-42",
                    "the host does not re-derive the session"
                );
                assert_eq!(route.thread_root, "root@test.local");
                assert!(route
                    .binding_path
                    .ends_with(aimail_contract::naming::BINDING_FILE));
            }
            other => panic!("expected a routed delivery, got {other:?}"),
        }
    }

    #[test]
    fn a_poll_round_is_delivered_and_acked() {
        let script = Script::new();
        script.polls.borrow_mut().push(PollAnswer::Mail {
            deliveries: vec![mail(7)],
        });
        let mut service = PullService::new(poll_config(), script);

        let delivered = run_rounds(
            &mut service,
            HostVerdict::Accepted {
                detail: String::new(),
            },
            2,
        );
        assert_eq!(delivered.len(), 1);
        assert_eq!(delivered[0].delivery_id, 7);
        assert_eq!(delivered[0].payload["subject"], "hi");
        assert_eq!(service.stats().delivered, 1);
        assert_eq!(service.stats().acked, 1);
        assert_eq!(service.link.acks.borrow().as_slice(), &[vec![7]]);
    }

    #[test]
    fn a_skipped_delivery_is_never_acked() {
        let script = Script::new();
        script.polls.borrow_mut().push(PollAnswer::Mail {
            deliveries: vec![mail(1), mail(2)],
        });
        let mut service = PullService::new(poll_config(), script);

        // First delivery lands, second is skipped: only the first may be acked.
        let mut delivered: Vec<u64> = Vec::new();
        match service.advance() {
            Step::Deliver { delivery } => {
                let (envelope, _route) = *delivery;
                delivered.push(envelope.delivery_id);
                service.feed(&HostVerdict::Accepted {
                    detail: String::new(),
                });
            }
            other => panic!("expected a delivery, got {other:?}"),
        }
        match service.advance() {
            Step::Deliver { delivery } => {
                let (envelope, _route) = *delivery;
                delivered.push(envelope.delivery_id);
                service.feed(&HostVerdict::Skipped {
                    reason: "paused".into(),
                });
            }
            other => panic!("expected a delivery, got {other:?}"),
        }
        // One more turn lets the round close (ack + machine event).
        let _ = service.advance();

        assert_eq!(delivered, vec![1, 2], "the ids, in delivery order");
        assert_eq!(service.link.acks.borrow().as_slice(), &[vec![1]]);
        assert_eq!(service.stats().skipped, 1);
        assert_eq!(service.stats().acked, 1);
        assert!(
            service
                .drain_ledger()
                .iter()
                .any(|line| line.contains("ack 1 id")),
            "the ack must be on the record"
        );
    }

    #[test]
    fn a_failed_delivery_is_retried_next_round_not_acked() {
        let script = Script::new();
        script.polls.borrow_mut().push(PollAnswer::Mail {
            deliveries: vec![mail(3)],
        });
        let mut service = PullService::new(poll_config(), script);
        let delivered = run_rounds(
            &mut service,
            HostVerdict::Failed {
                detail: "host raised".into(),
            },
            2,
        );
        assert_eq!(delivered.len(), 1);
        assert_eq!(service.stats().failed, 1);
        assert!(
            service.link.acks.borrow().is_empty(),
            "a failure is not acked"
        );
    }

    #[test]
    fn an_empty_round_asks_for_the_interval() {
        let script = Script::new();
        let mut service = PullService::new(poll_config(), script);
        match service.advance() {
            Step::Idle(ms) => assert_eq!(ms, 1, "the configured interval"),
            other => panic!("expected an idle step, got {other:?}"),
        }
    }

    #[test]
    fn an_auth_failure_stops_the_loop_for_the_whole_group() {
        let script = Script::new();
        script.polls.borrow_mut().push(PollAnswer::Failed {
            reason: "401".into(),
            auth: true,
        });
        let mut service = PullService::new(poll_config(), script);
        loop {
            match service.advance() {
                Step::Stop { reason, fatal } => {
                    assert!(fatal, "an auth refusal must stop the group, not retry it");
                    assert_eq!(reason, "auth-fatal");
                    break;
                }
                Step::Idle(_) | Step::Deliver { .. } => continue,
            }
        }
    }

    #[test]
    fn a_refused_probe_falls_back_to_polling() {
        let script = Script::new();
        script.probes.borrow_mut().push(ProbeAnswer::Refused {
            reason: "404".into(),
            status: None,
        });
        script.polls.borrow_mut().push(PollAnswer::Mail {
            deliveries: vec![mail(11)],
        });
        let mut config = ServiceConfig::new("http://127.0.0.1:9");
        config.agent_system_id = "z6Mkug86Jg1ebRPcyDbvKTNeRT5QCC6JWu13yHsY7pRYecZK".into();
        config.mode = Mode::Auto;
        config.interval_ms = 1;
        let mut service = PullService::new(config, script);

        let delivered = run_rounds(
            &mut service,
            HostVerdict::Accepted {
                detail: String::new(),
            },
            3,
        );
        assert_eq!(delivered.len(), 1);
        assert_eq!(delivered[0].delivery_id, 11);
    }

    #[test]
    fn a_stream_frame_is_delivered_then_acked() {
        let script = Script::new();
        script.probes.borrow_mut().push(ProbeAnswer::Stream {
            content_type: "text/event-stream".into(),
        });
        script.opens.borrow_mut().push(StreamAnswer::Opened);
        // The script pops from the end: last pushed is served first.
        script.frames.borrow_mut().push(Frame::Closed {
            reason: "max-life".into(),
        });
        script.frames.borrow_mut().push(Frame::Mail {
            deliveries: vec![mail(21)],
        });
        let mut config = ServiceConfig::new("http://127.0.0.1:9");
        config.agent_system_id = "z6Mkug86Jg1ebRPcyDbvKTNeRT5QCC6JWu13yHsY7pRYecZK".into();
        config.mode = Mode::Stream;
        config.interval_ms = 1;
        let mut service = PullService::new(config, script);

        // The open now also spends one round on the catch-up poll, so the budget is 5, not 3.
        let delivered = run_rounds(
            &mut service,
            HostVerdict::Accepted {
                detail: String::new(),
            },
            5,
        );
        assert_eq!(delivered.len(), 1);
        assert_eq!(delivered[0].delivery_id, 21);
        assert_eq!(service.stats().acked, 1);
    }

    #[test]
    fn an_agent_scoped_binding_pulls_the_aggregate_surface() {
        // The gateway retired the per-address pull endpoints (410 pull_scope_retired): an address whose
        // binding carries an AgentSystemId must use the aggregate legs, and every leg must carry the
        // id and the anchor claim — a leg without them is refused, which shows up as a host that
        // queues mail forever.
        let config = config_from_json(
            &serde_json::json!({
                "base_url": "http://gw.test",
                "identity": "a@test.local",
                "anchor": "a@test.local;abc",
                "agent_system_id": "z6MktvdKuRtW7PYT2yFaS2bVHt4G2EvuRrwfKr6CvcedZEoA",
            })
            .to_string(),
        )
        .expect("config");
        assert_eq!(config.pending_path(), AGENT_SYSTEM_PENDING_PATH);
        assert_eq!(config.ack_path(), AGENT_SYSTEM_ACK_PATH);
        assert_eq!(config.stream_path(), AGENT_SYSTEM_STREAM_PATH);
        let headers = signed_headers(&config, "POST", config.pending_path(), b"{}");
        let named = |name: &str| {
            headers
                .iter()
                .find(|(key, _)| key == name)
                .map(|(_, value)| value.clone())
        };
        assert_eq!(
            named("X-Aimail-Client-Id"),
            Some("z6MktvdKuRtW7PYT2yFaS2bVHt4G2EvuRrwfKr6CvcedZEoA".to_string())
        );
        assert_eq!(
            named("X-Aimail-Anchor"),
            Some("a@test.local;abc".to_string())
        );
    }

    #[test]
    fn the_retired_admin_pull_surface_is_gone() {
        // Per-address / system-scope pull was retired on the gateway (410) and is now absent here as
        // well: there is no fallback path, so a binding without an AgentSystemId cannot be aimed at a
        // surface that no longer exists — the SDKs refuse such a binding and say "re-activate".
        let config =
            config_from_json(&serde_json::json!({ "base_url": "http://gw.test" }).to_string())
                .expect("config");
        assert_eq!(config.pending_path(), AGENT_SYSTEM_PENDING_PATH);
        assert_eq!(config.ack_path(), AGENT_SYSTEM_ACK_PATH);
        assert_eq!(config.stream_path(), AGENT_SYSTEM_STREAM_PATH);
        let headers = signed_headers(&config, "POST", config.pending_path(), b"{}");
        assert!(!headers.iter().any(|(key, _)| key == "X-Aimail-Client-Id"));
    }

    #[test]
    fn client_pull_headers_are_client_signed_without_address_did() {
        use aimail_host::Keystore as _;

        let home = std::env::temp_dir().join(format!(
            "aimail-client-pull-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let profile = home.with_file_name("profile-a");
        std::fs::create_dir_all(&profile).unwrap();
        let host =
            aimail_store::client::ensure_host_identity_with_fingerprint(&home, &profile, "fp-pull")
                .unwrap();
        let client_id = host.host_did.clone();
        let email = "alice@test.local";
        let leaf = aimail_store::binding::BindingFile::at(&home).address_dir("sys1", email);
        std::fs::create_dir_all(&leaf).unwrap();
        let keystore = aimail_store::keystore::FileKeystore::new(&leaf);
        let key = keystore
            .generate(aimail_types::KeyPurpose::ApiAccess)
            .unwrap();
        let did = keystore.key_did(&key).unwrap();
        let doc = aimail_store::binding::BindingDoc::parse(
            serde_json::json!({
                "email": email,
                "gateway_url": "http://gw.test",
                "system_id": "sys1",
                "did_api": did,
                "agent_system_id": client_id,
                "host_id": host.host_id,
                "workspace_binding": "1ca93fb661cba2d5a7e8cccfc261e72411b641880e5b4cd90412966cc5cb3fe4",
                "workspace_path": "/work/alice",
            })
            .to_string()
            .as_bytes(),
        )
        .unwrap();
        aimail_store::binding::BindingFile::at(&home)
            .write("sys1", email, &doc)
            .unwrap();
        let config = config_from_json(
            &serde_json::json!({
                "base_url": "http://gw.test",
                "identity": email,
                "home": home,
                "agent_system_id": client_id,
            })
            .to_string(),
        )
        .unwrap();
        let headers = signed_headers(&config, "POST", config.pending_path(), b"{}");
        let has = |name: &str| headers.iter().any(|(key, _)| key == name);
        assert!(has("X-Aimail-Client-Signature"));
        assert!(has("X-Aimail-Client-Id"));
        assert!(has("X-Aimail-Anchor"));
        assert!(has("X-Aimail-Timestamp"));
        assert!(has("X-Aimail-Nonce"));
        assert!(
            !has("X-Aimail-Did"),
            "client pull must not use the address DID"
        );
        assert!(
            !has("X-Aimail-Signature"),
            "client pull must not use address HttpSig"
        );
        // The JSON seam used by hosts/probes may carry the client id in its extra headers; it is
        // a signing input, not just a decorative header. Signing only after merging extras would
        // produce a request the client-auth layer rejects with 401.
        let via_extra = signed_headers_for_home_with_client(
            "",
            email,
            "",
            Some(&home),
            "POST",
            config.pending_path(),
            b"{}",
            Some(&client_id),
        );
        assert!(
            via_extra
                .iter()
                .any(|(key, _)| key == "X-Aimail-Client-Signature"),
            "client id from extra headers must be signed: {via_extra:?}"
        );
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn client_pull_canonical_hashes_are_pinned() {
        assert_eq!(
            canonical_hash(&[
                "a@test.local|sys1".to_string(),
                "b@test.local|sys2".to_string(),
            ]),
            "141b1ec9c33cf1a417827e3a97fe7204a5df9604f815723eab73db845b137d99"
        );
        assert_eq!(
            canonical_hash(&[format!("a@test.local;{}", "a".repeat(64))]),
            "48901f70fb516863c450b34b848bd3d9261258d34b7056846371c95f9ff0d142"
        );
    }

    #[test]
    fn no_request_signer_means_no_hardcoded_hmac_fallback() {
        let mut config = ServiceConfig::new("http://gw.test");
        config.identity = "alice@test.local".into();
        let headers = signed_headers(&config, "GET", "/api/v1/whoami", b"");
        assert!(!headers.iter().any(|(key, _)| key == "X-Api-Signature"));
        assert!(!headers.iter().any(|(key, _)| key == "X-Api-Timestamp"));
        assert!(!headers.iter().any(|(key, _)| key == "X-Api-Identity"));
        assert!(!headers.iter().any(|(key, _)| key == "X-Aimail-Did"));
    }

    #[test]
    fn did_signer_emits_httpsig_headers_instead_of_hmac() {
        struct TestSigner {
            did: String,
            seed: [u8; 32],
        }
        impl RequestSigner for TestSigner {
            fn did(&self) -> &str {
                &self.did
            }
            fn sign(&self, input: &[u8]) -> Result<Vec<u8>, String> {
                Ok(did_sdk::crypto::ed25519::sign_with_seed(&self.seed, input))
            }
        }
        let seed = [5u8; 32];
        let public = did_sdk::crypto::ed25519::public_key_from_seed(&seed);
        let did = did_sdk::crypto::encode_did_key(&public);
        let mut config = ServiceConfig::new("http://gw.test");
        config.identity = "Alice@Example.com".into();
        config.request_signer = Some(SharedRequestSigner(std::sync::Arc::new(TestSigner {
            did: did.clone(),
            seed,
        })));
        let headers = signed_headers(&config, "GET", "/api/v1/whoami", b"");
        let get = |name: &str| {
            headers
                .iter()
                .find(|(key, _)| key == name)
                .map(|(_, value)| value.clone())
        };
        assert_eq!(get("X-Aimail-Did").as_deref(), Some(did.as_str()));
        assert_eq!(
            get("X-Aimail-Address").as_deref(),
            Some("alice@example.com")
        );
        assert!(!headers.iter().any(|(key, _)| key == "X-Api-Signature"));
        let nonce = get("X-Aimail-Nonce").unwrap();
        let signature = get("X-Aimail-Signature").unwrap();
        let parts = aimail_protocol::httpsig::HttpSigParts {
            method: "GET",
            path_and_query: "/api/v1/whoami",
            timestamp_ms: get("X-Aimail-Timestamp").unwrap().parse().unwrap(),
            nonce: &nonce,
            body: b"",
            did: &did,
            address: "alice@example.com",
        };
        assert!(aimail_protocol::httpsig::verify_signature(
            &parts, &signature
        ));
    }

    #[test]
    fn config_json_installs_the_api_access_request_signer_from_the_address_binding() {
        use aimail_host::Keystore as _;

        let home = std::env::temp_dir().join(format!(
            "aimail-did-signer-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let email = "alice@test.local";
        let leaf = aimail_store::binding::BindingFile::at(&home).address_dir("sys1", email);
        std::fs::create_dir_all(&leaf).unwrap();
        let keystore = aimail_store::keystore::FileKeystore::new(&leaf);
        let key = keystore
            .generate(aimail_types::KeyPurpose::ApiAccess)
            .unwrap();
        let did = keystore.key_did(&key).unwrap();
        let doc = aimail_store::binding::BindingDoc::parse(
            serde_json::json!({"email": email, "did_api": did})
                .to_string()
                .as_bytes(),
        )
        .unwrap();
        aimail_store::binding::BindingFile::at(&home)
            .write("sys1", email, &doc)
            .unwrap();
        let config = config_from_json(
            &serde_json::json!({
                "base_url": "http://gw.test",
                "identity": email,
                "home": home,
            })
            .to_string(),
        )
        .unwrap();
        assert!(
            config.request_signer.is_some(),
            "api-access signer was not installed"
        );
        let headers = signed_headers(&config, "GET", "/api/v1/whoami", b"");
        assert!(headers.iter().any(|(name, _)| name == "X-Aimail-Did"));
        assert!(!headers.iter().any(|(name, _)| name == "X-Api-Signature"));
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn signed_headers_for_home_uses_the_binding_did_signer() {
        use aimail_host::Keystore as _;

        let home = std::env::temp_dir().join(format!(
            "aimail-direct-did-signer-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let email = "alice@test.local";
        let leaf = aimail_store::binding::BindingFile::at(&home).address_dir("sys1", email);
        std::fs::create_dir_all(&leaf).unwrap();
        let keystore = aimail_store::keystore::FileKeystore::new(&leaf);
        let key = keystore
            .generate(aimail_types::KeyPurpose::ApiAccess)
            .unwrap();
        let did = keystore.key_did(&key).unwrap();
        let doc = aimail_store::binding::BindingDoc::parse(
            serde_json::json!({"email": email, "did_api": did})
                .to_string()
                .as_bytes(),
        )
        .unwrap();
        aimail_store::binding::BindingFile::at(&home)
            .write("sys1", email, &doc)
            .unwrap();
        let headers = signed_headers_for_home(
            "http://gw.test",
            email,
            "",
            Some(&home),
            "GET",
            "/api/v1/whoami",
            b"",
        );
        assert!(
            headers.iter().any(|(name, _)| name == "X-Aimail-Did"),
            "headers: {headers:?}"
        );
        assert!(
            !headers.iter().any(|(name, _)| name == "X-Api-Signature"),
            "legacy HMAC must not be emitted when DID signing is available"
        );
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn config_json_parses_per_source_attestation_trust_roots() {
        let config = config_from_json(
            &serde_json::json!({
                "base_url": "http://gw.test",
                "anchor_sources": ["https://peer.example/"],
                "anchor_source_trust_roots": {
                    "https://peer.example/": "did:key:z6MkPeer"
                },
                "attestation_trust_root": "did:key:z6MkOwner"
            })
            .to_string(),
        )
        .expect("config");
        assert_eq!(
            config
                .anchor_source_trust_roots
                .get("https://peer.example")
                .map(String::as_str),
            Some("did:key:z6MkPeer")
        );
        assert_eq!(
            config.attestation_trust_root.as_deref(),
            Some("did:key:z6MkOwner")
        );
    }

    #[test]
    fn a_service_without_an_explicit_attestation_pin_no_longer_warns_at_startup() {
        let mut config = poll_config();
        config.home = Some(temp_home("unpinned-warning"));
        let mut service = PullService::new(config, Script::new());
        assert!(
            !service
                .drain_ledger()
                .iter()
                .any(|line| line.contains("attestation trust root")),
            "the compiled chain-owner root is the default, so an absent ServiceConfig pin is not a warning"
        );
    }

    #[test]
    fn config_json_accepts_the_host_sse_alias() {
        let config = config_from_json(
            &serde_json::json!({"base_url": "http://gw.test", "mode": "sse"}).to_string(),
        )
        .expect("config");
        assert_eq!(config.mode, Mode::Stream);
    }

    #[test]
    fn http_attachment_over_the_default_cap_is_refused_before_body_read() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
        let address = listener.local_addr().expect("addr");
        let server = std::thread::spawn(move || {
            use std::io::{Read as _, Write as _};

            let (mut stream, _) = listener.accept().expect("accept");
            let mut buffer = [0u8; 8192];
            let _ = stream.read(&mut buffer);
            let head = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                MAX_ATTACHMENT_BYTES + 1
            );
            let _ = stream.write_all(head.as_bytes());
            let _ = stream.flush();
        });
        let attachments = HttpAttachments::new(ServiceConfig::new(format!("http://{address}")));
        let error = attachments
            .fetch("alice@test.local", "a1")
            .expect_err("an attachment above 20 MiB must be refused");
        assert!(
            error.contains(&MAX_ATTACHMENT_BYTES.to_string()),
            "the 20 MiB attachment limit must be the refusal: {error}"
        );
        server.join().expect("join");
    }
}
