//! The conformance entry point: run one vector case by name.
//!
//! `aimail-conformance/vectors/tools.json` holds cases produced by the **shipped Python**; the
//! runner (`cargo xtask vectors`) feeds each case's `input` through [`run_case`] and compares
//! the result with the `expected` the Python produced. Keeping the dispatch here means the
//! same table serves a Rust host, a Python host and, later, the TypeScript one — the vectors
//! are the contract, not this file.
//!
//! Results are wrapped so a case can never be ambiguous: `{"value": …}` for an answer,
//! `{"refusal": …}` for a documented refusal envelope. A refusal is a behaviour, so it is
//! compared like any other output.

use serde_json::{json, Value};

use crate::{address, board, calibrator, contacts, ids, search, send, summary};

/// Run one case. `input` is the case's argument object.
///
/// Unknown kinds answer with a refusal naming the kind — a vector that no code runs must be
/// red, never a silent pass.
#[must_use]
pub fn run_case(kind: &str, input: &Value) -> Value {
    let value = match kind {
        "sanitize_message_id" => json!({
            "value": ids::sanitize_message_id(text(input, "message_id"))
        }),
        "meta_rel_path" => json!({
            "value": opt_string(ids::meta_rel_path(text(input, "message_id")))
        }),
        "thread_rel_path" => json!({
            "value": opt_string(ids::thread_rel_path(text(input, "message_id")))
        }),
        "message_id_header" => json!({
            "value": ids::message_id_header(text(input, "hex"), text(input, "domain"))
        }),
        "thread_id_of" => json!({
            "value": ids::thread_id_of(
                input.get("stored").and_then(Value::as_str),
                text(input, "message_id"),
            )
        }),
        "references_of" => json!({
            "value": ids::references_of(input.get("references").unwrap_or(&Value::Null))
        }),
        "board_id" => json!({
            "value": board::board_id_of(text(input, "address"))
        }),
        "board_normalize" => match board::normalize_board(text(input, "handle")) {
            Ok(id) => json!({ "value": { "id": id, "error": "" } }),
            Err(error) => json!({ "value": { "id": "", "error": error } }),
        },
        "quote" => json!({
            "value": board::quote(text(input, "input"))
        }),
        "board_request" => board_request(input),
        "search_validate" => {
            let limit = input.get("limit");
            match search::validate(
                text(input, "scope"),
                text(input, "since"),
                text(input, "until"),
                text(input, "from"),
                limit,
                text(input, "query"),
            ) {
                Ok(query) => json!({
                    "value": {
                        "scope": query.scope,
                        "since": query.since,
                        "until": query.until,
                        "from": query.from,
                        "limit": query.limit,
                        "words": query.words,
                        "fts_safe": search::is_fts_safe(&query.words),
                    }
                }),
                Err(envelope) => json!({ "refusal": envelope }),
            }
        }
        "fts_query" => json!({
            "value": search::fts_query(&words(input, "words"))
        }),
        "make_snippet" => json!({
            "value": search::make_snippet(
                text(input, "text"),
                &words(input, "words"),
                input.get("width").and_then(Value::as_u64).unwrap_or(90) as usize,
            )
        }),
        "norm_to_json" => json!({
            "value": search::norm_to_json(input.get("value").unwrap_or(&Value::Null))
        }),
        "match_of" => {
            let (matched_in, snippet) = search::match_of(
                &words(input, "words"),
                text(input, "subject"),
                text(input, "body"),
                text(input, "att_text"),
            );
            json!({ "value": { "matched_in": matched_in, "snippet": snippet } })
        }
        "is_text_attachment" => json!({
            "value": search::is_text_attachment(
                text(input, "extension"),
                input.get("size").and_then(Value::as_u64).unwrap_or(0),
            )
        }),
        "is_date" => json!({ "value": search::is_date(text(input, "date")) }),
        "clamp_limit" => json!({ "value": search::clamp_limit(input.get("limit")) }),
        "send_wire_to" => json!({
            "value": send::wire_to(input.get("to").unwrap_or(&Value::Null))
        }),
        "send_cc" => json!({
            "value": match send::cc_list(input.get("cc").unwrap_or(&Value::Null)) {
                Some(list) => Value::Array(list.into_iter().map(Value::String).collect()),
                None => Value::Null,
            }
        }),
        "sender_of" => json!({
            "value": send::sender_of(
                text(input, "base_email"),
                input.get("stored_persona").and_then(Value::as_str),
                input.get("current_persona").and_then(Value::as_str),
                input.get("persona_approved").and_then(Value::as_bool).unwrap_or(false),
            )
        }),
        "welcome_envelope" => json!({
            "value": match input.get("status").and_then(Value::as_i64) {
                Some(status) => calibrator::envelope(status, input.get("response").unwrap_or(&Value::Null)),
                // No status at all: the profile never reached the gateway.
                None => calibrator::not_activated(),
            }
        }),
        "address_tool" => address_tool(input),
        "summary_validate" => validate_summary(input),
        "summary_read" => json!({
            "value": summary::read_envelope(
                text(input, "thread_id"),
                input.get("thread_file").filter(|file| file.is_object()),
            )
        }),
        "manage_contacts" => manage_contacts(input),
        "approval_request_body" => json!({
            "value": contacts::approval_request_body(
                text(input, "email"),
                text(input, "address"),
                text(input, "direction"),
                text(input, "description"),
            )
        }),
        "contact_profile_by_name" => {
            let candidates: Vec<(String, Option<Value>)> = input
                .get("candidates")
                .and_then(Value::as_array)
                .map(|entries| {
                    entries
                        .iter()
                        .map(|entry| {
                            (
                                entry
                                    .get("address")
                                    .and_then(Value::as_str)
                                    .unwrap_or("")
                                    .to_string(),
                                entry.get("profile").cloned(),
                            )
                        })
                        .collect()
                })
                .unwrap_or_default();
            json!({ "value": contacts::profile_by_name(text(input, "name"), &candidates) })
        }
        other => {
            return json!({ "refusal": { "error": format!("no such case kind: {other}") } });
        }
    };
    value
}

fn address_tool(input: &Value) -> Value {
    let view = address::View {
        active: input
            .get("active")
            .filter(|value| value.is_object())
            .map(|value| address::Binding {
                api_key: text(value, "api_key").to_string(),
                system_id: text(value, "system_id").to_string(),
                email: text(value, "email").to_string(),
                path: text(value, "path").to_string(),
                paused: value
                    .get("paused")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
            }),
        archived_path: text(input, "archived_path").to_string(),
        single_address_host: input
            .get("single_address_host")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        other_active_emails: words(input, "other_active_emails"),
    };
    let request = address::Request {
        action: text(input, "action").to_string(),
        email: text(input, "email").to_string(),
        code: text(input, "code").to_string(),
        gateway_url: text(input, "gateway_url").to_string(),
    };
    let pointer = input.get("pointer").cloned().unwrap_or_else(|| json!({}));
    let pointer_written = pointer
        .get("written")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let pointer_path = text(&pointer, "path").to_string();
    let store = input.get("store").cloned().unwrap_or_else(|| json!({}));
    let store_success = store
        .get("success")
        .and_then(Value::as_bool)
        .unwrap_or(true);
    let store_reason = text(&store, "reason").to_string();
    let store_path = text(&store, "path").to_string();
    let store_archived = text(&store, "archived").to_string();
    let store_detail = store.get("detail").and_then(Value::as_str);

    match address::decide(&request, &view, text(input, "env_gateway_url")) {
        address::Decision::Refuse(envelope) => json!({ "refusal": envelope }),
        address::Decision::Activate {
            email,
            code,
            gateway_url,
        } => {
            json!({ "value": { "kind": "activate", "email": email, "code": code, "gateway_url": gateway_url } })
        }
        address::Decision::AlreadyBound {
            email,
            system_id,
            path,
        } => json!({
            "value": address::already_bound(
                &email,
                &system_id,
                &path,
                pointer_written,
                &pointer_path,
            )
        }),
        address::Decision::Restore { email, .. } => {
            if !store_success {
                return json!({ "value": address::restore_failed(&email, &store_reason, &store_path) });
            }
            let restored_email = text(&store, "restored_email");
            if restored_email.to_lowercase() != email {
                return json!({ "value": address::restore_email_mismatch(&email, &store_path) });
            }
            json!({
                "value": address::restored(
                    &email,
                    text(&store, "system_id"),
                    &store_path,
                    pointer_written,
                    &pointer_path,
                )
            })
        }
        address::Decision::Pause { email } => json!({
            "value": address::paused(
                &email,
                store_success,
                &store_reason,
                &store_path,
                store_detail,
            )
        }),
        address::Decision::Resume { email } => json!({
            "value": address::resumed(
                &email,
                store_success,
                &store_reason,
                &store_path,
                store_detail,
            )
        }),
        address::Decision::Unbind { email } => {
            let pointer_outcome = input
                .get("pointer_clear")
                .cloned()
                .unwrap_or_else(|| json!({}));
            json!({
                "value": address::unbound(
                    &email,
                    &address::UnbindFacts {
                        success: store_success,
                        reason: &store_reason,
                        path: &store_path,
                        archived: &store_archived,
                        detail: store_detail,
                        pointer_cleared: pointer_outcome
                            .get("cleared")
                            .and_then(Value::as_bool)
                            .unwrap_or(false),
                        pointer_path: text(&pointer_outcome, "path"),
                    },
                )
            })
        }
    }
}

fn validate_summary(input: &Value) -> Value {
    let candidate = input.get("summary").unwrap_or(&Value::Null);
    match summary::validate_write(
        text(input, "message_id"),
        candidate,
        text(input, "thread_id"),
        text(input, "now"),
    ) {
        Ok(summary::SummaryWrite::Delete { thread_id }) => json!({
            "value": { "kind": "delete", "thread_id": thread_id }
        }),
        Ok(summary::SummaryWrite::Store {
            thread_id,
            summary,
            updated_at,
        }) => json!({
            "value": {
                "kind": "store",
                "thread_id": thread_id,
                "summary": summary,
                "updated_at": updated_at,
            }
        }),
        Err(envelope) => json!({ "refusal": envelope }),
    }
}

fn manage_contacts(input: &Value) -> Value {
    let outcome = contacts::manage_contacts(
        text(input, "action"),
        text(input, "address"),
        text(input, "direction"),
        text(input, "description"),
        input
            .get("configured")
            .and_then(Value::as_bool)
            .unwrap_or(true),
        text(input, "manager_address"),
        text(input, "email"),
    );
    match outcome {
        Ok(contacts::ContactIntent::Check { address, direction }) => {
            json!({ "value": { "kind": "check", "address": address, "direction": direction } })
        }
        Ok(contacts::ContactIntent::RequestApproval { to, subject, body }) => json!({
            "value": { "kind": "approval", "to": to, "subject": subject, "body": body }
        }),
        Ok(contacts::ContactIntent::Remove { address }) => {
            json!({ "value": { "kind": "remove", "address": address } })
        }
        Ok(contacts::ContactIntent::Update { address, direction }) => json!({
            "value": { "kind": "update", "address": address, "direction": direction }
        }),
        Err(envelope) => json!({ "refusal": envelope }),
    }
}

fn board_request(input: &Value) -> Value {
    let tool = text(input, "tool");
    let args = input.get("args").cloned().unwrap_or_else(|| json!({}));
    let board_handle = text(&args, "board");
    let member = text(&args, "member");
    let outcome = match tool {
        "board_status" => board::status(board_handle, member),
        "board_task_list" => board::task_list(
            board_handle,
            text(&args, "status"),
            text(&args, "assignee"),
            member,
        ),
        "board_task_show" => board::task_show(board_handle, text(&args, "task_id"), member),
        "board_heartbeat" => board::heartbeat(
            board_handle,
            text(&args, "task_id"),
            text(&args, "note"),
            member,
        ),
        "board_members" => board::members(board_handle, text(&args, "email"), member),
        "board_roles" => board::roles(board_handle, text(&args, "role"), member),
        other => {
            return json!({ "refusal": board::error_envelope(&format!("no such board tool: {other}")) });
        }
    };
    match outcome {
        Ok(request) => json!({
            "value": { "method": request.method, "path": request.path, "body": request.body }
        }),
        Err(message) => json!({ "refusal": board::error_envelope(&message) }),
    }
}

fn text<'a>(value: &'a Value, key: &str) -> &'a str {
    value.get(key).and_then(Value::as_str).unwrap_or("")
}

fn words(value: &Value, key: &str) -> Vec<String> {
    value
        .get(key)
        .and_then(Value::as_array)
        .map(|entries| {
            entries
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

fn opt_string(value: Option<String>) -> Value {
    value.map_or(Value::Null, Value::String)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

    use super::*;

    #[test]
    fn every_wrapped_answer_has_exactly_one_outcome_key() {
        let cases = [
            ("sanitize_message_id", json!({"message_id": "<a@b>"})),
            ("board_normalize", json!({"handle": "t_1"})),
            ("search_validate", json!({"scope": "inbox"})),
            (
                "summary_validate",
                json!({"message_id": " ", "summary": "x"}),
            ),
            ("board_request", json!({"tool": "nope"})),
        ];
        for (kind, input) in cases {
            let outcome = run_case(kind, &input);
            let object = outcome.as_object().expect("an object");
            assert_eq!(object.len(), 1, "{kind}: {outcome}");
            assert!(
                object.contains_key("value") || object.contains_key("refusal"),
                "{kind}: {outcome}"
            );
        }
    }

    #[test]
    fn an_unknown_kind_is_a_refusal_never_a_pass() {
        let outcome = run_case("not_a_case", &json!({}));
        assert!(outcome.get("refusal").is_some(), "{outcome}");
    }

    #[test]
    fn the_board_request_wrapper_carries_the_wire_shape() {
        let outcome = run_case(
            "board_request",
            &json!({
                "tool": "board_status",
                "args": {"board": "xk9mp2q.a2a@mail.example.com", "member": "a@b.c"}
            }),
        );
        let value = &outcome["value"];
        assert_eq!(value["method"], json!("GET"));
        assert!(value["path"]
            .as_str()
            .expect("path is a string")
            .ends_with("/status?email=a%40b.c"));
    }
}
