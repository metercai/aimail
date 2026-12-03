//! The three contact tools: whitelist management and contact profiles.
//!
//! `manage_contacts` is the tool that taught this migration its lesson: the agent cannot add a
//! whitelist entry itself, it sends an *approval request* to the manager, and the gateway's
//! command handler acts on that mail. So the interesting semantics are the request text and the
//! refusals — a wrong body means a silent non-approval, and a wrong refusal code means the
//! model retries forever.

use serde_json::{json, Value};

/// The whitelist-check endpoint (one composite key, no entry ids).
pub const WHITELIST_CHECK_PATH: &str = "/api/v1/whitelists/check";

/// The whitelist collection endpoint, addressed by `domain_addr` + `value`.
pub const WHITELIST_PATH: &str = "/api/v1/whitelists";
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

/// `GET /api/v1/whitelists/check` addressed the way the shipped client addressed it: the values
/// are interpolated raw (an address's `@` needs no escaping) and `direction` is compared as a
/// string by the gateway.
#[must_use]
pub fn check_path(email: &str, address: &str, direction: &str) -> String {
    format!("{WHITELIST_CHECK_PATH}?domain_addr={email}&value={address}&direction={direction}")
}

/// `GET|PUT|DELETE /api/v1/whitelists` addressed by the composite key, not by entry id.
///
/// The shipped comment on `delete_whitelist_by_value` warns that the admin branch reads this
/// parameter as a *domain*; the tool has always sent the full address anyway, and the answer it
/// gets (404) is part of what the model sees. Behaviour preserved, documented here instead.
#[must_use]
pub fn entry_path(email: &str, address: &str) -> String {
    format!("{WHITELIST_PATH}?domain_addr={email}&value={address}")
}

/// `check`: a 200 whose `whitelisted` is true, otherwise "not in contacts" — the gateway leaks
/// nothing else, and neither does the answer.
#[must_use]
pub fn checked(status: i64, response: &Value, address: &str, direction: &str) -> Value {
    let in_contacts = status == 200
        && response
            .get("whitelisted")
            .and_then(Value::as_bool)
            .unwrap_or(false);
    let found = if in_contacts {
        text(response, "direction").unwrap_or_else(|| direction.to_string())
    } else {
        direction.to_string()
    };
    json!({
        "success": true,
        "in_contacts": in_contacts,
        "direction": found,
        "address": address,
    })
}

/// `add`: the approval request left, or it did not — the note names the manager so the model can
/// tell the user where the request went.
#[must_use]
pub fn approval_sent(status: i64, response: &Value, manager: &str) -> Value {
    if (200..300).contains(&status) {
        json!({
            "success": true,
            "note": format!("Approval request sent to manager ({manager})"),
        })
    } else {
        json!({
            "success": false,
            "error": format!("Failed to send approval request: {}", failure(status, response)),
        })
    }
}

/// `remove`: 204 is success, 404 is "not there" (a different sentence), anything else is a failure.
#[must_use]
pub fn removed(status: i64, response: &Value, address: &str) -> Value {
    if status == 204 {
        json!({ "success": true })
    } else if status == 404 {
        json!({ "success": false, "error": format!("{address} not found in whitelist") })
    } else {
        json!({
            "success": false,
            "error": format!("Failed to remove {address}: {}", failure(status, response)),
        })
    }
}

/// `update`: the new direction is echoed back, because that is what the user asked to change.
#[must_use]
pub fn updated(status: i64, response: &Value, address: &str, direction: &str) -> Value {
    if (200..300).contains(&status) {
        json!({ "success": true, "note": format!("direction updated to {direction}") })
    } else {
        json!({
            "success": false,
            "error": format!("Failed to update {address}: {}", failure(status, response)),
        })
    }
}

/// The gateway's own wording for a failure, or the one a user has always seen when it said nothing.
fn failure(status: i64, response: &Value) -> String {
    text(response, "error")
        .or_else(|| text(response, "detail"))
        .unwrap_or_else(|| format!("HTTP {status}"))
}

fn text(response: &Value, key: &str) -> Option<String> {
    response
        .get(key)
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
        .map(String::from)
}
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

    #[test]
    fn the_whitelist_paths_are_the_shipped_ones() {
        assert_eq!(
            check_path("me@x", "a@x", "from"),
            "/api/v1/whitelists/check?domain_addr=me@x&value=a@x&direction=from"
        );
        assert_eq!(
            entry_path("me@x", "a@x"),
            "/api/v1/whitelists?domain_addr=me@x&value=a@x"
        );
    }

    #[test]
    fn a_check_reports_the_entry_direction_only_when_it_found_one() {
        assert_eq!(
            checked(
                200,
                &json!({"whitelisted": true, "direction": "to"}),
                "a@x",
                "from"
            ),
            json!({"success": true, "in_contacts": true, "direction": "to", "address": "a@x"})
        );
        assert_eq!(
            checked(200, &json!({"whitelisted": false}), "a@x", "from")["direction"],
            json!("from")
        );
        // A non-200 is "not in contacts" even if the body claims otherwise.
        assert_eq!(
            checked(404, &json!({"whitelisted": true}), "a@x", "all")["in_contacts"],
            json!(false)
        );
    }

    #[test]
    fn removal_tells_absent_from_failed() {
        assert_eq!(removed(204, &json!({}), "a@x"), json!({"success": true}));
        assert_eq!(
            removed(404, &json!({}), "a@x"),
            json!({"success": false, "error": "a@x not found in whitelist"})
        );
        assert_eq!(
            removed(500, &json!({"detail": "boom"}), "a@x"),
            json!({"success": false, "error": "Failed to remove a@x: boom"})
        );
        assert_eq!(
            removed(502, &json!({}), "a@x")["error"],
            json!("Failed to remove a@x: HTTP 502")
        );
    }

    #[test]
    fn the_approval_and_the_update_quote_the_gateway() {
        assert_eq!(
            approval_sent(202, &json!({}), "m@x"),
            json!({"success": true, "note": "Approval request sent to manager (m@x)"})
        );
        assert_eq!(
            approval_sent(403, &json!({"error": "sender mismatch"}), "m@x"),
            json!({"success": false, "error": "Failed to send approval request: sender mismatch"})
        );
        assert_eq!(
            updated(200, &json!({}), "a@x", "to"),
            json!({"success": true, "note": "direction updated to to"})
        );
        assert_eq!(
            updated(422, &json!({"detail": "bad"}), "a@x", "to"),
            json!({"success": false, "error": "Failed to update a@x: bad"})
        );
    }
}

/// One gateway call an intent resolves to: method, path and the bytes to sign.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Call {
    /// `GET` | `POST` | `PUT` | `DELETE`.
    pub method: &'static str,
    /// Path with its query string, exactly as it goes on the wire.
    pub path: String,
    /// Body bytes; `None` for the calls the gateway reads from the query alone.
    pub body: Option<Vec<u8>>,
}

/// The request an intent issues.
///
/// In this crate, not in each binding, for the same reason the envelopes are: the path, the query
/// parameter names and the command-carrying body are what the gateway keys on, and a second copy of
/// them is a second place for them to drift. (`/api/v1/send` is spelled here rather than imported
/// because this crate must not depend on the transport — the constant is pinned by a test below.)
#[must_use]
pub fn call_for(intent: &ContactIntent, email: &str) -> Call {
    match intent {
        ContactIntent::Check { address, direction } => Call {
            method: "GET",
            path: check_path(email, address, direction),
            body: None,
        },
        ContactIntent::RequestApproval { to, subject, body } => Call {
            method: "POST",
            path: "/api/v1/send".to_string(),
            body: Some(
                serde_json::to_vec(&json!({
                    "to": to,
                    "subject": subject,
                    "markdown": body,
                }))
                .unwrap_or_default(),
            ),
        },
        ContactIntent::Remove { address } => Call {
            method: "DELETE",
            path: entry_path(email, address),
            body: None,
        },
        ContactIntent::Update { address, direction } => Call {
            method: "PUT",
            path: entry_path(email, address),
            body: Some(serde_json::to_vec(&json!({ "direction": direction })).unwrap_or_default()),
        },
    }
}

/// The answer for the request [`call_for`] returned.
#[must_use]
pub fn finish(intent: &ContactIntent, status: i64, response: &Value, manager: &str) -> Value {
    match intent {
        ContactIntent::Check { address, direction } => {
            checked(status, response, address, direction)
        }
        ContactIntent::RequestApproval { .. } => approval_sent(status, response, manager),
        ContactIntent::Remove { address } => removed(status, response, address),
        ContactIntent::Update { address, direction } => {
            updated(status, response, address, direction)
        }
    }
}

#[cfg(test)]
mod call_tests {
    #![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

    use super::*;

    fn intent(action: &str, address: &str, direction: &str) -> ContactIntent {
        manage_contacts(action, address, direction, "", true, "m@x", "me@x").expect("valid")
    }

    #[test]
    fn each_action_issues_the_request_the_gateway_expects() {
        let check = call_for(&intent("check", "a@x", "to"), "me@x");
        assert_eq!(check.method, "GET");
        assert_eq!(
            check.path,
            "/api/v1/whitelists/check?domain_addr=me@x&value=a@x&direction=to"
        );
        assert!(check.body.is_none());

        let add = call_for(&intent("add", "a@x", "from"), "me@x");
        assert_eq!(add.method, "POST");
        assert_eq!(add.path, "/api/v1/send");
        let payload: Value = serde_json::from_slice(&add.body.expect("body")).expect("json");
        assert_eq!(payload["to"], json!("m@x"));
        assert_eq!(payload["subject"], json!("[AIMail] Contact request: a@x"));
        assert_eq!(
            payload["markdown"],
            json!(approval_request_body("me@x", "a@x", "from", ""))
        );

        let remove = call_for(&intent("remove", "a@x", "all"), "me@x");
        assert_eq!(remove.method, "DELETE");
        assert_eq!(remove.path, "/api/v1/whitelists?domain_addr=me@x&value=a@x");

        let update = call_for(&intent("update", "a@x", "from"), "me@x");
        assert_eq!(update.method, "PUT");
        assert_eq!(update.path, "/api/v1/whitelists?domain_addr=me@x&value=a@x");
        assert_eq!(
            serde_json::from_slice::<Value>(&update.body.expect("body")).expect("json"),
            json!({ "direction": "from" })
        );
    }

    #[test]
    fn finish_reads_the_intent_it_was_given() {
        let check = intent("check", "a@x", "to");
        assert_eq!(
            finish(
                &check,
                200,
                &json!({"whitelisted": true, "direction": "to"}),
                "m@x"
            ),
            json!({"success": true, "in_contacts": true, "direction": "to", "address": "a@x"})
        );
        let add = intent("add", "a@x", "from");
        assert_eq!(
            finish(&add, 201, &json!({}), "m@x")["note"],
            json!("Approval request sent to manager (m@x)")
        );
        let remove = intent("remove", "a@x", "all");
        assert_eq!(
            finish(&remove, 204, &json!({}), "m@x"),
            json!({"success": true})
        );
        let update = intent("update", "a@x", "to");
        assert_eq!(
            finish(&update, 200, &json!({}), "m@x")["note"],
            json!("direction updated to to")
        );
    }
}
