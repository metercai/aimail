//! Percent-encoding for identifiers placed in gateway URLs.
//!
//! A signature's `vc` anchor id and an envelope's sender address are attacker-controlled strings.
//! They are path segments, and nonces are query values. Interpolating them raw lets `/`, `?`, `#`,
//! `%` or CR/LF change which endpoint or query the client requests. Encode every segment/value
//! with this module instead.
//!
//! The allowlist is RFC 3986's unreserved set. That keeps ordinary identifiers (`anchor-1`,
//! hex/base64url nonces) and the SDK's existing `bob%40test.local` spelling while making every
//! structural character, percent sign, control byte and non-ASCII byte explicit.

#![forbid(unsafe_code)]

const HEX: &[u8; 16] = b"0123456789ABCDEF";

fn encode_unreserved(value: &str) -> String {
    let mut encoded = String::with_capacity(value.len());
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
            encoded.push(char::from(byte));
        } else {
            encoded.push('%');
            encoded.push(char::from(HEX[usize::from(byte >> 4)]));
            encoded.push(char::from(HEX[usize::from(byte & 0x0f)]));
        }
    }
    encoded
}

/// Percent-encode one URL path segment.
#[must_use]
pub fn encode_path_segment(value: &str) -> String {
    encode_unreserved(value)
}

/// Percent-encode one URL query parameter value.
#[must_use]
pub fn encode_query_value(value: &str) -> String {
    encode_unreserved(value)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

    use super::*;

    #[test]
    fn ordinary_identifiers_keep_their_existing_spelling() {
        assert_eq!(encode_path_segment("anchor-1"), "anchor-1");
        assert_eq!(encode_path_segment("bob@test.local"), "bob%40test.local");
        assert_eq!(encode_path_segment("a.b_c~d"), "a.b_c~d");
        assert_eq!(encode_query_value("dGVzdC1ub25jZQ"), "dGVzdC1ub25jZQ");
        assert_eq!(
            encode_query_value("0123456789abcdefABCDEF"),
            "0123456789abcdefABCDEF"
        );
    }

    #[test]
    fn structural_characters_and_controls_are_encoded() {
        assert_eq!(
            encode_path_segment("anchor/../keys/x?purpose=evil#frag"),
            "anchor%2F..%2Fkeys%2Fx%3Fpurpose%3Devil%23frag"
        );
        assert_eq!(encode_path_segment("anchor:test"), "anchor%3Atest");
        assert_eq!(encode_path_segment("a%40b"), "a%2540b");
        assert_eq!(encode_path_segment("a\r\nb\tc d"), "a%0D%0Ab%09c%20d");
        assert_eq!(
            encode_query_value("nonce&purpose=evil#frag\r\n"),
            "nonce%26purpose%3Devil%23frag%0D%0A"
        );
    }

    #[test]
    fn non_ascii_is_encoded_as_utf8_bytes() {
        assert_eq!(encode_path_segment("ü@test.local"), "%C3%BC%40test.local");
        assert_eq!(encode_query_value("é"), "%C3%A9");
    }
}
