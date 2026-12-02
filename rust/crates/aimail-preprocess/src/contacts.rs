//! B1 — the batch contact-profile lookup (S5b-4).
//!
//! One `GET` answers "who is the sender, who are the recipients, and who am I" — three profiles from
//! a single round trip, which is why it exists: per-address lookups were N requests per mail and the
//! gateway rate-limited the busy mailboxes first. What is ported here is everything except the
//! request: which addresses to ask for (and in what order), how the query is encoded, how the answer
//! is read, and what gets injected.
//!
//! The order is load-bearing and easy to lose in a rewrite: **the sender goes first**, because the
//! endpoint treats the first address as the inbound sender and answers `my_profile` for it. Reorder
//! the list and every mail is attributed to the wrong person — silently, because the reply is still
//! a 200 with profiles in it.

#![forbid(unsafe_code)]

use std::collections::BTreeMap;

use aimail_contract::endpoints;
use serde_json::{Map, Value};

/// The profiles one batch lookup returned.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Contacts {
    /// The calling agent's own approved persona (the endpoint's `my_profile.profile`).
    pub my_profile: Option<String>,
    /// `address → profile` for the sender (when the gateway could identify one).
    pub sender_profile: BTreeMap<String, String>,
    /// `address → profile` for the recipients.
    pub recipients_profile: BTreeMap<String, String>,
}

impl Contacts {
    /// Whether there is anything worth injecting.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.my_profile.is_none()
            && self.sender_profile.is_empty()
            && self.recipients_profile.is_empty()
    }
}

/// The addresses to ask about: sender first, then `to`, then `cc`, lower-cased, deduped in order.
///
/// Parity: the `batch_addrs` construction in `preprocess_mail_payload`. A `to`/`cc` entry that is a
/// display-name string (`"Alice <a@x>"`) is reduced to the address, because the query is a list of
/// mailbox addresses and the gateway matches on them exactly.
#[must_use]
pub fn batch_addresses(payload: &Value) -> Vec<String> {
    let mut ordered: Vec<String> = Vec::new();
    let sender = payload
        .get("from")
        .and_then(|value| value.as_str())
        .map(|text| text.trim().to_lowercase())
        .unwrap_or_default();
    if !sender.is_empty() {
        ordered.push(bare_address(&sender));
    }
    for key in ["to", "cc"] {
        match payload.get(key) {
            Some(Value::Array(list)) => {
                for entry in list {
                    if let Some(text) = entry.as_str() {
                        ordered.push(bare_address(&text.trim().to_lowercase()));
                    }
                }
            }
            Some(Value::String(text)) => {
                for part in text.split(',') {
                    ordered.push(bare_address(&part.trim().to_lowercase()));
                }
            }
            _ => {}
        }
    }
    let mut seen = BTreeMap::new();
    ordered.retain(|address| !address.is_empty() && seen.insert(address.clone(), ()).is_none());
    ordered
}

/// `Alice <a@x>` → `a@x`; anything without angle brackets is returned trimmed.
#[must_use]
fn bare_address(text: &str) -> String {
    let text = text.trim();
    if let (Some(open), Some(close)) = (text.find('<'), text.rfind('>')) {
        if open < close {
            return text[open + 1..close].trim().to_string();
        }
    }
    text.to_string()
}

/// The query value for a set of addresses, percent-encoded the way `urllib.parse.quote` does it.
///
/// Parity: `urllib.parse.quote(",".join(addrs), safe="@")` — so `@` and `/` survive and **the comma
/// between addresses is encoded too** (`%2C`), which is correct and surprising: the gateway decodes
/// the query back into a comma-separated list. Encoding the `@` (the "obvious" thing) still works
/// against a lenient gateway and fails against a strict one, which is the kind of difference that
/// shows up as one host "not getting profiles".
#[must_use]
pub fn query(addresses: &[String]) -> String {
    let joined = addresses.join(",");
    let mut out = String::with_capacity(joined.len());
    for byte in joined.bytes() {
        let keep =
            byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~' | b'@' | b'/');
        if keep {
            out.push(char::from(byte));
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

/// The request path for a batch lookup (`CONTACTS?addresses=…`), `None` when there is nothing to ask.
#[must_use]
pub fn path(addresses: &[String]) -> Option<String> {
    if addresses.is_empty() {
        return None;
    }
    Some(format!(
        "{}?addresses={}",
        endpoints::CONTACTS,
        query(addresses)
    ))
}

/// Read a batch reply (parity: `get_contact_profiles`).
///
/// Only a 200 yields profiles; anything else is "no profiles", never a partial map — a mail must
/// still be delivered when the lookup fails, and the shipped code treats failure as empty.
#[must_use]
pub fn parse(status: u16, fields: &Map<String, Value>) -> Option<Contacts> {
    if status != 200 {
        return None;
    }
    let contacts = Contacts {
        my_profile: fields
            .get("my_profile")
            .and_then(profile_of)
            .map(str::to_string),
        sender_profile: profile_map(fields.get("sender_profile")),
        recipients_profile: profile_map(fields.get("recipients_profile")),
    };
    if contacts.is_empty() {
        None
    } else {
        Some(contacts)
    }
}

/// Inject the profiles into a payload (only the ones that are present).
pub fn inject(payload: &mut Value, contacts: &Contacts) -> bool {
    let Some(object) = payload.as_object_mut() else {
        return false;
    };
    let mut injected = false;
    if let Some(profile) = &contacts.my_profile {
        object.insert("my_profile".to_string(), Value::String(profile.clone()));
        injected = true;
    }
    if !contacts.sender_profile.is_empty() {
        object.insert(
            "sender_profile".to_string(),
            Value::Object(
                contacts
                    .sender_profile
                    .iter()
                    .map(|(k, v)| (k.clone(), Value::String(v.clone())))
                    .collect(),
            ),
        );
        injected = true;
    }
    if !contacts.recipients_profile.is_empty() {
        object.insert(
            "recipients_profile".to_string(),
            Value::Object(
                contacts
                    .recipients_profile
                    .iter()
                    .map(|(k, v)| (k.clone(), Value::String(v.clone())))
                    .collect(),
            ),
        );
        injected = true;
    }
    injected
}

/// A profile value: a bare string, or an object with a `profile` field (`my_profile` is an object).
fn profile_of(value: &Value) -> Option<&str> {
    match value {
        Value::String(text) if !text.trim().is_empty() => Some(text),
        Value::Object(object) => object
            .get("profile")
            .and_then(|inner| inner.as_str())
            .filter(|text| !text.trim().is_empty()),
        _ => None,
    }
}

/// An `address → profile` map from the reply (values may be strings or profile objects).
fn profile_map(value: Option<&Value>) -> BTreeMap<String, String> {
    let mut map = BTreeMap::new();
    if let Some(Value::Object(object)) = value {
        for (address, entry) in object {
            if let Some(profile) = profile_of(entry) {
                map.insert(address.clone(), profile.to_string());
            }
        }
    }
    map
}

#[cfg(test)]
mod tests {
    // Test code may assert hard: a failed expectation is the point.
    #![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

    use super::*;
    use serde_json::json;

    #[test]
    fn the_sender_is_first_because_the_endpoint_reads_the_first_address_as_the_sender() {
        let payload = json!({
            "from": "Them@X.test",
            "to": ["me@x.test"],
            "cc": ["other@x.test"]
        });
        assert_eq!(
            batch_addresses(&payload),
            vec!["them@x.test", "me@x.test", "other@x.test"],
            "reordering this answers my_profile for the wrong mailbox"
        );
    }

    #[test]
    fn duplicates_collapse_in_order_and_display_names_are_reduced() {
        let payload = json!({
            "from": "Alice <Alice@X.test>",
            "to": ["alice@x.test", " Bob <bob@x.test> "],
            "cc": "bob@x.test, carol@x.test"
        });
        assert_eq!(
            batch_addresses(&payload),
            vec!["alice@x.test", "bob@x.test", "carol@x.test"]
        );
    }

    #[test]
    fn no_sender_and_no_recipients_means_no_request() {
        assert!(batch_addresses(&json!({})).is_empty());
        assert_eq!(path(&[]), None);
    }

    #[test]
    fn the_query_keeps_at_signs_and_encodes_everything_else() {
        let addrs = vec!["a@x.test".to_string(), "weird+tag@y.test".to_string()];
        // The separator is encoded as well (verified against the shipped Python: `quote(", ".join)`
        // leaves only `@` and `/` alone).
        assert_eq!(query(&addrs), "a@x.test%2Cweird%2Btag@y.test");
        assert_eq!(
            path(&addrs).as_deref(),
            Some("/api/v1/contacts?addresses=a@x.test%2Cweird%2Btag@y.test"),
            "the endpoint comes from aimail-contract, not from a local string"
        );
    }

    #[test]
    fn a_200_yields_profiles_and_my_profile_is_an_object_in_the_reply() {
        let fields = json!({
            "my_profile": {"profile": "reviewer", "address": "me@x.test"},
            "sender_profile": {"them@x.test": "support"},
            "recipients_profile": {"me@x.test": {"profile": "reviewer"}}
        });
        let contacts = parse(200, fields.as_object().unwrap()).expect("profiles");
        assert_eq!(contacts.my_profile.as_deref(), Some("reviewer"));
        assert_eq!(contacts.sender_profile["them@x.test"], "support");
        assert_eq!(contacts.recipients_profile["me@x.test"], "reviewer");
    }

    #[test]
    fn anything_but_a_200_is_no_profiles_at_all() {
        let fields = json!({"my_profile": {"profile": "reviewer"}});
        for status in [0u16, 401, 403, 404, 429, 500] {
            assert_eq!(
                parse(status, fields.as_object().unwrap()),
                None,
                "a failed lookup must not half-inject"
            );
        }
    }

    #[test]
    fn an_empty_profile_object_is_not_a_profile() {
        let fields = json!({"my_profile": {}, "sender_profile": {"a@x.test": ""}});
        assert_eq!(parse(200, fields.as_object().unwrap()), None);
    }

    #[test]
    fn injection_only_touches_the_fields_that_arrived() {
        let mut payload = json!({"message_id": "m1"});
        let contacts = Contacts {
            my_profile: Some("reviewer".into()),
            sender_profile: BTreeMap::from([("them@x.test".to_string(), "support".to_string())]),
            recipients_profile: BTreeMap::new(),
        };
        assert!(inject(&mut payload, &contacts));
        assert_eq!(payload["my_profile"], "reviewer");
        assert_eq!(payload["sender_profile"]["them@x.test"], "support");
        assert!(
            payload.get("recipients_profile").is_none(),
            "an empty map would claim the gateway said something"
        );
    }

    #[test]
    fn an_empty_contact_set_injects_nothing() {
        let mut payload = json!({"message_id": "m1"});
        let before = payload.clone();
        assert!(!inject(&mut payload, &Contacts::default()));
        assert_eq!(payload, before);
    }
}
