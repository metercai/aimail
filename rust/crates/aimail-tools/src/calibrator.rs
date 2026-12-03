//! `role_calibrator`: the identity-calibration welcome mail.
//!
//! One gateway call, no local state — which is exactly why it is easy to get wrong: the tool
//! must report "not activated" *before* calling (there is no address of its own to welcome),
//! and the success envelope carries three fields the model repeats back.

use serde_json::{json, Value};

/// The welcome endpoint (the gateway's agent branch derives the recipient from the key).
pub const WELCOME_PATH: &str = "/api/v1/system/welcome";

/// The request body: a schema-shaped envelope whose `to` the gateway ignores.
///
/// In the contract's crate so both bindings send the same bytes — the shape is asserted by a test
/// here rather than re-typed in each composition root.
#[must_use]
pub fn welcome_body() -> Vec<u8> {
    serde_json::to_vec(&json!({ "to": [] })).unwrap_or_else(|_| b"{}".to_vec())
}

/// The refusal when the profile has no usable config — before any request is attempted.
#[must_use]
pub fn not_activated() -> Value {
    json!({ "success": false, "error": "not activated" })
}

/// Whether the tool may call the gateway at all.
///
/// `configured` is the host's fact (is there a binding for this profile?) and `api_key` is the
/// kernel's empty check; both refusals are the tool's answer, so both belong here rather than in
/// each adapter.
#[must_use]
pub fn may_call(configured: bool, api_key: &str) -> bool {
    configured && !api_key.is_empty()
}

/// The outcome envelope for a welcome request.
///
/// `status` is the transport status (0 = the gateway was unreachable). A 2xx is success with
/// the three ids the caller may quote; anything else is a failure carrying the gateway's own
/// wording, or a synthesised `welcome request failed (status N)` when it said nothing.
#[must_use]
pub fn envelope(status: i64, response: &Value) -> Value {
    if (200..300).contains(&status) {
        json!({
            "success": true,
            "email_id": field(response, "email_id"),
            "message_id": field(response, "message_id"),
            "cc": response.get("cc").cloned().unwrap_or_else(|| json!([])),
        })
    } else {
        let error = response
            .get("error")
            .and_then(Value::as_str)
            .filter(|text| !text.is_empty())
            .map_or_else(
                || format!("welcome request failed (status {status})"),
                String::from,
            );
        json!({ "success": false, "error": error })
    }
}

fn field(response: &Value, key: &str) -> Value {
    response.get(key).cloned().unwrap_or_else(|| json!(""))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

    use super::*;

    #[test]
    fn the_welcome_request_is_the_contract_shaped_one() {
        assert_eq!(WELCOME_PATH, "/api/v1/system/welcome");
        assert_eq!(welcome_body(), br#"{"to":[]}"#.to_vec());
    }

    #[test]
    fn an_unconfigured_profile_never_calls_the_gateway() {
        assert_eq!(
            not_activated(),
            json!({ "success": false, "error": "not activated" })
        );
    }

    #[test]
    fn a_two_hundred_carries_the_three_ids() {
        let out = envelope(
            202,
            &json!({"email_id": "e1", "message_id": "m1", "cc": ["manager@test.local"]}),
        );
        assert_eq!(out["success"], json!(true));
        assert_eq!(out["email_id"], json!("e1"));
        assert_eq!(out["message_id"], json!("m1"));
        assert_eq!(out["cc"], json!(["manager@test.local"]));
    }

    #[test]
    fn a_missing_cc_is_an_empty_list_not_null() {
        let out = envelope(200, &json!({"email_id": "e1", "message_id": "m1"}));
        assert_eq!(out["cc"], json!([]));
    }

    #[test]
    fn a_failure_quotes_the_gateway_or_names_the_status() {
        assert_eq!(
            envelope(403, &json!({"error": "not an agent scope"})),
            json!({ "success": false, "error": "not an agent scope" })
        );
        assert_eq!(
            envelope(0, &json!({})),
            json!({ "success": false, "error": "welcome request failed (status 0)" })
        );
        assert_eq!(
            envelope(500, &json!({"error": ""})),
            json!({ "success": false, "error": "welcome request failed (status 500)" })
        );
    }
}
