//! Arming and reconciling the aggregate streams (S5c, first half).
//!
//! `start_reconcile` is the one entry a host adapter calls on load, on binding-created and after
//! pause/resume/unbind: it decides how many streams to arm, from how many bindings, and prints the
//! line the L2 gate greps. Both SDKs implement it (py `com/system_pull.py::start_reconcile`, ts
//! `core/poll-entry.ts::startAgentSystemGroups`) and both get the *counting* slightly differently:
//! `streams` counts groups that have a representative, `bindings` counts the deduped active
//! bindings — two numbers that look interchangeable and are not. That is why this is ported as a
//! pure function over [`BindingDoc`]s: the counts, the group order and the five possible lines are
//! all decidable without I/O, so they can be pinned by tests instead of by an L2 run per host.

#![forbid(unsafe_code)]

use std::collections::BTreeMap;

use aimail_contract::ledger::{self, LedgerTemplate};
use aimail_store::binding::{BindingDoc, BindingFile};

/// One armed group: everything the loop needs, and the numbers its evidence line quotes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GroupPlan {
    /// The AgentSystemId the group belongs to.
    pub agent_system_id: String,
    /// The gateway (trailing `/` trimmed).
    pub gateway_url: String,
    /// Member addresses, sorted (the group's stable order across restarts).
    pub members: Vec<String>,
    /// The first active member by address — the one whose key the stream uses.
    pub representative: Option<String>,
    /// Members that are not paused.
    pub active_members: u64,
    /// Total members, including paused ones.
    pub total_members: u64,
    /// Whether the representative carries both DID keys the current activation writes.
    pub has_key: bool,
}

impl GroupPlan {
    /// Whether this group produces a stream (a representative *and* a key).
    #[must_use]
    pub fn arms(&self) -> bool {
        self.representative.is_some() && self.has_key
    }
}

/// One evidence line, as a template plus its fields (never a pre-formatted string).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LedgerLine {
    /// A template from `aimail-contract`.
    pub template: LedgerTemplate,
    /// The field values for that template.
    pub fields: Vec<(&'static str, String)>,
}

impl LedgerLine {
    /// The rendered text (tests, greps, and the case where the adapter wants to log it verbatim).
    #[must_use]
    pub fn text(&self) -> String {
        let borrowed: Vec<(&str, &str)> = self
            .fields
            .iter()
            .map(|(key, value)| (*key, value.as_str()))
            .collect();
        self.template.render(&borrowed)
    }
}

/// The reconcile verdict for one arming pass.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Reconcile {
    /// One plan per `(AgentSystemId, gateway)`, sorted by that key.
    pub groups: Vec<GroupPlan>,
    /// How many streams to arm (groups with a representative).
    pub streams: u64,
    /// How many deduped active bindings the streams are built from.
    pub bindings: u64,
    /// The lines to write, in order: the reconcile line, then one line per group.
    pub lines: Vec<LedgerLine>,
}

impl Reconcile {
    /// The rendered lines, for tests and for an adapter that logs them itself.
    #[must_use]
    pub fn rendered(&self) -> Vec<String> {
        self.lines.iter().map(LedgerLine::text).collect()
    }
}

/// Decide what to arm (parity: `com/system_pull.py::start_reconcile`).
///
/// * `active` — armable, deduped bindings (drives the `from N binding(s)` count);
/// * `groupable` — the same set *including paused* rows, so an all-paused group is reported
///   instead of disappearing (contract §13.1).
///
/// The counts are deliberately two different things: a group whose members are all paused still
/// exists and must be reported, but it arms no stream.
#[must_use]
pub fn reconcile(active: &[BindingDoc], groupable: &[BindingDoc]) -> Reconcile {
    let groups = BindingFile::group(groupable);
    let mut plans: Vec<GroupPlan> = Vec::new();
    for ((asid, gateway), members) in groups.iter() {
        let representative = BindingFile::representative(members).map(BindingDoc::email);
        let has_key = BindingFile::representative(members)
            .map(|doc| !doc.text("did_mail").is_empty() && !doc.text("did_api").is_empty())
            .unwrap_or(false);
        let active_members = members.iter().filter(|doc| !doc.paused()).count() as u64;
        plans.push(GroupPlan {
            agent_system_id: asid.clone(),
            gateway_url: gateway.clone(),
            members: members.iter().map(BindingDoc::email).collect(),
            representative,
            active_members,
            total_members: members.len() as u64,
            has_key,
        });
    }

    let streams = plans
        .iter()
        .filter(|plan| plan.representative.is_some())
        .count() as u64;
    let mut lines = vec![LedgerLine {
        template: ledger::PULL_RECONCILE,
        fields: vec![
            ("streams", streams.to_string()),
            ("bindings", active.len().to_string()),
        ],
    }];

    if plans.is_empty() {
        lines.push(LedgerLine {
            template: ledger::PULL_NO_BINDING,
            fields: Vec::new(),
        });
        return Reconcile {
            groups: plans,
            streams: 0,
            bindings: active.len() as u64,
            lines,
        };
    }

    for plan in &plans {
        match (&plan.representative, plan.has_key) {
            (None, _) => lines.push(LedgerLine {
                template: ledger::PULL_ALL_PAUSED,
                fields: vec![
                    ("asid", plan.agent_system_id.clone()),
                    ("gateway", plan.gateway_url.clone()),
                    ("members", plan.members.join(", ")),
                ],
            }),
            (Some(_), false) => lines.push(LedgerLine {
                template: ledger::PULL_NO_KEY,
                fields: vec![
                    ("asid", plan.agent_system_id.clone()),
                    ("gateway", plan.gateway_url.clone()),
                ],
            }),
            (Some(rep), true) => lines.push(LedgerLine {
                template: ledger::PULL_GROUP,
                fields: vec![
                    ("asid", plan.agent_system_id.clone()),
                    ("gateway", plan.gateway_url.clone()),
                    ("members", plan.members.join(",")),
                    ("rep", rep.clone()),
                    ("active", plan.active_members.to_string()),
                    ("total", plan.total_members.to_string()),
                ],
            }),
        }
    }

    Reconcile {
        groups: plans,
        streams,
        bindings: active.len() as u64,
        lines,
    }
}

/// The `§8.4` status surface: what a host can show without reading the ledger.
///
/// Both SDKs keep this as loose dicts today, so the shapes disagree (`mode` is `stream`/`poll` on
/// one side and absent on the other). One struct, one set of names — and `last_error` is a string
/// the caller already sanitised, never an exception object.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct EngineState {
    /// `off` / `stream` / `poll`, whichever the loop is doing now.
    pub mode: String,
    /// The AgentSystemId the state belongs to.
    pub agent_system_id: String,
    /// Gateways currently armed, sorted and deduped.
    pub gateways: Vec<String>,
    /// Monotonic or wall-clock ms of the last delivered mail, if any.
    pub last_event_at: Option<i64>,
    /// The last error, already sanitised (never a secret).
    pub last_error: Option<String>,
}

impl EngineState {
    /// A state for one AgentSystemId, before anything is armed.
    #[must_use]
    pub fn new(agent_system_id: impl Into<String>) -> Self {
        Self {
            mode: "off".to_string(),
            agent_system_id: agent_system_id.into(),
            gateways: Vec::new(),
            last_event_at: None,
            last_error: None,
        }
    }

    /// Record an arming pass: the mode follows whether any stream was armed.
    pub fn armed(&mut self, reconcile: &Reconcile) {
        let mut gateways: Vec<String> = reconcile
            .groups
            .iter()
            .filter(|plan| plan.arms())
            .map(|plan| plan.gateway_url.clone())
            .collect();
        gateways.sort();
        gateways.dedup();
        self.mode = if gateways.is_empty() {
            "off".to_string()
        } else {
            "stream".to_string()
        };
        self.gateways = gateways;
    }

    /// Record one delivery.
    pub fn delivered(&mut self, at_ms: i64) {
        self.last_event_at = Some(at_ms);
        self.last_error = None;
    }

    /// Record one failure (already sanitised by the caller).
    pub fn failed(&mut self, detail: impl Into<String>) {
        self.last_error = Some(detail.into());
    }
}

/// The session keys of one group as a map, for the loop's per-delivery lookup.
///
/// Kept here rather than in the caller because both SDKs build it twice, and a mismatched key is
/// how a delivery lands in the wrong agent's session.
#[must_use]
pub fn member_index(members: &[BindingDoc]) -> BTreeMap<String, String> {
    let mut index = BTreeMap::new();
    for doc in members {
        let email = doc.email();
        if email.is_empty() {
            continue;
        }
        index.insert(email.clone(), doc.text("agent_system_id"));
    }
    index
}

#[cfg(test)]
mod tests {
    // Test code may assert hard: a failed expectation is the point.
    #![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

    use serde_json::json;

    use super::*;

    fn doc(email: &str, gateway: &str, paused: bool, key: &str) -> BindingDoc {
        let mut fields = serde_json::Map::new();
        fields.insert("email".into(), json!(email));
        fields.insert("gateway_url".into(), json!(gateway));
        fields.insert("domain".into(), json!("test.local"));
        fields.insert("system_id".into(), json!("system-1"));
        fields.insert(
            "agent_system_id".into(),
            json!("z6MkgBP4vw43KWg2aFubmxLMWojscZguXcyXXPxcD4f8FXv1"),
        );
        fields.insert(
            "did_mail".into(),
            json!(if key.is_empty() { "" } else { "did:key:test" }),
        );
        fields.insert(
            "did_api".into(),
            json!(if key.is_empty() {
                ""
            } else {
                "did:key:test-api"
            }),
        );
        fields.insert("agent_id".into(), json!("l2dsh"));
        fields.insert("binding_source".into(), json!("activate-address-code"));
        fields.insert("activated_at".into(), json!("2026-12-02T10:00:00Z"));
        fields.insert("paused".into(), json!(paused));
        BindingDoc::from_fields(fields)
    }

    #[test]
    fn two_numbers_that_look_alike_are_not() {
        // Two gateways, one of which is entirely paused: one armed stream, but two active bindings
        // and a *reported* paused group.
        let gw1 = vec![
            doc("a@test.local", "https://gw1.test", false, "k"),
            doc("b@test.local", "https://gw1.test", false, "k"),
        ];
        let gw2 = [doc("c@test.local", "https://gw2.test", true, "k")];
        let active: Vec<BindingDoc> = gw1.clone();
        let groupable: Vec<BindingDoc> = gw1.iter().chain(gw2.iter()).cloned().collect();

        let plan = reconcile(&active, &groupable);
        assert_eq!(plan.streams, 1, "only gw1 has an active member");
        assert_eq!(plan.bindings, 2, "the count is deduped *active* bindings");
        assert_eq!(plan.groups.len(), 2, "the paused group is still a group");

        let lines = plan.rendered();
        assert_eq!(
            lines[0],
            "[aimail-pull] SSE reconcile: 1 gateway stream(s) from 2 binding(s)"
        );
        assert_eq!(
            lines[1],
            "[aimail-pull] aggregate agent:z6MkgBP4vw43KWg2aFubmxLMWojscZguXcyXXPxcD4f8FXv1 gw=https://gw1.test \
             members=[a@test.local,b@test.local] (rep a@test.local, 2/2 active)"
        );
        assert_eq!(
            lines[2],
            "[aimail-pull] aggregate agent:z6MkgBP4vw43KWg2aFubmxLMWojscZguXcyXXPxcD4f8FXv1 gw=https://gw2.test: \
             all members paused — no stream (members: c@test.local)"
        );
    }

    #[test]
    fn an_all_paused_group_has_no_representative() {
        let paused = vec![doc("a@test.local", "https://gw.test", true, "k")];
        let plan = reconcile(&[], &paused);
        assert_eq!(plan.streams, 0);
        let group = &plan.groups[0];
        assert!(group.representative.is_none());
        assert!(!group.arms());
        assert!(plan.rendered()[1].contains("all members paused"));
    }

    #[test]
    fn a_keyless_representative_is_reported_not_armed() {
        let bindings = vec![doc("a@test.local", "https://gw.test", false, "")];
        let plan = reconcile(&bindings, &bindings);
        let group = &plan.groups[0];
        assert_eq!(group.representative.as_deref(), Some("a@test.local"));
        assert!(!group.has_key);
        assert!(!group.arms(), "no key ⇒ no stream");
        assert_eq!(
            plan.rendered()[1],
            "[aimail-pull] aggregate agent:z6MkgBP4vw43KWg2aFubmxLMWojscZguXcyXXPxcD4f8FXv1 gw=https://gw.test: \
             representative has no key — no stream"
        );
    }

    #[test]
    fn nothing_to_arm_says_so_instead_of_printing_zero_streams_only() {
        let plan = reconcile(&[], &[]);
        assert!(plan.groups.is_empty());
        assert_eq!(plan.streams, 0);
        let lines = plan.rendered();
        assert_eq!(
            lines[0],
            "[aimail-pull] SSE reconcile: 0 gateway stream(s) from 0 binding(s)"
        );
        assert_eq!(
            lines[1],
            "[aimail-pull] no agent-scope binding — polling not started \
             (push path unchanged; address-code activation enables it)"
        );
    }

    #[test]
    fn a_trailing_slash_on_the_gateway_is_the_same_gateway() {
        let bindings = vec![
            doc("a@test.local", "https://gw.test/", false, "k"),
            doc("b@test.local", "https://gw.test", false, "k"),
        ];
        let plan = reconcile(&bindings, &bindings);
        assert_eq!(plan.groups.len(), 1, "one gateway, one group");
        assert_eq!(plan.groups[0].gateway_url, "https://gw.test");
    }

    #[test]
    fn the_state_follows_what_was_armed_and_what_arrived() {
        let mut state = EngineState::new("z6MkgBP4vw43KWg2aFubmxLMWojscZguXcyXXPxcD4f8FXv1");
        assert_eq!(state.mode, "off");

        let bindings = vec![doc("a@test.local", "https://gw.test", false, "k")];
        let plan = reconcile(&bindings, &bindings);
        state.armed(&plan);
        assert_eq!(state.mode, "stream");
        assert_eq!(state.gateways, vec!["https://gw.test"]);

        state.failed("401 invalid signature");
        assert!(state.last_error.is_some());
        state.delivered(1_000);
        assert_eq!(state.last_event_at, Some(1_000));
        assert_eq!(
            state.last_error, None,
            "a delivery clears the error, it does not hide it"
        );

        state.armed(&reconcile(&[], &[]));
        assert_eq!(state.mode, "off");
        assert!(state.gateways.is_empty());
    }

    #[test]
    fn the_member_index_is_keyed_by_lowercased_address() {
        let members = vec![
            doc("A@Test.Local", "https://gw.test", false, "k"),
            doc("b@test.local", "https://gw.test", false, "k"),
        ];
        let index = member_index(&members);
        assert_eq!(
            index.get("a@test.local").map(String::as_str),
            Some("z6MkgBP4vw43KWg2aFubmxLMWojscZguXcyXXPxcD4f8FXv1")
        );
        assert_eq!(index.len(), 2);
    }
}
