//! `email_summary` / `set_email_summary`: the thread summary's argument contract.
//!
//! The summary lives next to the thread file, and "empty summary" means "delete the thread" —
//! a real behaviour users rely on. That makes the refusals load-bearing: a `None` that should
//! have been a string must be refused with a code the caller can branch on, not written as
//! the text `"None"`.

use serde_json::{json, Value};

/// Longest summary the tool accepts, in characters (not bytes — a Chinese summary of 2000
/// characters is legitimate and is well past 2000 bytes).
pub const SUMMARY_MAX_CHARS: usize = 2000;

/// What a validated `set_email_summary` call does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SummaryWrite {
    /// Empty summary: the thread file is removed.
    Delete {
        /// Thread whose file goes away.
        thread_id: String,
    },
    /// Non-empty summary: the thread file is written with this payload.
    Store {
        /// Thread the summary belongs to.
        thread_id: String,
        /// The summary text, verbatim.
        summary: String,
        /// ISO-8601 timestamp supplied by the caller (the clock is the host's).
        updated_at: String,
    },
}

/// Validate a `set_email_summary` call.
///
/// `thread_id` is used only after validation — the caller resolves it from the local meta, and
/// a message id that fails the checks here must not cause a lookup.
///
/// # Errors
///
/// The shipped envelope: `MESSAGE_ID_REQUIRED`, `SUMMARY_MUST_BE_STRING`, or `SUMMARY_TOO_LONG`
/// (which also carries `max_length`).
pub fn validate_write(
    message_id: &str,
    summary: &Value,
    thread_id: &str,
    now: &str,
) -> Result<SummaryWrite, Value> {
    if message_id.trim().is_empty() {
        return Err(json!({
            "success": false,
            "error_code": "MESSAGE_ID_REQUIRED",
        }));
    }
    let Value::String(text) = summary else {
        return Err(json!({
            "success": false,
            "error_code": "SUMMARY_MUST_BE_STRING",
        }));
    };
    if text.chars().count() > SUMMARY_MAX_CHARS {
        return Err(json!({
            "success": false,
            "error_code": "SUMMARY_TOO_LONG",
            "max_length": SUMMARY_MAX_CHARS,
        }));
    }
    if text.trim().is_empty() {
        return Ok(SummaryWrite::Delete {
            thread_id: thread_id.to_string(),
        });
    }
    Ok(SummaryWrite::Store {
        thread_id: thread_id.to_string(),
        summary: text.clone(),
        updated_at: now.to_string(),
    })
}

/// The `email_summary` result for a resolved thread.
///
/// `found` follows the shipped code, not its docstring: it is `false` only when no thread id
/// resolved (an empty message id), and `true` whenever one did — so "no summary stored yet"
/// and "this id is not in my mailbox" are the same envelope today. The comment here says so
/// deliberately, because the vectors pin the behaviour that exists, and correcting it is a
/// separate change to a tool users' models already read.
///
/// `thread_file` is the parsed thread file when it exists. A thread that resolved but whose
/// file is missing or unreadable is still `found: true` with an empty summary: the message is
/// here, its summary is not.
#[must_use]
pub fn read_envelope(thread_id: &str, thread_file: Option<&Value>) -> Value {
    if thread_id.is_empty() {
        return json!({ "success": true, "thread_id": "", "summary": "", "found": false });
    }
    let summary = thread_file
        .and_then(|file| file.get("summary"))
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    json!({ "success": true, "thread_id": thread_id, "summary": summary, "found": true })
}

/// The thread id a message belongs to: its local meta's `thread_id`, else the id itself.
///
/// Parity: `_resolve_thread_id`. A message this mailbox never recorded resolves to itself — the
/// shipped behaviour, and the reason a "not found" answer can still name a thread.
#[must_use]
pub fn thread_id_of(address_dir: &std::path::Path, message_id: &str) -> String {
    let mid = message_id.trim();
    if mid.is_empty() {
        return String::new();
    }
    let stored = aimail_store::meta::read(address_dir, mid)
        .and_then(|document| {
            document
                .get("thread_id")
                .and_then(serde_json::Value::as_str)
                .map(str::to_string)
        })
        .unwrap_or_default();
    aimail_store::meta::thread_id_of(Some(&stored), mid)
}

/// Read one thread's summary: `{thread_id, summary, found}`, the tool's envelope.
///
/// The two steps the host used to do — resolve the thread through the local meta, then read the
/// thread document — are one call now, so the two SDKs cannot disagree about which file a message's
/// summary lives in.
#[must_use]
pub fn read(address_dir: &std::path::Path, message_id: &str) -> serde_json::Value {
    let thread_id = thread_id_of(address_dir, message_id);
    let file = thread_file(address_dir, &thread_id);
    read_envelope(&thread_id, file.as_ref())
}

/// Write (or delete) one thread's summary; the shipped envelope on every path.
pub fn write(
    address_dir: &std::path::Path,
    message_id: &str,
    summary: &serde_json::Value,
    now: &str,
) -> serde_json::Value {
    let thread_id = thread_id_of(address_dir, message_id);
    let action = match validate_write(message_id, summary, &thread_id, now) {
        Ok(action) => action,
        Err(refusal) => return refusal,
    };
    match action {
        SummaryWrite::Delete { thread_id } => {
            if let Some(path) = thread_path(address_dir, &thread_id) {
                let _ = std::fs::remove_file(path);
            }
            json!({ "success": true })
        }
        SummaryWrite::Store {
            thread_id,
            summary,
            updated_at,
        } => {
            let Some(path) = thread_path(address_dir, &thread_id) else {
                return json!({ "success": false, "error": "Failed to store summary: no thread path" });
            };
            let document = json!({ "success": true, "thread_id": thread_id,
                "summary": summary,
                "updated_at": updated_at,
            });
            let bytes = match serde_json::to_vec_pretty(&document) {
                Ok(bytes) => bytes,
                Err(error) => {
                    return json!({ "success": false, "error": format!("Failed to store summary: {error}") })
                }
            };
            match aimail_store::private::write_text(&path, &bytes) {
                Ok(_) => json!({ "success": true }),
                Err(error) => {
                    json!({ "success": false, "error": format!("Failed to store summary: {error}") })
                }
            }
        }
    }
}

fn thread_path(address_dir: &std::path::Path, thread_id: &str) -> Option<std::path::PathBuf> {
    aimail_store::meta::thread_rel_path(thread_id).map(|relative| address_dir.join(relative))
}

fn thread_file(address_dir: &std::path::Path, thread_id: &str) -> Option<serde_json::Value> {
    let path = thread_path(address_dir, thread_id)?;
    let bytes = std::fs::read(path).ok()?;
    serde_json::from_slice(&bytes).ok()
}

#[cfg(test)]
mod tests {
    #![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

    use super::*;

    fn temp_dir(tag: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "aimail-summary-{tag}-{}-{:?}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .expect("clock")
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).expect("dirs");
        dir
    }

    #[test]
    fn write_then_read_round_trips_through_the_thread_document() {
        let dir = temp_dir("roundtrip");
        let written = write(&dir, "<m-1@x>", &json!("a summary"), "2026-12-03T00:00:00");
        assert_eq!(written, json!({"success": true}));
        // The thread document is where both SDKs keep it: `threads/<xx>/<id>.json`.
        let path = dir.join(aimail_store::meta::thread_rel_path("m-1@x").expect("path"));
        assert!(path.is_file(), "the summary lands in the thread document");
        let read_back = read(&dir, "<m-1@x>");
        // The id keeps its angle brackets in the envelope, exactly as `_resolve_thread_id` leaves it:
        // the file path sanitises, the value does not.
        assert_eq!(
            read_back,
            json!({ "success": true, "thread_id": "<m-1@x>", "summary": "a summary", "found": true})
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn an_empty_summary_deletes_the_thread_document_and_still_succeeds() {
        let dir = temp_dir("delete");
        assert_eq!(
            write(&dir, "m-2@x", &json!("first"), "t0"),
            json!({"success": true})
        );
        assert_eq!(
            write(&dir, "m-2@x", &json!("   "), "t1"),
            json!({"success": true})
        );
        let path = dir.join(aimail_store::meta::thread_rel_path("m-2@x").expect("path"));
        assert!(
            !path.is_file(),
            "an empty summary means there is no summary"
        );
        assert_eq!(
            read(&dir, "m-2@x")["found"],
            json!(true),
            "the message is still here"
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_message_this_mailbox_never_saw_resolves_to_itself() {
        let dir = temp_dir("unknown");
        assert_eq!(
            read(&dir, "never-seen@x"),
            json!({ "success": true, "thread_id": "never-seen@x", "summary": "", "found": true}),
            "the shipped fallback: an unknown id is its own thread"
        );
        assert_eq!(
            read(&dir, ""),
            json!({ "success": true, "thread_id": "", "summary": "", "found": false})
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_missing_message_id_is_refused_before_anything_else() {
        let error = validate_write("  ", &json!("x"), "", "now").expect_err("empty id");
        assert_eq!(error["error_code"], json!("MESSAGE_ID_REQUIRED"));
    }

    #[test]
    fn a_non_string_summary_is_refused_with_its_own_code() {
        let error = validate_write("<m@x>", &json!(null), "<m@x>", "now").expect_err("null");
        assert_eq!(error["error_code"], json!("SUMMARY_MUST_BE_STRING"));
        let error = validate_write("<m@x>", &json!(42), "<m@x>", "now").expect_err("number");
        assert_eq!(error["error_code"], json!("SUMMARY_MUST_BE_STRING"));
    }

    #[test]
    fn the_length_cap_counts_characters() {
        let long = "测".repeat(SUMMARY_MAX_CHARS + 1);
        let error = validate_write("<m@x>", &json!(long), "<m@x>", "now").expect_err("too long");
        assert_eq!(error["error_code"], json!("SUMMARY_TOO_LONG"));
        assert_eq!(error["max_length"], json!(2000));

        let at_cap = "测".repeat(SUMMARY_MAX_CHARS);
        assert!(
            validate_write("<m@x>", &json!(at_cap), "<m@x>", "now").is_ok(),
            "2000 characters of Chinese is 6000 bytes and must be accepted"
        );
    }

    #[test]
    fn an_empty_summary_deletes_and_a_whitespace_one_too() {
        assert_eq!(
            validate_write("<m@x>", &json!("   \n "), "t1", "now").expect("blank"),
            SummaryWrite::Delete {
                thread_id: "t1".to_string()
            }
        );
        assert_eq!(
            validate_write("<m@x>", &json!("kept"), "t1", "2026-12-01T00:00:00").expect("text"),
            SummaryWrite::Store {
                thread_id: "t1".to_string(),
                summary: "kept".to_string(),
                updated_at: "2026-12-01T00:00:00".to_string(),
            }
        );
    }

    #[test]
    fn the_read_envelope_separates_absent_from_empty() {
        assert_eq!(
            read_envelope("", None),
            json!({ "success": true, "thread_id": "", "summary": "", "found": false })
        );
        assert_eq!(
            read_envelope("t1", None),
            json!({ "success": true, "thread_id": "t1", "summary": "", "found": true })
        );
        assert_eq!(
            read_envelope("t1", Some(&json!({ "summary": "agreed on X" }))),
            json!({ "success": true, "thread_id": "t1", "summary": "agreed on X", "found": true })
        );
        assert_eq!(
            read_envelope("t1", Some(&json!({ "success": true, "thread_id": "t1" }))),
            json!({ "success": true, "thread_id": "t1", "summary": "", "found": true }),
            "a thread file without a summary is not a miss"
        );
    }
}
