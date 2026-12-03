//! B2 — the thread summary preload (S5b-2, first piece).
//!
//! Before a mail is rendered into a prompt, the pipeline tries to attach the conversation summary
//! for the thread it belongs to. It is a *local* step: no gateway round trip, just "is there a
//! `threads/<xx>/<id>.json` for this thread, and does it carry a summary". Both SDKs do it inline,
//! and both derive the thread id the same way the write path does — first `References` entry, else
//! the message id — which is the part that must not drift: a different id reads a different file,
//! and the agent silently loses the context it had in the previous turn.
//!
//! Two behaviours are deliberate:
//!
//! * **A first mail in a thread gets nothing.** No file yet is not an error; inventing an empty
//!   summary would put "summary: (none)" into prompts forever.
//! * **A broken file is a miss, not a crash.** The shipped Python catches the exception and logs a
//!   warning; a mail must still be delivered when its thread file is half-written.

#![forbid(unsafe_code)]

use std::path::Path;

use aimail_contract::sanitize_message_id;
use aimail_store::meta::thread_rel_path;
use serde_json::Value;

/// The thread id a mail belongs to (parity: the B2 block in `preprocess_mail_payload`).
///
/// `References[0]` is the thread root; a string form is split on whitespace (gateways emit both a
/// list and a header string). With no references the message id *is* the thread — that is how the
/// write path derives it, so a first mail in a thread and the file it later creates agree.
#[must_use]
pub fn thread_id(payload: &Value) -> String {
    let from_refs = match payload.get("references") {
        Some(Value::Array(list)) => list
            .first()
            .map(|value| value.as_str().unwrap_or("").trim().to_string())
            .unwrap_or_default(),
        Some(Value::String(text)) => text
            .split_whitespace()
            .next()
            .unwrap_or("")
            .trim()
            .to_string(),
        _ => String::new(),
    };
    if !from_refs.is_empty() {
        return from_refs;
    }
    payload
        .get("message_id")
        .and_then(|value| value.as_str())
        .unwrap_or("")
        .trim()
        .to_string()
}

/// Read the stored summary for one thread, `None` when there is none to inject.
///
/// The file layout is the tools' (`threads/<xx>/<id>.json`, sharded by the sanitised id), so this
/// uses the same derivation rather than a second one. `None` covers three cases that are all
/// "nothing to inject": no file, no `summary` field, and an empty/whitespace summary.
#[must_use]
pub fn read_summary(home: &Path, thread: &str) -> Option<String> {
    if thread.trim().is_empty() {
        return None;
    }
    let rel = thread_rel_path(thread)?;
    let path = home.join(rel);
    let bytes = std::fs::read(&path).ok()?;
    let parsed: Value = serde_json::from_slice(&bytes).ok()?;
    let summary = parsed
        .get("summary")
        .and_then(|value| value.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    if summary.is_empty() {
        return None;
    }
    Some(summary)
}

/// Attach `thread_summary` to the payload when the thread has one; returns whether it did.
///
/// The field is *not* created when there is nothing to inject: an explicit empty value would make
/// every prompt claim the thread has a summary.
pub fn preload(payload: &mut Value, home: &Path) -> bool {
    let thread = thread_id(payload);
    let Some(summary) = read_summary(home, &thread) else {
        return false;
    };
    if let Some(object) = payload.as_object_mut() {
        object.insert("thread_summary".to_string(), Value::String(summary));
        return true;
    }
    false
}

/// The thread file's path, for diagnostics (`threads/<xx>/<id>.json`).
#[must_use]
pub fn thread_file(home: &Path, thread: &str) -> Option<std::path::PathBuf> {
    let rel = thread_rel_path(thread)?;
    Some(home.join(rel))
}

/// The sanitised thread id, exported so a caller can log the same key the file uses.
#[must_use]
pub fn thread_key(thread: &str) -> String {
    sanitize_message_id(thread)
}

#[cfg(test)]
mod tests {
    // Test code may assert hard: a failed expectation is the point.
    #![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

    use super::*;
    use serde_json::json;

    fn home(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("aimail-thread-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("temp dir");
        dir
    }

    fn write_thread(home: &Path, thread: &str, body: &str) {
        let path = thread_file(home, thread).expect("path");
        std::fs::create_dir_all(path.parent().unwrap()).expect("mkdir");
        std::fs::write(path, body).expect("write");
    }

    #[test]
    fn the_thread_id_is_the_first_reference_else_the_message_id() {
        assert_eq!(
            thread_id(&json!({"references": ["<root@x>", "<mid@x>"], "message_id": "m"})),
            "<root@x>"
        );
        assert_eq!(
            thread_id(&json!({"references": "<root@x> <mid@x>", "message_id": "m"})),
            "<root@x>",
            "the string form is split, not taken whole"
        );
        assert_eq!(thread_id(&json!({"message_id": "m"})), "m");
        assert_eq!(thread_id(&json!({})), "");
    }

    #[test]
    fn a_stored_summary_is_read_through_the_same_path_derivation_as_the_writer() {
        let home = home("read");
        write_thread(
            &home,
            "<root@x.test>",
            r#"{"summary": "  we agreed on the plan  "}"#,
        );
        assert_eq!(
            read_summary(&home, "<root@x.test>").as_deref(),
            Some("we agreed on the plan"),
            "trimmed, like the Python"
        );
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn three_ways_of_having_nothing_are_all_a_miss() {
        let home = home("missing");
        assert_eq!(read_summary(&home, "<nope@x.test>"), None, "no file");
        write_thread(&home, "<empty@x.test>", r#"{"summary": "   "}"#);
        assert_eq!(read_summary(&home, "<empty@x.test>"), None, "empty summary");
        write_thread(&home, "<broken@x.test>", "{ not json");
        assert_eq!(
            read_summary(&home, "<broken@x.test>"),
            None,
            "half-written file"
        );
        assert_eq!(read_summary(&home, ""), None);
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn preload_attaches_the_summary_only_when_there_is_one() {
        let home = home("preload");
        let mut payload = json!({"message_id": "<m1@x.test>"});
        assert!(!preload(&mut payload, &home), "first mail in a thread");
        assert!(
            payload.get("thread_summary").is_none(),
            "no field at all — an empty value would claim a summary exists"
        );

        write_thread(&home, "<m1@x.test>", r#"{"summary": "previous turn"}"#);
        assert!(preload(&mut payload, &home));
        assert_eq!(payload["thread_summary"], "previous turn");
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn the_reference_path_is_what_selects_the_file() {
        let home = home("refs");
        write_thread(&home, "<root@x.test>", r#"{"summary": "root summary"}"#);
        let mut payload = json!({
            "references": ["<root@x.test>"],
            "message_id": "<reply@x.test>"
        });
        assert!(preload(&mut payload, &home));
        assert_eq!(payload["thread_summary"], "root summary");
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn the_thread_key_is_the_sanitised_id_the_file_is_named_after() {
        assert_eq!(thread_key("<0061ee@test.local>"), "0061ee_test.local");
        let home = home("key");
        let path = thread_file(&home, "<0061ee@test.local>").expect("path");
        assert!(
            path.ends_with("threads/00/0061ee_test.local.json"),
            "sharded by the first two characters: {}",
            path.display()
        );
        let _ = std::fs::remove_dir_all(&home);
    }
}
