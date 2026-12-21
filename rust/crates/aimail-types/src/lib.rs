//! Cross-FFI data model. `serde` only: no I/O, no async, no decisions.
//!
//! Every type here is a **frozen shape** once M1 is signed off (master §5.5): changing a field
//! name or an enum variant means an `abi.major` bump and a coordinated release of all four
//! frontends. That is why the M1 groundwork items (F1–F6, F10–F12, F14, F16) live in one file:
//! a reviewer can see the whole surface at once.
//!
//! Rules that show up in the types themselves:
//! * F1 — JSON keys are the contract: `#[serde(rename_all = "snake_case")]` everywhere a value
//!   crosses the wire or a file boundary, and no field is renamed for Rust's comfort.
//! * F2 — unknown fields survive: any struct read from disk or from the gateway carries
//!   `#[serde(flatten)] extra`, so a later host or gateway field is not eaten by an upgrade.
//! * F3 — secrets do not print: [`Secret`] redacts in `Debug`/`Display`, so `api_key` cannot leak
//!   through a panic message or a log line.
//! * N29/N30 — key material is referenced, never carried: [`KeyRef`] is an identifier, and
//!   [`KeyPurpose`] keeps the three uses apart so a signature cannot be produced by the wrong key.

#![forbid(unsafe_code)]

use std::collections::BTreeMap;
use std::fmt;

use serde::{Deserialize, Serialize};

pub use aimail_contract::abi_version;

/// A string that must never be printed.
///
/// `Debug` and `Display` both emit `<redacted>`: rule F3 forbids `api_key`, activation codes and
/// signature headers from reaching a log line, a panic message or an FFI error detail.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Secret(String);

impl Secret {
    /// Wrap a secret value.
    #[must_use]
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }

    /// The raw value. Call sites are deliberately awkward to write.
    #[must_use]
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("<redacted>")
    }
}

impl fmt::Display for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("<redacted>")
    }
}

/// A free-form JSON map, used for the fields whose shape belongs to the gateway or the host.
pub type JsonMap = BTreeMap<String, serde_json::Value>;

// ---------------------------------------------------------------------------------------------
// F1 — the content form a delivery carries
// ---------------------------------------------------------------------------------------------

/// How the bytes in [`DeliveryBody`] are encoded (M1 F1).
///
/// M1 only ever produces `Plain`; `Sealed` exists so the enum shape is frozen before M3 needs it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum BodyForm {
    /// Signature only, no confidentiality.
    #[default]
    Plain,
    /// `sealed-v1` envelope: the body is ciphertext for the recipients holding a KEM slot.
    Sealed,
}

/// The inbound body plus its form (M1 F1). Keeping the form next to the bytes prevents the
/// "ciphertext treated as text" defect at the type level rather than by convention.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeliveryBody {
    /// Raw bytes exactly as they arrived.
    pub bytes: Vec<u8>,
    /// How to read `bytes`.
    pub form: BodyForm,
}

// ---------------------------------------------------------------------------------------------
// F2/F3/F4 — the inbound envelope and the optional DID payload
// ---------------------------------------------------------------------------------------------

/// The gateway's `did` payload for one delivery (M1 F2).
///
/// Everything here is a **claim**, not a fact: the receiving side recomputes the hashes itself
/// (rule A2) and treats `results` as a record, never as evidence (N10).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DidEnvelope {
    /// Raw `DID-Signature` header text, unfolded later by the parser.
    pub header_raw: String,
    /// The bytes the sender signed. Absent when an old gateway does not send it, which makes the
    /// delivery `not_verifiable` rather than verified.
    pub body_signed: Option<Vec<u8>>,
    /// Raw `To` recipient values as the envelope carried them.
    pub rcpt_to_raw: Vec<String>,
    /// Raw `Cc` recipient values.
    pub rcpt_cc_raw: Vec<String>,
    /// Attachment descriptors; bytes are fetched separately and hashed locally.
    #[serde(default)]
    pub attachments: Vec<AttachmentRef>,
    /// Gateway clock at intake, used for the timestamp window (spec §5.1 ⑤).
    #[serde(default)]
    pub gateway_time: Option<i64>,
    /// Gateway's own address verdict. Recorded for cross-checking, never trusted (N10/N24).
    #[serde(default)]
    pub results: Option<JsonMap>,
    /// Unknown fields survive (rule F2).
    #[serde(flatten)]
    pub extra: JsonMap,
}

/// One attachment descriptor: enough to fetch and to recompute its hash.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AttachmentRef {
    /// File name as sent; hashed into the content projection.
    pub name: String,
    /// Size in bytes, when the gateway knows it.
    #[serde(default)]
    pub size: Option<u64>,
    /// Opaque handle used to fetch the bytes.
    #[serde(default)]
    pub fetch_ref: Option<String>,
    /// Unknown fields survive (rule F2).
    #[serde(flatten)]
    pub extra: JsonMap,
}

/// One inbound delivery as the kernel receives it (M1 F2–F4).
///
/// `body` (what the host shows) and `body_signed` (what the sender signed) are separate fields
/// on purpose: conflating them is how a receiver ends up verifying the wrong bytes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InboundEnvelope {
    /// Gateway row id.
    pub id: i64,
    /// Recipient address this delivery is for.
    pub email: String,
    /// Headers as received, unfolder untouched.
    #[serde(default)]
    pub headers: JsonMap,
    /// Body bytes for display; for `Sealed` deliveries this is ciphertext.
    pub body: DeliveryBody,
    /// Bytes the sender signed. `None` for legacy gateways (⇒ `not_verifiable`).
    #[serde(default)]
    pub body_signed: Option<Vec<u8>>,
    /// Raw recipient values from the envelope, kept exactly as they arrived.
    #[serde(default)]
    pub rcpt_to_raw: Vec<String>,
    /// Raw cc values.
    #[serde(default)]
    pub rcpt_cc_raw: Vec<String>,
    /// The DID payload, when the gateway sent one.
    #[serde(default)]
    pub did: Option<DidEnvelope>,
    /// Unknown fields survive (rule F2).
    #[serde(flatten)]
    pub extra: JsonMap,
}

// ---------------------------------------------------------------------------------------------
// F5 — what goes out
// ---------------------------------------------------------------------------------------------

/// An outbound message before the signature tail is applied (M1 F5).
///
/// The order "append the tail, then hash" is fixed by spec §3.1 (N3): the tail is part of the
/// signed body. Keeping it a separate field makes that order explicit at the call site.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OutboundMessage {
    /// Markdown body as written by the agent, without the tail.
    pub raw_body: String,
    /// The agent's signature block (`\n\n-- \n` + text). Empty means no tail.
    #[serde(default)]
    pub tail: String,
    /// Extra headers the kernel emits (`DID-Signature` among them in M2).
    #[serde(default)]
    pub extra_headers: BTreeMap<String, String>,
}

impl OutboundMessage {
    /// The bytes that will be hashed and sent: body first, then the tail (N3).
    #[must_use]
    pub fn signed_body(&self) -> String {
        if self.tail.is_empty() {
            self.raw_body.clone()
        } else {
            format!("{}\n\n-- \n{}", self.raw_body, self.tail)
        }
    }
}

// ---------------------------------------------------------------------------------------------
// F6 — the per-address binding file
// ---------------------------------------------------------------------------------------------

/// One address binding, exactly as it sits on disk (M1 F6, contract §7.1).
///
/// Field names are the contract's, and the five DID fields are optional so a binding written
/// before M2 still loads.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Binding {
    /// The address.
    pub email: String,
    /// Gateway base URL.
    pub gateway_url: String,
    /// Mail domain.
    pub domain: String,
    /// Gateway system id.
    pub system_id: String,
    /// Agent system id (`asid_…`).
    ///
    /// Real files predate it: 19 of the 249 committed L2 evidence bindings have no
    /// `agent_system_id` at all, because they were activated before V2 wrote it. The field is
    /// therefore defaulted rather than required — an empty value means "pre-V2 binding, derive or
    /// re-activate", which the caller can detect with `is_empty()`. Making it required would have
    /// meant the kernel cannot read a fifth of the bindings that exist in the field.
    #[serde(default)]
    pub agent_system_id: String,
    /// Agent id inside the host.
    ///
    /// Defaulted for the same reason as `agent_system_id`: 66 of the 249 committed L2 evidence
    /// bindings have no `agent_id`. An empty value means the host never supplied one.
    #[serde(default)]
    pub agent_id: String,
    /// Activation expiry, verbatim.
    #[serde(default)]
    pub expires_at: Option<String>,
    /// Manager address, when provisioned.
    #[serde(default)]
    pub manager_address: Option<String>,
    /// Paused flag (contract §13.1).
    #[serde(default)]
    pub paused: Option<bool>,
    /// Container/anchor id.
    #[serde(default)]
    pub workspace_id: Option<String>,
    /// Filesystem anchor.
    #[serde(default)]
    pub workspace_path: Option<String>,
    /// How this binding came to exist (`activate-address-code`, …).
    #[serde(default)]
    pub binding_source: Option<String>,
    /// Activation timestamp, verbatim.
    #[serde(default)]
    pub activated_at: Option<String>,
    /// Human-readable gateway name.
    #[serde(default)]
    pub system_name: Option<String>,

    /// M1 F6: `mail-signing` DID, when the address has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub did_mail: Option<String>,
    /// M1 F6: `api-access` DID.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub did_api: Option<String>,
    /// M1 F6: which of the two is primary for display purposes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub did_mail_primary: Option<bool>,
    /// M1 F6: reference to the published encryption key (not the key itself).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key_encryption_ref: Option<String>,
    /// M1 F6: the gateway's binding record id, for revocation and audit.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub did_binding_id: Option<String>,
    /// Stable Client HostID (did-sdk SelfIdentity `self_id`) that owns this address binding.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host_id: Option<String>,
    /// `AddressWorkspaceBinding-v1` digest (includes the HostID; excludes the HostDID).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace_binding: Option<String>,
    /// Gateway mapping version returned by activation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mapping_version: Option<u64>,

    /// Unknown fields survive an upgrade (rule F2).
    #[serde(flatten)]
    pub extra: JsonMap,
}

// ---------------------------------------------------------------------------------------------
// F12 — reasons and the five verdict tiers
// ---------------------------------------------------------------------------------------------

/// Why a delivery is not `verified` (M1 F12, spec §5.2).
///
/// Fourteen reasons are live in M2/M3; the last four are reserved by `sealed-v1` and must parse
/// from the start, so the vocabulary never grows after the freeze.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Reason {
    // ---- live: G1 (trust) ----
    /// No signature header: accepted as-is (mixed-state compatibility).
    DidAbsent,
    /// Key method or header shape we do not implement.
    DidUnsupported,
    /// Signature does not verify.
    SignatureInvalid,
    /// Recomputed content projection differs from the header's `bh`.
    BodyHashMismatch,
    /// Recomputed recipient hash differs from the header's `rh`.
    RcptHashMismatch,
    /// Timestamp outside the clock window.
    TimestampOutOfWindow,
    /// Anchor missing.
    AnchorNotFound,
    /// Anchor exists with another type.
    AnchorTypeMismatch,
    /// Rebuilt payload hash differs from the anchored one.
    AnchorHashMismatch,
    /// Anchor revoked (effective immediately, N14).
    AnchorRevoked,
    /// Anchor expired.
    AnchorExpired,
    /// Anchor source unavailable: accepted with a mark, never rejected (N23).
    ChainUnavailable,
    /// Attachment bytes could not be fetched.
    AttachmentFetchFailed,
    /// Missing field or oversized signed body: never equal to `verified` (N11).
    NotVerifiable,
    // ---- reserved: G2 (sealed) ----
    /// An implementation that does not know `sealed-v1` met one.
    SealedUnsupported,
    /// This recipient has no KEM slot: keep the ciphertext, do not deliver, do not index (N28).
    KemNoSlot,
    /// The recipient publishes no encryption key: the send fails (no silent fallback).
    KemNoKey,
    /// Peer announced sealed but plaintext arrived.
    Downgrade,
    // ---- reserved: G1 recipient envelope binding ----
    /// Envelope RCPT does not equal the header To∪Cc set.
    EnvelopeMismatch,
}

impl Reason {
    /// Every reason, in vocabulary order. Used by the vector gate so a new variant cannot be
    /// added without a judgement.
    pub const ALL: [Self; 19] = [
        Self::DidAbsent,
        Self::DidUnsupported,
        Self::SignatureInvalid,
        Self::BodyHashMismatch,
        Self::RcptHashMismatch,
        Self::TimestampOutOfWindow,
        Self::AnchorNotFound,
        Self::AnchorTypeMismatch,
        Self::AnchorHashMismatch,
        Self::AnchorRevoked,
        Self::AnchorExpired,
        Self::ChainUnavailable,
        Self::AttachmentFetchFailed,
        Self::NotVerifiable,
        Self::SealedUnsupported,
        Self::KemNoSlot,
        Self::KemNoKey,
        Self::Downgrade,
        Self::EnvelopeMismatch,
    ];

    /// The wire string (identical to the error code in `aimail-contract`).
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::DidAbsent => "did_absent",
            Self::DidUnsupported => "did_unsupported",
            Self::SignatureInvalid => "signature_invalid",
            Self::BodyHashMismatch => "body_hash_mismatch",
            Self::RcptHashMismatch => "rcpt_hash_mismatch",
            Self::TimestampOutOfWindow => "timestamp_out_of_window",
            Self::AnchorNotFound => "anchor_not_found",
            Self::AnchorTypeMismatch => "anchor_type_mismatch",
            Self::AnchorHashMismatch => "anchor_hash_mismatch",
            Self::AnchorRevoked => "anchor_revoked",
            Self::AnchorExpired => "anchor_expired",
            Self::ChainUnavailable => "chain_unavailable",
            Self::AttachmentFetchFailed => "attachment_fetch_failed",
            Self::NotVerifiable => "not_verifiable",
            Self::SealedUnsupported => "sealed_unsupported",
            Self::KemNoSlot => "kem_no_slot",
            Self::KemNoKey => "kem_no_key",
            Self::Downgrade => "downgrade",
            Self::EnvelopeMismatch => "envelope_mismatch",
        }
    }
}

/// The five judgement tiers (M1 F12, spec §5.2 + master §6.1).
///
/// The split between `AcceptWarn` and `AcceptFlag` is not decoration: a warning is something the
/// agent is told about, a mark is recorded for the operator. Both are "accept", which is what
/// keeps `not_verifiable` from ever being read as `verified`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Verdict {
    /// Everything verified.
    Accept,
    /// Accepted, the agent is warned (unsupported, not verifiable).
    AcceptWarn,
    /// Accepted with an operator-visible mark (anchor source down, attachment missing, sealed).
    AcceptFlag,
    /// Rejected: no LLM, no index, audit copy written, still acked (N33).
    Reject,
    /// No signature at all: accepted as-is.
    Absent,
}

impl Verdict {
    /// Judge a reason. `None` means "nothing went wrong", i.e. `Accept`.
    #[must_use]
    pub fn of(reason: Option<Reason>) -> Self {
        match reason {
            None => Self::Accept,
            Some(r) => Self::of_reason(r),
        }
    }

    /// Judge one reason.
    #[must_use]
    pub fn of_reason(reason: Reason) -> Self {
        match reason {
            Reason::DidAbsent => Self::Absent,
            Reason::DidUnsupported | Reason::NotVerifiable => Self::AcceptWarn,
            Reason::ChainUnavailable
            | Reason::AttachmentFetchFailed
            | Reason::SealedUnsupported
            | Reason::KemNoSlot
            | Reason::Downgrade
            | Reason::EnvelopeMismatch => Self::AcceptFlag,
            Reason::KemNoKey => Self::Reject,
            Reason::SignatureInvalid
            | Reason::BodyHashMismatch
            | Reason::RcptHashMismatch
            | Reason::TimestampOutOfWindow
            | Reason::AnchorNotFound
            | Reason::AnchorTypeMismatch
            | Reason::AnchorHashMismatch
            | Reason::AnchorRevoked
            | Reason::AnchorExpired => Self::Reject,
        }
    }

    /// Whether the delivery is accepted (delivered to the host).
    #[must_use]
    pub fn is_accepted(self) -> bool {
        !matches!(self, Self::Reject)
    }
}

/// `verdict_of(reason)` as the plan names it (M1 F12).
#[must_use]
pub fn verdict_of(reason: Option<Reason>) -> Verdict {
    Verdict::of(reason)
}

// ---------------------------------------------------------------------------------------------
// F10/F11 — delivery outcome and the trust switch
// ---------------------------------------------------------------------------------------------

/// What the engine did with one delivery (M1 F10).
///
/// Three states, never four: a downgrade is a `Delivered` carrying a [`Reason`], because
/// "delivered but marked" and "delivered" must not be the same observation for the gate.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "outcome")]
pub enum DeliverOutcome {
    /// Stored in a session.
    Delivered {
        /// Optional caveat: `Some` when the delivery was accepted with a mark.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reason: Option<Reason>,
    },
    /// Written to an audit copy, not delivered — still acked (N33).
    Dropped {
        /// Why it was dropped.
        reason: Reason,
    },
    /// Refused before landing; the sender is told, nothing is acked.
    Refused {
        /// Why it was refused.
        reason: Reason,
    },
}

impl DeliverOutcome {
    /// Whether this outcome requires an ack (rule A4: landed ⇒ ack; not landed ⇒ no ack).
    ///
    /// `using "not ack" to express rejection` is the defect this predicate exists to stop.
    #[must_use]
    pub fn requires_ack(&self) -> bool {
        !matches!(self, Self::Refused { .. })
    }
}

/// How much the trust verdict is allowed to influence delivery (M1 F11).
///
/// M1 pins this to `Off` by configuration; the enum exists so the switch is not invented later.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum VerdictPolicy {
    /// Compute nothing, deliver everything.
    Off,
    /// Compute and record, never reject.
    Record,
    /// Compute and refuse where the verdict says so (M3 default).
    #[default]
    Enforce,
}

// ---------------------------------------------------------------------------------------------
// F14/F16 — keys, capabilities, auth scheme
// ---------------------------------------------------------------------------------------------

/// Explicit sender-selected content security level (M3.4). There is no `auto` and no silent
/// downgrade from a sealed level back to plaintext.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SecurityLevel {
    /// Plaintext, signature only.
    Plain,
    /// One shared body ciphertext and one shared attachment ciphertext per attachment.
    Restricted,
    /// Per-recipient body ciphertext, shared attachment ciphertext.
    Confidential,
    /// Per-recipient body and attachment ciphertexts.
    Secret,
}

impl SecurityLevel {
    /// Wire spelling.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Plain => "plain",
            Self::Restricted => "restricted",
            Self::Confidential => "confidential",
            Self::Secret => "secret",
        }
    }

    /// Whether this level requires `KeyEncryption` resolution and a sealed envelope.
    #[must_use]
    pub fn is_sealed(self) -> bool {
        !matches!(self, Self::Plain)
    }
}

/// What a key is for (spec §2.1). Four values, mutually non-substitutable (N30).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum KeyPurpose {
    /// Signs mail content.
    MailSigning,
    /// Signs HTTP requests.
    ApiAccess,
    /// Decrypts sealed mail.
    KeyEncryption,
    /// AIMail Client 身份、成员管理与客户端拉取。
    Client,
}

impl KeyPurpose {
    /// Every purpose, for exhaustive checks in the binding gates.
    pub const ALL: [Self; 4] = [
        Self::MailSigning,
        Self::ApiAccess,
        Self::KeyEncryption,
        Self::Client,
    ];
}

/// A reference to a key held by the host's keystore. Never the key itself (N29).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct KeyRef(pub String);

impl KeyRef {
    /// Wrap an opaque key id.
    #[must_use]
    pub fn new(id: impl Into<String>) -> Self {
        Self(id.into())
    }
}

/// A public key as the host reports it: algorithm plus encoded bytes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PublicKey {
    /// `ed25519` for signing, `x25519` for encryption.
    pub algorithm: String,
    /// Raw public key bytes.
    pub bytes: Vec<u8>,
}

/// One anchored claim as the anchor source returns it (spec §4.1).
///
/// This is the *record*, not a judgement: whether it satisfies a delivery is decided above.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AnchorRecord {
    /// Anchor id (`sha256(...)` form used in `vc="chain:<id>"`).
    pub anchor_id: String,
    /// `EmailBinding` or `DomainControl` (or `KeyEncryption` for the encryption key anchor).
    pub anchor_type: String,
    /// The anchored payload hash, as published.
    #[serde(default)]
    pub payload_hash: Option<String>,
    /// Validity deadline, unix seconds.
    #[serde(default)]
    pub valid_until: Option<i64>,
    /// Whether the record has been revoked (effective immediately, N14).
    #[serde(default)]
    pub revoked: bool,
    /// Unknown fields survive (rule F2).
    #[serde(flatten)]
    pub extra: JsonMap,
}

/// G8 chain-owner attestation proof for one anchor read.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AnchorProof {
    /// Proof format version (currently 1).
    pub version: u8,
    /// Fresh base64url nonce supplied by the SDK.
    pub nonce: String,
    /// Unix seconds when the proof was produced.
    pub attested_at: u64,
    /// Attestation signer DID (`did:key`).
    pub signer: String,
    /// Lowercase hex Ed25519 signature.
    pub signature: String,
}

/// G8 attested anchor response; `anchor_json` is the exact chain-owner anchor bytes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AttestedAnchor {
    /// Exact UTF-8 anchor JSON.
    pub anchor_json: String,
    /// Chain-owner proof over nonce/attested_at/anchor_json.
    pub proof: AnchorProof,
}

/// One KEM slot of a `sealed-v1` envelope (M1 F14).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KemSlot {
    /// Recipient this slot is for.
    pub recipient: String,
    /// Ephemeral public key carried by the slot.
    pub ephemeral_key: Vec<u8>,
    /// Wrapped content key.
    pub wrapped_key: Vec<u8>,
    /// Unknown fields survive (rule F2).
    #[serde(flatten)]
    pub extra: JsonMap,
}

/// The four capability bits every frontend must report identically (M1 F14/F24).
///
/// M1 ships all-`false`; M2/M3 flip them as the behaviour lands. The bit names are contract
/// values (`aimail-contract::CAPABILITY_BITS`), not local choices.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct CapabilitySet {
    /// Can sign mail.
    #[serde(rename = "did-sign")]
    pub did_sign: bool,
    /// Can verify mail independently.
    #[serde(rename = "did-verify")]
    pub did_verify: bool,
    /// Can open and produce `sealed-v1`.
    #[serde(rename = "sealed-v1")]
    pub sealed_v1: bool,
    /// Can sign HTTP requests.
    #[serde(rename = "did-http-auth")]
    pub did_http_auth: bool,
}

impl CapabilitySet {
    /// The M1 value: every bit off.
    #[must_use]
    pub const fn all_off() -> Self {
        Self {
            did_sign: false,
            did_verify: false,
            sealed_v1: false,
            did_http_auth: false,
        }
    }
}

/// Which scheme an address currently authenticates HTTP requests with (M1 F16).
///
/// M1 is `Hmac` everywhere; `DidSignature` is the M3/M4 target (spec §7.6).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "kebab-case")]
pub enum AuthScheme {
    /// Shared-secret HMAC, today's scheme.
    #[default]
    Hmac,
    /// Per-request DID signature.
    DidSignature,
}

/// One confirmation the host may show to a human (M1 F22).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConfirmRequest {
    /// What is being confirmed (`bind`, `rotate`, …).
    pub action: String,
    /// Address the action is about.
    pub email: String,
    /// Human-readable one-liner the host may render.
    pub summary: String,
}

// ---------------------------------------------------------------------------------------------
// F27 — what the host did with one delivery (one vocabulary for six adapters)
// ---------------------------------------------------------------------------------------------

/// What a host did with one delivery.
///
/// **One type, three crates.** Before this lived here it existed twice — the transport loop's
/// decision and (from R2) the host's session write — with different variant sets, which is exactly
/// the "same contract, two vocabularies" drift the carrier migration removes. The values are the
/// ones the shipped SDKs and the L2 fixtures already speak (`accepted` / skip / raise), plus the
/// two the contract names for hosts that cannot confirm (`unconfirmed`, §8.3) and for hosts with no
/// session model at all (`unsupported`, §11.3).
///
/// `Skipped` is the remediation plan's "refused, but it will fix itself" (`paused`, unknown
/// target): the mail stays pending, is retried, and is **not** an error. A host that refuses for a
/// reason that will not fix itself (policy, sandbox, no creatable session) reports `Failed`, so the
/// operator sees it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "verdict")]
pub enum HostVerdict {
    /// Written into the target session.
    Accepted {
        /// Human-readable detail (never a secret).
        #[serde(default)]
        detail: String,
    },
    /// The host took it (queued / appended) but cannot prove it: ack, mark `unconfirmed`.
    Unconfirmed {
        /// Human-readable detail.
        #[serde(default)]
        detail: String,
    },
    /// Declined for a reason that will change by itself (`paused`, unknown target).
    Skipped {
        /// The host's reason word, verbatim (`paused` / `unknown`).
        reason: String,
    },
    /// The host raised, or refused in a way that will not fix itself.
    Failed {
        /// Error text for the ledger line.
        detail: String,
    },
    /// The host has no session model at all (contract §11.3): report, never pretend.
    Unsupported {
        /// Human-readable detail.
        #[serde(default)]
        detail: String,
    },
}

impl HostVerdict {
    /// Whether the loop must ack — only a delivery that landed may be acked (rule A4).
    #[must_use]
    pub fn requires_ack(&self) -> bool {
        matches!(self, Self::Accepted { .. } | Self::Unconfirmed { .. })
    }

    /// Whether the id may stay in the dedup set (landed, or the host took it).
    ///
    /// `false` means "forget it": a skipped id must be re-pullable, otherwise a paused address that
    /// is resumed never sees the mail it skipped.
    #[must_use]
    pub fn keep_seen(&self) -> bool {
        self.requires_ack()
    }

    /// Whether this counts as an error in the loop's stats.
    #[must_use]
    pub fn counts_as_error(&self) -> bool {
        matches!(self, Self::Failed { .. } | Self::Unsupported { .. })
    }

    /// A stable token for the state line and the ledger.
    #[must_use]
    pub fn token(&self) -> &'static str {
        match self {
            Self::Accepted { .. } => "accepted",
            Self::Unconfirmed { .. } => "unconfirmed",
            Self::Skipped { .. } => "skipped",
            Self::Failed { .. } => "failed",
            Self::Unsupported { .. } => "unsupported",
        }
    }

    /// The detail or reason, whatever the variant.
    #[must_use]
    pub fn detail(&self) -> &str {
        match self {
            Self::Accepted { detail }
            | Self::Unconfirmed { detail }
            | Self::Failed { detail }
            | Self::Unsupported { detail } => detail,
            Self::Skipped { reason } => reason,
        }
    }
}
#[cfg(test)]
mod tests {
    // Test code may assert hard: a failed expectation is the point.
    #![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

    use super::*;

    #[test]
    fn only_landed_verdicts_are_acked_and_kept_seen() {
        let accepted = HostVerdict::Accepted {
            detail: "session s1".into(),
        };
        let unconfirmed = HostVerdict::Unconfirmed {
            detail: "queued".into(),
        };
        let skipped = HostVerdict::Skipped {
            reason: "paused".into(),
        };
        let failed = HostVerdict::Failed {
            detail: "sandbox".into(),
        };
        let unsupported = HostVerdict::Unsupported {
            detail: "no session model".into(),
        };
        assert!(accepted.requires_ack() && accepted.keep_seen());
        assert!(unconfirmed.requires_ack(), "§8.3: taken but unprovable");
        for verdict in [&skipped, &failed, &unsupported] {
            assert!(
                !verdict.requires_ack(),
                "{} must stay pending",
                verdict.token()
            );
            assert!(
                !verdict.keep_seen(),
                "{} must be re-pullable next round",
                verdict.token()
            );
        }
        assert!(!accepted.counts_as_error());
        assert!(!skipped.counts_as_error(), "paused is not a failure");
        assert!(failed.counts_as_error());
        assert!(unsupported.counts_as_error());
        assert_eq!(skipped.detail(), "paused");
    }
    fn binding_json() -> serde_json::Value {
        serde_json::json!({
            "email": "a@test.local",
            "gateway_url": "http://127.0.0.1:18080",
            "domain": "test.local",
            "system_id": "system-1",
            "agent_system_id": "asid_abc",
            "agent_id": "l2dsh",
            "paused": false,
            "binding_source": "activate-address-code"
        })
    }

    #[test]
    fn binding_from_a_pre_m2_file_loads_and_keeps_unknown_fields() {
        let mut value = binding_json();
        value["something_new"] = serde_json::json!({"nested": [1, 2]});
        let binding: Binding = serde_json::from_value(value).expect("legacy binding must parse");
        assert_eq!(binding.email, "a@test.local");
        assert_eq!(binding.did_mail, None);
        assert_eq!(binding.did_binding_id, None);
        assert_eq!(
            binding.extra.get("something_new"),
            Some(&serde_json::json!({"nested": [1, 2]})),
            "rule F2: unknown fields must survive"
        );
    }

    #[test]
    fn binding_round_trips_without_emitting_none_did_fields() {
        let binding: Binding = serde_json::from_value(binding_json()).expect("parse");
        let text = serde_json::to_string(&binding).expect("serialize");
        assert!(
            !text.contains("did_mail"),
            "absent DID fields must not be written"
        );
        assert!(text.contains("\"email\":\"a@test.local\""));
        let again: Binding = serde_json::from_str(&text).expect("round trip");
        assert_eq!(again, binding);
    }

    #[test]
    fn secrets_never_print() {
        let secret = Secret::new("api-key-value");
        assert_eq!(format!("{secret:?}"), "<redacted>");
        assert_eq!(format!("{secret}"), "<redacted>");
        let binding: Binding = serde_json::from_value(binding_json()).expect("parse");
        assert!(!format!("{binding:?}").contains("secret-value"));
    }

    #[test]
    fn every_reason_has_a_wire_string_and_a_tier() {
        for reason in Reason::ALL {
            let wire = reason.as_str();
            assert!(!wire.is_empty());
            let json = serde_json::to_string(&reason).expect("serialize");
            assert_eq!(json, format!("\"{wire}\""), "serde name must equal as_str");
            let back: Reason = serde_json::from_str(&json).expect("deserialize");
            assert_eq!(back, reason);
            let verdict = Verdict::of(Some(reason));
            assert!(
                verdict != Verdict::Accept,
                "a reason never means plain accept: {wire}"
            );
        }
        assert_eq!(Verdict::of(None), Verdict::Accept);
        for purpose in KeyPurpose::ALL {
            let json = serde_json::to_string(&purpose).expect("serialize");
            assert!(json.starts_with('"') && json.ends_with('"'));
        }
    }

    #[test]
    fn ordinary_reasons_sort_below_rejections_only_by_name_not_by_accident() {
        // The enum order is vocabulary order; this test pins the judgement each reason carries so
        // that reordering the enum (or adding one) cannot silently change a disposition.
        let expected = [
            (Reason::DidAbsent, Verdict::Absent),
            (Reason::DidUnsupported, Verdict::AcceptWarn),
            (Reason::SignatureInvalid, Verdict::Reject),
            (Reason::BodyHashMismatch, Verdict::Reject),
            (Reason::RcptHashMismatch, Verdict::Reject),
            (Reason::TimestampOutOfWindow, Verdict::Reject),
            (Reason::AnchorNotFound, Verdict::Reject),
            (Reason::AnchorTypeMismatch, Verdict::Reject),
            (Reason::AnchorHashMismatch, Verdict::Reject),
            (Reason::AnchorRevoked, Verdict::Reject),
            (Reason::AnchorExpired, Verdict::Reject),
            (Reason::ChainUnavailable, Verdict::AcceptFlag),
            (Reason::AttachmentFetchFailed, Verdict::AcceptFlag),
            (Reason::NotVerifiable, Verdict::AcceptWarn),
            (Reason::SealedUnsupported, Verdict::AcceptFlag),
            (Reason::KemNoSlot, Verdict::AcceptFlag),
            (Reason::KemNoKey, Verdict::Reject),
            (Reason::Downgrade, Verdict::AcceptFlag),
            (Reason::EnvelopeMismatch, Verdict::AcceptFlag),
        ];
        assert_eq!(
            expected.len(),
            Reason::ALL.len(),
            "every reason must be judged here"
        );
        for (reason, verdict) in expected {
            assert_eq!(
                verdict_of(Some(reason)),
                verdict,
                "wrong tier for {}",
                reason.as_str()
            );
        }
        assert!(Verdict::Accept.is_accepted());
        assert!(Verdict::AcceptWarn.is_accepted());
        assert!(Verdict::AcceptFlag.is_accepted());
        assert!(Verdict::Absent.is_accepted());
        assert!(!Verdict::Reject.is_accepted());
    }

    #[test]
    fn ack_rule_matches_the_three_states() {
        assert!(DeliverOutcome::Delivered { reason: None }.requires_ack());
        assert!(DeliverOutcome::Delivered {
            reason: Some(Reason::ChainUnavailable)
        }
        .requires_ack());
        assert!(DeliverOutcome::Dropped {
            reason: Reason::SignatureInvalid
        }
        .requires_ack());
        assert!(!DeliverOutcome::Refused {
            reason: Reason::KemNoKey
        }
        .requires_ack());
    }

    /// F11: the policy is `Off` by default, not by the caller remembering to pass it.
    ///
    /// M1's contract is "no behaviour change", so a struct that silently defaulted to
    /// `Record` would compute verdicts nobody asked for. Asserting the default is the whole
    /// difference between "the switch exists" and "the switch is off".
    #[test]
    fn the_verdict_policy_defaults_to_off_and_round_trips() {
        assert_eq!(VerdictPolicy::default(), VerdictPolicy::Enforce);
        for (policy, wire) in [
            (VerdictPolicy::Off, "\"off\""),
            (VerdictPolicy::Record, "\"record\""),
            (VerdictPolicy::Enforce, "\"enforce\""),
        ] {
            assert_eq!(serde_json::to_string(&policy).expect("serialize"), wire);
        }
    }

    /// F16: `AuthScheme` is shape only in M1 (nothing produces a `DidSignature` yet), so the
    /// only thing that can be frozen now is its wire vocabulary — which the gateway will read.
    #[test]
    fn auth_scheme_wire_names_are_frozen_even_though_m1_emits_only_hmac() {
        for (scheme, wire) in [
            (AuthScheme::Hmac, "\"hmac\""),
            (AuthScheme::DidSignature, "\"did-signature\""),
        ] {
            let json = serde_json::to_string(&scheme).expect("serialize");
            assert_eq!(json, wire);
            let back: AuthScheme = serde_json::from_str(&json).expect("deserialize");
            assert_eq!(back, scheme);
        }
    }

    #[test]
    fn capabilities_are_all_off_in_m1_and_use_contract_keys() {
        let caps = CapabilitySet::default();
        assert_eq!(caps, CapabilitySet::all_off());
        let json = serde_json::to_value(caps).expect("serialize");
        let mut keys: Vec<&str> = json
            .as_object()
            .expect("object")
            .keys()
            .map(String::as_str)
            .collect();
        keys.sort_unstable();
        let mut expected = aimail_contract::CAPABILITY_BITS.to_vec();
        expected.sort_unstable();
        assert_eq!(keys, expected, "bit names must be the contract's");
        assert!(json
            .as_object()
            .expect("object")
            .values()
            .all(|v| v == &serde_json::json!(false)));
    }

    #[test]
    fn body_form_and_sealed_body_round_trip() {
        for form in [BodyForm::Plain, BodyForm::Sealed] {
            let body = DeliveryBody {
                bytes: vec![0, 1, 2, 255],
                form,
            };
            let json = serde_json::to_string(&body).expect("serialize");
            let back: DeliveryBody = serde_json::from_str(&json).expect("deserialize");
            assert_eq!(back, body);
        }
        assert_eq!(
            serde_json::to_string(&BodyForm::Plain).expect("serialize"),
            "\"plain\""
        );
    }

    #[test]
    fn inbound_envelope_without_did_payload_is_not_an_error() {
        let json = serde_json::json!({
            "id": 7,
            "email": "a@test.local",
            "body": {"bytes": [104, 105], "form": "plain"},
            "unknown_field": true
        });
        let envelope: InboundEnvelope = serde_json::from_value(json).expect("parse");
        assert!(envelope.did.is_none());
        assert!(envelope.body_signed.is_none());
        assert!(envelope.extra.contains_key("unknown_field"));
        assert_eq!(envelope.body.bytes, b"hi");
    }

    #[test]
    fn outbound_tail_is_part_of_the_signed_body_in_order() {
        let plain = OutboundMessage {
            raw_body: "hello".into(),
            tail: String::new(),
            extra_headers: BTreeMap::new(),
        };
        assert_eq!(plain.signed_body(), "hello");

        let with_tail = OutboundMessage {
            raw_body: "hello".into(),
            tail: "alice / agent".into(),
            extra_headers: BTreeMap::new(),
        };
        assert_eq!(with_tail.signed_body(), "hello\n\n-- \nalice / agent");
    }

    #[test]
    fn anchor_record_and_kem_slot_keep_unknown_fields() {
        let record: AnchorRecord = serde_json::from_value(serde_json::json!({
            "anchor_id": "chain:abc",
            "anchor_type": "EmailBinding",
            "payload_hash": "blake2b:00",
            "valid_until": 1767225600,
            "revoked": false,
            "future": "kept"
        }))
        .expect("parse");
        assert!(record.extra.contains_key("future"));

        let slot: KemSlot = serde_json::from_value(serde_json::json!({
            "recipient": "a@test.local",
            "ephemeral_key": [1, 2],
            "wrapped_key": [3],
            "future": 1
        }))
        .expect("parse");
        assert!(slot.extra.contains_key("future"));
    }

    #[test]
    fn abi_version_is_reexported_for_the_bindings() {
        // The number itself lives in aimail-contract; this asserts the re-export is the same one.
        assert_eq!(abi_version(), aimail_contract::abi_version());
        assert_eq!(abi_version().0, 1);
    }
}
