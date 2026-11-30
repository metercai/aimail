//! The three contact tools: whitelist management and contact profiles.
//!
//! `manage_contacts` is the tool that taught this migration its lesson: the agent cannot add a
//! whitelist entry itself, it sends an *approval request* to the manager, and the gateway's
//! command handler acts on that mail. So the interesting semantics are the request text and the
//! refusals — a wrong body means a silent non-approval, and a wrong refusal code means the
//! model retries forever.

use serde_json::{json, Value};

/// What a validated `manage_contacts` call does on the gateway.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ContactIntent {
    /// Ask whether an address is on this profile's whitelist.
    Check {
        /// Address to test.
        address: String,
        /// `from` | `to` | `all`.
        direction: String,
    },
    /// Mail the manager an approval request (the agent may not edit the whitelist itself).
    RequestApproval {
        /// Manager address the request goes to.
        to: String,
        /// Exact subject the command handler triggers on.
        subject: String,
        /// Exact body carrying the command and the approval instructions.
        body: String,
    },
    /// Remove an address from the whitelist.
    Remove {
        /// Address to remove.
        address: String,
    },
    /// Change an existing entry's direction.
    Update {
        /// Address whose direction changes.
        address: String,
        /// The new direction.
        direction: String,
    },
}

/// Validate a `manage_contacts` call and say what it means.
///
/// `configured` is whether the profile has an aimail config at all; `manager_address` is the
/// profile's manager (empty when it has none). Both are read by the caller — this function does
/// no I/O.
///
/// # Errors
///
/// The shipped envelope `{"success": false, "error": …}`. The wording is user-facing and is
/// pinned by the vectors: users have pasted these strings into bug reports.
pub fn manage_contacts(
    action: &str,
    address: &str,
    direction: &str,
    description: &str,
    configured: bool,
    manager_address: &str,
    email: &str,
) -> Result<ContactIntent, Value> {
    if !configured {
        return Err(refusal("aimail not configured for this profile"));
    }
    match action {
        "check" => {
            if address.is_empty() {
                return Err(refusal("address is required for check"));
            }
            Ok(ContactIntent::Check {
                address: address.to_string(),
                direction: direction.to_string(),
            })
        }
        "add" => {
            if address.is_empty() {
                return Err(refusal("address is required for add"));
            }
            if manager_address.is_empty() {
                return Err(refusal(
                    "No manager_address configured — cannot send approval request",
                ));
            }
            Ok(ContactIntent::RequestApproval {
                to: manager_address.to_string(),
                subject: format!("[AIMail] Contact request: {address}"),
                body: approval_request_body(email, address, direction, description),
            })
        }
        "remove" => {
            if address.is_empty() {
                return Err(refusal("address is required for remove"));
            }
            Ok(ContactIntent::Remove {
                address: address.to_string(),
            })
        }
        "update" => {
            if address.is_empty() {
                return Err(refusal("address is required for update"));
            }
            if direction.is_empty() {
                return Err(refusal("direction is required for update"));
            }
            Ok(ContactIntent::Update {
                address: address.to_string(),
                direction: direction.to_string(),
            })
        }
        other => Err(refusal(&format!("Unknown action: {other}"))),
    }
}

/// The approval-request body, byte for byte.
///
/// The last two lines are a command the gateway parses: `[CMD] add contact` as the subject and
/// `add <addr> to my contacts with direction=<d>` in the body. A reformatted body is a request
/// the manager's reply cannot approve.
#[must_use]
pub fn approval_request_body(
    email: &str,
    address: &str,
    direction: &str,
    description: &str,
) -> String {
    let description_line = if description.is_empty() {
        String::new()
    } else {
        format!("\ndescription: {description}")
    };
    format!(
        "Please add {address} to {email}'s contacts with direction={direction}.{description_line}\n\n\
         To approve, reply to this email with the subject set exactly to:\n\
         [CMD] add contact\n\
         and the body:\n\
         add {address} to my contacts with direction={direction}"
    )
}

fn refusal(message: &str) -> Value {
    json!({ "success": false, "error": message })
}

/// `contact_profile` with neither address nor name: refused, before any lookup.
#[must_use]
pub fn profile_needs_a_key() -> Value {
    json!({ "address": "", "profile": null, "error": "address or name required" })
}

/// `contact_profile` on a profile with no aimail config: an empty answer, no error.
#[must_use]
pub fn profile_unconfigured(address: &str) -> Value {
    json!({ "address": address, "profile": null })
}

/// `contact_profile` looked up by exact address. A miss is `profile: null`, not an error.
#[must_use]
pub fn profile_by_address(address: &str, profile: Option<&Value>) -> Value {
    match profile {
        Some(found) => json!({ "address": address, "profile": found }),
        None => json!({ "address": address, "profile": null }),
    }
}

/// `contact_profile` looked up by name: none, exactly one, or ambiguous.
///
/// Ambiguity is reported with the candidate addresses and **no** profile: picking one would be
/// a guess, and the model can ask again with an address.
#[must_use]
pub fn profile_by_name(name: &str, candidates: &[(String, Option<Value>)]) -> Value {
    match candidates {
        [] => json!({ "address": "", "profile": null, "searched_name": name }),
        [(address, profile)] => json!({ "address": address, "profile": profile }),
        many => json!({
            "ambiguous": true,
            "candidates": many
                .iter()
                .map(|(address, _)| json!(address))
                .collect::<Vec<Value>>(),
        }),
    }
}

/// `set_contact_profile` on a profile with no config.
#[must_use]
pub fn profile_store_unconfigured() -> Value {
    json!({ "success": false, "error": "no profile config" })
}

#[cfg(test)]
mod tests {
    #![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

    use super::*;

    fn configured() -> bool {
        true
    }

    #[test]
    fn an_unconfigured_profile_refuses_every_action_first() {
        for action in ["check", "add", "remove", "update"] {
            let error = manage_contacts(action, "a@x", "all", "", false, "m@x", "me@x")
                .expect_err("unconfigured");
            assert_eq!(
                error["error"],
                json!("aimail not configured for this profile")
            );
        }
    }

    #[test]
    fn each_action_names_the_argument_it_needs() {
        for action in ["check", "remove", "update"] {
            let error = manage_contacts(action, "", "all", "", configured(), "m@x", "me@x")
                .expect_err("no address");
            assert_eq!(
                error["error"],
                json!(format!("address is required for {action}"))
            );
        }
        let error = manage_contacts("update", "a@x", "", "", configured(), "m@x", "me@x")
            .expect_err("no direction");
        assert_eq!(error["error"], json!("direction is required for update"));
        let error = manage_contacts("frobnicate", "a@x", "all", "", configured(), "m@x", "me@x")
            .expect_err("unknown");
        assert_eq!(error["error"], json!("Unknown action: frobnicate"));
    }

    #[test]
    fn adding_without_a_manager_is_refused_not_guessed() {
        let error = manage_contacts("add", "a@x", "all", "", configured(), "", "me@x")
            .expect_err("no manager");
        assert_eq!(
            error["error"],
            json!("No manager_address configured — cannot send approval request")
        );
    }

    #[test]
    fn the_approval_request_carries_the_command_the_gateway_parses() {
        let intent = manage_contacts(
            "add",
            "bob@example.com",
            "from",
            "works with us",
            configured(),
            "manager@example.com",
            "agent@example.com",
        )
        .expect("valid");
        let ContactIntent::RequestApproval { to, subject, body } = intent else {
            panic!("add must ask the manager");
        };
        assert_eq!(to, "manager@example.com");
        assert_eq!(subject, "[AIMail] Contact request: bob@example.com");
        assert_eq!(
            body,
            "Please add bob@example.com to agent@example.com's contacts with \
             direction=from.\ndescription: works with us\n\n\
             To approve, reply to this email with the subject set exactly to:\n\
             [CMD] add contact\n\
             and the body:\n\
             add bob@example.com to my contacts with direction=from"
        );
    }

    #[test]
    fn the_approval_request_omits_the_description_line_when_there_is_none() {
        let body = approval_request_body("agent@example.com", "bob@example.com", "all", "");
        assert!(!body.contains("description:"));
        assert!(body.starts_with("Please add bob@example.com to agent@example.com's contacts with direction=all.\n\nTo approve,"));
    }

    #[test]
    fn check_and_remove_pass_the_arguments_through() {
        assert_eq!(
            manage_contacts("check", "a@x", "to", "", configured(), "m@x", "me@x").expect("ok"),
            ContactIntent::Check {
                address: "a@x".to_string(),
                direction: "to".to_string()
            }
        );
        assert_eq!(
            manage_contacts("remove", "a@x", "all", "", configured(), "m@x", "me@x").expect("ok"),
            ContactIntent::Remove {
                address: "a@x".to_string()
            }
        );
    }

    #[test]
    fn profile_lookups_shape_their_answers() {
        assert_eq!(
            profile_needs_a_key()["error"],
            json!("address or name required")
        );
        assert_eq!(
            profile_unconfigured("a@x"),
            json!({ "address": "a@x", "profile": null })
        );
        assert_eq!(
            profile_by_address("a@x", Some(&json!({"name": "Ann"}))),
            json!({ "address": "a@x", "profile": {"name": "Ann"} })
        );
        assert_eq!(
            profile_by_address("a@x", None),
            json!({ "address": "a@x", "profile": null })
        );
        assert_eq!(
            profile_by_name("Ann", &[]),
            json!({ "address": "", "profile": null, "searched_name": "Ann" })
        );
        let one = vec![("a@x".to_string(), Some(json!({"name": "Ann"})))];
        assert_eq!(
            profile_by_name("Ann", &one),
            json!({ "address": "a@x", "profile": {"name": "Ann"} })
        );
        let many = vec![
            ("a@x".to_string(), None),
            ("b@x".to_string(), Some(json!({"name": "Ann"}))),
        ];
        assert_eq!(
            profile_by_name("Ann", &many),
            json!({ "ambiguous": true, "candidates": ["a@x", "b@x"] })
        );
        assert_eq!(
            profile_store_unconfigured(),
            json!({ "success": false, "error": "no profile config" })
        );
    }
}
