//! The recipient/sender block and the two "was this aimed at me" facts.
//!
//! Steps 4–9 of the inbound chain: turn the gateway's payload plus the MIME headers into the
//! display form of `recipients`, the `sender` line, and `direct_message` / `mentioned`. They decide
//! what the model is *told* about who a mail was for, so a drift here changes an agent's behaviour
//! without changing a byte on the wire.
//!
//! Ported from the shipped Python `aimail_base::preprocess_inbound` chain (its nested
//! `_parse_header_addrs` / `_base_email` / `_to_list` helpers, since removed — the kernel is now
//! the only implementation). The parsing is deliberately the shipped one, quirks included: the
//! split is on every comma (a quoted `"Doe, John" <j@x>` therefore splits exactly as the shipped
//! code splits it), and a part without `@` is dropped rather than guessed.
//!
//! Pure: no I/O, no clock, `Value` in, `Value`/strings out.

use serde_json::{json, Value};

/// One address from a header, with the display name the header carried.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Named {
    /// The display name; the local part when the header carried none.
    pub name: String,
    /// The address, lower-cased.
    pub email: String,
}

/// The recipient view of one mail, after the header and payload are merged.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Recipients {
    /// `recipients.to`, in display form (`"Ann <ann@x>"`, or the bare address).
    pub to: Vec<String>,
    /// `recipients.cc`, in display form.
    pub cc: Vec<String>,
    /// The `sender` line in display form, when the headers named one.
    pub sender: Option<String>,
    /// Bare `to` addresses, for matching.
    pub to_bare: Vec<String>,
    /// Bare `cc` addresses, for matching.
    pub cc_bare: Vec<String>,
}

/// The two facts steps 9 decides.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Aimed {
    /// One `to`, no `cc`, and it is us.
    pub direct_message: bool,
    /// The body names us (by local part, profile, or display name).
    pub mentioned: bool,
}

/// Addresses out of one header value (`"Ann <a@x>, b@y"`).
///
/// The shipped rules, in order: split on `,`; a part with `<…>` takes the angle-bracketed address
/// and the text before `<` as the name (falling back to the local part); a part with `@` but no
/// angle brackets is a bare address with the local part as its name; anything else is dropped.
#[must_use]
pub fn addrs(header: &str) -> Vec<Named> {
    let mut out = Vec::new();
    for part in header.split(',') {
        let part = part.trim();
        if part.is_empty() {
            continue;
        }
        if let Some(email) = angle(part) {
            let display = match part.find('<') {
                Some(at) => part[..at].trim().to_string(),
                None => String::new(),
            };
            out.push(Named {
                name: if display.is_empty() {
                    local_part(&email)
                } else {
                    display
                },
                email,
            });
        } else if part.contains('@') {
            let email = part.trim().to_lowercase();
            out.push(Named {
                name: local_part(&email),
                email,
            });
        }
    }
    out
}

/// The address inside `<…>`, lower-cased.
fn angle(part: &str) -> Option<String> {
    let open = part.find('<')?;
    let close = part[open..].find('>')? + open;
    Some(part[open + 1..close].trim().to_lowercase())
}

fn local_part(email: &str) -> String {
    email.split('@').next().unwrap_or(email).to_string()
}

/// `persona.profile.sys@domain` → `profile[.sys]@domain` (the persona prefix stripped).
///
/// Parity: `aimail_base::base_email`, which routes through the persona parser and then rebuilds the
/// address from its parts. A value with no `@` keeps the empty domain, exactly as the shipped one
/// does (`profile@`).
#[must_use]
pub fn base_email(email: &str, system_name: &str) -> String {
    let parsed = crate::enrich::parse_address(email, system_name);
    let domain = email
        .split_once('@')
        .map(|(_, domain)| domain)
        .unwrap_or("");
    if parsed.sys_name.is_empty() {
        format!("{}@{domain}", parsed.profile)
    } else {
        format!("{}.{}@{domain}", parsed.profile, parsed.sys_name)
    }
}

/// One payload field as the list the chain expects: an array is stripped item by item, a string is
/// split on commas.
#[must_use]
pub fn to_list(value: Option<&Value>) -> Vec<String> {
    match value {
        Some(Value::Array(items)) => items
            .iter()
            .filter_map(Value::as_str)
            .map(str::trim)
            .filter(|item| !item.is_empty())
            .map(str::to_string)
            .collect(),
        Some(Value::String(text)) => text
            .split(',')
            .map(str::trim)
            .filter(|item| !item.is_empty())
            .map(str::to_string)
            .collect(),
        _ => Vec::new(),
    }
}

/// Merge the payload's `to`/`cc` with the headers' display names (steps 4–6).
///
/// A header that names addresses wins over the payload for that field: the payload's copy has been
/// through the gateway's own flattening, and the display name only survives in the header.
#[must_use]
pub fn recipients(payload: &Value, headers: &Value) -> Recipients {
    let text = |key: &str| -> &str {
        headers
            .get(key)
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or("")
    };
    let to_named = addrs(text("to"));
    let cc_named = addrs(text("cc"));
    let from_named = addrs(text("from"));
    let to_raw = to_list(payload.get("to"));
    let cc_raw = to_list(payload.get("cc"));

    let display = |named: &[Named], raw: &[String]| -> Vec<String> {
        if named.is_empty() {
            return raw.to_vec();
        }
        named
            .iter()
            .map(|item| {
                if item.name.is_empty() {
                    item.email.clone()
                } else {
                    format!("{} <{}>", item.name, item.email)
                }
            })
            .collect::<Vec<String>>()
    };
    let bare = |named: &[Named], raw: &[String]| -> Vec<String> {
        if named.is_empty() {
            return raw.iter().map(|item| item.to_lowercase()).collect();
        }
        named.iter().map(|item| item.email.clone()).collect()
    };
    Recipients {
        to: display(&to_named, &to_raw),
        cc: display(&cc_named, &cc_raw),
        sender: from_named.first().map(|item| {
            if item.name.is_empty() {
                item.email.clone()
            } else {
                format!("{} <{}>", item.name, item.email)
            }
        }),
        to_bare: bare(&to_named, &to_raw),
        cc_bare: bare(&cc_named, &cc_raw),
    }
}

/// Step 9: was this mail aimed at us, and does the body name us?
///
/// `me` is the mailbox's own address and `profile` the profile the delivery parsed out of `to`;
/// both feed the matching. `system_name` only matters for the shared-domain forms.
#[must_use]
pub fn aimed(
    me: &str,
    profile: &str,
    system_name: &str,
    recipients: &Recipients,
    headers: &Value,
    body: &str,
) -> Aimed {
    if me.is_empty() {
        return Aimed::default();
    }
    let agent_base = base_email(&me.to_lowercase(), system_name);
    let direct_message = recipients.to_bare.len() == 1
        && recipients.cc_bare.is_empty()
        && base_email(&recipients.to_bare[0], system_name) == agent_base;

    let agent_local = local_part(me);
    let mut targets: Vec<String> = vec![agent_local];
    if !profile.is_empty() {
        targets.push(profile.to_string());
    }
    // The display name only counts when the header used one for OUR address.
    for key in ["to", "cc"] {
        let named = addrs(
            headers
                .get(key)
                .and_then(Value::as_str)
                .map(str::trim)
                .unwrap_or(""),
        );
        if let Some(hit) = named.iter().find(|item| {
            !item.name.is_empty() && base_email(&item.email, system_name) == agent_base
        }) {
            targets.push(hit.name.clone());
            break;
        }
    }
    let body_lower = body.to_lowercase();
    let tokens: Vec<&str> = body_lower.split_whitespace().collect();
    let mentioned = targets
        .iter()
        .filter(|target| !target.is_empty())
        .any(|target| {
            let lower = target.to_lowercase();
            body_lower.contains(&format!("@{lower}")) || tokens.contains(&lower.as_str())
        });
    Aimed {
        direct_message,
        mentioned,
    }
}

/// The message this one answers: `in_reply_to` when present, else the **last** `references` entry.
///
/// Parity: `runtime/session-router.ts::parentMessageId` and the shipped Python's `_refs[0]`-based
/// thread root are deliberately different questions — the thread root is the *first* reference, the
/// parent is the *last*. Only the immediate parent may grant a direct reply: a reply to somebody
/// else's mail inside our thread is a thread-level fact, not a direct one.
#[must_use]
pub fn parent_message_id(payload: &Value, headers: &Value) -> String {
    let declared = ["in_reply_to"]
        .iter()
        .find_map(|key| payload.get(*key).and_then(Value::as_str))
        .map(str::to_string)
        .or_else(|| {
            headers
                .get("in-reply-to")
                .and_then(Value::as_str)
                .map(str::to_string)
        })
        .unwrap_or_default();
    let declared = trim_id(&declared);
    if !declared.is_empty() {
        return declared;
    }
    let references = payload
        .get("references")
        .cloned()
        .or_else(|| headers.get("references").cloned())
        .unwrap_or(Value::Null);
    let list = aimail_store::meta::references_of(&references);
    list.last().map(|id| trim_id(id)).unwrap_or_default()
}

/// `<a@b>` → `a@b`, trimmed; the ids travel with brackets and every comparison wants them off.
fn trim_id(value: &str) -> String {
    value
        .trim()
        .trim_start_matches('<')
        .trim_end_matches('>')
        .trim()
        .to_string()
}

/// Steps 4–9 in one call: rewrite the payload's `recipients`/`sender`, add the two facts.
///
/// The payload is the document the model reads, so these land in it rather than beside it — that is
/// what both shipped implementations do, and a host that only forwards `payload` must not lose them.
#[must_use]
pub fn apply(
    payload: &mut Value,
    headers: &Value,
    me: &str,
    profile: &str,
    system_name: &str,
) -> Aimed {
    let block = recipients(payload, headers);
    let body = payload
        .get("body")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let facts = aimed(me, profile, system_name, &block, headers, &body);
    if let Some(object) = payload.as_object_mut() {
        object.insert(
            "recipients".to_string(),
            json!({ "to": block.to, "cc": block.cc }),
        );
        if let Some(sender) = &block.sender {
            object.insert("sender".to_string(), json!(sender));
        }
        object.insert("direct_message".to_string(), json!(facts.direct_message));
        object.insert("mentioned".to_string(), json!(facts.mentioned));
    }
    facts
}

#[cfg(test)]
mod tests {
    #![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

    use super::*;

    #[test]
    fn header_names_become_the_display_form_and_the_bare_list() {
        let named = addrs("Ann Lee <ann@x.test>, bob@y.test");
        assert_eq!(
            named,
            vec![
                Named {
                    name: "Ann Lee".to_string(),
                    email: "ann@x.test".to_string()
                },
                Named {
                    name: "bob".to_string(),
                    email: "bob@y.test".to_string()
                },
            ]
        );
    }

    #[test]
    fn the_shipped_comma_split_is_kept_even_when_a_name_holds_a_comma() {
        // `"Doe, John" <j@x>` splits at the comma like the shipped code: the first part has no `@`
        // and is dropped, the second keeps the address. Reproducing the quirk is the point — a
        // better parser here would be a behaviour change nobody asked for.
        let named = addrs("\"Doe, John <j@x.test>");
        assert_eq!(
            named,
            vec![Named {
                name: "John".to_string(),
                email: "j@x.test".to_string()
            }]
        );
    }

    #[test]
    fn payload_addresses_are_used_when_the_header_names_none() {
        let payload = json!({ "to": ["A@x.test", " b@y.test "], "cc": [] });
        let block = recipients(&payload, &json!({}));
        assert_eq!(block.to, vec!["A@x.test", "b@y.test"]);
        assert_eq!(block.to_bare, vec!["a@x.test", "b@y.test"]);
        assert!(block.cc.is_empty() && block.sender.is_none());
    }

    #[test]
    fn base_email_strips_the_persona_and_keeps_the_shared_system() {
        assert_eq!(
            base_email("support.ql-biopharm.myco@aimail.test", "myco"),
            "ql-biopharm.myco@aimail.test"
        );
        assert_eq!(
            base_email("support.alice@agent.test", ""),
            "alice@agent.test"
        );
        assert_eq!(base_email("no-at", ""), "no-at@");
    }

    #[test]
    fn a_single_to_and_no_cc_is_a_direct_message_even_with_a_persona() {
        let payload = json!({ "to": ["support.alice@agent.test"], "cc": [] });
        let headers = json!({ "to": "Support <support.alice@agent.test>" });
        let block = recipients(&payload, &headers);
        let facts = aimed("alice@agent.test", "alice", "", &block, &headers, "hello");
        assert!(facts.direct_message, "one to, no cc, and it is us");
        assert!(!facts.mentioned);
    }

    #[test]
    fn a_cc_makes_it_a_thread_delivery_not_a_direct_one() {
        let payload = json!({ "to": ["alice@agent.test"], "cc": ["peer@y.test"] });
        let block = recipients(&payload, &json!({}));
        assert!(!aimed("alice@agent.test", "alice", "", &block, &json!({}), "hi").direct_message);
    }

    #[test]
    fn mentioned_matches_at_sign_infix_and_a_standalone_token() {
        let payload = json!({ "to": ["alice@agent.test"], "cc": [] });
        let block = recipients(&payload, &json!({}));
        for body in ["thanks @alice", "alice please look", "@ALICE"] {
            assert!(
                aimed("alice@agent.test", "alice", "", &block, &json!({}), body).mentioned,
                "{body}"
            );
        }
        assert!(
            !aimed(
                "alice@agent.test",
                "alice",
                "",
                &block,
                &json!({}),
                "alices mailbox"
            )
            .mentioned,
            "a token must match whole, not as a prefix"
        );
        // The shipped test is `token in body.split()`: punctuation stays attached, so a colon
        // stops the match. Reproduced, not fixed — the port's job is the shipped behaviour.
        assert!(
            !aimed(
                "alice@agent.test",
                "alice",
                "",
                &block,
                &json!({}),
                "alice: look"
            )
            .mentioned
        );
    }

    #[test]
    fn the_display_name_also_counts_as_a_mention() {
        let payload = json!({ "to": ["alice@agent.test"], "cc": [] });
        let headers = json!({ "to": "Alice Zhang <alice@agent.test>" });
        let block = recipients(&payload, &headers);
        assert!(
            aimed(
                "alice@agent.test",
                "alice",
                "",
                &block,
                &headers,
                "ping @Alice"
            )
            .mentioned
        );
    }

    #[test]
    fn apply_lands_the_block_in_the_payload() {
        let mut payload = json!({ "to": ["alice@agent.test"], "cc": [], "body": "hi @alice" });
        let headers = json!({ "to": "Alice <alice@agent.test>", "from": "Bob <bob@y.test>" });
        let facts = apply(&mut payload, &headers, "alice@agent.test", "alice", "");
        assert!(facts.direct_message && facts.mentioned);
        assert_eq!(
            payload["recipients"]["to"],
            json!(["Alice <alice@agent.test>"])
        );
        assert_eq!(payload["sender"], json!("Bob <bob@y.test>"));
        assert_eq!(payload["direct_message"], json!(true));
    }
}
