//! Recipient `KeyEncryption` resolution through the gateway's chain-sdk interface (M3.3).
//!
//! The gateway only lists chain-owner anchors; the SDK rebuilds the `KeyEncryption-v1` preimage and
//! checks `payload_hash` before returning the X25519 public key. A missing, revoked, expired,
//! malformed or hash-mismatched payload is `kem_no_key`, never a placeholder key.

use aimail_host::{HostError, RecipientKeyResolver};
use aimail_protocol::url::encode_path_segment;
use aimail_types::PublicKey;
use serde_json::Value;

use crate::blocking;
use crate::http::HttpConfig;

/// Recipient-key resolver backed by `GET /api/v1/did/keys/:address?purpose=key-encryption`.
#[derive(Debug, Clone)]
pub struct GatewayRecipientKeyResolver {
    base_url: String,
    timeout_ms: u64,
}

impl GatewayRecipientKeyResolver {
    /// Build a resolver for one gateway.
    #[must_use]
    pub fn new(base_url: impl Into<String>, timeout_ms: u64) -> Self {
        Self {
            base_url: base_url.into(),
            timeout_ms,
        }
    }
}

impl RecipientKeyResolver for GatewayRecipientKeyResolver {
    fn encryption_key(&self, address: &str) -> Result<PublicKey, HostError> {
        let address = address.trim().to_ascii_lowercase();
        let path = keys_lookup_path(&address);
        let reply = blocking::request(
            HttpConfig::new(self.base_url.clone()).with_timeout_ms(self.timeout_ms),
            "GET",
            &path,
            None,
            &[],
        );
        if reply.status != 200 {
            return Err(HostError::unsupported(format!(
                "kem_no_key: KeyEncryption lookup failed for {address} (status {})",
                reply.status
            )));
        }
        let body = Value::Object(reply.fields.clone());
        choose_key(&address, &body)
            .map(|bytes| PublicKey {
                algorithm: "x25519".to_string(),
                bytes,
            })
            .ok_or_else(|| {
                HostError::unsupported(format!(
                    "kem_no_key: no verified KeyEncryption key for {address}"
                ))
            })
    }
}

/// The recipient-key lookup URL with the address as one encoded path segment.
fn keys_lookup_path(address: &str) -> String {
    format!(
        "/api/v1/did/keys/{}?purpose=key-encryption",
        encode_path_segment(address)
    )
}

/// Select the newest valid KeyEncryption key (anchor id, x25519 public).
#[must_use]
pub fn choose_key_with_kid(address: &str, body: &Value) -> Option<(String, Vec<u8>)> {
    aimail_protocol::recipient_keys::choose_key_with_kid(address, body)
}

/// Select the newest valid KeyEncryption key, discarding the anchor id.
#[must_use]
pub fn choose_key(address: &str, body: &Value) -> Option<Vec<u8>> {
    aimail_protocol::recipient_keys::choose_key(address, body)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]
    use super::*;
    use aimail_protocol::anchor::{key_encryption_preimage, payload_hash};

    fn anchor(address: &str, did: &str, enc: &str, payload_hash: &str) -> Value {
        let mut anchor = serde_json::json!({
            "anchor_id": "a1",
            "anchor_type": {"kind": "KeyEncryption"},
            "submitter_id": 1,
            "delegated_by_did": null,
            "issuer_did": "did:web:gw.test",
            "payload_hash": payload_hash,
            "revoked": false,
            "created_at": 10,
            "valid_until": 0,
            "subject": {"kind": "Email", "value": address},
            "public_payload": {"did": did, "enc_pub_b64": enc},
            "service_id": "service:test",
        });
        aimail_testkit::attach_anchor_host_evidence(&mut anchor, did_sdk::KEY_ENCRYPTION_PROFILE)
            .expect("attach KeyEncryption host evidence");
        anchor
    }

    #[test]
    fn chooses_a_hash_verified_key_and_rejects_tampering() {
        let address = "alice@example.com";
        let did = "did:key:z6MkOwner";
        let enc = aimail_protocol::mail::base64url_encode(&[0x42u8; 32]);
        let preimage = key_encryption_preimage(did, address, "did:web:gw.test", &enc).unwrap();
        let hash = payload_hash(&preimage);
        let valid = anchor(address, did, &enc, &hash);
        assert_eq!(
            choose_key(address, &serde_json::json!({"keys": [valid.clone()]}))
                .unwrap()
                .len(),
            32
        );
        let tampered = anchor(address, did, &enc, "blake2b:bad");
        assert!(choose_key(address, &serde_json::json!({"keys": [tampered]})).is_none());
        let mut revoked = valid;
        revoked["revoked"] = Value::Bool(true);
        assert!(choose_key(address, &serde_json::json!({"keys": [revoked]})).is_none());
    }

    #[test]
    fn key_lookup_paths_encode_normal_and_hostile_addresses() {
        assert_eq!(
            keys_lookup_path("alice@example.com"),
            "/api/v1/did/keys/alice%40example.com?purpose=key-encryption"
        );
        assert_eq!(
            keys_lookup_path("alice@example.com/../bob?purpose=evil#frag"),
            "/api/v1/did/keys/alice%40example.com%2F..%2Fbob%3Fpurpose%3Devil%23frag?purpose=key-encryption"
        );
        assert_eq!(
            keys_lookup_path("alice%40example.com"),
            "/api/v1/did/keys/alice%2540example.com?purpose=key-encryption"
        );
        assert_eq!(
            keys_lookup_path("alice@example.com\r\nX-Test: y"),
            "/api/v1/did/keys/alice%40example.com%0D%0AX-Test%3A%20y?purpose=key-encryption"
        );
    }
}
