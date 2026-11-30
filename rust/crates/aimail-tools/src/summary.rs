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
        return json!({ "thread_id": "", "summary": "", "found": false });
    }
    let summary = thread_file
        .and_then(|file| file.get("summary"))
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    json!({ "thread_id": thread_id, "summary": summary, "found": true })
}

#[cfg(test)]
mod tests {
    #![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

    use super::*;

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
            json!({ "thread_id": "", "summary": "", "found": false })
        );
        assert_eq!(
            read_envelope("t1", None),
            json!({ "thread_id": "t1", "summary": "", "found": true })
        );
        assert_eq!(
            read_envelope("t1", Some(&json!({ "summary": "agreed on X" }))),
            json!({ "thread_id": "t1", "summary": "agreed on X", "found": true })
        );
        assert_eq!(
            read_envelope("t1", Some(&json!({ "thread_id": "t1" }))),
            json!({ "thread_id": "t1", "summary": "", "found": true }),
            "a thread file without a summary is not a miss"
        );
    }
}
