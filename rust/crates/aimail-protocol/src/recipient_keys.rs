//! Pure recipient key selection from an EmailBinding anchor v2.
//!
//! One address has one Ed25519 address key (one `did:key` DID) and an X25519 child derived inside
//! the KeyVault. Senders resolve the address's active EmailBinding anchor v2, which publishes the
//! DID, normalized email and `keyAgreementPublicKey`; there is no separate KeyEncryption anchor or
//! encryption-key list.

use crate::anchor::email_binding_preimage;
use crate::url::{encode_path_segment, encode_query_value};
use did_sdk::anchor_claim::{decode_key_agreement_public_key, AnchorClaimContext};
use did_sdk::{verify_hosted_anchor_claim, AnchorRecord, AnchorSubject, AnchorType};

/// The verified recipient facts from one EmailBinding anchor v2.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecipientBinding {
    /// The EmailBinding anchor id (also the sealed slot `kid`).
    pub anchor_id: String,
    /// The address's single Ed25519 `did:key` DID.
    pub did: String,
    /// Canonical lower-case address from the anchor subject.
    pub email: String,
    /// Semantic issuer DID.
    pub issuer_did: String,
    /// Canonical unpadded base64url of the 32-byte X25519 child public key.
    pub key_agreement_public_key: String,
    /// Decoded X25519 child public key.
    pub key_agreement_public_key_bytes: [u8; 32],
}

/// The attested by-email EmailBinding anchor v2 read path.
///
/// The address is one encoded path segment; the nonce is one encoded query value.
#[must_use]
pub fn email_binding_lookup_path(address: &str, nonce: &str) -> String {
    format!(
        "/api/v1/did/anchor/email/{}?nonce={}",
        encode_path_segment(&address.trim().to_ascii_lowercase()),
        encode_query_value(nonce)
    )
}

/// Validate one chain-owner EmailBinding anchor v2 for `address`.
///
/// Returns the DID and X25519 child public key only after the payload hash, public payload,
/// normalized email subject and host-grounded EmailBinding v2 claim all verify. Revoked/expired
/// lifecycle is the caller's decision; a mismatch is no recipient key, never a placeholder key.
#[must_use]
pub fn verified_email_binding(address: &str, record: &AnchorRecord) -> Option<RecipientBinding> {
    let address = address.trim().to_ascii_lowercase();
    if record.anchor_type != AnchorType::EmailBinding {
        return None;
    }
    let payload = record.public_payload.as_ref()?.as_object()?;
    let did = payload.get("did")?.as_str()?;
    let key_agreement_public_key = payload.get("keyAgreementPublicKey")?.as_str()?;
    let email = match record.subject.as_ref()? {
        AnchorSubject::Email(email) => email.trim().to_ascii_lowercase(),
        _ => return None,
    };
    if email != address {
        return None;
    }
    let preimage =
        email_binding_preimage(did, &address, &record.issuer_did, key_agreement_public_key).ok()?;
    if record.payload_hash != crate::anchor::payload_hash(&preimage) {
        return None;
    }
    verify_hosted_anchor_claim(
        record,
        &AnchorClaimContext::EmailBinding {
            did,
            email: &address,
            key_agreement_public_key,
        },
    )
    .ok()?;
    let key_agreement_public_key_bytes =
        decode_key_agreement_public_key(key_agreement_public_key).ok()?;
    Some(RecipientBinding {
        anchor_id: record.anchor_id.clone(),
        did: did.to_string(),
        email,
        issuer_did: record.issuer_did.clone(),
        key_agreement_public_key: key_agreement_public_key.to_string(),
        key_agreement_public_key_bytes,
    })
}

/// Validate one active chain-owner EmailBinding anchor v2 at `now` (unix seconds).
///
/// Revocation and expiry are rejected here; the caller still needs the AnchorProof/trust-root
/// check before calling this pure claim view.
#[must_use]
pub fn active_email_binding(
    address: &str,
    record: &AnchorRecord,
    now: i64,
) -> Option<RecipientBinding> {
    if record.revoked {
        return None;
    }
    if record.valid_until != 0 && now > record.valid_until as i64 {
        return None;
    }
    verified_email_binding(address, record)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]
    use super::*;
    use crate::mail::base64url_encode;
    use did_sdk::crypto::ed25519::sign_with_seed;
    use did_sdk::host::proof::payload_hash as host_payload_hash;
    use did_sdk::host::{
        derive_host_id, host_did_from_seed, HostExecutionProof, HostKeyBinding, HostRef,
        HOST_EXECUTION_PROOF_PROFILE, HOST_KEY_BINDING_PROFILE, HOST_ROOT_SCHEME,
    };
    use did_sdk::{
        AnchorHostEvidenceClaims, AnchorRecord as SdkAnchorRecord, AnchorSubject, AnchorType,
        ANCHOR_EMAIL_BINDING_ISSUE_PURPOSE, EMAIL_BINDING_PROFILE,
    };
    use serde_json::json;

    fn host_key_binding() -> (HostKeyBinding, [u8; 32]) {
        let seed = [0x71; 32];
        let mut binding = HostKeyBinding {
            profile: HOST_KEY_BINDING_PROFILE.into(),
            host_id: derive_host_id(&[0x72; 32]),
            host_did: host_did_from_seed(&seed),
            generation: 1,
            previous_binding_id: None,
            previous_host_did: None,
            issued_at: 1,
            valid_from: Some(1),
            valid_until: None,
            key_nonce: "00".repeat(32),
            host_root_scheme: HOST_ROOT_SCHEME,
            host_fingerprint_provider: "test.provider".into(),
            signature: Vec::new(),
            rotation_signature: None,
        };
        binding.signature = sign_with_seed(&seed, &binding.signing_input());
        (binding, seed)
    }

    fn host_execution_proof(
        binding: &HostKeyBinding,
        seed: &[u8; 32],
        purpose: &str,
        payload: &[u8],
    ) -> HostExecutionProof {
        let mut proof = HostExecutionProof {
            profile: HOST_EXECUTION_PROOF_PROFILE.into(),
            purpose: purpose.into(),
            payload_hash: host_payload_hash(payload),
            host_id: binding.host_id.clone(),
            host_did: binding.host_did.clone(),
            host_key_binding_hash: binding.binding_hash(),
            generation: binding.generation,
            issued_at: 1,
            nonce: "11".repeat(32),
            signature: Vec::new(),
        };
        proof.signature = sign_with_seed(seed, &proof.signing_input());
        proof
    }

    fn anchor(address: &str, kid: &str, created_at: u64) -> SdkAnchorRecord {
        let did = "did:key:z6MkTest";
        let issuer = "did:web:gw.test";
        let key_agreement = base64url_encode(&[7u8; 32]);
        let preimage = email_binding_preimage(did, address, issuer, &key_agreement).unwrap();
        let payload_hash = crate::anchor::payload_hash(&preimage);
        let subject = AnchorSubject::Email(address.to_string());
        let public_payload = json!({"did": did, "keyAgreementPublicKey": key_agreement});
        let (binding, seed) = host_key_binding();
        let host_ref = HostRef::from_binding(&binding);
        let claims = AnchorHostEvidenceClaims {
            anchor_type: AnchorType::EmailBinding,
            issuer_did: issuer.to_string(),
            payload_hash: payload_hash.clone(),
            subject: Some(subject.clone()),
            subject_host: Some(binding.host_id.clone()),
            service_id: Some("service:test".into()),
            delegated_by_did: None,
            public_payload: Some(public_payload.clone()),
            issuer_host: host_ref.clone(),
        };
        let signing_input = claims
            .signing_input(EMAIL_BINDING_PROFILE)
            .expect("AnchorHostEvidence input");
        let host_proof = host_execution_proof(
            &binding,
            &seed,
            ANCHOR_EMAIL_BINDING_ISSUE_PURPOSE,
            &signing_input,
        );
        let value = json!({
            "anchor_id": kid,
            "anchor_type": {"kind": "EmailBinding"},
            "submitter_id": 1,
            "delegated_by_did": null,
            "issuer_did": issuer,
            "payload_hash": payload_hash,
            "revoked": false,
            "valid_until": 0,
            "created_at": created_at,
            "subject": {"kind": "Email", "value": address},
            "public_payload": public_payload,
            "service_id": "service:test",
            "profile": EMAIL_BINDING_PROFILE,
            "issuer_host": host_ref,
            "issuer_host_proof": host_proof,
            "subject_host": binding.host_id,
        });
        serde_json::from_value(value).expect("chain anchor view")
    }

    #[test]
    fn returns_did_and_key_agreement_for_the_matching_address() {
        let alice = "alice@example.com";
        let record = anchor(alice, "anchor-email", 10);
        let binding = verified_email_binding(alice, &record).expect("verified recipient binding");
        assert_eq!(binding.anchor_id, "anchor-email");
        assert_eq!(binding.did, "did:key:z6MkTest");
        assert_eq!(binding.email, alice);
        assert_eq!(binding.key_agreement_public_key_bytes, [7u8; 32]);
    }

    #[test]
    fn rejects_wrong_address_tampered_hash_and_bad_key() {
        let alice = "alice@example.com";
        let record = anchor(alice, "anchor-email", 10);
        assert!(verified_email_binding("bob@example.com", &record).is_none());
        let mut bad_hash = record.clone();
        bad_hash.payload_hash = "blake2b:00".into();
        assert!(verified_email_binding(alice, &bad_hash).is_none());
        let mut bad_key = record.clone();
        bad_key.public_payload = Some(json!({
            "did": "did:key:z6MkTest",
            "keyAgreementPublicKey": "AAAA"
        }));
        assert!(verified_email_binding(alice, &bad_key).is_none());
    }

    #[test]
    fn rejects_hostless_email_binding_anchors() {
        let alice = "alice@example.com";
        let mut record = anchor(alice, "anchor-email", 10);
        record.issuer_host_proof = None;
        assert!(verified_email_binding(alice, &record).is_none());
    }

    #[test]
    fn lookup_path_encodes_address_and_nonce() {
        assert_eq!(
            email_binding_lookup_path("Alice@Example.com", "nonce-_AbC123"),
            "/api/v1/did/anchor/email/alice%40example.com?nonce=nonce-_AbC123"
        );
        assert_eq!(
            email_binding_lookup_path("a@example.com/../x?y#z\r\n", "n/once?x=1#y"),
            "/api/v1/did/anchor/email/a%40example.com%2F..%2Fx%3Fy%23z?nonce=n%2Fonce%3Fx%3D1%23y"
        );
    }
}
