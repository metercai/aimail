//! Mail-layer bytes — the single implementation the gateway and the SDK both use.
//!
//! M1.4 scope (groundwork only, no behaviour switched on):
//!
//! * **F13** — the `Content-v1` version bit. `enc=` absent must be byte-identical to the
//!   pre-sealed format (N2), `enc=none` is the explicit spelling of the same thing, and
//!   `enc=sealed-v1` is *refused* by an implementation that does not know it: an old client must
//!   say `sealed_unsupported`, never show ciphertext as a body (N28).
//! * the recipient hash `rh` (spec §3.2) — `sha256` over `To ∪ Cc`, case-insensitive, so the
//!   same recipient set always produces the same value regardless of how the envelope spelled it.
//!
//! Not here yet, deliberately: the seven-line signing object and the parameterized header. Those
//! arrive with M2 together with their vectors, and the vectors are what will judge them; writing
//! them now without the vector set would be a second, untested opinion.

#![forbid(unsafe_code)]

pub mod anchor;
pub mod httpsig;
pub mod mail;
pub mod recipient_keys;
pub mod sealed;
pub mod url;

use sha2::{Digest, Sha256};

use aimail_contract::CONTENT_V1_FIRST_LINE;
use aimail_types::Reason;

/// What the `enc=` parameter of the first line says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContentEncoding {
    /// No `enc=` at all: the pre-sealed format, byte-identical to what older implementations send.
    Absent,
    /// `enc=none`: the same bytes as `Absent`, spelled explicitly.
    None,
    /// `enc=sealed-v1`: this body is an envelope. An implementation that does not implement
    /// sealed content must refuse it rather than display it.
    SealedV1,
}

/// The parsed first line of a `Content-v1` projection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ContentV1Header {
    /// What the encoding parameter said.
    pub encoding: ContentEncoding,
}

/// Why a first line could not be accepted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ContentV1Error {
    /// The projection does not start with `Content-v1`.
    NotContentV1,
    /// An `enc=` value this implementation does not know.
    UnknownEncoding(String),
    /// A sealed body met an implementation without `sealed-v1` support.
    SealedUnsupported,
}

impl ContentV1Error {
    /// The reason this refusal maps to (spec §5.2 / §6.7).
    #[must_use]
    pub fn reason(&self) -> Reason {
        match self {
            Self::SealedUnsupported => Reason::SealedUnsupported,
            // A projection we cannot even parse is "not verifiable", never "verified" (N11).
            Self::NotContentV1 | Self::UnknownEncoding(_) => Reason::NotVerifiable,
        }
    }
}

/// Parse the first line of a `Content-v1` projection (F13).
///
/// Grammar: `Content-v1` optionally followed by whitespace and `enc=<value>`. Nothing else is
/// accepted on the first line — a projection with trailing junk is not the projection this
/// implementation signed.
pub fn parse_content_v1(first_line: &str) -> Result<ContentV1Header, ContentV1Error> {
    let line = first_line.strip_suffix('\n').unwrap_or(first_line);
    let rest = line
        .strip_prefix(CONTENT_V1_FIRST_LINE)
        .ok_or(ContentV1Error::NotContentV1)?;
    if rest.trim().is_empty() {
        return Ok(ContentV1Header {
            encoding: ContentEncoding::Absent,
        });
    }
    let param = rest
        .trim()
        .strip_prefix("enc=")
        .ok_or_else(|| ContentV1Error::UnknownEncoding(rest.trim().to_string()))?;
    match param {
        "none" => Ok(ContentV1Header {
            encoding: ContentEncoding::None,
        }),
        "sealed-v1" => Err(ContentV1Error::SealedUnsupported),
        other => Err(ContentV1Error::UnknownEncoding(other.to_string())),
    }
}

/// The first line this implementation writes for a given form.
///
/// `Absent` and `None` both render as the bare header: N2 requires that a client which never
/// heard of sealing produces the exact bytes it produced before.
#[must_use]
pub fn render_content_v1_first_line(encoding: ContentEncoding) -> String {
    match encoding {
        ContentEncoding::Absent | ContentEncoding::None => CONTENT_V1_FIRST_LINE.to_string(),
        ContentEncoding::SealedV1 => format!("{CONTENT_V1_FIRST_LINE} enc=sealed-v1"),
    }
}

/// The recipient hash `rh` (spec §3.2): `sha256:` over the lowercased, sorted union of To and Cc.
///
/// Sorting and lowercasing are part of the contract, not a convenience: the two sides must agree
/// on the value for the same recipient set no matter which order the envelope listed them in.
#[must_use]
pub fn recipient_hash<'a>(
    to: impl IntoIterator<Item = &'a str>,
    cc: impl IntoIterator<Item = &'a str>,
) -> String {
    let mut recipients: Vec<String> = to
        .into_iter()
        .chain(cc)
        .map(|addr| addr.trim().to_lowercase())
        .filter(|addr| !addr.is_empty())
        .collect();
    recipients.sort_unstable();
    recipients.dedup();
    let joined = recipients.join("\n");
    format!("sha256:{}", hex(&Sha256::digest(joined.as_bytes())))
}

fn hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        use std::fmt::Write as _;
        let _ = write!(out, "{byte:02x}");
    }
    out
}

#[cfg(test)]
mod tests {
    #![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

    use super::*;

    #[test]
    fn f13_absent_and_none_render_identically() {
        // N2: a client that never heard of sealing must produce the old bytes exactly.
        assert_eq!(
            render_content_v1_first_line(ContentEncoding::Absent),
            "Content-v1"
        );
        assert_eq!(
            render_content_v1_first_line(ContentEncoding::None),
            "Content-v1"
        );
        assert_ne!(
            render_content_v1_first_line(ContentEncoding::SealedV1),
            "Content-v1"
        );
    }

    #[test]
    fn f13_parse_accepts_both_spellings_and_tolerates_the_newline() {
        for line in [
            "Content-v1",
            "Content-v1\n",
            "Content-v1 enc=none",
            "Content-v1 enc=none\n",
        ] {
            let header = parse_content_v1(line).expect("must parse");
            assert!(
                header.encoding == ContentEncoding::Absent
                    || header.encoding == ContentEncoding::None,
                "{line}"
            );
        }
    }

    #[test]
    fn f13_sealed_is_refused_with_its_own_reason() {
        let err = parse_content_v1("Content-v1 enc=sealed-v1").expect_err("must refuse");
        assert_eq!(err, ContentV1Error::SealedUnsupported);
        assert_eq!(
            err.reason(),
            Reason::SealedUnsupported,
            "N28: never treat it as a body"
        );
        // The explicit spelling must survive a round trip through the writer.
        let written = render_content_v1_first_line(ContentEncoding::SealedV1);
        assert!(parse_content_v1(&written).is_err());
    }

    #[test]
    fn f13_unknown_enc_is_not_verifiable_and_not_verified() {
        let err = parse_content_v1("Content-v1 enc=sealed-v9").expect_err("must refuse");
        assert!(matches!(err, ContentV1Error::UnknownEncoding(_)));
        assert_eq!(
            err.reason(),
            Reason::NotVerifiable,
            "N11: never equal to verified"
        );
        assert!(parse_content_v1("NotContent").is_err());
    }

    #[test]
    fn recipient_hash_ignores_order_duplicates_and_case() {
        let a = recipient_hash(["Alice@Test.local", "bob@test.local"], ["carol@test.local"]);
        let b = recipient_hash(
            ["carol@test.local", "BOB@test.local"],
            ["alice@test.local", "bob@test.local"],
        );
        assert_eq!(
            a, b,
            "the recipient set, not its spelling, decides the hash"
        );
        assert!(a.starts_with("sha256:") && a.len() == "sha256:".len() + 64);
    }

    #[test]
    fn recipient_hash_separates_to_from_a_merge_of_both() {
        let both = recipient_hash(["a@test.local"], ["b@test.local"]);
        let only_to = recipient_hash(["a@test.local"], std::iter::empty());
        assert_ne!(
            both, only_to,
            "a recipient in Cc is not the same as no recipient"
        );
        assert_eq!(
            recipient_hash(std::iter::empty(), std::iter::empty()),
            recipient_hash([""], [""])
        );
    }
}
