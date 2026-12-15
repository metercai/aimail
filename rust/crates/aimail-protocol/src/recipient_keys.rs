//! Pure recipient KeyEncryption selection from a gateway key-list response (M3.3).

use crate::anchor::{key_encryption_preimage, payload_hash};
use serde_json::Value;

/// Select the newest valid KeyEncryption key, returning `(anchor_id, x25519_public)`.
#[must_use]
pub fn choose_key_with_kid(address: &str, body: &Value) -> Option<(String, Vec<u8>)> {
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
                != Some(address)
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
        let Ok(preimage) = key_encryption_preimage(did, address, issuer, enc_pub_b64) else {
            continue;
        };
        if anchor.get("payload_hash").and_then(Value::as_str)
            != Some(payload_hash(&preimage).as_str())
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
    use serde_json::json;

    fn anchor(address: &str, kid: &str, created_at: u64) -> Value {
        let did = "did:key:z6MkTest";
        let issuer = "did:web:gw.test";
        let enc = base64url_encode(&[7u8; 32]);
        let preimage = key_encryption_preimage(did, address, issuer, &enc).unwrap();
        json!({
            "anchor_id": kid,
            "anchor_type": {"kind": "KeyEncryption"},
            "issuer_did": issuer,
            "payload_hash": payload_hash(&preimage),
            "revoked": false,
            "valid_until": 0,
            "created_at": created_at,
            "subject": {"kind": "Email", "value": address},
            "public_payload": {"did": did, "enc_pub_b64": enc},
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
}
