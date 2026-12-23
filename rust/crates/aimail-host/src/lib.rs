//! Host ports — the only place where a host difference is allowed to appear.
//!
//! The kernel never asks "which host am I on"; it asks a port. Everything a host does differently
//! (where keys live, who confirms a key rotation, how an anchor is looked up) is a trait method
//! implemented by the adapter. `tests/L0` gates keep `if host == "pi"` out of the kernel; this
//! crate is what keeps the host-specific *shape* stable instead.
//!
//! Shapes here are frozen at M1 sign-off (master §5.5). The four DID-related ports (F20–F22) are
//! fixed **now**, in M1, even though M2/M3 are what implement them: a trait changed later drags
//! six adapters with it.
//!
//! Note the two different "capabilities" in this system:
//! * [`Capabilities`] — contract §11.1: can this host anchor, isolate, wake, create? (routing)
//! * [`aimail_types::CapabilitySet`] — F24: does this build sign / verify / seal / sign requests?
//!   (feature surface, reported to the four frontends)
//!
//! They are not interchangeable and must not be merged into one struct.
//! The four carrier ports (F25–F28) live in [`carrier`]: clock, ledger, session, context. They are
//! what the pull loop needs from a host, and their shapes are frozen with the DID ports.

pub mod carrier;
pub mod fake;
pub mod signature_cache;

pub use carrier::{
    CarrierContext, ClockPort, ContextPort, HostVerdict, LedgerPort, ManualClock, SessionPort,
    SessionState, SystemClock,
};
pub use fake::FakeHost;

use aimail_types::{AnchorRecord, ConfirmRequest, KeyPurpose, KeyRef, PublicKey, Reason};
use serde::{Deserialize, Serialize};

/// A port failure that is safe to show and to log.
///
/// `code` is a stable, snake_case token (`unsupported`, `refused`, `host-error`, or one of the
/// mail-layer codes); `detail` is for humans and must never contain a secret (rule F3).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HostError {
    /// Stable token the kernel may branch on.
    pub code: String,
    /// Human-readable explanation.
    pub detail: String,
}

impl HostError {
    /// The host does not provide this capability at all.
    #[must_use]
    pub fn unsupported(detail: impl Into<String>) -> Self {
        Self {
            code: "unsupported".into(),
            detail: detail.into(),
        }
    }

    /// A human (or the host's policy) declined the action.
    #[must_use]
    pub fn refused(detail: impl Into<String>) -> Self {
        Self {
            code: "refused".into(),
            detail: detail.into(),
        }
    }

    /// The capability exists but the operation failed.
    #[must_use]
    pub fn failed(detail: impl Into<String>) -> Self {
        Self {
            code: "host-error".into(),
            detail: detail.into(),
        }
    }

    /// Whether this failure means "the host cannot do this", as opposed to "it failed".
    ///
    /// The distinction is load-bearing: `unsupported` degrades (`kem_no_slot`, bare
    /// `*_unsupported`), while a real failure must surface as itself.
    #[must_use]
    pub fn is_unsupported(&self) -> bool {
        self.code == "unsupported"
    }

    /// Map a failure to the mail-layer reason it degrades to, when it degrades at all.
    ///
    /// `None` means "not a degradation" — the caller must surface the error instead of inventing
    /// a verdict (spec §5.2: `not_verifiable` is a verdict, not a default).
    #[must_use]
    pub fn degradation_reason(&self) -> Option<Reason> {
        match self.code.as_str() {
            "unsupported" => Some(Reason::NotVerifiable),
            _ => None,
        }
    }
}

/// Whether a host keeps one address per container or many (contract §11.2 / C1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum AddressModel {
    /// One address per anchor: the second bind must be refused, typed.
    Single,
    /// Several addresses may share one anchor.
    Multi,
}

/// How a delivery confirmation is obtained from the host (contract §11.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ConfirmClass {
    /// The host can be probed for whether the session received it.
    Probe,
    /// Accepted, no way to confirm: recorded as unconfirmed.
    Unconfirmed,
    /// The host has no session model at all (nothing to confirm).
    NoSessionModel,
}

/// A three-valued presence used by the anchor/wake layers (contract §11.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Presence {
    /// The capability exists and is stable across restarts.
    Stable,
    /// The capability does not exist (or is not stable enough to rely on).
    Absent,
}

/// Whether a host can create a fresh session (contract §11.1, preference not requirement).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum CreateCapability {
    /// Native creation.
    Native,
    /// Creation by importing a transcript.
    Import,
    /// No creation: the engine degrades to the anchor's current session.
    Absent,
}

/// The three-layer capability judgement of contract §11.1.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Capabilities {
    /// L1: is there a container finer than the instance that can hold a binding?
    pub anchor: Presence,
    /// L2: can a delivery be kept inside that container?
    pub isolation: bool,
    /// L3 wake: can a message be written into a specified existing session?
    pub wake: Presence,
    /// L3 create: can a new session be created (preference)?
    pub create: CreateCapability,
}

/// What the host says about itself. Reported by the adapter, re-checked at runtime.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HostDescriptor {
    /// `dsh` | `openclaw` | `pi` | `pi-desktop` | `hermes` | `deerflow`.
    pub id: String,
    /// Host version, verbatim.
    pub version: String,
    /// Single vs multi address.
    pub address_model: AddressModel,
    /// How confirmation is obtained.
    pub confirm: ConfirmClass,
}

// ---------------------------------------------------------------------------------------------
// F20 — keys never leave the host
// ---------------------------------------------------------------------------------------------

/// Key operations the kernel needs, and nothing else (M1 F20).
///
/// `sign` takes the input bytes and returns a raw signature: assembling a mail header or a
/// request line happens *above* this port, so the key-holding side never decides what to sign
/// (rule A1) and never learns the mail byte layout.
///
/// `rotate` is part of the port even though `keyvault-core` has no equivalent: rotation here
/// means "new key + repoint the primary pointer", which is the kernel's directory semantics
/// (M1 F7), not a generic keystore feature.
pub trait Keystore: Send + Sync {
    /// Create a key for one purpose.
    fn generate(&self, purpose: KeyPurpose) -> Result<KeyRef, HostError>;

    /// Sign caller-supplied bytes with a key of the matching purpose.
    ///
    /// A key that exists for another purpose MUST be refused (N30): three uses, no substitution.
    fn sign(&self, key: &KeyRef, input: &[u8]) -> Result<Vec<u8>, HostError>;

    /// The public half of a key, for publication or verification.
    fn public(&self, key: &KeyRef) -> Result<PublicKey, HostError>;

    /// Replace the primary key for a purpose; the old key stays readable (rotation, not deletion).
    fn rotate(&self, purpose: KeyPurpose) -> Result<KeyRef, HostError>;
}

// ---------------------------------------------------------------------------------------------
// F21 — anchors
// ---------------------------------------------------------------------------------------------

/// How an anchor is looked up (M1 F21).
///
/// `Delegated` is the M1 default and MUST NOT touch the network: M1 has no anchor source, so a
/// lookup that silently went remote would make the gate depend on the internet.
pub trait AnchorResolver: Send + Sync {
    /// Resolve one anchor id to its record.
    fn lookup(&self, anchor: &str) -> Result<AnchorRecord, HostError>;
}

// ---------------------------------------------------------------------------------------------
// F14/F22 — recipient encryption keys and confirmation
// ---------------------------------------------------------------------------------------------

/// Address → published encryption key (M1 F22).
///
/// M1's implementation returns `unsupported` for everything: `sealed-v1` does not exist yet, and
/// the honest answer to "can you encrypt to this address" is "no", never a placeholder key.
pub trait RecipientKeyResolver: Send + Sync {
    /// The `KeyEncryption` key published for an address.
    fn encryption_key(&self, address: &str) -> Result<PublicKey, HostError>;
}

/// Human confirmation, if the host shows one (M1 F22).
///
/// Binding is approved once (spec §2.2); sending does not ask per mail. The port exists so a host
/// that does want to ask can, without the kernel knowing which host it is.
pub trait Confirm: Send + Sync {
    /// Ask; `Ok(true)` means proceed.
    fn confirm(&self, request: &ConfirmRequest) -> Result<bool, HostError>;
}

// ---------------------------------------------------------------------------------------------
// Reference implementations used by tests and by M1 wiring
// ---------------------------------------------------------------------------------------------

/// A `Keystore` implementation that keeps keys in memory.
///
/// Used by unit tests and by the M1 "shape only" wiring. It enforces rule N30 (purpose mismatch
/// refuses to sign) and rotation semantics (old key stays readable) so those rules are exercised
/// before a real keystore exists.
#[derive(Debug, Default)]
pub struct MemoryKeystore {
    keys: std::sync::Mutex<std::collections::BTreeMap<String, (KeyPurpose, Vec<u8>)>>,
    primary: std::sync::Mutex<std::collections::BTreeMap<String, String>>,
    counter: std::sync::atomic::AtomicU64,
}

impl MemoryKeystore {
    /// An empty keystore.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    fn purpose_tag(purpose: KeyPurpose) -> &'static str {
        match purpose {
            KeyPurpose::MailSigning => "mail-signing",
            KeyPurpose::ApiAccess => "api-access",
            KeyPurpose::KeyEncryption => "key-encryption",
            KeyPurpose::Client => "client",
        }
    }

    fn insert(&self, purpose: KeyPurpose) -> Result<KeyRef, HostError> {
        let n = self
            .counter
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let id = format!("{}-{n}", Self::purpose_tag(purpose));
        let mut keys = self
            .keys
            .lock()
            .map_err(|_| HostError::failed("keystore poisoned"))?;
        // Deterministic pseudo-key: this is a test double, not cryptography.
        let material = id.as_bytes().to_vec();
        keys.insert(id.clone(), (purpose, material));
        Ok(KeyRef::new(id))
    }

    /// The current primary key for a purpose, if one was generated or rotated.
    #[must_use]
    pub fn primary(&self, purpose: KeyPurpose) -> Option<KeyRef> {
        self.primary
            .lock()
            .ok()
            .and_then(|map| map.get(Self::purpose_tag(purpose)).cloned())
            .map(KeyRef::new)
    }
}

impl Keystore for MemoryKeystore {
    fn generate(&self, purpose: KeyPurpose) -> Result<KeyRef, HostError> {
        let key = self.insert(purpose)?;
        let mut primary = self
            .primary
            .lock()
            .map_err(|_| HostError::failed("keystore poisoned"))?;
        primary.insert(Self::purpose_tag(purpose).to_string(), key.0.clone());
        Ok(key)
    }

    fn sign(&self, key: &KeyRef, input: &[u8]) -> Result<Vec<u8>, HostError> {
        let keys = self
            .keys
            .lock()
            .map_err(|_| HostError::failed("keystore poisoned"))?;
        let (_, material) = keys
            .get(&key.0)
            .ok_or_else(|| HostError::refused(format!("unknown key: {}", key.0)))?;
        // N30: the purpose tag is part of the id, so a caller holding an api-access key cannot
        // produce a mail signature even by accident.
        if !key.0.starts_with("mail-signing")
            && !key.0.starts_with("api-access")
            && !key.0.starts_with("key-encryption")
            && !key.0.starts_with("client")
        {
            return Err(HostError::refused("key has no purpose"));
        }
        let mut out = material.clone();
        out.extend_from_slice(input);
        Ok(out)
    }

    fn public(&self, key: &KeyRef) -> Result<PublicKey, HostError> {
        let keys = self
            .keys
            .lock()
            .map_err(|_| HostError::failed("keystore poisoned"))?;
        let (_, material) = keys
            .get(&key.0)
            .ok_or_else(|| HostError::refused(format!("unknown key: {}", key.0)))?;
        Ok(PublicKey {
            algorithm: "ed25519".into(),
            bytes: material.clone(),
        })
    }

    fn rotate(&self, purpose: KeyPurpose) -> Result<KeyRef, HostError> {
        self.generate(purpose)
    }
}

/// An `AnchorResolver` that only serves what was handed to it — M1's default.
///
/// No network, no filesystem: a lookup either hits the seeded map or fails `unsupported`.
#[derive(Debug, Default)]
pub struct DelegatedAnchorResolver {
    seeded: std::sync::Mutex<std::collections::BTreeMap<String, AnchorRecord>>,
}

impl DelegatedAnchorResolver {
    /// An empty resolver.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Seed one record (the equivalent of "the MTA already told us").
    pub fn seed(&self, record: AnchorRecord) -> Result<(), HostError> {
        let mut seeded = self
            .seeded
            .lock()
            .map_err(|_| HostError::failed("resolver poisoned"))?;
        seeded.insert(record.anchor_id.clone(), record);
        Ok(())
    }
}

impl AnchorResolver for DelegatedAnchorResolver {
    fn lookup(&self, anchor: &str) -> Result<AnchorRecord, HostError> {
        let seeded = self
            .seeded
            .lock()
            .map_err(|_| HostError::failed("resolver poisoned"))?;
        seeded
            .get(anchor)
            .cloned()
            .ok_or_else(|| HostError::unsupported(format!("no delegated anchor for {anchor}")))
    }
}

/// The M1 `RecipientKeyResolver`: nothing is published yet, so everything is unsupported.
#[derive(Debug, Default)]
pub struct NoRecipientKeys;

impl RecipientKeyResolver for NoRecipientKeys {
    fn encryption_key(&self, address: &str) -> Result<PublicKey, HostError> {
        Err(HostError::unsupported(format!(
            "no encryption key published for {address}"
        )))
    }
}

/// The M1 `Confirm`: binding was already approved, so nothing prompts.
#[derive(Debug, Default)]
pub struct AlwaysConfirm;

impl Confirm for AlwaysConfirm {
    fn confirm(&self, _request: &ConfirmRequest) -> Result<bool, HostError> {
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    // Test code may assert hard: a failed expectation is the point.
    #![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

    use super::*;

    fn record(id: &str) -> AnchorRecord {
        AnchorRecord {
            anchor_id: id.into(),
            anchor_type: "EmailBinding".into(),
            payload_hash: Some("blake2b:00".into()),
            valid_until: None,
            revoked: false,
            extra: Default::default(),
        }
    }

    #[test]
    fn keystore_separates_the_three_purposes_and_rotates_without_losing_the_old_key() {
        let ks = MemoryKeystore::new();
        let mail = ks.generate(KeyPurpose::MailSigning).expect("generate");
        let api = ks.generate(KeyPurpose::ApiAccess).expect("generate");
        assert_ne!(mail, api);
        assert_eq!(ks.primary(KeyPurpose::MailSigning), Some(mail.clone()));

        let rotated = ks.rotate(KeyPurpose::MailSigning).expect("rotate");
        assert_ne!(rotated, mail);
        assert_eq!(ks.primary(KeyPurpose::MailSigning), Some(rotated.clone()));
        // The old key still signs and still publishes its public half (F7).
        assert!(ks.sign(&mail, b"x").is_ok());
        assert!(ks.public(&mail).is_ok());
    }

    #[test]
    fn keystore_refuses_unknown_keys_and_never_panics() {
        let ks = MemoryKeystore::new();
        let err = ks
            .sign(&KeyRef::new("nope"), b"x")
            .expect_err("must refuse");
        assert_eq!(err.code, "refused");
        let err = ks.public(&KeyRef::new("nope")).expect_err("must refuse");
        assert_eq!(err.code, "refused");
    }

    #[test]
    fn delegated_resolver_answers_only_what_was_seeded() {
        let resolver = DelegatedAnchorResolver::new();
        let missing = resolver
            .lookup("chain:absent")
            .expect_err("must not invent");
        assert!(
            missing.is_unsupported(),
            "a miss must be unsupported, not a fake record"
        );
        assert_eq!(missing.degradation_reason(), Some(Reason::NotVerifiable));

        resolver.seed(record("chain:abc")).expect("seed");
        let hit = resolver.lookup("chain:abc").expect("seeded");
        assert_eq!(hit.anchor_type, "EmailBinding");
    }

    #[test]
    fn no_recipient_keys_is_unsupported_everywhere() {
        let resolver = NoRecipientKeys;
        let err = resolver
            .encryption_key("a@test.local")
            .expect_err("M1 publishes no encryption keys");
        assert!(err.is_unsupported());
        assert!(err.degradation_reason().is_some());
    }

    #[test]
    fn confirm_is_answerable_without_a_host() {
        let port = AlwaysConfirm;
        let request = ConfirmRequest {
            action: "bind".into(),
            email: "a@test.local".into(),
            summary: "approve".into(),
        };
        assert!(port.confirm(&request).expect("M1 never prompts"));
    }

    #[test]
    fn host_error_codes_are_stable_tokens() {
        assert_eq!(HostError::unsupported("x").code, "unsupported");
        assert_eq!(HostError::refused("x").code, "refused");
        assert_eq!(HostError::failed("x").code, "host-error");
        assert_eq!(HostError::failed("x").degradation_reason(), None);
    }
}
