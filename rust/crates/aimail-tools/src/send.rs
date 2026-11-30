//! `send_mail`: who the mail says it is from, and who it goes to.
//!
//! Two normalisations carry real risk and used to differ between the SDKs:
//!
//! * **`cc`** — a model routinely passes `"a@x, b@y"` where the gateway wants a JSON array, and
//!   the gateway answers 422 for a string. The tool splits it, so the lenient form works;
//! * **the sender** — a reply must go out from the persona the *thread* was in, not from the
//!   current profile persona. Sending from the wrong address breaks the thread and, on this
//!   gateway, is refused as `Sender mismatch` after the mail has already been composed.

use serde_json::Value;

/// Recipients as a list: split on commas, strip, drop empties.
///
/// This is the only place a recipient string is parsed. `to` arrives as a string, a list, or a
/// comma-separated string inside a list, and every downstream shape (the wire value, the
/// snapshot's `to_json`, the search index) is derived from this list.
#[must_use]
pub fn address_list(value: &Value) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    match value {
        Value::Array(entries) => {
            for entry in entries {
                for part in string_of(entry).split(',') {
                    let trimmed = part.trim();
                    if !trimmed.is_empty() {
                        out.push(trimmed.to_string());
                    }
                }
            }
        }
        other => {
            for part in string_of(other).split(',') {
                let trimmed = part.trim();
                if !trimmed.is_empty() {
                    out.push(trimmed.to_string());
                }
            }
        }
    }
    out
}

/// The `to` value actually sent: the addresses joined with a single comma.
///
/// No space after the comma — the gateway stores what it is given, and a changed separator
/// shows up as a different header the moment a mail is forwarded.
#[must_use]
pub fn wire_to(value: &Value) -> String {
    address_list(value).join(",")
}

/// `cc` as the gateway wants it: a list, or `None` when there is nothing to carbon-copy.
///
/// A string is split on commas and stripped; an array is stripped item by item. Empties are
/// dropped on both paths, and an empty result becomes `None` so the request omits the field
/// instead of sending `[]`.
#[must_use]
pub fn cc_list(value: &Value) -> Option<Vec<String>> {
    let collected: Vec<String> = match value {
        Value::Null => Vec::new(),
        Value::String(text) => text
            .split(',')
            .map(|part| part.trim().to_string())
            .filter(|part| !part.is_empty())
            .collect(),
        Value::Array(entries) => entries
            .iter()
            .map(|entry| string_of(entry).trim().to_string())
            .filter(|entry| !entry.is_empty())
            .collect(),
        other => vec![string_of(other).trim().to_string()]
            .into_iter()
            .filter(|entry| !entry.is_empty())
            .collect(),
    };
    if collected.is_empty() {
        None
    } else {
        Some(collected)
    }
}

/// Who the mail is sent as.
///
/// The reply path wins: when the thread's stored metadata carries an address, that address is
/// the sender (the reply stays in the thread's persona). For a new mail, the current persona is
/// used **only if it is an approved persona** — deriving one from the profile directory name
/// produced addresses the gateway refused as `Sender mismatch`.
#[must_use]
pub fn sender_of(
    base_email: &str,
    stored_persona: Option<&str>,
    current_persona: Option<&str>,
    persona_approved: bool,
) -> String {
    if let Some(stored) = stored_persona {
        if !stored.is_empty() && stored.contains('@') {
            return stored.to_string();
        }
    }
    if let Some(persona) = current_persona {
        if persona_approved {
            if let Some((local, domain)) = base_email.split_once('@') {
                return format!("{local}.{persona}@{domain}");
            }
        }
    }
    base_email.to_string()
}

fn string_of(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        other => other.to_string(),
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

    use super::*;
    use serde_json::json;

    #[test]
    fn recipients_are_split_stripped_and_joined_for_the_wire() {
        assert_eq!(
            address_list(&json!(["a@x", "b@x"])),
            vec!["a@x".to_string(), "b@x".to_string()]
        );
        assert_eq!(
            address_list(&json!("a@x, b@x ,, c@x")),
            vec!["a@x".to_string(), "b@x".to_string(), "c@x".to_string()]
        );
        assert_eq!(address_list(&json!("")), Vec::<String>::new());
        assert_eq!(wire_to(&json!(["a@x", "b@x"])), "a@x,b@x");
        assert_eq!(wire_to(&json!(" a@x , b@x ")), "a@x,b@x");
    }

    #[test]
    fn cc_becomes_a_list_or_none() {
        assert_eq!(
            cc_list(&json!("a@x, b@y ,, ")),
            Some(vec!["a@x".to_string(), "b@y".to_string()])
        );
        assert_eq!(
            cc_list(&json!(["a@x", " b@y ", ""])),
            Some(vec!["a@x".to_string(), "b@y".to_string()])
        );
        assert_eq!(cc_list(&json!(null)), None);
        assert_eq!(cc_list(&json!("")), None);
        assert_eq!(cc_list(&json!("  ,  ")), None);
        assert_eq!(cc_list(&json!([])), None);
    }

    #[test]
    fn a_reply_keeps_the_thread_persona() {
        assert_eq!(
            sender_of(
                "agent@test.local",
                Some("agent.writer@test.local"),
                Some("seller"),
                true
            ),
            "agent.writer@test.local",
            "the thread's persona wins over the current one"
        );
    }

    #[test]
    fn a_new_mail_uses_a_persona_only_when_it_is_approved() {
        assert_eq!(
            sender_of("agent@test.local", None, Some("writer"), true),
            "agent.writer@test.local"
        );
        assert_eq!(
            sender_of("agent@test.local", None, Some("writer"), false),
            "agent@test.local",
            "an unapproved persona is how a send gets refused as Sender mismatch"
        );
        assert_eq!(
            sender_of("agent@test.local", None, None, false),
            "agent@test.local"
        );
    }

    #[test]
    fn a_stored_persona_without_an_at_sign_is_ignored() {
        assert_eq!(
            sender_of("agent@test.local", Some("writer"), None, false),
            "agent@test.local"
        );
        assert_eq!(
            sender_of("agent@test.local", Some(""), None, false),
            "agent@test.local"
        );
    }
}
