//! `aimail_address`: the mailbox lifecycle decision table.
//!
//! Four actions, and the interesting part is the **order** of the refusals — a wrong order
//! spends an activation code that cannot be re-issued:
//!
//! 1. `bad-action` / `missing-email` before anything is read;
//! 2. no code and an active local binding that still carries a key is `already_bound`;
//! 3. no code and an archived binding is `code_required` — archives are never a local restore
//!    source;
//! 4. a supplied code always goes to the Gateway (renewal, key rotation, authoritative state),
//!    but on a single-address host an active binding for a *different* address is refused
//!    **before** the code is spent (`SINGLE_ADDRESS_HOST`);
//! 5. no code at all and no local binding is `NO_ACTIVATION_CONTEXT`, not a gateway error.
//!
//! The store and the host supply the facts ([`View`]); this module supplies the decision and
//! the exact envelope. That split is what makes the table testable: every branch below has a
//! vector produced by the shipped Python.

use serde_json::{json, Value};

/// The four lifecycle actions.
pub const ACTIONS: [&str; 4] = ["bind", "pause", "resume", "unbind"];

/// The active binding's local facts, as the store reports them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Binding {
    /// Local `AgentSystemId` (what the aggregate stream authorizes).
    pub system_id: String,
    /// The address the file belongs to (compared lowercased).
    pub email: String,
    /// Absolute path of the active binding file.
    pub path: String,
    /// The local receive flag.
    pub paused: bool,
}

/// Everything the decision needs from outside: the local traces and the host's address model.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct View {
    /// Active binding, if any.
    pub active: Option<Binding>,
    /// Path of the archived binding, if one exists (empty when not).
    pub archived_path: String,
    /// The host says it carries exactly one mailbox.
    pub single_address_host: bool,
    /// Active bindings for *other* addresses (only read on a single-address host).
    pub other_active_emails: Vec<String>,
}

/// The arguments, already strings.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Request {
    /// `bind` | `pause` | `resume` | `unbind` (case and surrounding space tolerated).
    pub action: String,
    /// The address this acts on.
    pub email: String,
    /// One-time activation code (bind only).
    pub code: String,
    /// Gateway URL from the call.
    pub gateway_url: String,
}

/// What to do. A refusal is a value, because it *is* the tool's answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Decision {
    /// Answer with this object and touch nothing.
    Refuse(Value),
    /// bind mode ①: a local key exists. Write (or heal) the profile pointer only.
    AlreadyBound {
        /// Lowercased address.
        email: String,
        /// System id the pointer carries.
        system_id: String,
        /// Path of the existing binding file.
        path: String,
    },
    /// bind mode ②: redeem `code` against the cloud.
    Activate {
        /// Lowercased address.
        email: String,
        /// The code, stripped.
        code: String,
        /// Gateway URL (call argument, else the environment).
        gateway_url: String,
    },
    /// Flip the paused flag on the active binding (purely local).
    Pause {
        /// Lowercased address.
        email: String,
    },
    /// Flip the paused flag back and let the host hot-add the binding.
    Resume {
        /// Lowercased address.
        email: String,
    },
    /// Archive the binding and clear this profile's pointer.
    Unbind {
        /// Lowercased address.
        email: String,
    },
}

/// Decide what `aimail_address` does.
///
/// `environment_gateway_url` is `AIMAIL_GW_URL`, used only when the call passed no URL —
/// exactly as the shipped tool does.
#[must_use]
pub fn decide(request: &Request, view: &View, environment_gateway_url: &str) -> Decision {
    let action = request.action.trim().to_lowercase();
    let email = request.email.trim().to_lowercase();
    if !ACTIONS.contains(&action.as_str()) {
        return Decision::Refuse(json!({
            "success": false,
            "action": action,
            "reason": "bad-action",
            "error": "action must be one of bind|pause|resume|unbind",
        }));
    }
    if email.is_empty() {
        return Decision::Refuse(json!({
            "success": false,
            "action": action,
            "reason": "missing-email",
            "error": "email is required — the mailbox this acts on",
        }));
    }

    if action == "bind" {
        let has_code = !request.code.trim().is_empty();
        if !has_code {
            if let Some(active) = &view.active {
                return Decision::AlreadyBound {
                    email,
                    system_id: active.system_id.clone(),
                    path: active.path.clone(),
                };
            }
            if !view.archived_path.is_empty() {
                return Decision::Refuse(json!({
                    "success": false,
                    "action": "bind",
                    "reason": "code_required",
                    "error_code": "CODE_REQUIRED",
                    "error": "this address is unbound locally; request an activation code from \
                              the manager and bind again — archived bindings cannot be restored \
                              without the Gateway",
                    "retryable": false,
                    "email": email,
                }));
            }
        }
        if view.single_address_host && !view.other_active_emails.is_empty() {
            let existing = view
                .other_active_emails
                .first()
                .cloned()
                .unwrap_or_default();
            return Decision::Refuse(json!({
                "success": false,
                "action": "bind",
                "reason": "second-address",
                "error_code": "SINGLE_ADDRESS_HOST",
                // Contract C18: name the first unmet layer of §11.2.
                "failed": "wake",
                "error": format!(
                    "this is a single-address host and it already carries another mailbox ({existing})"
                ),
                "hint": "unbind the current mailbox first, or run on a multi-address host; \
                         the activation code was NOT consumed",
                "retryable": false,
                "email": email,
                "existing_emails": view.other_active_emails.clone(),
            }));
        }
        if !has_code {
            return Decision::Refuse(json!({
                "success": false,
                "action": "bind",
                "reason": "not-bound",
                "error_code": "NO_ACTIVATION_CONTEXT",
                "error": "no local binding for this address and no activation code given",
                "hint": "binding happens during install; nothing to do in this conversation",
                "retryable": false,
                "email": email,
            }));
        }
        let gateway_url = if request.gateway_url.trim().is_empty() {
            environment_gateway_url.trim().to_string()
        } else {
            request.gateway_url.trim().to_string()
        };
        if gateway_url.is_empty() {
            return Decision::Refuse(json!({
                "success": false,
                "action": "bind",
                "reason": "gateway-url-required",
                "error": "gateway_url is required for cloud activation (or set AIMAIL_GW_URL)",
                "email": email,
            }));
        }
        return Decision::Activate {
            email,
            code: request.code.trim().to_string(),
            gateway_url,
        };
    }

    // pause / resume / unbind all need an ACTIVE local binding.
    if view.active.is_none() {
        let extra = if view.archived_path.is_empty() {
            ""
        } else {
            " (an archived binding exists — an activation code is required to re-bind)"
        };
        return Decision::Refuse(json!({
            "success": false,
            "action": action,
            "reason": "not-bound",
            "error": format!("no active local binding for {email}{extra}"),
            "email": email,
        }));
    }
    match action.as_str() {
        "pause" => Decision::Pause { email },
        "resume" => Decision::Resume { email },
        _ => Decision::Unbind { email },
    }
}

/// bind mode ① answer: nothing was called, so the envelope says exactly that.
#[must_use]
pub fn already_bound(
    email: &str,
    system_id: &str,
    path: &str,
    pointer_written: bool,
    pointer_path: &str,
) -> Value {
    json!({
        "success": true,
        "action": "bind",
        "reason": "already_bound",
        "email": email,
        "system_id": system_id,
        "path": path,
        "gateway_calls": 0,
        "pointer_written": pointer_written,
        "pointer_path": pointer_path,
        "note": "binding already carries a key — nothing was called, no code was consumed, \
                 the key is untouched",
    })
}

/// pause / resume, composed from the store's own result.
///
/// The notes are the load-bearing part: they tell the model that the cloud key is untouched,
/// which is the difference between "wait and resume" and "the mailbox is gone".
#[must_use]
pub fn paused(email: &str, success: bool, reason: &str, path: &str, detail: Option<&str>) -> Value {
    let mut out = json!({
        "success": success,
        "reason": reason,
        "path": path,
        "action": "pause",
        "email": email,
    });
    if let Some(detail) = detail {
        out["detail"] = json!(detail);
    }
    if success && reason == "paused" {
        out["note"] =
            json!("receiving stopped locally; the cloud key is untouched — resume to continue");
    }
    out
}

/// The resume counterpart of [`paused`].
#[must_use]
pub fn resumed(
    email: &str,
    success: bool,
    reason: &str,
    path: &str,
    detail: Option<&str>,
) -> Value {
    let mut out = json!({
        "success": success,
        "reason": reason,
        "path": path,
        "action": "resume",
        "email": email,
    });
    if let Some(detail) = detail {
        out["detail"] = json!(detail);
    }
    if success && reason == "resumed" {
        out["note"] = json!("receiving resumed locally (0 gateway calls)");
    }
    out
}

/// What the store reported for an unbind: the archive result plus this profile's pointer.
#[derive(Debug, Clone, Copy)]
pub struct UnbindFacts<'a> {
    /// Whether the archive rename succeeded.
    pub success: bool,
    /// The store's reason (`archived`, `email-mismatch`, …).
    pub reason: &'a str,
    /// Path of the (former) active binding file.
    pub path: &'a str,
    /// Path of the archived copy.
    pub archived: &'a str,
    /// Error class when the store reported one.
    pub detail: Option<&'a str>,
    /// Whether this profile's pointer was removed.
    pub pointer_cleared: bool,
    /// Pointer path, when it was.
    pub pointer_path: &'a str,
}

/// unbind, composed from the archive result and this profile's pointer result.
#[must_use]
pub fn unbound(email: &str, facts: &UnbindFacts<'_>) -> Value {
    let mut out = json!({
        "success": facts.success,
        "reason": facts.reason,
        "path": facts.path,
        "archived": facts.archived,
        "action": "unbind",
        "email": email,
    });
    if let Some(detail) = facts.detail {
        out["detail"] = json!(detail);
    }
    if facts.success && facts.reason == "archived" {
        out["pointer_cleared"] = json!(facts.pointer_cleared);
        out["pointer_path"] = json!(facts.pointer_path);
        out["note"] = json!(
            "workspace binding released on the Gateway and archived locally (key bytes kept); \
             re-binding requires a new activation code"
        );
    }
    out
}

/// The failed activation, mapped onto the documented classes (including the 409 workspace conflict).
///
/// `retryable` is true **only** for the network class: a consumed or rejected code must never
/// be retried, because the second attempt cannot succeed and each one costs the user a code.
#[must_use]
pub fn activation_failure(status: i64, error: &str) -> Value {
    let workspace_conflict = status == 409
        && error
            .to_ascii_lowercase()
            .contains("workspace_binding_conflict");
    let (code, hint) = match status {
        0 => ("NETWORK", "gateway unreachable; retry later"),
        400 => (
            "CODE_INVALID",
            "the code was rejected (invalid or expired); request a new one from your \
             administrator",
        ),
        403 => (
            "CODE_ADDRESS_MISMATCH",
            "this code was issued for a different address — check the address/code pairing; \
             do not retry other paths",
        ),
        404 => (
            "ADDRESS_CODE_UNAVAILABLE",
            "this gateway has no address-code service — do not retry other paths",
        ),
        409 if workspace_conflict => (
            "WORKSPACE_BINDING_CONFLICT",
            "this workspace is already held by another active address or Host — the activation \
             code was NOT consumed. The owner must unbind the active binding on the Gateway, then \
             re-activate with a new code; do not retry this code",
        ),
        409 => (
            "ADDRESS_ACTIVE",
            "this address is already active — the code cannot redeem it. Do not retry or try \
             other paths; surface this to the user and stop",
        ),
        _ => (
            "GATEWAY_ERROR",
            "internal gateway failure — surface and stop; do not retry from here",
        ),
    };
    let message = if error.is_empty() {
        format!("activation failed (status {status})")
    } else {
        error.to_string()
    };
    json!({
        "success": false,
        "error_code": code,
        "error": message,
        "hint": hint,
        "retryable": status == 0,
        "status": status,
    })
}

#[cfg(test)]
mod tests {
    #![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

    use super::*;

    fn request(action: &str, email: &str) -> Request {
        Request {
            action: action.to_string(),
            email: email.to_string(),
            ..Request::default()
        }
    }

    fn active(_api_key: &str) -> View {
        View {
            active: Some(Binding {
                system_id: "sid1".to_string(),
                email: "a@x".to_string(),
                path: "/b/binding.json".to_string(),
                paused: false,
            }),
            ..View::default()
        }
    }

    #[test]
    fn the_action_and_the_address_are_checked_first() {
        let decision = decide(&request("BIND ", "a@x"), &View::default(), "");
        assert!(
            matches!(decision, Decision::Refuse(_)),
            "a bad action must not read the store"
        );
        let Decision::Refuse(envelope) = decide(&request("move", "a@x"), &View::default(), "")
        else {
            panic!("move is not an action");
        };
        assert_eq!(envelope["reason"], json!("bad-action"));
        assert_eq!(envelope["action"], json!("move"));
        assert_eq!(
            envelope["error"],
            json!("action must be one of bind|pause|resume|unbind")
        );

        let Decision::Refuse(envelope) = decide(&request("pause", "  "), &active("k"), "") else {
            panic!("no address");
        };
        assert_eq!(envelope["reason"], json!("missing-email"));
        assert_eq!(
            envelope["error"],
            json!("email is required — the mailbox this acts on")
        );
    }

    #[test]
    fn a_supplied_code_goes_to_the_gateway_even_when_a_local_binding_exists() {
        let mut req = request("bind", "A@X");
        req.code = "renewal-code".to_string();
        req.gateway_url = "https://gw.invalid".to_string();
        let decision = decide(&req, &active("k"), "");
        assert_eq!(
            decision,
            Decision::Activate {
                email: "a@x".to_string(),
                code: "renewal-code".to_string(),
                gateway_url: "https://gw.invalid".to_string(),
            },
            "a supplied code must reach the Gateway for renewal/key rotation"
        );
        let mut no_code = request("bind", "A@X");
        no_code.gateway_url = "https://gw.invalid".to_string();
        let decision = decide(&no_code, &active("k"), "");
        assert_eq!(
            decision,
            Decision::AlreadyBound {
                email: "a@x".to_string(),
                system_id: "sid1".to_string(),
                path: "/b/binding.json".to_string(),
            },
            "without a code, an existing binding is the idempotent short-circuit"
        );
    }

    #[test]
    fn an_archived_binding_is_never_restored_without_a_code() {
        let view = View {
            archived_path: "/b/binding.json.unbound".to_string(),
            ..View::default()
        };
        let Decision::Refuse(envelope) = decide(&request("bind", "a@x"), &view, "") else {
            panic!("archive without a code");
        };
        assert_eq!(envelope["reason"], json!("code_required"));
        assert_eq!(envelope["error_code"], json!("CODE_REQUIRED"));
        assert_eq!(envelope["retryable"], json!(false));
    }

    #[test]
    fn a_single_address_host_refuses_the_second_mailbox_before_spending_the_code() {
        let mut view = View {
            single_address_host: true,
            other_active_emails: vec!["b@x".to_string()],
            ..View::default()
        };
        let mut req = request("bind", "a@x");
        req.code = "CODE-1".to_string();
        let Decision::Refuse(envelope) = decide(&req, &view, "") else {
            panic!("single-address host");
        };
        assert_eq!(envelope["reason"], json!("second-address"));
        assert_eq!(envelope["error_code"], json!("SINGLE_ADDRESS_HOST"));
        assert_eq!(envelope["failed"], json!("wake"));
        assert_eq!(
            envelope["error"],
            json!("this is a single-address host and it already carries another mailbox (b@x)")
        );
        assert_eq!(envelope["retryable"], json!(false));
        assert_eq!(envelope["existing_emails"], json!(["b@x"]));

        // A multi-address host proceeds.
        view.single_address_host = false;
        req.gateway_url = "https://gw.invalid".to_string();
        assert!(matches!(decide(&req, &view, ""), Decision::Activate { .. }));
    }

    #[test]
    fn no_code_and_no_archive_is_a_context_refusal_not_a_gateway_error() {
        let Decision::Refuse(envelope) = decide(&request("bind", "a@x"), &View::default(), "")
        else {
            panic!("no context");
        };
        assert_eq!(envelope["reason"], json!("not-bound"));
        assert_eq!(envelope["error_code"], json!("NO_ACTIVATION_CONTEXT"));
        assert_eq!(envelope["retryable"], json!(false));
    }

    #[test]
    fn the_gateway_url_comes_from_the_call_then_the_environment() {
        let mut req = request("bind", "a@x");
        req.code = "CODE".to_string();
        let Decision::Refuse(envelope) = decide(&req, &View::default(), "  ") else {
            panic!("no gateway url");
        };
        assert_eq!(envelope["reason"], json!("gateway-url-required"));

        req.gateway_url = "https://call.invalid".to_string();
        assert_eq!(
            decide(&req, &View::default(), "https://env.invalid"),
            Decision::Activate {
                email: "a@x".to_string(),
                code: "CODE".to_string(),
                gateway_url: "https://call.invalid".to_string(),
            }
        );
        req.gateway_url = String::new();
        assert_eq!(
            decide(&req, &View::default(), "https://env.invalid"),
            Decision::Activate {
                email: "a@x".to_string(),
                code: "CODE".to_string(),
                gateway_url: "https://env.invalid".to_string(),
            }
        );
    }

    #[test]
    fn pause_and_resume_and_unbind_need_an_active_binding() {
        for action in ["pause", "resume", "unbind"] {
            let Decision::Refuse(envelope) = decide(&request(action, "a@x"), &View::default(), "")
            else {
                panic!("{action} without a binding");
            };
            assert_eq!(envelope["reason"], json!("not-bound"));
            assert_eq!(
                envelope["error"],
                json!("no active local binding for a@x"),
                "no archive hint when there is no archive"
            );
        }

        let view = View {
            archived_path: "/b/binding.json.archived".to_string(),
            ..View::default()
        };
        let Decision::Refuse(envelope) = decide(&request("pause", "a@x"), &view, "") else {
            panic!("paused without a binding");
        };
        assert_eq!(
            envelope["error"],
            json!(
                "no active local binding for a@x (an archived binding exists — an activation \
                   code is required to re-bind)"
            )
        );

        assert_eq!(
            decide(&request("pause", "a@x"), &active("k"), ""),
            Decision::Pause {
                email: "a@x".to_string()
            }
        );
        assert_eq!(
            decide(&request("unbind", "a@x"), &active("k"), ""),
            Decision::Unbind {
                email: "a@x".to_string()
            }
        );
    }

    #[test]
    fn the_pause_envelope_says_the_cloud_key_is_untouched() {
        let out = paused("a@x", true, "paused", "/b/binding.json", None);
        assert_eq!(out["action"], json!("pause"));
        assert_eq!(out["success"], json!(true));
        assert_eq!(
            out["note"],
            json!("receiving stopped locally; the cloud key is untouched — resume to continue")
        );

        let again = paused("a@x", true, "already-paused", "/b/binding.json", None);
        assert!(
            again.get("note").is_none(),
            "an idempotent pause must not claim it just stopped anything"
        );

        let failed = paused(
            "a@x",
            false,
            "write-failed",
            "/b/binding.json",
            Some("OSError"),
        );
        assert_eq!(failed["detail"], json!("OSError"));
    }

    #[test]
    fn unbind_reports_the_pointer_only_when_it_archived() {
        let out = unbound(
            "a@x",
            &UnbindFacts {
                success: true,
                reason: "archived",
                path: "/b/binding.json",
                archived: "/b/binding.json.archived",
                detail: None,
                pointer_cleared: true,
                pointer_path: "/p/ptr",
            },
        );
        assert_eq!(out["pointer_cleared"], json!(true));
        assert_eq!(out["pointer_path"], json!("/p/ptr"));
        assert!(out["note"]
            .as_str()
            .expect("note")
            .contains("re-binding requires a new activation code"));

        let failure = unbound(
            "a@x",
            &UnbindFacts {
                success: false,
                reason: "email-mismatch",
                path: "/b/binding.json",
                archived: "/b/binding.json.archived",
                detail: None,
                pointer_cleared: false,
                pointer_path: "",
            },
        );
        assert!(failure.get("pointer_cleared").is_none());
        assert!(failure.get("note").is_none());
    }

    #[test]
    fn the_activation_failure_map_includes_the_workspace_conflict_class() {
        assert_eq!(activation_failure(0, "")["error_code"], json!("NETWORK"));
        assert_eq!(activation_failure(0, "")["retryable"], json!(true));
        for (status, code) in [
            (400, "CODE_INVALID"),
            (403, "CODE_ADDRESS_MISMATCH"),
            (404, "ADDRESS_CODE_UNAVAILABLE"),
            (409, "ADDRESS_ACTIVE"),
            (500, "GATEWAY_ERROR"),
            (418, "GATEWAY_ERROR"),
        ] {
            let out = activation_failure(status, "");
            assert_eq!(out["error_code"], json!(code), "status {status}");
            assert_eq!(
                out["retryable"],
                json!(false),
                "status {status} must not be retried"
            );
            assert_eq!(
                out["error"],
                json!(format!("activation failed (status {status})"))
            );
        }
        assert_eq!(
            activation_failure(409, "address already active")["error"],
            json!("address already active"),
            "the gateway's own wording wins over the synthesised one"
        );
        let conflict = activation_failure(409, "workspace_binding_conflict");
        assert_eq!(conflict["error_code"], json!("WORKSPACE_BINDING_CONFLICT"));
        assert_eq!(conflict["error"], json!("workspace_binding_conflict"));
        assert_eq!(conflict["retryable"], json!(false));
        assert!(conflict["hint"]
            .as_str()
            .expect("hint")
            .contains("code was NOT consumed"));
        assert!(conflict["hint"].as_str().expect("hint").contains("unbind"));
    }
}
