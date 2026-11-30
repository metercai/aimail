//! The tool surface as data, and the enum it is pinned to.
//!
//! The spec text is the contract's (`aimail_contract::tool_spec_json`). This module is the
//! only parser of it in the kernel: the four hosts project *from here*, so a name that the
//! spec carries but [`Tool`] does not (or the reverse) is a compile-time-adjacent failure in
//! the tests rather than a tool that silently never dispatches.

use serde::Deserialize;
use serde_json::Value;
use std::fmt;

/// One tool definition, in the spec's own JSON shape.
#[derive(Debug, Clone, Deserialize)]
pub struct ToolDefinition {
    /// Bare tool name as registered in every host (`send_mail`, …).
    pub name: String,
    /// Model-facing description; hosts that hash tool names rely on it to trigger anything.
    pub description: String,
    /// JSON Schema object: `{type, properties, required}`.
    pub parameters: Parameters,
}

/// The `parameters` object: JSON Schema, which is also the MCP `inputSchema` shape.
#[derive(Debug, Clone, Deserialize)]
pub struct Parameters {
    /// Always `"object"`; a non-object schema is a broken tool, not a variant.
    #[serde(rename = "type")]
    pub kind: String,
    /// Parameter schemas, keyed by parameter name.
    #[serde(default)]
    pub properties: serde_json::Map<String, Value>,
    /// Required parameter names. Empty is legal (`role_calibrator`).
    #[serde(default)]
    pub required: Vec<String>,
}

/// Why the embedded spec could not be read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpecError {
    /// The parser's message, kept verbatim so the gate can print it.
    pub detail: String,
}

impl fmt::Display for SpecError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "tool spec unreadable: {}", self.detail)
    }
}

impl std::error::Error for SpecError {}

/// The 15 tools, in spec order.
///
/// The order is load-bearing: hosts register in this order and the parity gates compare
/// lists, so a reordering here is a registration-order change everywhere at once.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Tool {
    /// Outbound mail: threading headers, message-id, snapshot + meta + alias.
    SendMail,
    /// Contact whitelist: check / add-via-manager / remove / update direction.
    ManageContacts,
    /// Contact profile lookup by address or name.
    ContactProfile,
    /// Contact profile write (the gateway merges atomically).
    SetContactProfile,
    /// Thread summary read.
    EmailSummary,
    /// Thread summary write (empty summary deletes the thread file).
    SetEmailSummary,
    /// Local full-text search over snapshots.
    SearchMail,
    /// Board status overview.
    BoardStatus,
    /// Board task list, filtered by status / assignee.
    BoardTaskList,
    /// One board task's detail.
    BoardTaskShow,
    /// Board task heartbeat.
    BoardHeartbeat,
    /// Board member list.
    BoardMembers,
    /// Board role table.
    BoardRoles,
    /// Mailbox lifecycle: bind / pause / resume / unbind.
    AimailAddress,
    /// Identity-calibration welcome mail.
    RoleCalibrator,
}

impl Tool {
    /// Every tool, in spec order.
    pub const ALL: [Self; 15] = [
        Self::SendMail,
        Self::ManageContacts,
        Self::ContactProfile,
        Self::SetContactProfile,
        Self::EmailSummary,
        Self::SetEmailSummary,
        Self::SearchMail,
        Self::BoardStatus,
        Self::BoardTaskList,
        Self::BoardTaskShow,
        Self::BoardHeartbeat,
        Self::BoardMembers,
        Self::BoardRoles,
        Self::AimailAddress,
        Self::RoleCalibrator,
    ];

    /// The bare name the hosts register.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::SendMail => "send_mail",
            Self::ManageContacts => "manage_contacts",
            Self::ContactProfile => "contact_profile",
            Self::SetContactProfile => "set_contact_profile",
            Self::EmailSummary => "email_summary",
            Self::SetEmailSummary => "set_email_summary",
            Self::SearchMail => "search_mail",
            Self::BoardStatus => "board_status",
            Self::BoardTaskList => "board_task_list",
            Self::BoardTaskShow => "board_task_show",
            Self::BoardHeartbeat => "board_heartbeat",
            Self::BoardMembers => "board_members",
            Self::BoardRoles => "board_roles",
            Self::AimailAddress => "aimail_address",
            Self::RoleCalibrator => "role_calibrator",
        }
    }

    /// Look a tool up by registered name. Exact match only — hosts do not fuzzy-match.
    #[must_use]
    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|tool| tool.name() == name)
    }
}

/// Parse the embedded spec.
///
/// # Errors
///
/// Returns [`SpecError`] when the text is not a JSON array of tool definitions — a build
/// that ships an unparseable spec must fail loudly, since every registration surface reads
/// this.
pub fn definitions() -> Result<Vec<ToolDefinition>, SpecError> {
    let text = aimail_contract::tool_spec_json();
    let definitions: Vec<ToolDefinition> =
        serde_json::from_str(text).map_err(|error| SpecError {
            detail: error.to_string(),
        })?;
    if definitions.is_empty() {
        return Err(SpecError {
            detail: "spec is an empty array".to_string(),
        });
    }
    Ok(definitions)
}

/// The 15 bare names, in spec order.
///
/// # Errors
///
/// As [`definitions`].
pub fn names() -> Result<Vec<String>, SpecError> {
    Ok(definitions()?.into_iter().map(|d| d.name).collect())
}

/// Look one definition up by tool.
///
/// # Errors
///
/// As [`definitions`], and [`SpecError`] when the spec has no entry for `tool` — that is a
/// broken build, never a runtime possibility.
pub fn definition(tool: Tool) -> Result<ToolDefinition, SpecError> {
    definitions()?
        .into_iter()
        .find(|d| d.name == tool.name())
        .ok_or_else(|| SpecError {
            detail: format!("spec carries no entry for {}", tool.name()),
        })
}

#[cfg(test)]
mod tests {
    #![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

    use super::*;
    use std::collections::BTreeSet;

    #[test]
    fn the_spec_and_the_enum_agree_one_for_one_in_order() {
        let names = names().expect("spec parses");
        let expected: Vec<&str> = Tool::ALL.iter().map(|t| t.name()).collect();
        assert_eq!(
            names, expected,
            "a tool added to the spec without a Tool variant (or reordered) would never dispatch"
        );
        assert_eq!(names.len(), 15);
        let unique: BTreeSet<&String> = names.iter().collect();
        assert_eq!(unique.len(), names.len(), "duplicate tool name in the spec");
    }

    #[test]
    fn every_definition_is_a_well_formed_object_schema() {
        for definition in definitions().expect("spec parses") {
            assert!(
                !definition.description.trim().is_empty(),
                "{} has no description: hosts that hash tool names rely on it",
                definition.name
            );
            assert_eq!(
                definition.parameters.kind, "object",
                "{} parameters are not a JSON Schema object",
                definition.name
            );
            for required in &definition.parameters.required {
                assert!(
                    definition.parameters.properties.contains_key(required),
                    "{} requires {required} but does not declare it",
                    definition.name
                );
            }
        }
    }

    #[test]
    fn lookups_are_exact() {
        assert_eq!(Tool::from_name("send_mail"), Some(Tool::SendMail));
        assert_eq!(Tool::from_name("send-mail"), None);
        assert_eq!(Tool::from_name("SEND_MAIL"), None);
        assert_eq!(Tool::from_name(""), None);
    }

    #[test]
    fn definitions_carry_the_required_arrays_the_python_layer_trusts() {
        // `send_mail` requires to/subject/body; `role_calibrator` requires nothing.
        let send = definition(Tool::SendMail).expect("send_mail in spec");
        assert_eq!(send.parameters.required, ["to", "subject", "body"]);
        let calibrator = definition(Tool::RoleCalibrator).expect("role_calibrator in spec");
        assert!(calibrator.parameters.required.is_empty());
    }
}
