//! The mail-layer bytes of M2: `Content-v1`, the seven-line signing object, and the
//! parameterized `DID-Signature` header (spec §3.1–§3.4).
//!
//! Everything here is a pure function over caller-supplied bytes. Signing is *not* here: the key
//! holder signs [`signing_preimage`], and verification lives above this crate. That split is what
//! keeps the byte rules testable without a key and keeps `aimail-host`'s `Keystore` port the only
//! place a private key is touched (rule A1).
//!
//! The parser is deliberately strict where the spec is strict (unfold, 998 octets, duplicate
//! parameters) and deliberately tolerant where forward compatibility demands it (unknown
//! parameters survive in [`DidSignature::extra`], spec N5).

#![forbid(unsafe_code)]

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use sha2::{Digest, Sha256};

use aimail_contract::{CONTENT_V1_FIRST_LINE, DID_SIGNATURE_HEADER};

/// First line of the seven-line signing object (spec §3.3).
pub const SIGNING_OBJECT_FIRST_LINE: &str = "DID-Signature-v1";
/// First line of the activation bind proof (gateway M2.5).
pub const BIND_PROOF_FIRST_LINE: &str = "AimailBind-v1";
/// The separator the client writes before the approved agent signature (N3).
pub const TAIL_SEPARATOR: &str = "\n\n-- \n";
/// Upper bound of the signed body the gateway may carry (`body_signed`, spec §3.6).
pub const MAX_BODY_SIGNED: usize = 1024 * 1024;
/// Upper bound of an unfolded `DID-Signature` header (spec §3.4 / N5).
pub const MAX_HEADER_OCTETS: usize = 998;

/// One attachment, already hashed from bytes the caller holds (A2: never from the gateway).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AttachmentDigest {
    /// File name as sent (hashed into the projection).
    pub name: String,
    /// `sha256:` of the UTF-8 name.
    pub name_hash: String,
    /// `sha256:` of the raw bytes.
    pub file_hash: String,
}

impl AttachmentDigest {
    /// Hash one attachment's name and bytes.
    #[must_use]
    pub fn from_bytes(name: &str, bytes: &[u8]) -> Self {
        Self {
            name: name.to_string(),
            name_hash: sha256_prefixed(name.as_bytes()),
            file_hash: sha256_prefixed(bytes),
        }
    }
}

/// Everything the `Content-v1` projection commits to (spec §3.1).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContentProjection<'a> {
    /// Subject exactly as it will be sent (unfolded, no CR/LF).
    pub subject: &'a str,
    /// Body **including** the agent tail (N3); hashing normalizes it.
    pub body: &'a str,
    /// Attachments in submission order.
    pub attachments: &'a [AttachmentDigest],
}

/// Why a mail-layer byte rule could not be satisfied.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MailError {
    /// A field that must occupy exactly one line carried a CR or LF.
    FieldNotALine(&'static str),
    /// A file name carried a separator the projection uses (`\n`, `\r`, `\t`).
    AttachmentNameNotALine,
    /// A `From` value was not a single bare addr-spec.
    BadFrom,
    /// A header value carried a quote that the parameter grammar cannot escape.
    BadQuote(&'static str),
    /// A signature is not base64url.
    BadSignature,
}

impl fmt::Display for MailError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::FieldNotALine(field) => write!(f, "{field} must be a single line"),
            Self::AttachmentNameNotALine => {
                write!(
                    f,
                    "attachment name must not contain a line or column separator"
                )
            }
            Self::BadFrom => write!(f, "From must be one bare addr-spec"),
            Self::BadQuote(field) => write!(f, "{field} must not contain a quote"),
            Self::BadSignature => write!(f, "signature is not base64url"),
        }
    }
}

impl std::error::Error for MailError {}

/// Why a `DID-Signature` header could not be parsed (spec §3.4 / N5).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HeaderError {
    /// No header text at all.
    Empty,
    /// A bare CR/LF that is not a folded continuation.
    Newline,
    /// More than [`MAX_HEADER_OCTETS`] after unfolding.
    TooLong,
    /// The same parameter appeared twice.
    Duplicate(String),
    /// A required parameter is absent.
    Missing(&'static str),
    /// A parameter has no `=`.
    Malformed(String),
    /// Unbalanced quotes.
    Quote,
    /// A version this implementation does not speak (`did_unsupported`).
    UnsupportedVersion(u8),
    /// `t` is not a non-negative integer.
    BadTimestamp,
    /// `s` is not base64url.
    BadSignature,
    /// The header carried a value that cannot be rendered back.
    BadValue(&'static str),
}

impl HeaderError {
    /// The reason a header-level failure maps to (spec §5.2).
    #[must_use]
    pub fn reason(&self) -> aimail_types::Reason {
        match self {
            Self::UnsupportedVersion(_) => aimail_types::Reason::DidUnsupported,
            _ => aimail_types::Reason::SignatureInvalid,
        }
    }
}

impl fmt::Display for HeaderError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Empty => write!(f, "empty header"),
            Self::Newline => write!(f, "header carries a bare CR/LF"),
            Self::TooLong => write!(
                f,
                "header exceeds {MAX_HEADER_OCTETS} octets after unfolding"
            ),
            Self::Duplicate(key) => write!(f, "duplicate parameter {key}"),
            Self::Missing(key) => write!(f, "missing parameter {key}"),
            Self::Malformed(part) => write!(f, "malformed parameter {part:?}"),
            Self::Quote => write!(f, "unbalanced quote"),
            Self::UnsupportedVersion(v) => write!(f, "unsupported DID-Signature version v={v}"),
            Self::BadTimestamp => write!(f, "t is not a non-negative integer"),
            Self::BadSignature => write!(f, "s is not base64url"),
            Self::BadValue(field) => write!(f, "{field} cannot be rendered into a header"),
        }
    }
}

impl std::error::Error for HeaderError {}

/// The seven-line signing object (spec §3.3). Every line, including the last, ends in `\n`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SigningObject<'a> {
    /// The signer's `did:key`.
    pub did: &'a str,
    /// Canonical bare sender addr-spec (lowercase, no display name).
    pub from: &'a str,
    /// Unix seconds.
    pub t: i64,
    /// `chain:<anchor_id>`.
    pub vc: &'a str,
    /// `sha256:<64hex>` of the `Content-v1` body hash.
    pub bh: &'a str,
    /// `sha256:<64hex>` of `To ∪ Cc`.
    pub rh: &'a str,
}

/// The parsed `DID-Signature` header (spec §3.4).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DidSignature {
    /// `v=1` today; any other value is refused by the parser.
    pub v: u8,
    /// `did:key:…`.
    pub did: String,
    /// Unix seconds.
    pub t: i64,
    /// base64url of the 64-byte signature.
    pub s: String,
    /// `chain:<anchor_id>`.
    pub vc: String,
    /// `sha256:<64hex>` echo.
    pub bh: String,
    /// `sha256:<64hex>` echo (empty when the header omitted it).
    pub rh: String,
    /// Unknown parameters, kept for forward compatibility (N5).
    pub extra: BTreeMap<String, String>,
}

impl DidSignature {
    /// Decode `s`; the caller verifies it against [`signing_preimage`].
    pub fn signature_bytes(&self) -> Result<Vec<u8>, HeaderError> {
        base64url_decode(&self.s).ok_or(HeaderError::BadSignature)
    }

    /// Whether the header carries the required recipient echo (spec §3.4).
    #[must_use]
    pub fn has_rcpt_echo(&self) -> bool {
        !self.rh.is_empty()
    }
}

/// Normalize a body the way §3.1 defines before hashing.
///
/// `\r\n`/`\r` → `\n`, every line's trailing whitespace stripped, trailing empty lines dropped,
/// and exactly one trailing `\n` when any line remains. An empty body normalizes to the empty
/// string (there is no line to terminate).
#[must_use]
pub fn normalize_body(body: &str) -> String {
    let unified = body.replace("\r\n", "\n").replace('\r', "\n");
    let mut lines: Vec<&str> = unified.split('\n').map(str::trim_end).collect();
    while lines.last().is_some_and(|line| line.is_empty()) {
        lines.pop();
    }
    if lines.is_empty() {
        String::new()
    } else {
        let mut out = lines.join("\n");
        out.push('\n');
        out
    }
}

/// `sha256:<64hex>` of the normalized body.
#[must_use]
pub fn body_hash(body: &str) -> String {
    sha256_prefixed(normalize_body(body).as_bytes())
}

/// Render the `Content-v1` projection (spec §3.1). Every line, including the last, ends in `\n`.
pub fn content_v1_bytes(projection: &ContentProjection<'_>) -> Result<Vec<u8>, MailError> {
    if projection.subject.contains(['\n', '\r']) {
        return Err(MailError::FieldNotALine("subject"));
    }
    for attachment in projection.attachments {
        if attachment.name.contains('\n')
            || attachment.name.contains('\r')
            || attachment.name.contains('\t')
        {
            return Err(MailError::AttachmentNameNotALine);
        }
    }
    let mut out = String::new();
    out.push_str(CONTENT_V1_FIRST_LINE);
    out.push('\n');
    out.push_str(projection.subject);
    out.push('\n');
    out.push_str(&body_hash(projection.body));
    out.push('\n');
    out.push_str(&projection.attachments.len().to_string());
    out.push('\n');
    for (index, attachment) in projection.attachments.iter().enumerate() {
        out.push_str(&(index + 1).to_string());
        out.push('\t');
        out.push_str(&attachment.name_hash);
        out.push('\t');
        out.push_str(&attachment.file_hash);
        out.push('\n');
    }
    Ok(out.into_bytes())
}

/// `sha256:<64hex>` of the whole `Content-v1` projection (R24: "assemble `Content-v1`, compare `bh`").
///
/// This is the value the header's `bh` echoes and the seven-line object signs. It covers the
/// subject, the body hash and every attachment row, which is why replacing an attachment byte is a
/// `body_hash_mismatch` and not a silent pass.
pub fn content_v1_hash(projection: &ContentProjection<'_>) -> Result<String, MailError> {
    Ok(sha256_prefixed(&content_v1_bytes(projection)?))
}

/// The activation bind proof: `AimailBind-v1\n{code}\n{email}\n{ts}\n{did}\n`.
///
/// Pins the one-time code, the address, a fresh timestamp and the DID: a proof cannot be moved to
/// another address or replayed outside the window.
pub fn bind_proof_preimage(
    code: &str,
    email: &str,
    ts: i64,
    did: &str,
) -> Result<Vec<u8>, MailError> {
    for (field, value) in [("code", code), ("email", email), ("did", did)] {
        if value.contains('\n') || value.contains('\r') {
            return Err(MailError::FieldNotALine(field));
        }
    }
    Ok(format!(
        "{BIND_PROOF_FIRST_LINE}\n{code}\n{}\n{ts}\n{did}\n",
        email.trim().to_lowercase()
    )
    .into_bytes())
}

/// The bytes covered by the signature (spec §3.3): seven lines, each including the last, with `\n`.
pub fn signing_preimage(object: &SigningObject<'_>) -> Result<Vec<u8>, MailError> {
    for (field, value) in [
        ("did", object.did),
        ("from", object.from),
        ("vc", object.vc),
        ("bh", object.bh),
        ("rh", object.rh),
    ] {
        if value.contains('\n') || value.contains('\r') {
            return Err(MailError::FieldNotALine(field));
        }
    }
    let mut out = String::new();
    for line in [
        SIGNING_OBJECT_FIRST_LINE,
        object.did,
        object.from,
        &object.t.to_string(),
        object.vc,
        object.bh,
        object.rh,
    ] {
        out.push_str(line);
        out.push('\n');
    }
    Ok(out.into_bytes())
}

/// Append the approved agent signature the way the gateway used to (N3).
///
/// An empty signature means "no tail": the body is returned unchanged. This is the *only* place
/// the separator is written, so the two SDKs cannot disagree about it.
#[must_use]
pub fn append_tail(body: &str, signature: &str) -> String {
    if signature.is_empty() {
        body.to_string()
    } else {
        format!("{body}{TAIL_SEPARATOR}{signature}")
    }
}

/// Canonicalize a sender into the lowercase bare addr-spec the signing object uses.
pub fn canonical_from(raw: &str) -> Result<String, MailError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(MailError::BadFrom);
    }
    let candidate = match (trimmed.rfind('<'), trimmed.rfind('>')) {
        (Some(open), Some(close)) if open < close => &trimmed[open + 1..close],
        _ => trimmed,
    };
    let lowered = candidate.trim().trim_matches('"').to_lowercase();
    if lowered.is_empty()
        || lowered.matches('@').count() != 1
        || lowered.starts_with('@')
        || lowered.ends_with('@')
        || lowered.chars().any(char::is_whitespace)
        || lowered.contains(['<', '>', '(', ')', ',', ';', ':'])
    {
        return Err(MailError::BadFrom);
    }
    Ok(lowered)
}

/// The anchor id inside `vc`: `chain:<id>` or `chain:<id>@<issuer-base-url>`.
#[must_use]
pub fn anchor_id_from_vc(vc: &str) -> Option<&str> {
    let rest = vc.strip_prefix("chain:")?;
    Some(rest.split_once('@').map_or(rest, |(id, _)| id))
}

/// The issuer gateway base URL inside `vc`, when the sender supplied one.
#[must_use]
pub fn issuer_from_vc(vc: &str) -> Option<&str> {
    vc.strip_prefix("chain:")?
        .split_once('@')
        .map(|(_, issuer)| issuer)
        .filter(|issuer| !issuer.is_empty())
}

/// Parse one `DID-Signature` header (spec §3.4 / N5).
pub fn parse_header(raw: &str) -> Result<DidSignature, HeaderError> {
    let unfolded = unfold(raw)?;
    if unfolded.is_empty() {
        return Err(HeaderError::Empty);
    }
    if unfolded.len() > MAX_HEADER_OCTETS {
        return Err(HeaderError::TooLong);
    }
    let parameters = unfolded
        .strip_prefix_ascii_case_insensitive(&format!("{DID_SIGNATURE_HEADER}:"))
        .unwrap_or(&unfolded)
        .trim();
    let parts = split_parameters(parameters)?;
    let mut seen = BTreeSet::new();
    let mut values: BTreeMap<String, String> = BTreeMap::new();
    for part in parts {
        let part = part.trim();
        if part.is_empty() {
            continue;
        }
        let (key, value) = part
            .split_once('=')
            .ok_or_else(|| HeaderError::Malformed(part.to_string()))?;
        let key = key.trim().to_ascii_lowercase();
        if key.is_empty() {
            return Err(HeaderError::Malformed(part.to_string()));
        }
        if !seen.insert(key.clone()) {
            return Err(HeaderError::Duplicate(key));
        }
        let value = unquote(value.trim())?;
        values.insert(key, value);
    }
    let required = ["v", "did", "t", "s", "bh"];
    for key in required {
        if !values.contains_key(key) {
            return Err(HeaderError::Missing(key));
        }
    }
    let v: u8 = values["v"]
        .parse()
        .map_err(|_| HeaderError::Malformed("v".to_string()))?;
    if v != 1 {
        return Err(HeaderError::UnsupportedVersion(v));
    }
    let t: i64 = values["t"]
        .parse()
        .ok()
        .filter(|value| *value >= 0)
        .ok_or(HeaderError::BadTimestamp)?;
    let s = values["s"].trim_end_matches('=').to_string();
    if s.is_empty() || base64url_decode(&s).is_none() {
        return Err(HeaderError::BadSignature);
    }
    if values["did"].trim().is_empty() {
        return Err(HeaderError::BadValue("did"));
    }
    if values["bh"].trim().is_empty() {
        return Err(HeaderError::BadValue("bh"));
    }
    let mut extra = BTreeMap::new();
    for key in ["vc", "rh"] {
        if !values.contains_key(key) {
            values.insert(key.to_string(), String::new());
        }
    }
    for (key, value) in &values {
        match key.as_str() {
            "v" | "did" | "t" | "s" | "bh" | "vc" | "rh" => {}
            other => {
                extra.insert(other.to_string(), value.clone());
            }
        }
    }
    Ok(DidSignature {
        v,
        did: values["did"].clone(),
        t,
        s,
        vc: values["vc"].clone(),
        bh: values["bh"].clone(),
        rh: values["rh"].clone(),
        extra,
    })
}

/// Render a header in the parameter order the contract pins (`v`, `did`, `t`, `s`, `vc`, `bh`,
/// `rh`, then unknown parameters alphabetically).
pub fn render_header(signature: &DidSignature) -> Result<String, MailError> {
    for (field, value) in [
        ("did", signature.did.as_str()),
        ("vc", signature.vc.as_str()),
        ("bh", signature.bh.as_str()),
        ("rh", signature.rh.as_str()),
    ] {
        if value.contains('\n') || value.contains('\r') || value.contains('"') {
            return Err(MailError::BadQuote(field));
        }
    }
    if base64url_decode(signature.s.trim_end_matches('=')).is_none() {
        return Err(MailError::BadSignature);
    }
    let mut out = format!(
        "{DID_SIGNATURE_HEADER}: v={}; did=\"{}\"; t={}; s={}",
        signature.v, signature.did, signature.t, signature.s
    );
    if !signature.vc.is_empty() {
        out.push_str(&format!("; vc=\"{}\"", signature.vc));
    }
    out.push_str(&format!("; bh=\"{}\"", signature.bh));
    if !signature.rh.is_empty() {
        out.push_str(&format!("; rh=\"{}\"", signature.rh));
    }
    for (key, value) in &signature.extra {
        if !key
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_')
        {
            return Err(MailError::BadQuote("extra"));
        }
        if value.contains('\n') || value.contains('\r') || value.contains('"') {
            return Err(MailError::BadQuote("extra"));
        }
        out.push_str(&format!("; {key}=\"{value}\""));
    }
    Ok(out)
}

fn sha256_prefixed(bytes: &[u8]) -> String {
    format!("sha256:{}", hex(&Sha256::digest(bytes)))
}

fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        let _ = write!(out, "{byte:02x}");
    }
    out
}

/// Remove folded newlines (RFC 5322): a CRLF/LF followed by SP/HTAB is a fold. A bare newline is
/// an injection and is refused (N5).
fn unfold(raw: &str) -> Result<String, HeaderError> {
    let chars: Vec<char> = raw.chars().collect();
    let mut out = String::with_capacity(raw.len());
    let mut index = 0;
    while index < chars.len() {
        let ch = chars[index];
        if ch == '\r' || ch == '\n' {
            let mut next = index + 1;
            if ch == '\r' && chars.get(next) == Some(&'\n') {
                next += 1;
            }
            let mut continuation = next;
            while matches!(chars.get(continuation), Some(' ') | Some('\t')) {
                continuation += 1;
            }
            if continuation == next {
                return Err(HeaderError::Newline);
            }
            index = continuation;
            continue;
        }
        out.push(ch);
        index += 1;
    }
    Ok(out)
}

trait StripPrefixAscii {
    fn strip_prefix_ascii_case_insensitive<'a>(&'a self, prefix: &str) -> Option<&'a str>;
}

impl StripPrefixAscii for str {
    fn strip_prefix_ascii_case_insensitive<'a>(&'a self, prefix: &str) -> Option<&'a str> {
        let head = self.get(..prefix.len())?;
        if head.eq_ignore_ascii_case(prefix) {
            self.get(prefix.len()..)
        } else {
            None
        }
    }
}

/// Split parameters on `;`, ignoring separators inside quotes.
fn split_parameters(text: &str) -> Result<Vec<String>, HeaderError> {
    let mut parts = Vec::new();
    let mut current = String::new();
    let mut quoted = false;
    for ch in text.chars() {
        match ch {
            '"' => {
                quoted = !quoted;
                current.push(ch);
            }
            ';' if !quoted => {
                parts.push(std::mem::take(&mut current));
            }
            _ => current.push(ch),
        }
    }
    if quoted {
        return Err(HeaderError::Quote);
    }
    parts.push(current);
    Ok(parts)
}

fn unquote(value: &str) -> Result<String, HeaderError> {
    if let Some(inner) = value.strip_prefix('"') {
        let inner = inner.strip_suffix('"').ok_or(HeaderError::Quote)?;
        if inner.contains('"') {
            return Err(HeaderError::Quote);
        }
        Ok(inner.to_string())
    } else if value.contains('"') {
        Err(HeaderError::Quote)
    } else {
        Ok(value.to_string())
    }
}

/// base64url without padding, per spec §3.4.
#[must_use]
pub fn base64url_encode(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b0 = u32::from(chunk[0]);
        let b1 = chunk.get(1).map_or(0, |byte| u32::from(*byte));
        let b2 = chunk.get(2).map_or(0, |byte| u32::from(*byte));
        let triple = (b0 << 16) | (b1 << 8) | b2;
        out.push(ALPHABET[(triple >> 18) as usize & 0x3f] as char);
        out.push(ALPHABET[(triple >> 12) as usize & 0x3f] as char);
        if chunk.len() > 1 {
            out.push(ALPHABET[(triple >> 6) as usize & 0x3f] as char);
        }
        if chunk.len() > 2 {
            out.push(ALPHABET[triple as usize & 0x3f] as char);
        }
    }
    out
}

/// Decode base64url, tolerating absent or present padding. `None` means "not base64url".
#[must_use]
pub fn base64url_decode(text: &str) -> Option<Vec<u8>> {
    let trimmed = text.trim_end_matches('=');
    let mut bits: u32 = 0;
    let mut count = 0;
    let mut out = Vec::with_capacity(trimmed.len() * 3 / 4);
    for ch in trimmed.bytes() {
        let value = match ch {
            b'A'..=b'Z' => ch - b'A',
            b'a'..=b'z' => ch - b'a' + 26,
            b'0'..=b'9' => ch - b'0' + 52,
            b'-' => 62,
            b'_' => 63,
            _ => return None,
        };
        bits = (bits << 6) | u32::from(value);
        count += 1;
        if count == 4 {
            out.push((bits >> 16) as u8);
            out.push((bits >> 8) as u8);
            out.push(bits as u8);
            bits = 0;
            count = 0;
        }
    }
    match count {
        0 => {}
        1 => return None,
        2 => out.push((bits >> 4) as u8),
        3 => {
            out.push((bits >> 10) as u8);
            out.push((bits >> 2) as u8);
        }
        _ => unreachable!(),
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

    use super::*;

    fn example_object() -> SigningObject<'static> {
        SigningObject {
            did: "did:key:z6MkExample",
            from: "alice@test.local",
            t: 1_765_144_656,
            vc: "chain:abc",
            bh: "sha256:1111111111111111111111111111111111111111111111111111111111111111",
            rh: "sha256:2222222222222222222222222222222222222222222222222222222222222222",
        }
    }

    #[test]
    fn body_normalization_matches_the_spec() {
        assert_eq!(normalize_body("a\r\nb\r\n\r\n"), "a\nb\n");
        assert_eq!(normalize_body("a  \n b\t\n\n"), "a\n b\n");
        assert_eq!(normalize_body(""), "");
        assert_eq!(normalize_body("\n\n"), "");
        assert_eq!(normalize_body("x"), "x\n");
    }

    #[test]
    fn projection_has_one_trailing_newline_per_line() {
        let bytes = content_v1_bytes(&ContentProjection {
            subject: "s",
            body: "b",
            attachments: &[],
        })
        .unwrap();
        let text = String::from_utf8(bytes).unwrap();
        assert!(text.starts_with("Content-v1\ns\nsha256:"));
        assert!(text.ends_with("\n0\n"));
        assert_eq!(text.lines().count(), 4);
    }

    #[test]
    fn seven_lines_all_end_in_newline() {
        let bytes = signing_preimage(&example_object()).unwrap();
        assert_eq!(bytes.last(), Some(&b'\n'));
        assert_eq!(bytes.iter().filter(|byte| **byte == b'\n').count(), 7);
    }

    #[test]
    fn header_round_trips_through_parse_and_render() {
        let signature = DidSignature {
            v: 1,
            did: "did:key:z6MkExample".to_string(),
            t: 1_765_144_656,
            s: base64url_encode(&[7u8; 64]),
            vc: "chain:abc".to_string(),
            bh: "sha256:11".to_string(),
            rh: "sha256:22".to_string(),
            extra: BTreeMap::new(),
        };
        let rendered = render_header(&signature).unwrap();
        let parsed = parse_header(&rendered).unwrap();
        assert_eq!(rendered, render_header(&parsed).unwrap());
        assert_eq!(parsed.signature_bytes().unwrap(), vec![7u8; 64]);
    }

    #[test]
    fn folds_are_removed_and_bare_newlines_refused() {
        let folded = "DID-Signature: v=1;\r\n did=\"did:key:x\";\r\n t=1; s=c2ln; bh=\"sha256:11\"";
        assert!(parse_header(folded).is_ok());
        assert_eq!(
            parse_header("DID-Signature: v=1;\ndid=\"x\"").unwrap_err(),
            HeaderError::Newline
        );
    }

    #[test]
    fn duplicate_parameters_are_refused_and_unknown_ones_survive() {
        let duplicate = "DID-Signature: v=1; v=1; did=\"x\"; t=1; s=c2ln; bh=\"b\"";
        assert_eq!(
            parse_header(duplicate).unwrap_err(),
            HeaderError::Duplicate("v".to_string())
        );
        let unknown = "DID-Signature: v=1; did=\"x\"; t=1; s=c2ln; bh=\"b\"; zz=\"1\"";
        let parsed = parse_header(unknown).unwrap();
        assert_eq!(parsed.extra.get("zz").map(String::as_str), Some("1"));
    }

    #[test]
    fn unsupported_version_maps_to_did_unsupported() {
        let error = parse_header("DID-Signature: v=2; did=\"x\"; t=1; s=c2ln; bh=\"b\"")
            .expect_err("v=2 must be refused");
        assert_eq!(error.reason(), aimail_types::Reason::DidUnsupported);
    }

    #[test]
    fn from_canonicalization_is_lowercase_bare_addr_spec() {
        assert_eq!(
            canonical_from(" Alice <Alice@Test.Local> ").unwrap(),
            "alice@test.local"
        );
        assert!(canonical_from("not an address").is_err());
        assert!(canonical_from("a@b@c").is_err());
    }

    #[test]
    fn bind_proof_is_four_lines_with_a_trailing_newline() {
        let bytes = bind_proof_preimage("code", " Alice@Test.Local ", 7, "did:key:x").unwrap();
        assert_eq!(
            String::from_utf8(bytes).unwrap(),
            "AimailBind-v1\ncode\nalice@test.local\n7\ndid:key:x\n"
        );
        assert!(bind_proof_preimage("a\nb", "x", 1, "d").is_err());
    }

    #[test]
    fn tail_is_only_added_when_a_signature_exists() {
        assert_eq!(append_tail("body", ""), "body");
        assert_eq!(append_tail("body", "-- A"), "body\n\n-- \n-- A");
    }

    #[test]
    fn vc_carries_an_optional_issuer_without_changing_the_anchor_id() {
        assert_eq!(anchor_id_from_vc("chain:abc"), Some("abc"));
        assert_eq!(anchor_id_from_vc("chain:abc@https://gw.test"), Some("abc"));
        assert_eq!(issuer_from_vc("chain:abc"), None);
        assert_eq!(
            issuer_from_vc("chain:abc@https://gw.test"),
            Some("https://gw.test")
        );
        assert_eq!(anchor_id_from_vc("nope"), None);
    }
}
