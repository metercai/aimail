//! The anchor layer's bytes (spec §4): the three type-specific preimages, the BLAKE2b-256 payload
//! hash, and the lifecycle judgement.
//!
//! The preimage is the whole point: an anchor record only proves "this payload hash existed under
//! this issuer". Rebuilding the same bytes on the receiver is what turns that into "this DID is
//! bound to this address" (EmailBinding). The mail-layer hashes use SHA-256; anchor commitments use
//! BLAKE2b-256 — the two layers deliberately differ (§4.7).

#![forbid(unsafe_code)]

use std::fmt;

use aimail_types::{AnchorRecord, AttestedAnchor, Reason};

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

/// G8 attestation verification failure.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AttestationError {
    /// Unsupported proof version.
    UnsupportedVersion,
    /// Proof nonce does not equal the fresh nonce requested by the SDK.
    NonceMismatch,
    /// Proof signer does not equal the pinned trust root.
    SignerMismatch,
    /// Signature is not canonical hex/Ed25519 or does not verify.
    BadSignature,
    /// The signed anchor JSON was not a valid chain-sdk anchor record.
    MalformedAnchor,
    /// The anchor id in the signed JSON differs from the requested id.
    AnchorMismatch,
}

impl fmt::Display for AttestationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnsupportedVersion => write!(f, "unsupported attestation version"),
            Self::NonceMismatch => write!(f, "attestation nonce mismatch"),
            Self::SignerMismatch => write!(f, "attestation signer is not pinned"),
            Self::BadSignature => write!(f, "attestation signature invalid"),
            Self::MalformedAnchor => write!(f, "attested anchor JSON is malformed"),
            Self::AnchorMismatch => write!(f, "attested anchor id mismatch"),
        }
    }
}

impl std::error::Error for AttestationError {}

/// Verify a G8 chain-owner attestation and map its signed JSON to an AIMail anchor record.
pub fn verify_attested_anchor(
    attested: &AttestedAnchor,
    expected_anchor_id: &str,
    expected_nonce: &str,
    trust_root: &str,
) -> Result<AnchorRecord, AttestationError> {
    let proof = &attested.proof;
    if proof.version != 1 {
        return Err(AttestationError::UnsupportedVersion);
    }
    if proof.nonce != expected_nonce {
        return Err(AttestationError::NonceMismatch);
    }
    if proof.signer != trust_root {
        return Err(AttestationError::SignerMismatch);
    }
    let public = did_sdk::crypto::decode_did_key_pubkey(&proof.signer)
        .map_err(|_| AttestationError::BadSignature)?;
    let signature = hex::decode(proof.signature.trim())
        .map_err(|_| AttestationError::BadSignature)?;
    if signature.len() != 64 {
        return Err(AttestationError::BadSignature);
    }
    let input = format!(
        "AnchorAttestation-v1\n{}\n{}\n{}",
        proof.nonce, proof.attested_at, attested.anchor_json
    );
    if !did_sdk::crypto::ed25519::verify(&public, input.as_bytes(), &signature) {
        return Err(AttestationError::BadSignature);
    }
    map_chain_anchor(&attested.anchor_json, expected_anchor_id)
}

fn map_chain_anchor(
    anchor_json: &str,
    expected_anchor_id: &str,
) -> Result<AnchorRecord, AttestationError> {
    use serde_json::Value;
    let value: Value =
        serde_json::from_str(anchor_json).map_err(|_| AttestationError::MalformedAnchor)?;
    let object = value
        .as_object()
        .ok_or(AttestationError::MalformedAnchor)?;
    let anchor_id = object
        .get("anchor_id")
        .and_then(Value::as_str)
        .ok_or(AttestationError::MalformedAnchor)?
        .to_string();
    if anchor_id != expected_anchor_id {
        return Err(AttestationError::AnchorMismatch);
    }
    let anchor_type = match object
        .get("anchor_type")
        .and_then(Value::as_object)
        .ok_or(AttestationError::MalformedAnchor)?
    {
        value => {
            let kind = value
                .get("kind")
                .and_then(Value::as_str)
                .ok_or(AttestationError::MalformedAnchor)?;
            if kind == "Custom" {
                value
                    .get("name")
                    .and_then(Value::as_str)
                    .ok_or(AttestationError::MalformedAnchor)?
                    .to_string()
            } else {
                kind.to_string()
            }
        }
    };
    let revoked = object
        .get("revoked")
        .and_then(Value::as_bool)
        .ok_or(AttestationError::MalformedAnchor)?;
    let valid_until = object
        .get("valid_until")
        .and_then(Value::as_u64)
        .map(|value| (value != 0).then_some(value as i64))
        .ok_or(AttestationError::MalformedAnchor)?;
    let payload_hash = object
        .get("payload_hash")
        .and_then(Value::as_str)
        .map(str::to_string);
    let mut extra = std::collections::BTreeMap::new();
    for key in [
        "issuer_did",
        "subject",
        "public_payload",
        "submitter_id",
        "created_at",
        "delegated_by_did",
    ] {
        if let Some(value) = object.get(key) {
            extra.insert(key.to_string(), value.clone());
        }
    }
    Ok(AnchorRecord {
        anchor_id,
        anchor_type,
        payload_hash,
        valid_until,
        revoked,
        extra,
    })
}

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

/// DNS TXT record name for DomainControl verification.
#[must_use]
pub fn domain_control_txt_name(domain: &str) -> String {
    format!("_email-verification.{}", domain.trim().trim_end_matches('.'))
}

/// Expected DNS TXT record value for a DomainControl anchor id.
#[must_use]
pub fn domain_control_txt_value(anchor_id: &str) -> String {
    let anchor_id = anchor_id.strip_prefix("chain:").unwrap_or(anchor_id);
    format!("ev-anchor=chain:{anchor_id}")
}

/// `KeyEncryptionPublish-v1\n{address}\n{enc_pub_b64}\n{ts}\n{signing_did}\n`.
///
/// This is the address owner's proof that a new encryption public key may be published, signed by
/// the address's primary `mail-signing` DID. The gateway verifies it before forwarding the anchor
/// write to chain-owner.
pub fn key_encryption_publish_preimage(
    address: &str,
    enc_pub_b64: &str,
    ts: i64,
    signing_did: &str,
) -> Result<Vec<u8>, AnchorError> {
    let address = address.trim().to_ascii_lowercase();
    let fields = check_fields([
        ("address", address.as_str()),
        ("enc_pub_b64", enc_pub_b64.trim()),
        ("signing_did", signing_did.trim()),
    ])?;
    let ts = ts.to_string();
    Ok(preimage(
        "KeyEncryptionPublish-v1",
        &[fields[0], fields[1], &ts, fields[2]],
    ))
}

/// `AIMailDidBinding-v1\n{address}\n{purpose}\n{did}\n{ts}\n`.
///
/// The new DID proves possession when an address owner enrolls it as a `mail-signing` or
/// `api-access` binding; the existing address-scoped request auth proves ownership.
pub fn did_binding_preimage(
    address: &str,
    purpose: &str,
    did: &str,
    ts: i64,
) -> Result<Vec<u8>, AnchorError> {
    let address = address.trim().to_ascii_lowercase();
    let fields = check_fields([
        ("address", address.as_str()),
        ("purpose", purpose.trim()),
        ("did", did.trim()),
    ])?;
    let ts = ts.to_string();
    Ok(preimage(
        "AIMailDidBinding-v1",
        &[fields[0], fields[1], fields[2], &ts],
    ))
}

/// `"blake2b:" + BLAKE2b-256(preimage)` (spec §4.7).
#[must_use]
pub fn payload_hash(preimage: &[u8]) -> String {
    let digest = did_sdk::crypto::blake2b256(preimage);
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
    fn key_encryption_publish_preimage_is_canonical() {
        let input = key_encryption_publish_preimage(
            "Alice@Example.com",
            "AAAA",
            1_700_000_000,
            "did:key:z6MkOwner",
        )
        .unwrap();
        let text = String::from_utf8(input).unwrap();
        assert_eq!(
            text,
            "KeyEncryptionPublish-v1\nalice@example.com\nAAAA\n1700000000\ndid:key:z6MkOwner\n"
        );
    }

    #[test]
    fn did_binding_preimage_is_canonical() {
        let input = did_binding_preimage(
            "Alice@Example.com",
            "api-access",
            "did:key:z6MkNew",
            1_700_000_000,
        )
        .unwrap();
        assert_eq!(
            String::from_utf8(input).unwrap(),
            "AIMailDidBinding-v1\nalice@example.com\napi-access\ndid:key:z6MkNew\n1700000000\n"
        );
    }

    #[test]
    fn domain_control_txt_helpers_use_the_expected_name_and_value() {
        assert_eq!(
            domain_control_txt_name("Example.COM."),
            "_email-verification.Example.COM"
        );
        assert_eq!(
            domain_control_txt_value("chain:abc"),
            "ev-anchor=chain:abc"
        );
        assert_eq!(domain_control_txt_value("abc"), "ev-anchor=chain:abc");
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

    fn attested_fixture() -> aimail_types::AttestedAnchor {
        use aimail_types::AnchorProof;
        let seed = [7u8; 32];
        let public = did_sdk::crypto::ed25519::public_key_from_seed(&seed);
        let signer = did_sdk::crypto::encode_did_key(&public);
        let anchor_json = serde_json::json!({
            "anchor_id": "anchor:test",
            "anchor_type": {"kind": "EmailBinding"},
            "submitter_id": 1,
            "issuer_did": "did:web:gw.example",
            "delegated_by_did": null,
            "payload_hash": "blake2b:aa",
            "revoked": false,
            "created_at": 1,
            "valid_until": 0,
            "subject": {"kind": "Email", "value": "alice@example.com"},
            "public_payload": {"enc_pub_b64": "AAAA"}
        })
        .to_string();
        let input = format!("AnchorAttestation-v1\nnonce-1\n1700000000\n{anchor_json}");
        let signature = hex::encode(did_sdk::crypto::ed25519::sign_with_seed(
            &seed,
            input.as_bytes(),
        ));
        aimail_types::AttestedAnchor {
            anchor_json,
            proof: AnchorProof {
                version: 1,
                nonce: "nonce-1".into(),
                attested_at: 1_700_000_000,
                signer,
                signature,
            },
        }
    }

    #[test]
    fn attested_anchor_verifies_and_maps_chain_fields() {
        let attested = attested_fixture();
        let record = verify_attested_anchor(
            &attested,
            "anchor:test",
            "nonce-1",
            &attested.proof.signer,
        )
        .unwrap();
        assert_eq!(record.anchor_id, "anchor:test");
        assert_eq!(record.anchor_type, "EmailBinding");
        assert_eq!(record.payload_hash.as_deref(), Some("blake2b:aa"));
        assert_eq!(record.valid_until, None);
        assert_eq!(
            record.extra.get("issuer_did"),
            Some(&serde_json::json!("did:web:gw.example"))
        );
        assert_eq!(
            record.extra.get("public_payload"),
            Some(&serde_json::json!({"enc_pub_b64": "AAAA"}))
        );
    }

    #[test]
    fn attested_anchor_rejects_tamper_nonce_signer_and_anchor_id() {
        let attested = attested_fixture();
        let mut tampered = attested.clone();
        tampered.anchor_json = tampered.anchor_json.replace("blake2b:aa", "blake2b:bb");
        assert_eq!(
            verify_attested_anchor(
                &tampered,
                "anchor:test",
                "nonce-1",
                &attested.proof.signer
            ),
            Err(AttestationError::BadSignature)
        );
        assert_eq!(
            verify_attested_anchor(&attested, "anchor:test", "other", &attested.proof.signer),
            Err(AttestationError::NonceMismatch)
        );
        assert_eq!(
            verify_attested_anchor(&attested, "anchor:test", "nonce-1", "did:key:z6MkOther"),
            Err(AttestationError::SignerMismatch)
        );
        assert_eq!(
            verify_attested_anchor(&attested, "anchor:other", "nonce-1", &attested.proof.signer),
            Err(AttestationError::AnchorMismatch)
        );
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
