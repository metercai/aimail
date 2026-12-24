//! The anchor layer's bytes (spec §4): AIMail action preimages and the lifecycle judgement.
//!
//! The core claim preimages (EmailBinding anchor v2, DomainControl), the DNS TXT challenge
//! helpers, the BLAKE2b-256 payload hash, and AnchorProof verification are delegated to did-sdk. The former local copies were removed so email/domain/key anchor claims
//! and attestations have one implementation shared by producers and verifiers. The mail-layer
//! hashes use SHA-256; anchor commitments use BLAKE2b-256 — the two layers deliberately differ
//! (§4.7). The anchor type is did-sdk's canonical `AnchorType` re-exported here; AIMail no longer
//! defines a narrow duplicate.

#![forbid(unsafe_code)]

use std::fmt;

use aimail_types::{AnchorRecord, AttestedAnchor, Reason};
pub use did_sdk::anchor_claim::{
    domain_control_preimage, domain_control_txt_name, domain_control_txt_value,
    email_binding_preimage, payload_hash, AnchorClaimError,
};
pub use did_sdk::AnchorType;

/// Why an AIMail action preimage could not be built.
///
/// Core anchor claim preimages use `did_sdk::anchor_claim::AnchorClaimError` from its re-export.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AnchorError {
    /// A preimage field carried a CR/LF (it would create an extra preimage line).
    FieldNotALine(&'static str),
    /// A field that must be present was empty.
    Empty(&'static str),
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
        }
    }
}

impl std::error::Error for AnchorError {}

/// Convert AIMail's wire `AttestedAnchor` into did-sdk's Anchor evidence.
#[must_use]
pub fn anchor_evidence(attested: &AttestedAnchor) -> did_sdk::AnchorEvidence {
    let proof = &attested.proof;
    did_sdk::AnchorEvidence {
        anchor_json: attested.anchor_json.clone(),
        proof: did_sdk::AnchorProof {
            version: proof.version,
            nonce: proof.nonce.clone(),
            attested_at: proof.attested_at,
            signer: proof.signer.clone(),
            signature: proof.signature.clone(),
        },
    }
}

/// Parse the exact signed Anchor JSON as did-sdk's canonical record view.
#[must_use]
pub fn anchor_record(attested: &AttestedAnchor) -> Option<did_sdk::AnchorRecord> {
    serde_json::from_str(&attested.anchor_json).ok()
}

/// Verify one Anchor through did-sdk's two-stage [`did_sdk::AnchorVerifier`] and default registry.
///
/// The caller supplies the `AnchorProofRoots` it read from its Host's signed
/// `host-trust-roots` document, the expected anchor id and fresh nonce, and the type-specific
/// claim context. Unknown proof versions, untrusted signers, lifecycle failures and unknown claim
/// profiles all fail closed inside the verifier.
pub fn verify_anchor(
    attested: &AttestedAnchor,
    expected_anchor_id: &str,
    expected_nonce: &str,
    roots: &did_sdk::AnchorProofRoots,
    context: &did_sdk::anchor_claim::AnchorClaimContext<'_>,
    now: u64,
) -> Result<did_sdk::VerifiedAnchor, did_sdk::AnchorError> {
    let evidence = anchor_evidence(attested);
    let expectation = did_sdk::Expectation::new(expected_anchor_id, expected_nonce);
    did_sdk::AnchorVerifier::new(roots.clone()).verify(&evidence, &expectation, context, now)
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

#[cfg(test)]
mod tests {
    #![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

    use super::*;
    use aimail_types::JsonMap;
    use did_sdk::anchor_claim::AnchorClaimError;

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
    fn email_binding_preimage_is_v2_and_normalizes_the_address() {
        let key_agreement = crate::mail::base64url_encode(&[7u8; 32]);
        let bytes =
            email_binding_preimage("did:key:x", " Alice@Test.Local ", ISSUER, &key_agreement)
                .unwrap();
        assert_eq!(
            String::from_utf8(bytes).unwrap(),
            format!(
                "EmailBinding-v2\ndid:key:x\nalice@test.local\ndid:key:z6MkIssuer\n{key_agreement}\n"
            )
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
        assert_eq!(domain_control_txt_value("chain:abc"), "ev-anchor=chain:abc");
        assert_eq!(domain_control_txt_value("abc"), "ev-anchor=chain:abc");
    }

    #[test]
    fn preimages_reject_newlines_and_empty_fields() {
        assert_eq!(
            email_binding_preimage(
                "did:key:x",
                "a\nb@c",
                ISSUER,
                &crate::mail::base64url_encode(&[7u8; 32]),
            )
            .unwrap_err(),
            AnchorClaimError::InvalidField {
                field: "email",
                reason: "must be a single line".into(),
            }
        );
        assert_eq!(
            domain_control_preimage("", ISSUER).unwrap_err(),
            AnchorClaimError::InvalidField {
                field: "domain",
                reason: "must be a non-empty domain".into(),
            }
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
            "public_payload": {"did": "did:key:z6MkIssuerHost", "keyAgreementPublicKey": "BwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwc"},
            "service_id": "service:test",
            "profile": "anchor.email-binding/v2",
            "issuer_host": {
                "host_id": "host_aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
                "host_did": "did:key:z6MkIssuerHost",
                "host_key_binding_hash": "blake2b:bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
                "generation": 1
            },
            "issuer_host_proof": {
                "profile": "host.execution-proof/v1",
                "purpose": "anchor.email-binding.issue",
                "payload_hash": "blake2b:cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc",
                "host_id": "host_aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
                "host_did": "did:key:z6MkIssuerHost",
                "host_key_binding_hash": "blake2b:bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
                "generation": 1,
                "issued_at": 1700000000,
                "nonce": "dddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddd",
                "signature": vec![0u8; 64]
            },
            "subject_host": "host_aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"
        })
        .to_string();
        let input = format!("AnchorProof-v1\nnonce-1\n1700000000\n{anchor_json}");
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
    fn anchor_record_parses_the_signed_chain_view() {
        let attested = attested_fixture();
        let record = anchor_record(&attested).expect("record");
        assert_eq!(record.anchor_id, "anchor:test");
        assert_eq!(record.anchor_type.as_str(), "EmailBinding");
        assert_eq!(record.payload_hash, "blake2b:aa");
        assert_eq!(
            record.public_payload,
            Some(serde_json::json!({
                "did": "did:key:z6MkIssuerHost",
                "keyAgreementPublicKey": "BwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwc"
            }))
        );
        assert_eq!(record.issuer_did, "did:web:gw.example");
        assert_eq!(
            record.profile.as_deref(),
            Some(did_sdk::EMAIL_BINDING_PROFILE)
        );
    }

    #[test]
    fn anchor_verifier_rejects_tamper_nonce_signer_and_anchor_id() {
        let attested = attested_fixture();
        let signer = attested.proof.signer.clone();
        let roots = did_sdk::AnchorProofRoots::from_dids([signer.clone()]).unwrap();
        let other_signer = did_sdk::crypto::encode_did_key(
            &did_sdk::crypto::ed25519::public_key_from_seed(&[0x44; 32]),
        );
        let other_roots = did_sdk::AnchorProofRoots::from_dids([other_signer]).unwrap();
        let did = "did:key:z6MkIssuerHost";
        let key = "BwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwc";
        let context = did_sdk::anchor_claim::AnchorClaimContext::EmailBinding {
            did,
            email: "alice@example.com",
            key_agreement_public_key: key,
        };
        let mut tampered = attested.clone();
        tampered.anchor_json = tampered.anchor_json.replace("blake2b:aa", "blake2b:bb");
        assert!(matches!(
            verify_anchor(
                &tampered,
                "anchor:test",
                "nonce-1",
                &roots,
                &context,
                1_700_000_000
            ),
            Err(did_sdk::AnchorError::Proof(_))
        ));
        assert!(matches!(
            verify_anchor(
                &attested,
                "anchor:test",
                "other",
                &roots,
                &context,
                1_700_000_000
            ),
            Err(did_sdk::AnchorError::Proof(_))
        ));
        assert!(matches!(
            verify_anchor(
                &attested,
                "anchor:test",
                "nonce-1",
                &other_roots,
                &context,
                1_700_000_000,
            ),
            Err(did_sdk::AnchorError::Proof(_))
        ));
        assert!(matches!(
            verify_anchor(
                &attested,
                "anchor:other",
                "nonce-1",
                &roots,
                &context,
                1_700_000_000
            ),
            Err(did_sdk::AnchorError::Proof(_))
        ));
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
