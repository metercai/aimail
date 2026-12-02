//! The prompt chain: which role prompt a mail gets, in the contract's order (S5b-5).
//!
//! Four channels can ask for a role prompt, and the shipped order is a strict precedence —
//! `[WHOAMI]` > welcome/role-calibrator > board > gateway header — with "stop on the first hit, only
//! recognise one hit". Both SDKs implement it inline, and the failure modes are quiet:
//!
//! * **recognising two hits** makes the board role overwrite the calibration prompt, so a persona
//!   update is answered as the board's generic role;
//! * **recognising a partial welcome** (the marker without the three body labels, or the labels
//!   without the marker) must not inject anything — the shipped code warns and falls through to the
//!   default prompt, because a drifted template should be visible, not silently degraded;
//! * **the gateway header is last**, never first: the gateway stamps it *after* deciding a hit, so
//!   it is the tie-breaker, not the authority.
//!
//! This module returns *which* channel fired and the role name to read; reading the role file and
//! rendering it is [`crate::roles`] + [`crate::enrich::fill_template`], both already ported.

#![forbid(unsafe_code)]

use serde_json::Value;

/// The subject marker the whoami channel uses (contract: the inquiry is `[WHOAMI]` in the subject).
pub const WHOAMI_MARKER: &str = "[WHOAMI]";

/// The subject marker of the merged welcome mail.
pub const WELCOME_MARKER: &str = "welcome to aimail world";

/// The three body labels a welcome mail must carry, at the start of their lines.
pub const WELCOME_LABELS: [&str; 3] = ["persona", "signature", "current_time"];

/// The gateway's prompt header: its value is the role file name, without `.md`.
pub const PROMPT_HEADER: &str = "X-AIMail-Prompt";

/// Which channel asked for a prompt.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PromptHit {
    /// The whoami channel: inject `whoami` rendered with the context.
    WhoAmI,
    /// The role-calibrator channel: inject `role_calibrator`.
    RoleCalibrator,
    /// The board channel: inject the board role's file, with the generic fallback allowed.
    Board {
        /// The board id (also part of the a2a session key).
        board_id: String,
        /// The role name inside the board.
        role: String,
        /// The sender, for the a2a session key.
        sender: String,
    },
    /// The gateway stamped a prompt header: inject that role file, no generic fallback.
    GatewayHeader {
        /// The role name from the header (`.md` stripped if present).
        role: String,
    },
    /// A welcome-shaped mail whose marker and labels do not agree — inject nothing, say so.
    Mismatch {
        /// Whether the subject carried the marker.
        welcome_marker: bool,
        /// Whether all three body labels were present.
        labels: bool,
    },
    /// No channel fired: the default prompt is used.
    None,
}

impl PromptHit {
    /// The role file to read, when this channel needs one.
    #[must_use]
    pub fn role_file(&self) -> Option<&str> {
        match self {
            Self::WhoAmI => Some("whoami"),
            Self::RoleCalibrator => Some("role_calibrator"),
            Self::Board { role, .. } => Some(role.as_str()),
            Self::GatewayHeader { role } => Some(role.as_str()),
            Self::Mismatch { .. } | Self::None => None,
        }
    }

    /// Whether the generic `common.md` fallback is allowed for this channel.
    ///
    /// Only the board: the other channels must never fall back to the generic template (a
    /// calibration turn answered as the generic role is the defect that ruling exists to stop).
    #[must_use]
    pub fn allows_common(&self) -> bool {
        matches!(self, Self::Board { .. })
    }

    /// The a2a session key, when this is a board delivery.
    #[must_use]
    pub fn a2a_session_key(&self) -> Option<String> {
        match self {
            Self::Board {
                board_id, sender, ..
            } => Some(format!("a2a:{board_id}:{sender}")),
            _ => None,
        }
    }

    /// A stable token for the ledger.
    #[must_use]
    pub fn token(&self) -> &'static str {
        match self {
            Self::WhoAmI => "whoami",
            Self::RoleCalibrator => "role-calibrator",
            Self::Board { .. } => "board",
            Self::GatewayHeader { .. } => "gateway-header",
            Self::Mismatch { .. } => "marker-mismatch",
            Self::None => "none",
        }
    }
}

/// Decide which channel a mail belongs to (parity: the prompt chain in `preprocess_mail_payload`).
///
/// `headers` are the gateway's mail headers (case-insensitive lookup, as hosts hand over both
/// spellings).
#[must_use]
pub fn classify(payload: &Value, headers: &Value) -> PromptHit {
    let subject = payload
        .get("subject")
        .and_then(|value| value.as_str())
        .unwrap_or("")
        .trim()
        .to_string();

    // 1. whoami — the strongest marker, checked on the raw subject.
    if subject.to_uppercase().starts_with(WHOAMI_MARKER) {
        return PromptHit::WhoAmI;
    }

    let subject_lower = subject.to_lowercase();
    let body_lower = payload
        .get("body")
        .and_then(|value| value.as_str())
        .unwrap_or("")
        .to_lowercase();
    let welcome_marker = subject_lower.contains(WELCOME_MARKER);
    let labels = WELCOME_LABELS.iter().all(|label| {
        body_lower
            .split('\n')
            .any(|line| line.trim_start().starts_with(&format!("{label}:")))
    });

    // 2. role calibrator — the persona-update instruction, or a complete welcome mail.
    if subject_lower.contains("update persona") || (welcome_marker && labels) {
        return PromptHit::RoleCalibrator;
    }
    // A welcome mail that only half matches: inject nothing, but report the disagreement so a
    // drifted template is visible instead of silently degrading to the default prompt.
    if welcome_marker || labels {
        return PromptHit::Mismatch {
            welcome_marker,
            labels,
        };
    }

    // 3. board — the interceptor supplies both fields; one without the other is not a board mail.
    let board_id = payload
        .get("board_id")
        .and_then(|value| value.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    let board_role = payload
        .get("board_role")
        .and_then(|value| value.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    if !board_id.is_empty() && !board_role.is_empty() {
        let sender = payload
            .get("from")
            .and_then(|value| value.as_str())
            .unwrap_or("")
            .trim()
            .to_string();
        return PromptHit::Board {
            board_id,
            role: board_role,
            sender,
        };
    }

    // 4. the gateway's own header, last: the value is the role file name without `.md`.
    if let Some(role) = header(headers, PROMPT_HEADER) {
        let role = role.trim().trim_end_matches(".md").trim().to_string();
        if !role.is_empty() {
            return PromptHit::GatewayHeader { role };
        }
    }

    PromptHit::None
}

/// A case-insensitive header read (`None` when absent or empty).
fn header(headers: &Value, name: &str) -> Option<String> {
    let object = headers.as_object()?;
    for (key, value) in object {
        if !key.trim().eq_ignore_ascii_case(name) {
            continue;
        }
        let text = match value {
            Value::String(text) => text.clone(),
            Value::Array(list) => list
                .first()
                .and_then(|entry| entry.as_str())
                .unwrap_or("")
                .to_string(),
            _ => String::new(),
        };
        let text = text.trim().to_string();
        if !text.is_empty() {
            return Some(text);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    // Test code may assert hard: a failed expectation is the point.
    #![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

    use super::*;
    use serde_json::json;

    fn welcome_body() -> String {
        "Persona: reviewer\nSignature: —\nCurrent_Time: 2026-12-02\nbody text\n".to_string()
    }

    #[test]
    fn whoami_wins_over_everything_else() {
        let payload = json!({
            "subject": "[whoami] who are you",
            "board_id": "b1", "board_role": "reviewer"
        });
        let headers = json!({"X-AIMail-Prompt": "support"});
        assert_eq!(classify(&payload, &headers), PromptHit::WhoAmI);
        assert_eq!(PromptHit::WhoAmI.role_file(), Some("whoami"));
        assert!(!PromptHit::WhoAmI.allows_common(), "no generic fallback");
    }

    #[test]
    fn a_persona_update_instruction_is_the_calibrator() {
        let payload = json!({"subject": "Please Update Persona for alice"});
        assert_eq!(classify(&payload, &json!({})), PromptHit::RoleCalibrator);
    }

    #[test]
    fn a_complete_welcome_mail_is_the_calibrator() {
        let payload = json!({
            "subject": "Welcome to AIMail World, alice, since 2026-12-02!",
            "body": welcome_body()
        });
        assert_eq!(classify(&payload, &json!({})), PromptHit::RoleCalibrator);
    }

    #[test]
    fn a_half_matching_welcome_is_reported_not_injected() {
        // Marker without labels.
        let marker_only = json!({
            "subject": "Welcome to AIMail World, alice!",
            "body": "no labels here"
        });
        assert_eq!(
            classify(&marker_only, &json!({})),
            PromptHit::Mismatch {
                welcome_marker: true,
                labels: false
            }
        );
        // Labels without the marker.
        let labels_only = json!({"subject": "hello", "body": welcome_body()});
        assert_eq!(
            classify(&labels_only, &json!({})),
            PromptHit::Mismatch {
                welcome_marker: false,
                labels: true
            }
        );
        assert_eq!(
            PromptHit::Mismatch {
                welcome_marker: true,
                labels: false
            }
            .role_file(),
            None,
            "a mismatch must inject nothing"
        );
    }

    #[test]
    fn the_board_channel_needs_both_fields_and_builds_the_session_key() {
        let payload = json!({
            "board_id": "b" ,
            "board_role": "Reviewer",
            "from": "them@x.test"
        });
        let hit = classify(&payload, &json!({}));
        assert_eq!(hit.token(), "board");
        assert_eq!(hit.role_file(), Some("Reviewer"));
        assert!(hit.allows_common(), "the board may use common.md");
        assert_eq!(hit.a2a_session_key().as_deref(), Some("a2a:b:them@x.test"));

        // One field alone is not a board mail.
        assert_eq!(
            classify(&json!({"board_id": "b"}), &json!({})),
            PromptHit::None
        );
    }

    #[test]
    fn the_gateway_header_is_the_last_word_and_never_the_first() {
        let headers = json!({"x-aimail-prompt": "support.md"});
        let hit = classify(&json!({"subject": "hi"}), &headers);
        assert_eq!(
            hit,
            PromptHit::GatewayHeader {
                role: "support".into()
            },
            "case-insensitive header, .md stripped"
        );
        assert!(!hit.allows_common(), "a gateway-stamped role is explicit");

        // A board mail outranks the header.
        let board = json!({"board_id": "b", "board_role": "reviewer", "from": "a@x"});
        assert_eq!(classify(&board, &headers).token(), "board");
    }

    #[test]
    fn a_plain_mail_fires_no_channel() {
        assert_eq!(
            classify(&json!({"subject": "hello"}), &json!({})),
            PromptHit::None
        );
        assert_eq!(
            classify(
                &json!({"subject": "hi"}),
                &json!({"X-AIMail-Prompt": "   "})
            ),
            PromptHit::None,
            "an empty header is not a role"
        );
    }
}
