//! The anchor layer's bytes (spec §4): the three type-specific preimages, the BLAKE2b-256 payload
//! hash, and the lifecycle judgement.
//!
//! The preimage is the whole point: an anchor record only proves "this payload hash existed under
//! this issuer". Rebuilding the same bytes on the receiver is what turns that into "this DID is
//! bound to this address" (EmailBinding). The mail-layer hashes use SHA-256; anchor commitments use
//! BLAKE2b-256 — the two layers deliberately differ (§4.7).

#![forbid(unsafe_code)]

use std::fmt;

use aimail_types::{AnchorRecord, Reason};

/// The three anchor types M2 defines. `anchor_type` is flat: it only decides the preimage.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum AnchorType {
    /// `did` ↔ `email` binding, issued by `issuer_did`.
    EmailBinding,
    /// A domain controlled by `issuer_did`.
    DomainControl,
    /// The encryption public key for `did`/`email` (rotatable, separate from the signing key).
    KeyEncryption,
}

impl AnchorType {
    /// The wire spelling used in `AnchorRecord.anchor_type`.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::EmailBinding => "EmailBinding",
            Self::DomainControl => "DomainControl",
            Self::KeyEncryption => "KeyEncryption",
        }
    }

    /// Parse the wire spelling (exact: the record's type is a contract value, not a hint).
    #[must_use]
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "EmailBinding" => Some(Self::EmailBinding),
            "DomainControl" => Some(Self::DomainControl),
            "KeyEncryption" => Some(Self::KeyEncryption),
            _ => None,
        }
    }
}

impl fmt::Display for AnchorType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Why an anchor preimage could not be built.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AnchorError {
    /// A preimage field carried a CR/LF (it would create a new line in a four-line preimage).
    FieldNotALine(&'static str),
    /// A field that must be present was empty.
    Empty(&'static str),
    /// An email was not one bare addr-spec after normalization.
    BadEmail,
}

impl AnchorError {
    /// A malformed anchor claim is not verifiable, never "invalid signature".
    #[must_use]
    pub fn reason(&self) -> Reason {
        Reason::NotVerifiable
    }
}

impl fmt::Display for AnchorError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::FieldNotALine(field) => write!(f, "{field} must be a single line"),
            Self::Empty(field) => write!(f, "{field} must not be empty"),
            Self::BadEmail => write!(f, "email must be one bare addr-spec"),
        }
    }
}

impl std::error::Error for AnchorError {}

/// `EmailBinding-v1\n{did}\n{email}\n{issuer_did}\n` (spec §4.2).
pub fn email_binding_preimage(
    did: &str,
    email: &str,
    issuer_did: &str,
) -> Result<Vec<u8>, AnchorError> {
    let email = canonical_email(email)?;
    let lines = check_fields([("did", did), ("email", &email), ("issuer_did", issuer_did)])?;
    Ok(preimage("EmailBinding-v1", &lines))
}

/// `DomainControl-v1\n{domain}\n{issuer_did}\n` (spec §4.3).
pub fn domain_control_preimage(domain: &str, issuer_did: &str) -> Result<Vec<u8>, AnchorError> {
    let domain = canonical_domain(domain)?;
    let lines = check_fields([("domain", &domain), ("issuer_did", issuer_did)])?;
    Ok(preimage("DomainControl-v1", &lines))
}

/// `KeyEncryption-v1\n{did}\n{email}\n{issuer_did}\n{enc_pub_b64}\n` (spec §4.4).
pub fn key_encryption_preimage(
    did: &str,
    email: &str,
    issuer_did: &str,
    enc_pub_b64: &str,
) -> Result<Vec<u8>, AnchorError> {
    let email = canonical_email(email)?;
    let lines = check_fields([
        ("did", did),
        ("email", &email),
        ("issuer_did", issuer_did),
        ("enc_pub_b64", enc_pub_b64),
    ])?;
    Ok(preimage("KeyEncryption-v1", &lines))
}

/// `"blake2b:" + BLAKE2b-256(preimage)` (spec §4.7).
#[must_use]
pub fn payload_hash(preimage: &[u8]) -> String {
    let digest = keyvault_core::crypto::blake2::blake2b256(preimage);
    format!("blake2b:{}", hex(&digest))
}

/// The lifecycle state of one anchor record at a wall-clock instant.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AnchorState {
    /// Neither revoked nor expired.
    Valid,
    /// Revoked: immediate, independent of `valid_until` (N14).
    Revoked,
    /// `valid_until` is in the past.
    Expired,
}

/// Judge the record's lifecycle at `now` (unix seconds). Revocation wins over expiry.
#[must_use]
pub fn state(record: &AnchorRecord, now: i64) -> AnchorState {
    if record.revoked {
        return AnchorState::Revoked;
    }
    if record.valid_until.is_some_and(|until| now > until) {
        return AnchorState::Expired;
    }
    AnchorState::Valid
}

/// Judge one anchor against what the message claims.
///
/// Order matters for attribution: type, then payload hash, then lifecycle. A missing record is the
/// caller's `anchor_not_found`; this function only sees a record that exists.
pub fn check(
    record: &AnchorRecord,
    expected_type: AnchorType,
    expected_payload_hash: &str,
    now: i64,
) -> Result<AnchorState, Reason> {
    if record.anchor_type != expected_type.as_str() {
        return Err(Reason::AnchorTypeMismatch);
    }
    if record.payload_hash.as_deref() != Some(expected_payload_hash) {
        return Err(Reason::AnchorHashMismatch);
    }
    match state(record, now) {
        AnchorState::Revoked => Err(Reason::AnchorRevoked),
        AnchorState::Expired => Err(Reason::AnchorExpired),
        AnchorState::Valid => Ok(AnchorState::Valid),
    }
}

fn preimage(first_line: &str, lines: &[&str]) -> Vec<u8> {
    let mut out = String::new();
    out.push_str(first_line);
    out.push('\n');
    for line in lines {
        out.push_str(line);
        out.push('\n');
    }
    out.into_bytes()
}

fn check_fields<'a, const N: usize>(
    fields: [(&'static str, &'a str); N],
) -> Result<[&'a str; N], AnchorError> {
    // Build the validated vector in order; the const-size array keeps the call sites honest.
    let mut out = [""; N];
    for (index, (name, value)) in fields.iter().enumerate() {
        if value.contains('\n') || value.contains('\r') {
            return Err(AnchorError::FieldNotALine(name));
        }
        if value.trim().is_empty() {
            return Err(AnchorError::Empty(name));
        }
        out[index] = value;
    }
    Ok(out)
}

fn canonical_email(email: &str) -> Result<String, AnchorError> {
    if email.contains('\n') || email.contains('\r') {
        return Err(AnchorError::FieldNotALine("email"));
    }
    let value = email.trim().to_lowercase();
    if value.is_empty()
        || value.matches('@').count() != 1
        || value.starts_with('@')
        || value.ends_with('@')
        || value.chars().any(char::is_whitespace)
    {
        return Err(AnchorError::BadEmail);
    }
    Ok(value)
}

fn canonical_domain(domain: &str) -> Result<String, AnchorError> {
    let value = domain.trim().to_lowercase();
    if value.is_empty()
        || value.contains('/')
        || value.contains(':')
        || value.chars().any(char::is_whitespace)
    {
        return Err(AnchorError::Empty("domain"));
    }
    Ok(value)
}

fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        let _ = write!(out, "{byte:02x}");
    }
    out
}

#[cfg(test)]
mod tests {
    #![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

    use super::*;
    use aimail_types::JsonMap;

    const ISSUER: &str = "did:key:z6MkIssuer";

    fn record(anchor_type: &str, hash: &str, revoked: bool, until: Option<i64>) -> AnchorRecord {
        AnchorRecord {
            anchor_id: "a".repeat(64),
            anchor_type: anchor_type.to_string(),
            payload_hash: Some(hash.to_string()),
            valid_until: until,
            revoked,
            extra: JsonMap::new(),
        }
    }

    #[test]
    fn email_binding_preimage_is_four_lines_and_normalizes_the_address() {
        let bytes = email_binding_preimage("did:key:x", " Alice@Test.Local ", ISSUER).unwrap();
        assert_eq!(
            String::from_utf8(bytes).unwrap(),
            "EmailBinding-v1\ndid:key:x\nalice@test.local\ndid:key:z6MkIssuer\n"
        );
    }

    #[test]
    fn preimages_reject_newlines_and_empty_fields() {
        assert_eq!(
            email_binding_preimage("did:key:x", "a\nb@c", ISSUER).unwrap_err(),
            AnchorError::FieldNotALine("email")
        );
        assert_eq!(
            domain_control_preimage("", ISSUER).unwrap_err(),
            AnchorError::Empty("domain")
        );
    }

    #[test]
    fn payload_hash_is_blake2b_prefixed() {
        let hash = payload_hash(b"abc");
        assert!(hash.starts_with("blake2b:"));
        assert_eq!(hash.len(), "blake2b:".len() + 64);
    }

    #[test]
    fn lifecycle_and_checks_are_ordered() {
        let hash = payload_hash(b"x");
        let valid = record("EmailBinding", &hash, false, Some(100));
        assert_eq!(
            check(&valid, AnchorType::EmailBinding, &hash, 50).unwrap(),
            AnchorState::Valid
        );
        assert_eq!(
            check(&valid, AnchorType::DomainControl, &hash, 50).unwrap_err(),
            Reason::AnchorTypeMismatch
        );
        assert_eq!(
            check(&valid, AnchorType::EmailBinding, "blake2b:00", 50).unwrap_err(),
            Reason::AnchorHashMismatch
        );
        assert_eq!(
            check(&valid, AnchorType::EmailBinding, &hash, 101).unwrap_err(),
            Reason::AnchorExpired
        );
        let revoked = record("EmailBinding", &hash, true, Some(100));
        assert_eq!(
            check(&revoked, AnchorType::EmailBinding, &hash, 50).unwrap_err(),
            Reason::AnchorRevoked
        );
    }
}
