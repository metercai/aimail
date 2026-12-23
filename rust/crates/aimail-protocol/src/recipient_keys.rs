//! Pure recipient KeyEncryption selection from a gateway key-list response (M3.3).

use crate::anchor::{key_encryption_preimage, payload_hash};
use did_sdk::anchor_claim::AnchorClaimContext;
use did_sdk::{verify_hosted_anchor_claim, AnchorRecord};
use serde_json::Value;

/// Select the newest valid KeyEncryption key, returning `(anchor_id, x25519_public)`.
#[must_use]
pub fn choose_key_with_kid(address: &str, body: &Value) -> Option<(String, Vec<u8>)> {
    let address = address.trim().to_ascii_lowercase();
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or_default();
    let mut best: Option<(u64, String, Vec<u8>)> = None;
    for anchor in body.get("keys")?.as_array()? {
        if anchor
            .get("anchor_type")
            .and_then(|value| value.get("kind"))
            .and_then(Value::as_str)
            != Some("KeyEncryption")
        {
            continue;
        }
        if anchor
            .get("revoked")
            .and_then(Value::as_bool)
            .unwrap_or(true)
        {
            continue;
        }
        let valid_until = anchor
            .get("valid_until")
            .and_then(Value::as_u64)
            .unwrap_or(0);
        if valid_until != 0 && now > valid_until {
            continue;
        }
        let subject = anchor.get("subject");
        if subject
            .and_then(|value| value.get("kind"))
            .and_then(Value::as_str)
            != Some("Email")
            || subject
                .and_then(|value| value.get("value"))
                .and_then(Value::as_str)
                .map(str::to_ascii_lowercase)
                .as_deref()
                != Some(address.as_str())
        {
            continue;
        }
        let Some(payload) = anchor.get("public_payload") else {
            continue;
        };
        let Some(did) = payload.get("did").and_then(Value::as_str) else {
            continue;
        };
        let Some(enc_pub_b64) = payload.get("enc_pub_b64").and_then(Value::as_str) else {
            continue;
        };
        let Some(issuer) = anchor.get("issuer_did").and_then(Value::as_str) else {
            continue;
        };
        let Ok(preimage) = key_encryption_preimage(did, &address, issuer, enc_pub_b64) else {
            continue;
        };
        if anchor.get("payload_hash").and_then(Value::as_str)
            != Some(payload_hash(&preimage).as_str())
        {
            continue;
        }
        let Ok(record) = serde_json::from_value::<AnchorRecord>(anchor.clone()) else {
            continue;
        };
        if verify_hosted_anchor_claim(
            &record,
            &AnchorClaimContext::KeyEncryption {
                did,
                email: &address,
                enc_pub_b64,
            },
        )
        .is_err()
        {
            continue;
        }
        let Some(bytes) = crate::mail::base64url_decode(enc_pub_b64) else {
            continue;
        };
        if bytes.len() != 32 {
            continue;
        }
        let Some(anchor_id) = anchor.get("anchor_id").and_then(Value::as_str) else {
            continue;
        };
        let created_at = anchor
            .get("created_at")
            .and_then(Value::as_u64)
            .unwrap_or(0);
        if best
            .as_ref()
            .is_none_or(|(best_at, _, _)| created_at >= *best_at)
        {
            best = Some((created_at, anchor_id.to_string(), bytes));
        }
    }
    best.map(|(_, anchor_id, bytes)| (anchor_id, bytes))
}

/// Select the newest valid KeyEncryption key, discarding the anchor id.
#[must_use]
pub fn choose_key(address: &str, body: &Value) -> Option<Vec<u8>> {
    choose_key_with_kid(address, body).map(|(_, bytes)| bytes)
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
        AnchorHostEvidenceClaims, AnchorSubject, AnchorType, ANCHOR_KEY_ENCRYPTION_ISSUE_PURPOSE,
        KEY_ENCRYPTION_PROFILE,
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

    fn anchor(address: &str, kid: &str, created_at: u64) -> Value {
        let did = "did:key:z6MkTest";
        let issuer = "did:web:gw.test";
        let enc = base64url_encode(&[7u8; 32]);
        let preimage = key_encryption_preimage(did, address, issuer, &enc).unwrap();
        let payload_hash = payload_hash(&preimage);
        let subject = AnchorSubject::Email(address.to_string());
        let public_payload = json!({"did": did, "enc_pub_b64": enc});
        let (binding, seed) = host_key_binding();
        let host_ref = HostRef::from_binding(&binding);
        let claims = AnchorHostEvidenceClaims {
            anchor_type: AnchorType::KeyEncryption,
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
            .signing_input(KEY_ENCRYPTION_PROFILE)
            .expect("AnchorHostEvidence input");
        let host_proof = host_execution_proof(
            &binding,
            &seed,
            ANCHOR_KEY_ENCRYPTION_ISSUE_PURPOSE,
            &signing_input,
        );
        json!({
            "anchor_id": kid,
            "anchor_type": {"kind": "KeyEncryption"},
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
            "profile": KEY_ENCRYPTION_PROFILE,
            "issuer_host": host_ref,
            "issuer_host_proof": host_proof,
            "subject_host": binding.host_id,
        })
    }

    #[test]
    fn selects_the_newest_valid_key_for_the_address() {
        let alice = "alice@example.com";
        let older = anchor(alice, "anchor-old", 10);
        let newer = anchor(alice, "anchor-new", 20);
        let body = json!({"keys": [older, newer]});
        let (kid, bytes) = choose_key_with_kid(alice, &body).unwrap();
        assert_eq!(kid, "anchor-new");
        assert_eq!(bytes, vec![7u8; 32]);
    }

    #[test]
    fn skips_revoked_expired_wrong_address_and_bad_hash() {
        let alice = "alice@example.com";
        let mut revoked = anchor(alice, "anchor-revoked", 1);
        revoked["revoked"] = json!(true);
        let mut expired = anchor(alice, "anchor-expired", 2);
        expired["valid_until"] = json!(1);
        let other = anchor("bob@example.com", "anchor-other", 3);
        let mut bad_hash = anchor(alice, "anchor-bad", 4);
        bad_hash["payload_hash"] = json!("blake2b:00");
        let body = json!({"keys": [revoked, expired, other, bad_hash]});
        assert!(choose_key_with_kid(alice, &body).is_none());
        assert!(choose_key(alice, &body).is_none());
    }

    #[test]
    fn skips_hostless_key_encryption_anchors() {
        let alice = "alice@example.com";
        let mut hostless = anchor(alice, "anchor-hostless", 1);
        hostless
            .as_object_mut()
            .unwrap()
            .remove("issuer_host_proof");
        let body = json!({"keys": [hostless]});
        assert!(choose_key(alice, &body).is_none());
    }
}
