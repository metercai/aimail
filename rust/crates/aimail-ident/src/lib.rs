//! Pure derivations — the same inputs must always produce the same string.
//!
//! Every value here ends up in a session key, an on-disk path or a header the gateway compares
//! against, so "deterministic" is not a preference: a drifting derivation moves a user's mail
//! into a new session after an upgrade.
//!
//! The algorithms were **transcribed from the shipped Python** (`pysdk/aimail/com/*.py`), byte for
//! byte, including the separators — the NUL in [`workspace_binding`] exists because without it
//! `"ab"+"c"` and `"a"+"bc"` would collide. The Python and TypeScript sides are thin adapters over
//! these functions now, so they cannot drift; the vectors remain the record of the shared wire
//! contract.

#![forbid(unsafe_code)]

use sha2::{Digest, Sha256};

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

/// A path segment that can never traverse: `.`, `..`, any `..` substring, and both separators.
fn has_traversal(value: &str) -> bool {
    value == "."
        || value == ".."
        || value.contains("..")
        || value.contains('/')
        || value.contains('\\')
}

/// Whether `value` is safe as one directory component under `systems/` (H-05).
///
/// The rule is the one the TypeScript SDK carried before H-05 became kernel-owned: 1–128 characters,
/// an ASCII alphanumeric first character, then `[A-Za-z0-9._-]`, no trimming, no leading dot, and no
/// `.`/`..`/path-separator anywhere. `BindingFile::valid_system_id` delegates here; the adapters call
/// the same predicate through the FFI so the three frontends cannot drift apart.
#[must_use]
pub fn is_valid_system_id(value: &str) -> bool {
    if value.is_empty() || value.len() > 128 || has_traversal(value) {
        return false;
    }
    let mut chars = value.bytes();
    match chars.next() {
        Some(first) if first.is_ascii_alphanumeric() => {}
        _ => return false,
    }
    chars.all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, b'.' | b'_' | b'-'))
}

/// Whether `value` is a client reference (`agent_system_id` / `X-Aimail-Client-Id`).
///
/// Optional `did:key:` prefix, alphanumeric first character, then `[A-Za-z0-9._-]`, total length at
/// most 263. This is deliberately *not* the canonical generated-client form
/// (`normalize_client_id`, which requires a bare `z6Mk…` multibase): host selectors such as
/// `asid_test_0001` are legitimate references. Traversal, separators and whitespace are refused.
#[must_use]
pub fn is_valid_client_ref(value: &str) -> bool {
    if value.is_empty() || value.len() > 263 || has_traversal(value) {
        return false;
    }
    let body = value.strip_prefix("did:key:").unwrap_or(value);
    // The bare body is one alphanumeric plus at most 255 more characters (the TS regex bound). The
    // total-length check above is what bounds a prefixed value (at most 255 after `did:key:`).
    if body.len() > 256 {
        return false;
    }
    let mut chars = body.bytes();
    match chars.next() {
        Some(first) if first.is_ascii_alphanumeric() => {}
        _ => return false,
    }
    chars.all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, b'.' | b'_' | b'-'))
}

/// One character of an RFC 5321 dot-atom local part (the TS `EMAIL_LOCAL_RE` character set).
fn is_email_atom_char(ch: u8) -> bool {
    ch.is_ascii_alphanumeric()
        || matches!(
            ch,
            b'!' | b'#'
                | b'$'
                | b'%'
                | b'&'
                | b'\''
                | b'*'
                | b'+'
                | b'/'
                | b'='
                | b'?'
                | b'^'
                | b'_'
                | b'`'
                | b'{'
                | b'|'
                | b'}'
                | b'~'
                | b'-'
        )
}

/// One DNS label: `[A-Za-z0-9]([A-Za-z0-9-]{0,61}[A-Za-z0-9])?` (1–63 characters).
fn is_email_label(label: &str) -> bool {
    let bytes = label.as_bytes();
    if bytes.is_empty() || bytes.len() > 63 {
        return false;
    }
    if !bytes[0].is_ascii_alphanumeric() || !bytes[bytes.len() - 1].is_ascii_alphanumeric() {
        return false;
    }
    bytes
        .iter()
        .all(|ch| ch.is_ascii_alphanumeric() || *ch == b'-')
}

/// Whether `value` is an address this SDK accepts (H-05).
///
/// Exactly the TypeScript `isValidEmail` rule: non-empty, at most 254 bytes, no whitespace, no
/// traversal, exactly one `@`, dot-atom local part at most 64 bytes, dot-separated DNS labels
/// (`[A-Za-z0-9]([A-Za-z0-9-]{0,61}[A-Za-z0-9])?`) at most 253 bytes. Values are **not trimmed**:
/// an address with surrounding whitespace is refused rather than silently normalised.
#[must_use]
pub fn is_valid_email(value: &str) -> bool {
    if value.is_empty() || value.len() > 254 {
        return false;
    }
    if value.chars().any(char::is_whitespace) || has_traversal(value) {
        return false;
    }
    let mut parts = value.split('@');
    let (Some(local), Some(domain), None) = (parts.next(), parts.next(), parts.next()) else {
        return false;
    };
    if local.is_empty() || domain.is_empty() {
        return false;
    }
    if local.len() > 64 || domain.len() > 253 {
        return false;
    }
    if !local
        .split('.')
        .all(|atom| !atom.is_empty() && atom.bytes().all(is_email_atom_char))
    {
        return false;
    }
    domain.split('.').all(is_email_label)
}

/// The address directory name: every character outside `[A-Za-z0-9_.-]` becomes `_`, and an empty,
/// `.` or `..` result falls back to `unnamed`.
///
/// ASCII-only on purpose: mail addresses are 7-bit (RFC 5321), so `\w` degrades to
/// `[A-Za-z0-9_]`, and a non-ASCII byte would otherwise become a filesystem path element.
#[must_use]
pub fn address_dir_name(address: &str) -> String {
    let cleaned: String = address
        .chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() || matches!(ch, '_' | '.' | '-') {
                ch
            } else {
                '_'
            }
        })
        .collect();
    if cleaned.is_empty() || cleaned == "." || cleaned == ".." {
        "unnamed".to_string()
    } else {
        cleaned
    }
}

/// Domain separator for the AddressWorkspaceBinding-v1 digest.
pub const WORKSPACE_BINDING_DOMAIN: &str = "AddressWorkspaceBinding-v1";

/// Whether `value` is a stable HostID (`host_` + 64 lowercase hex).
#[must_use]
pub fn is_valid_host_id(value: &str) -> bool {
    value.len() == 69
        && value.starts_with("host_")
        && value.as_bytes()[5..]
            .iter()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
}

/// Whether `value` is an `AddressWorkspaceBinding-v1` digest (64 lowercase hex).
#[must_use]
pub fn is_valid_workspace_binding(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
}

/// Canonicalize a workspace path for the AddressWorkspaceBinding-v1 digest.
///
/// The path must exist. The Gateway never sees this value; only the digest does.
pub fn canonical_workspace_path(path: &str) -> Result<String, String> {
    let value = path.trim();
    if value.is_empty() {
        return Err("workspace path is empty".into());
    }
    let canonical = std::fs::canonicalize(value)
        .map_err(|error| format!("workspace path {value:?} cannot be resolved: {error}"))?;
    canonical
        .to_str()
        .map(str::to_owned)
        .ok_or_else(|| format!("workspace path {value:?} is not valid UTF-8"))
}

/// `AddressWorkspaceBinding-v1` digest over the lowercased address, stable HostID and
/// canonical workspace path. Returns the empty string when any input is empty.
///
/// The NUL separators are load-bearing: each field is concatenated into one domain-separated
/// preimage. HostDID is deliberately absent — rotating the HostDID must not change the digest.
#[must_use]
pub fn workspace_binding(email: &str, host_id: &str, canonical_workspace_path: &str) -> String {
    let address = email.trim().to_lowercase();
    let host = host_id.trim();
    if address.is_empty() || host.is_empty() || canonical_workspace_path.is_empty() {
        return String::new();
    }
    let mut buf = Vec::with_capacity(
        WORKSPACE_BINDING_DOMAIN.len()
            + address.len()
            + host.len()
            + canonical_workspace_path.len()
            + 3,
    );
    buf.extend_from_slice(WORKSPACE_BINDING_DOMAIN.as_bytes());
    buf.push(0);
    buf.extend_from_slice(address.as_bytes());
    buf.push(0);
    buf.extend_from_slice(host.as_bytes());
    buf.push(0);
    buf.extend_from_slice(canonical_workspace_path.as_bytes());
    sha256_hex(&buf)
}

/// `X-Aimail-Anchor` for a set of bindings: `email;workspace_binding` pairs, comma separated,
/// first wins. The header name is retained as an opaque digest carrier; the value is the
/// AddressWorkspaceBinding-v1 digest, never the old address+workspace hash.
#[must_use]
pub fn workspace_binding_header<'a>(
    bindings: impl IntoIterator<Item = (&'a str, &'a str)>,
) -> String {
    let mut parts: Vec<String> = Vec::new();
    let mut seen: Vec<String> = Vec::new();
    for (email, binding) in bindings {
        let addr = email.trim().to_lowercase();
        let digest = binding.trim().to_lowercase();
        if addr.is_empty() || seen.contains(&addr) {
            continue;
        }
        if digest.len() != 64 || !digest.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            continue;
        }
        seen.push(addr.clone());
        parts.push(format!("{addr};{digest}"));
    }
    parts.join(",")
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
    fn system_id_rule_is_the_canonical_one() {
        assert!(is_valid_system_id("system-1"));
        assert!(is_valid_system_id("shared_addr_2"));
        assert!(is_valid_system_id("A"));
        assert!(is_valid_system_id("a-b_c.d"));
        assert!(is_valid_system_id(&"a".repeat(128)));
        for bad in [
            "", ".", "..", "...", ".hidden", "a..b", "a/b", "/abs", "a\\b", "a b", " a", "a ",
            "a\nb", "ü", "a@b",
        ] {
            assert!(!is_valid_system_id(bad), "{bad:?}");
        }
        assert!(!is_valid_system_id(&"a".repeat(129)));
    }

    #[test]
    fn client_ref_rule_is_the_ts_rule_and_stays_permissive_for_host_ids() {
        for good in [
            "asid_test_0001",
            "z6MkTestClient",
            "did:key:z6MkTestClient",
            "a",
            "a-b_c.d",
        ] {
            assert!(is_valid_client_ref(good), "{good:?}");
        }
        // Bare body: 1 + up to 255; with the prefix the 263 total bound is tighter (255 after prefix).
        assert!(is_valid_client_ref(&"a".repeat(256)));
        assert!(is_valid_client_ref(&format!("did:key:{}", "a".repeat(255))));
        for bad in [
            "",
            ".",
            "..",
            ".hidden",
            "a..b",
            "a/b",
            "/abs",
            "a\\b",
            "a b",
            " a",
            "a ",
            "did:key:",
            "did:key:.hidden",
            "ü",
        ] {
            assert!(!is_valid_client_ref(bad), "{bad:?}");
        }
        assert!(!is_valid_client_ref(&"a".repeat(257)));
        assert!(!is_valid_client_ref(&"a".repeat(263)));
        assert!(!is_valid_client_ref(&format!(
            "did:key:{}",
            "a".repeat(256)
        )));
    }

    #[test]
    fn email_rule_is_the_ts_rule_without_trimming() {
        for good in [
            "agent@example.com",
            "name.system_name@shared",
            "a@b",
            "a+b@c-d.e",
            "Alice@Test.Local",
            "a!#$%&'*+-=?^_`{|}~@example.com",
        ] {
            assert!(is_valid_email(good), "{good:?}");
        }
        for bad in [
            "",
            ".",
            "..",
            "no-at-sign",
            "@example.com",
            "a@",
            "a@b@c",
            " a@example.com",
            "a@example.com ",
            "a b@example.com",
            "a@exa mple.com",
            "a@example.com\n",
            "a..b@example.com",
            ".a@example.com",
            "a.@example.com",
            "a@..",
            "a@example..com",
            "a@example.com.",
            "a@.example.com",
            "a@-example.com",
            "a@example-.com",
            "a/b@example.com",
            "a\\b@example.com",
            "../a@example.com",
            "a@example.com/",
            "ü@example.com",
        ] {
            assert!(!is_valid_email(bad), "{bad:?}");
        }
        // Local part 64/65, label 63/64, total 254/255.
        assert!(is_valid_email(&format!("{}@b.c", "a".repeat(64))));
        assert!(!is_valid_email(&format!("{}@b.c", "a".repeat(65))));
        assert!(is_valid_email(&format!("a@{}.com", "b".repeat(63))));
        assert!(!is_valid_email(&format!("a@{}.com", "b".repeat(64))));
        let domain_252 = [
            "a".repeat(63),
            "b".repeat(63),
            "c".repeat(63),
            "d".repeat(60),
        ]
        .join(".");
        assert_eq!(domain_252.len(), 252);
        assert!(is_valid_email(&format!("a@{domain_252}")));
        let domain_253 = [
            "a".repeat(63),
            "b".repeat(63),
            "c".repeat(63),
            "d".repeat(61),
        ]
        .join(".");
        assert_eq!(domain_253.len(), 253);
        assert!(!is_valid_email(&format!("a@{domain_253}")));
    }

    #[test]
    fn address_dir_name_matches_the_store_rule() {
        assert_eq!(address_dir_name("Alice@Test.Local"), "Alice_Test.Local");
        assert_eq!(address_dir_name("a+b@c"), "a_b_c");
        assert_eq!(address_dir_name("x_y.z-w"), "x_y.z-w");
        // Python: re.sub(r"[^\w.\-]", "_", addr, flags=re.ASCII) — non-ASCII is not \w.
        assert_eq!(address_dir_name("ü@x"), "__x");
        assert_eq!(address_dir_name(""), "unnamed");
        assert_eq!(address_dir_name("."), "unnamed");
        assert_eq!(address_dir_name(".."), "unnamed");
        assert_eq!(address_dir_name("/"), "_");
    }

    const HOST_ID: &str = "host_0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
    const BINDING: &str = "1ca93fb661cba2d5a7e8cccfc261e72411b641880e5b4cd90412966cc5cb3fe4";
    const OTHER_BINDING: &str = "6caada64db2e39f5d8248a94535e845c0898d45ad891cfb1b7e2f997f711cc01";

    #[test]
    fn workspace_binding_is_the_documented_nul_separated_digest() {
        assert_eq!(
            workspace_binding("Alice@Test.Local", HOST_ID, "/work/ws"),
            BINDING
        );
        assert_eq!(workspace_binding("a@b.c", HOST_ID, "/tmp/x"), OTHER_BINDING);
        assert_eq!(workspace_binding("", HOST_ID, "/work/ws"), "");
        assert_eq!(workspace_binding("a@b.c", "", "/work/ws"), "");
        assert_eq!(workspace_binding("a@b.c", HOST_ID, ""), "");
        // HostDID is not an input: the same stable HostID and path always produce one digest.
        assert_eq!(workspace_binding("a@b.c", HOST_ID, "/work/ws").len(), 64);
    }

    #[test]
    fn host_id_format_is_strict() {
        assert!(is_valid_host_id(HOST_ID));
        assert!(!is_valid_host_id("host_ABC"));
        assert!(!is_valid_host_id(&format!("host_{}", "A".repeat(64))));
        assert!(!is_valid_host_id(
            "HOST_0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"
        ));
    }

    #[test]
    fn workspace_binding_format_is_strict_lowercase_hex() {
        assert!(is_valid_workspace_binding(BINDING));
        assert!(!is_valid_workspace_binding(""));
        assert!(!is_valid_workspace_binding(&"a".repeat(63)));
        assert!(!is_valid_workspace_binding(&"A".repeat(64)));
        assert!(!is_valid_workspace_binding(&"g".repeat(64)));
    }

    #[test]
    fn workspace_binding_header_is_deduped_and_ordered() {
        let header = workspace_binding_header([
            ("Alice@Test.local", BINDING),
            ("alice@test.local", OTHER_BINDING),
            ("bob@test.local", ""),
            ("carol@test.local", OTHER_BINDING),
        ]);
        let parts: Vec<&str> = header.split(',').collect();
        assert_eq!(
            parts.len(),
            2,
            "duplicate email and invalid digest drop out: {header}"
        );
        assert!(parts[0].starts_with("alice@test.local;"));
        assert!(parts[1].starts_with("carol@test.local;"));
        assert!(parts[0].ends_with(BINDING));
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
