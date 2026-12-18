//! The local mailbox's document formats: how a `Message-ID` becomes a file name, which `meta/…`
//! or `threads/…` bucket it lands in, and what a meta document says.
//!
//! Here rather than in the tool layer because three crates need it and none of them should own the
//! others: the tools write the documents, the inbound chain writes and reads them, and the router
//! reads them to answer "which session did this thread belong to". No I/O except [`read`], which is
//! one file.

#![forbid(unsafe_code)]

use serde_json::{json, Value};

/// Re-exported from `aimail-contract`: the same rule decides the sharded `meta/` names, the snapshot
/// names and the attachment directories, so it is defined once at the base of the dependency graph.
pub use aimail_contract::sanitize_message_id;

/// `<aimail>/meta/{first two chars}/{key}.json` — 256 buckets, relative to the mailbox root.
///
/// Returns `None` for an id that sanitises to nothing: a file called `.json` in the mailbox
/// root is not a shard, and writing there would collide across messages.
#[must_use]
pub fn rel_path(message_id: &str) -> Option<String> {
    shard_path("meta", message_id)
}

/// `<aimail>/threads/{first two chars}/{key}.json`, same bucketing as [`meta_rel_path`].
#[must_use]
pub fn thread_rel_path(thread_id: &str) -> Option<String> {
    shard_path("threads", thread_id)
}

fn shard_path(kind: &str, raw: &str) -> Option<String> {
    let key = sanitize_message_id(raw);
    let bucket: String = key.chars().take(2).collect();
    if bucket.is_empty() {
        return None;
    }
    Some(format!("{kind}/{bucket}/{key}.json"))
}

/// A `Message-ID` header value: `<{hex}@{domain}>`.
///
/// The id is passed in rather than generated: this crate has no randomness, and a caller that
/// cannot supply an id has no business building a header. `domain` defaults to `aimail.local`,
/// exactly as the profile fallback does.
#[must_use]
pub fn message_id_header(hex: &str, domain: &str) -> String {
    let domain = if domain.is_empty() {
        "aimail.local"
    } else {
        domain
    };
    format!("<{hex}@{domain}>")
}

/// The thread root: the first `References` id, else the message itself.
///
/// `stored` is what the local meta file said (absent when the message was never seen), so a
/// mail whose meta was pruned still resolves to itself instead of to an empty thread.
#[must_use]
pub fn thread_id_of(stored: Option<&str>, message_id: &str) -> String {
    match stored {
        Some(thread) if !thread.is_empty() => thread.to_string(),
        _ => message_id.trim().to_string(),
    }
}

/// The local meta payload written for every message, inbound or outbound.
///
/// `at` is injected (ISO-8601 local time) because the clock is the host's. `references` is
/// normalised the way the shipped helper does: a string is split on whitespace, a list is
/// stripped item by item, empties dropped — `References` arrives as both in practice.
#[must_use]
pub fn local_meta_payload(
    message_id: &str,
    references: &Value,
    my_address: &str,
    direction: &str,
    at: &str,
) -> Value {
    let refs = references_of(references);
    let thread_id = refs
        .first()
        .cloned()
        .unwrap_or_else(|| message_id.to_string());
    json!({
        "message_id": message_id,
        "references": refs,
        "thread_id": thread_id,
        "my_aimail_addr": my_address,
        "direction": direction,
        "at": at,
    })
}

/// `References` as a list of ids: a string splits on whitespace, an array is stripped.
#[must_use]
pub fn references_of(references: &Value) -> Vec<String> {
    match references {
        Value::String(text) => text
            .split_whitespace()
            .map(str::to_string)
            .filter(|item| !item.is_empty())
            .collect(),
        Value::Array(items) => items
            .iter()
            .map(|item| match item {
                Value::String(text) => text.trim().to_string(),
                other => other.to_string(),
            })
            .filter(|item| !item.is_empty())
            .collect(),
        _ => Vec::new(),
    }
}

/// One message's local meta document, or `None` when it is absent or unreadable.
///
/// `address_dir` is the mailbox leaf (`<home>/systems/<sid>/<address>`): the meta file lives inside
/// it, not inside `mail/`. A document that cannot be parsed is treated as absent — this is a lookup
/// that decides routing, and a corrupt file must not stop a delivery (the router falls back to the
/// thread ledger, which is the older and safer answer).
#[must_use]
pub fn read(address_dir: &std::path::Path, message_id: &str) -> Option<Value> {
    let relative = rel_path(message_id)?;
    let bytes = std::fs::read(address_dir.join(relative)).ok()?;
    serde_json::from_slice(&bytes).ok()
}

/// Write one message's local meta document (`meta/<xx>/<key>.json`), pretty-printed like the
/// shipped writer, under a `0700` parent and a `0600` file.
///
/// The document is written whole. A meta file is small and self-contained, and a partial update
/// would have to invent a merge rule for `references` — the one field a reply chain reads.
///
/// Returns the path written, or `None` when the message id has no usable key or the write fails —
/// the shipped writer logs and carries on, because a lost meta file must never fail a send.
#[must_use]
pub fn write(address_dir: &std::path::Path, payload: &Value) -> Option<std::path::PathBuf> {
    let message_id = payload
        .get("message_id")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let path = address_dir.join(rel_path(message_id)?);
    let bytes = serde_json::to_vec_pretty(payload).ok()?;
    crate::private::write_text(&path, &bytes).ok()?;
    Some(path)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

    use super::*;

    #[test]
    fn angle_brackets_and_hostile_characters_are_replaced() {
        assert_eq!(
            sanitize_message_id("<0061ee844310415faced7c8c86ced0b4@test.local>"),
            "0061ee844310415faced7c8c86ced0b4_test.local"
        );
        assert_eq!(sanitize_message_id("  <a/b:c*d>  "), "a_b_c_d");
        assert_eq!(sanitize_message_id("plain"), "plain");
        assert_eq!(sanitize_message_id("<>"), "");
        assert_eq!(sanitize_message_id(""), "");
        assert_eq!(sanitize_message_id("."), "unnamed");
        assert_eq!(sanitize_message_id(".."), "unnamed");
        assert_eq!(sanitize_message_id("..."), "unnamed");
    }

    #[test]
    fn shards_use_the_first_two_characters_and_refuse_empty_keys() {
        assert_eq!(
            rel_path("<0061ee844310415faced7c8c86ced0b4@test.local>").as_deref(),
            Some("meta/00/0061ee844310415faced7c8c86ced0b4_test.local.json")
        );
        assert_eq!(
            thread_rel_path("a1").as_deref(),
            Some("threads/a1/a1.json"),
            "a one-character thread id still buckets by what it has"
        );
        assert_eq!(rel_path("<>"), None);
    }

    #[test]
    fn the_header_falls_back_to_the_local_domain() {
        assert_eq!(message_id_header("abc", "test.local"), "<abc@test.local>");
        assert_eq!(message_id_header("abc", ""), "<abc@aimail.local>");
    }

    #[test]
    fn the_thread_root_is_the_first_reference_else_the_message() {
        assert_eq!(
            thread_id_of(Some("<root@test.local>"), "<child@test.local>"),
            "<root@test.local>"
        );
        assert_eq!(
            thread_id_of(None, " <solo@test.local> "),
            "<solo@test.local>"
        );
        assert_eq!(
            thread_id_of(Some(""), "<solo@test.local>"),
            "<solo@test.local>",
            "an empty stored thread must not resolve to an empty thread"
        );
    }

    #[test]
    fn references_arrive_as_both_a_string_and_a_list() {
        assert_eq!(
            references_of(&json!("<a@x>  <b@x>")),
            vec!["<a@x>".to_string(), "<b@x>".to_string()]
        );
        assert_eq!(
            references_of(&json!(["<a@x>", " <b@x> ", ""])),
            vec!["<a@x>".to_string(), "<b@x>".to_string()]
        );
        assert!(references_of(&json!(null)).is_empty());
    }

    #[test]
    fn the_meta_payload_uses_the_first_reference_as_the_thread() {
        let payload = local_meta_payload(
            "<child@test.local>",
            &json!("<root@test.local>"),
            "agent@test.local",
            "inbound",
            "2026-12-01T03:29:05",
        );
        assert_eq!(payload["thread_id"], json!("<root@test.local>"));
        assert_eq!(payload["references"], json!(["<root@test.local>"]));
        assert_eq!(payload["direction"], json!("inbound"));
        assert_eq!(payload["my_aimail_addr"], json!("agent@test.local"));
    }

    #[test]
    fn a_meta_document_is_read_back_from_the_address_directory() {
        let dir = std::env::temp_dir().join(format!(
            "aimail-meta-read-{}-{:?}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .expect("clock")
                .as_nanos()
        ));
        let relative = rel_path("m-1@test.local").expect("path");
        let path = dir.join(&relative);
        std::fs::create_dir_all(path.parent().expect("parent")).expect("dirs");
        std::fs::write(
            &path,
            br#"{"message_id":"m-1@test.local","direction":"outbound"}"#,
        )
        .expect("write");
        let document = read(&dir, "m-1@test.local").expect("read");
        assert_eq!(document["direction"], serde_json::json!("outbound"));
        // an unreadable or absent file is "no document", never a panic: the router treats it as
        // "nothing recorded" and falls back to the thread ledger.
        assert!(read(&dir, "never-seen@test.local").is_none());
        std::fs::write(&path, b"not json").expect("write junk");
        assert!(read(&dir, "m-1@test.local").is_none());
        std::fs::remove_dir_all(&dir).ok();
    }
}
