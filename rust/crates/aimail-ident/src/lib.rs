//! Pure derivations — the same inputs must always produce the same string.
//!
//! Every value here ends up in a session key, an on-disk path or a header the gateway compares
//! against, so "deterministic" is not a preference: a drifting derivation moves a user's mail
//! into a new session after an upgrade.
//!
//! The algorithms were **transcribed from the shipped Python** (`python/aimail/v2/*.py`), byte for
//! byte, including the separators — the NUL in [`anchor_id`] exists because without it `"ab"+"c"`
//! and `"a"+"bc"` would collide. The Python and TypeScript sides are thin adapters over these
//! functions now, so they cannot drift; the vectors remain the historical record that the port
//! agreed with the implementation it replaced.

#![forbid(unsafe_code)]

use sha2::{Digest, Sha256};

/// The seed that scopes agent system ids. Changing it re-identifies every agent.
pub const ASID_SEED: &str = "aimail-agent-system-v1";

/// Prefix of a host session key derived from a thread root.
pub const CHAT_ID_PREFIX: &str = "aimail:";

fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        let _ = write!(out, "{byte:02x}");
    }
    out
}

fn sha256_hex(bytes: &[u8]) -> String {
    hex(&Sha256::digest(bytes))
}

/// Lowercase, trim, and require exactly one `@` with both sides non-empty.
///
/// Returns `None` for anything that is not an address: a caller that gets `Some` can use the
/// value as a path segment or a key without a second sanity check.
#[must_use]
pub fn clean_addr(address: &str) -> Option<String> {
    let value = address.trim().to_lowercase();
    let (local, domain) = value.split_once('@')?;
    if local.is_empty() || domain.is_empty() || domain.contains('@') {
        return None;
    }
    Some(value)
}

/// The anchor identifier the gateway stores and re-checks (empty when either side is empty).
///
/// `sha256(lower(email) + NUL + anchor)`. The NUL is load-bearing: address and anchor are
/// concatenated, so a separator is the only thing stopping `("ab", "c")` from colliding with
/// `("a", "bc")`.
#[must_use]
pub fn anchor_id(email: &str, anchor: &str) -> String {
    let addr = email.trim().to_lowercase();
    let anch = anchor.trim();
    if addr.is_empty() || anch.is_empty() {
        return String::new();
    }
    let mut buf = Vec::with_capacity(addr.len() + 1 + anch.len());
    buf.extend_from_slice(addr.as_bytes());
    buf.push(0);
    buf.extend_from_slice(anch.as_bytes());
    sha256_hex(&buf)
}

/// `X-Aimail-Anchor` for a set of bindings: `email;hash` pairs, comma separated, first wins.
#[must_use]
pub fn anchor_header<'a>(bindings: impl IntoIterator<Item = (&'a str, &'a str)>) -> String {
    let mut parts: Vec<String> = Vec::new();
    let mut seen: Vec<String> = Vec::new();
    for (email, anchor) in bindings {
        let addr = email.trim().to_lowercase();
        if addr.is_empty() || seen.contains(&addr) {
            continue;
        }
        let id = anchor_id(&addr, anchor);
        if id.is_empty() {
            continue;
        }
        seen.push(addr.clone());
        parts.push(format!("{addr};{id}"));
    }
    parts.join(",")
}

/// Why an agent system id could not be derived.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AsidError {
    /// No agent home.
    EmptyHome,
    /// No hardware fingerprint.
    EmptyFingerprint,
}

impl std::fmt::Display for AsidError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::EmptyHome => f.write_str("agent system id: empty agent home"),
            Self::EmptyFingerprint => f.write_str("agent system id: empty hardware fingerprint"),
        }
    }
}

impl std::error::Error for AsidError {}

/// `asid_` + first 32 hex of `sha256(seed NUL realpath(home) NUL fingerprint)`.
///
/// An empty home or fingerprint is an **error**, never a degraded id: two hosts deriving the same
/// id would aggregate each other's mail, which is the failure this identity exists to prevent.
pub fn derive_agent_system_id(
    agent_home: &str,
    hardware_fingerprint: &str,
) -> Result<String, AsidError> {
    let home_in = agent_home.trim();
    if home_in.is_empty() {
        return Err(AsidError::EmptyHome);
    }
    let fingerprint = hardware_fingerprint.trim();
    if fingerprint.is_empty() {
        return Err(AsidError::EmptyFingerprint);
    }
    let home = realpath(home_in);
    let mut digest = Sha256::new();
    digest.update(ASID_SEED.as_bytes());
    digest.update([0u8]);
    digest.update(home.as_bytes());
    digest.update([0u8]);
    digest.update(fingerprint.as_bytes());
    let full = hex(&digest.finalize());
    Ok(format!("asid_{}", &full[..32]))
}

/// `realpath` that does not require the path to exist (Python's `os.path.realpath` semantics).
///
/// Canonicalising a missing directory would error, but a host may derive its id before creating
/// its home — the shipped Python tolerates that, so this must too.
fn realpath(path: &str) -> String {
    if let Ok(resolved) = std::fs::canonicalize(path) {
        return resolved.to_string_lossy().into_owned();
    }
    let mut out = std::path::PathBuf::new();
    for component in path.split('/') {
        match component {
            "" | "." => {}
            ".." => {
                out.pop();
            }
            part => out.push(part),
        }
    }
    let joined = out.to_string_lossy().into_owned();
    if path.starts_with('/') {
        format!("/{joined}")
    } else if joined.is_empty() {
        ".".to_string()
    } else {
        joined
    }
}

/// The stable thread identity of one delivery.
///
/// Order: first `references` entry, then `in_reply_to`, then `message_id`; surrounding `<>` and
/// whitespace are stripped. An empty result means "no thread information" ⇒ a new thread.
#[must_use]
pub fn thread_root(payload: &serde_json::Value, headers: &serde_json::Value) -> String {
    let pick = |payload_key: &str, header_keys: &[&str]| -> String {
        if let Some(value) = payload.get(payload_key) {
            let text = first_ref(value);
            if !text.is_empty() {
                return text;
            }
        }
        for key in header_keys {
            if let Some(text) = header_value(headers, key) {
                if !text.is_empty() {
                    return text;
                }
            }
        }
        String::new()
    };

    let first = pick("references", &["references"]);
    let in_reply_to = pick("in_reply_to", &["in-reply-to", "in_reply_to"]);
    let message_id = pick("message_id", &["message-id", "message_id"]);
    let root = if !first.is_empty() {
        first
    } else if !in_reply_to.is_empty() {
        in_reply_to
    } else {
        message_id
    };
    root.trim().trim_matches(['<', '>']).trim().to_string()
}

fn first_ref(value: &serde_json::Value) -> String {
    match value {
        serde_json::Value::Array(items) => items.first().map(first_ref).unwrap_or_default(),
        // The string form is a *list* in a header: `"<a@x> <b@x>"` means two references, and the
        // thread root is the first one. Returning the whole string (the bug this replaces) put every
        // reply in a new thread whenever a gateway sent the header form — which reads downstream as
        // "the model forgot the conversation".
        serde_json::Value::String(text) => text
            .split_whitespace()
            .next()
            .unwrap_or("")
            .trim()
            .trim_matches(['<', '>'])
            .trim()
            .to_string(),
        serde_json::Value::Null => String::new(),
        other => other.to_string().trim_matches('"').trim().to_string(),
    }
}

fn header_value(headers: &serde_json::Value, key: &str) -> Option<String> {
    let map = headers.as_object()?;
    map.iter()
        .find(|(name, _)| name.eq_ignore_ascii_case(key))
        .map(|(_, value)| first_ref(value))
}

/// The host session key for a thread root: `aimail:` + 12 hex, scoped by anchor when given.
///
/// Deterministic across restarts and processes (no counter, no random suffix) and short enough
/// for any host's session key. An empty anchor produces the legacy id, so threads created before
/// anchors existed keep their session after an upgrade.
#[must_use]
pub fn chat_id_for(root: &str, anchor: &str) -> String {
    let value = root.trim();
    let anch = anchor.trim();
    let seed = if anch.is_empty() {
        value.to_string()
    } else {
        format!("{value}|{anch}")
    };
    if seed.is_empty() {
        return format!("{CHAT_ID_PREFIX}{}", "0".repeat(12));
    }
    let digest = sha256_hex(seed.as_bytes());
    format!("{CHAT_ID_PREFIX}{}", &digest[..12])
}

#[cfg(test)]
mod tests {
    #![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

    use super::*;
    use serde_json::json;

    #[test]
    fn clean_addr_normalises_and_refuses_junk() {
        assert_eq!(
            clean_addr("  Alice@Test.Local ").as_deref(),
            Some("alice@test.local")
        );
        for bad in ["", "no-at-sign", "@test.local", "alice@", "a@b@c"] {
            assert_eq!(clean_addr(bad), None, "{bad}");
        }
    }

    #[test]
    fn anchor_id_separator_prevents_collisions() {
        assert_eq!(anchor_id("", "x"), "");
        assert_eq!(anchor_id("a@test.local", ""), "");
        // The NUL is what stops ("ab","c") colliding with ("a","bc").
        assert_ne!(anchor_id("ab", "c"), anchor_id("a", "bc"));
        assert_eq!(
            anchor_id(" A@Test.Local ", " /work "),
            anchor_id("a@test.local", "/work")
        );
        assert_eq!(anchor_id("a@test.local", "/work").len(), 64);
    }

    #[test]
    fn anchor_header_is_deduped_and_ordered() {
        let header = anchor_header([
            ("Alice@Test.local", "/w1"),
            ("alice@test.local", "/w2"),
            ("bob@test.local", ""),
            ("carol@test.local", "/w3"),
        ]);
        let parts: Vec<&str> = header.split(',').collect();
        assert_eq!(
            parts.len(),
            2,
            "duplicate email and empty anchor drop out: {header}"
        );
        assert!(parts[0].starts_with("alice@test.local;"));
        assert!(parts[1].starts_with("carol@test.local;"));
    }

    #[test]
    fn asid_is_stable_shaped_and_refuses_empty_inputs() {
        let id = derive_agent_system_id("/tmp/agent-home", "fp-1").expect("derive");
        assert!(id.starts_with("asid_"));
        assert_eq!(id.len(), "asid_".len() + 32);
        assert_eq!(
            id,
            derive_agent_system_id("/tmp/agent-home", "fp-1").expect("again")
        );
        assert_ne!(
            id,
            derive_agent_system_id("/tmp/agent-home", "fp-2").expect("other fp")
        );
        assert_ne!(
            id,
            derive_agent_system_id("/tmp/other-home", "fp-1").expect("other home")
        );
        assert_eq!(
            derive_agent_system_id("  ", "fp"),
            Err(AsidError::EmptyHome)
        );
        assert_eq!(
            derive_agent_system_id("/tmp", " "),
            Err(AsidError::EmptyFingerprint)
        );
    }

    #[test]
    fn thread_root_follows_the_documented_order_and_strips_brackets() {
        assert_eq!(
            thread_root(&json!({"references": ["<r1>", "r2"]}), &json!({})),
            "r1"
        );
        assert_eq!(
            thread_root(&json!({"in_reply_to": "<r2>"}), &json!({})),
            "r2"
        );
        assert_eq!(thread_root(&json!({"message_id": "m1"}), &json!({})), "m1");
        // Payload wins over headers; headers are matched case-insensitively.
        assert_eq!(
            thread_root(&json!({}), &json!({"In-Reply-To": "<h1>"})),
            "h1"
        );
        assert_eq!(
            thread_root(&json!({}), &json!({})),
            "",
            "no thread info ⇒ new thread"
        );
        assert_eq!(
            thread_root(&json!({"references": []}), &json!({"message-id": "m2"})),
            "m2",
            "an empty references list must not shadow a message id"
        );
    }

    #[test]
    fn chat_id_is_deterministic_short_and_anchor_scoped() {
        let a = chat_id_for("root-1", "");
        assert!(a.starts_with(CHAT_ID_PREFIX));
        assert_eq!(a.len(), CHAT_ID_PREFIX.len() + 12);
        assert_eq!(a, chat_id_for(" root-1 ", ""));
        assert_ne!(
            a,
            chat_id_for("root-1", "/work"),
            "the anchor is part of the identity"
        );
        assert_eq!(
            chat_id_for("", ""),
            format!("{CHAT_ID_PREFIX}{}", "0".repeat(12))
        );
    }
}
