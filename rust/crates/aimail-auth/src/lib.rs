//! The v1 HMAC request signature — transcribed from `python/aimail/aimail_base.py`, not redesigned.
//!
//! This is the one signing scheme that is **already in production**: every gateway verifies these
//! two headers today. So the only acceptable outcome for M1.5's port is byte equality with the
//! shipped Python, and the vectors in `vectors/hmac_v1.json` were produced by that Python before
//! this file existed.
//!
//! The shape, exactly as shipped:
//!
//! ```text
//! key       = sha256(raw api key)              # hex, then used as the HMAC key *as text*
//! base      = METHOD \n path_and_query \n timestamp_ms \n sha256_hex(body)
//! signature = hex(HMAC-SHA256(key, base))
//! headers   = X-Api-Timestamp: <ms>, X-Api-Signature: <hex>
//! ```
//!
//! Two traps worth naming, because both are load-bearing and neither is obvious:
//!
//! * the HMAC key is the **hex digest used as UTF-8 text**, not the 32 raw bytes of the digest —
//!   the raw key never crosses the wire, but its hex form does duty as the key;
//! * `METHOD` is upper-cased and `path` is used **verbatim**, query included, because the server
//!   re-derives the base string from `path_and_query()`. Re-encoding it here would break the
//!   gateway's comparison on the first request with a `%`-escape in it.
//!
//! Nothing in this crate knows about mail. `X-Api-Identity` is the caller's business: it is the
//! key's email for an address-scoped key and the system id for a system-level one, and that choice
//! belongs to whoever holds the binding.

#![forbid(unsafe_code)]

use hmac::{Hmac, Mac};
use sha2::{Digest, Sha256};

type HmacSha256 = Hmac<Sha256>;

/// The two headers a v1 signature consists of.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct V1Signature {
    /// `X-Api-Timestamp`, milliseconds as text (the gateway parses it as an integer).
    pub timestamp: String,
    /// `X-Api-Signature`, lowercase hex.
    pub signature: String,
}

/// Compute the v1 headers, or `None` when the api key is empty.
///
/// `None` (not an error and not an empty signature) matches the shipped behaviour: a caller with
/// no key sends no signature headers at all, and the gateway decides what that means.
#[must_use]
pub fn sign_v1(
    api_key: &str,
    method: &str,
    path: &str,
    body: &[u8],
    timestamp_ms: i64,
) -> Option<V1Signature> {
    if api_key.is_empty() {
        return None;
    }
    let key_hash = hex(&Sha256::digest(api_key.as_bytes()));
    let body_hash = hex(&Sha256::digest(body));
    let timestamp = timestamp_ms.to_string();
    let base = format!(
        "{}\n{}\n{}\n{}",
        method.to_uppercase(),
        path,
        timestamp,
        body_hash
    );

    // HMAC accepts a key of any length, so this cannot fail; the match keeps the workspace-wide
    // `expect_used` denial intact instead of carving out an exception for a "safe" expect.
    let mut mac = match HmacSha256::new_from_slice(key_hash.as_bytes()) {
        Ok(mac) => mac,
        Err(_) => return None,
    };
    mac.update(base.as_bytes());
    let signature = hex(&mac.finalize().into_bytes());

    Some(V1Signature {
        timestamp,
        signature,
    })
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

    #[test]
    fn empty_key_sends_no_headers() {
        assert_eq!(sign_v1("", "GET", "/api/v1/whoami", b"", 1), None);
    }

    #[test]
    fn method_is_uppercased_and_path_is_verbatim() {
        let a = sign_v1("k", "get", "/api/v1/x?a=1%20b", b"", 1000).expect("sign");
        let b = sign_v1("k", "GET", "/api/v1/x?a=1%20b", b"", 1000).expect("sign");
        assert_eq!(
            a, b,
            "method case must not matter; the path must be untouched"
        );
        assert_eq!(a.timestamp, "1000");
        assert_eq!(a.signature.len(), 64);
        assert!(a
            .signature
            .chars()
            .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase()));
    }

    #[test]
    fn body_and_path_both_change_the_signature() {
        let base = sign_v1("k", "POST", "/p", b"", 1).expect("a");
        assert_ne!(base, sign_v1("k", "POST", "/p", b"x", 1).expect("b"));
        assert_ne!(base, sign_v1("k", "POST", "/p?q=1", b"", 1).expect("c"));
        assert_ne!(base, sign_v1("k2", "POST", "/p", b"", 1).expect("d"));
    }

    #[test]
    fn timestamp_is_text_in_milliseconds() {
        let signed = sign_v1("k", "GET", "/p", b"", 1_765_144_656_000).expect("sign");
        assert_eq!(signed.timestamp, "1765144656000");
        // A different timestamp is a different signature (the gateway's window is in ms).
        assert_ne!(
            signed.signature,
            sign_v1("k", "GET", "/p", b"", 1).expect("other").signature
        );
    }
}
