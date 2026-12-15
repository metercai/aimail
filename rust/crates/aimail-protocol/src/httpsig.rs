//! `AIMail-HttpSig-v1` request signatures (M3.5).
//!
//! Canonical input (every line terminated by `\n`):
//!
//! ```text
//! AIMail-HttpSig-v1
//! {METHOD}
//! {PATH_AND_QUERY}
//! {TIMESTAMP_MS}
//! {NONCE}              # 16 random bytes, base64url without padding
//! sha256:{BODY_SHA256_HEX}
//! {DID}
//! {ADDRESS}            # lower-case address this request represents
//! ```

#![forbid(unsafe_code)]

use sha2::{Digest, Sha256};

/// Header carrying the signing DID.
pub const HEADER_DID: &str = "X-Aimail-Did";
/// Header carrying the address this request represents.
pub const HEADER_ADDRESS: &str = "X-Aimail-Address";
/// Header carrying Unix milliseconds.
pub const HEADER_TIMESTAMP: &str = "X-Aimail-Timestamp";
/// Header carrying the per-request nonce.
pub const HEADER_NONCE: &str = "X-Aimail-Nonce";
/// Header carrying the base64url(no padding) Ed25519 signature.
pub const HEADER_SIGNATURE: &str = "X-Aimail-Signature";

/// One request's signed components.
#[derive(Debug, Clone, Copy)]
pub struct HttpSigParts<'a> {
    /// HTTP method, uppercase.
    pub method: &'a str,
    /// Raw request target including query.
    pub path_and_query: &'a str,
    /// Unix milliseconds.
    pub timestamp_ms: u64,
    /// Fresh 16-byte nonce, base64url no padding.
    pub nonce: &'a str,
    /// Exact request body bytes.
    pub body: &'a [u8],
    /// `did:key` for the request's api-access identity.
    pub did: &'a str,
    /// Lower-case address the request represents.
    pub address: &'a str,
}

/// Build the canonical signing input.
#[must_use]
pub fn signing_input(parts: &HttpSigParts<'_>) -> Vec<u8> {
    let body_hash = hex::encode(Sha256::digest(parts.body));
    format!(
        "AIMail-HttpSig-v1\n{}\n{}\n{}\n{}\nsha256:{}\n{}\n{}\n",
        parts.method.to_ascii_uppercase(),
        parts.path_and_query,
        parts.timestamp_ms,
        parts.nonce,
        body_hash,
        parts.did,
        parts.address.trim().to_ascii_lowercase(),
    )
    .into_bytes()
}

/// Make a fresh 16-byte nonce, base64url without padding.
#[must_use]
pub fn fresh_nonce() -> Option<String> {
    let mut nonce = [0u8; 16];
    getrandom::fill(&mut nonce).ok()?;
    Some(crate::mail::base64url_encode(&nonce))
}

/// Sign a request with an Ed25519 seed, returning base64url(no padding) over the canonical input.
#[must_use]
pub fn sign_with_seed(seed: &[u8; 32], parts: &HttpSigParts<'_>) -> String {
    let input = signing_input(parts);
    crate::mail::base64url_encode(&did_sdk::crypto::ed25519::sign_with_seed(seed, &input))
}

/// Verify a request signature against the signing DID.
#[must_use]
pub fn verify_signature(parts: &HttpSigParts<'_>, signature_b64url: &str) -> bool {
    let Ok(public) = did_sdk::crypto::decode_did_key_pubkey(parts.did) else {
        return false;
    };
    let Some(signature) = crate::mail::base64url_decode(signature_b64url) else {
        return false;
    };
    did_sdk::crypto::ed25519::verify(&public, &signing_input(parts), &signature)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]
    use super::*;

    fn parts<'a>(method: &'a str, path: &'a str, nonce: &'a str, did: &'a str) -> HttpSigParts<'a> {
        HttpSigParts {
            method,
            path_and_query: path,
            timestamp_ms: 1_700_000_000_000,
            nonce,
            body: b"{\"ok\":true}",
            did,
            address: "Alice@Example.com",
        }
    }

    #[test]
    fn canonical_input_has_all_lines_and_lowercase_address() {
        let input = signing_input(&parts("post", "/api/v1/x?y=1", "bm9uY2U", "did:key:z6Mk"));
        let text = String::from_utf8(input).unwrap();
        let expected = format!(
            "AIMail-HttpSig-v1\nPOST\n/api/v1/x?y=1\n1700000000000\nbm9uY2U\nsha256:{}\ndid:key:z6Mk\nalice@example.com\n",
            hex::encode(Sha256::digest(b"{\"ok\":true}"))
        );
        assert_eq!(text, expected);
    }

    #[test]
    fn sign_and_verify_round_trip_and_reject_tamper() {
        let seed = [9u8; 32];
        let public = did_sdk::crypto::ed25519::public_key_from_seed(&seed);
        let did = did_sdk::crypto::encode_did_key(&public);
        let request = parts("POST", "/api/v1/x", "bm9uY2U", &did);
        let signature = sign_with_seed(&seed, &request);
        assert!(verify_signature(&request, &signature));

        let mut tampered = request;
        tampered.body = b"{\"ok\":false}";
        assert!(!verify_signature(&tampered, &signature));

        let mut other = request;
        other.address = "bob@example.com";
        assert!(!verify_signature(&other, &signature));
    }

    #[test]
    fn fresh_nonce_is_16_bytes_base64url() {
        let nonce = fresh_nonce().unwrap();
        assert_eq!(crate::mail::base64url_decode(&nonce).unwrap().len(), 16);
    }
}
