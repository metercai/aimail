//! Hot-add and per-delivery routing: what changes when the binding set changes (S5c, second half).
//!
//! Two behaviours that both SDKs implement inline and both get subtly wrong:
//!
//! * **hot-add** — after an activation (or a pause/resume/unbind) the loop must add or drop exactly
//!   one stream, without restarting the ones that did not change. Restarting everything on every
//!   `binding-created` event is what makes five hosts re-login in a burst; restarting nothing is
//!   what makes a newly activated address wait for the next process start.
//! * **per-delivery routing** — the arm-time group is a snapshot, so the address of a delivery is
//!   checked against the *group that pulled it* before anything else. A delivery that arrives on
//!   gateway A for an address bound to gateway B is not "unknown mail", it is "not mine" — and the
//!   difference decides whether it is retried forever or left to the other sink.
//!
//! Both are pure functions of the two reconcile snapshots, so they are pinned here rather than by
//! watching a host matrix.

#![forbid(unsafe_code)]

use aimail_store::binding::{BindingDoc, Skip};

use crate::reconcile::{GroupPlan, Reconcile};

/// What to do with one group when the binding set changed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ArmAction {
    /// A group that was not armed before: open its stream.
    Start {
        /// The plan to arm.
        plan: GroupPlan,
    },
    /// Already armed with the same representative and the same member set: leave it alone.
    Keep {
        /// The AgentSystemId.
        agent_system_id: String,
        /// The gateway.
        gateway_url: String,
    },
    /// Armed, but the stream's identity changed (representative or its key): re-arm.
    Restart {
        /// The plan to arm.
        plan: GroupPlan,
        /// Short stable token: `rep-changed` / `rep-key-changed` / `members-changed`.
        why: &'static str,
    },
    /// Armed before, gone (or no longer armable) now: stop it.
    Stop {
        /// The AgentSystemId.
        agent_system_id: String,
        /// The gateway.
        gateway_url: String,
        /// Short stable token: `removed` / `unarmed`.
        why: &'static str,
    },
}

impl ArmAction {
    /// The stable token for the ledger / status line.
    #[must_use]
    pub fn token(&self) -> &'static str {
        match self {
            Self::Start { .. } => "start",
            Self::Keep { .. } => "keep",
            Self::Restart { .. } => "restart",
            Self::Stop { .. } => "stop",
        }
    }
}

/// Compare two arming snapshots and say what to do (parity: py `start_reconcile` re-run on events,
/// ts `binding-hooks.ts` + `startAgentSystemGroups`).
///
/// Order: every action for a group that exists in `next` (Start / Keep / Restart), then every Stop,
/// so a caller can open before it closes and never leaves the mailbox unattended in between.
#[must_use]
pub fn plan(previous: &Reconcile, next: &Reconcile) -> Vec<ArmAction> {
    let mut actions = Vec::new();
    let prior: Vec<&GroupPlan> = previous.groups.iter().filter(|plan| plan.arms()).collect();
    let wanted: Vec<&GroupPlan> = next.groups.iter().filter(|plan| plan.arms()).collect();

    for plan in &wanted {
        match prior.iter().find(|old| same_group(old, plan)) {
            None => actions.push(ArmAction::Start {
                plan: (*plan).clone(),
            }),
            Some(old) => {
                if old.representative != plan.representative {
                    actions.push(ArmAction::Restart {
                        plan: (*plan).clone(),
                        why: "rep-changed",
                    });
                } else if old.members != plan.members {
                    actions.push(ArmAction::Restart {
                        plan: (*plan).clone(),
                        why: "members-changed",
                    });
                } else {
                    actions.push(ArmAction::Keep {
                        agent_system_id: plan.agent_system_id.clone(),
                        gateway_url: plan.gateway_url.clone(),
                    });
                }
            }
        }
    }

    for old in &prior {
        if wanted.iter().any(|plan| same_group(old, plan)) {
            continue;
        }
        // The group is still there but stopped being armable (paused, key removed) — that is a
        // different fact from "the binding file is gone", and the operator needs to tell them apart.
        let still_there = next.groups.iter().any(|plan| same_group(old, plan));
        actions.push(ArmAction::Stop {
            agent_system_id: old.agent_system_id.clone(),
            gateway_url: old.gateway_url.clone(),
            why: if still_there { "unarmed" } else { "removed" },
        });
    }
    actions
}

fn same_group(a: &GroupPlan, b: &GroupPlan) -> bool {
    a.agent_system_id == b.agent_system_id && a.gateway_url == b.gateway_url
}

/// Where a delivery pulled by `group` belongs.
///
/// `Ok(email)` — deliver into that address's target; `Err(Skip)` — leave it pending, and say why.
/// The membership check comes first: a delivery addressed elsewhere is not a routing failure, it is
/// another mailbox's mail, and treating it as `unknown` keeps it pending instead of dropping it.
pub fn route_delivery(group: &GroupPlan, address: &str) -> Result<String, Skip> {
    let want = address.trim().to_lowercase();
    if want.is_empty() {
        return Err(Skip::Unknown);
    }
    if !group.members.iter().any(|member| member == &want) {
        return Err(Skip::Unknown);
    }
    Ok(want)
}

/// The binding a delivery must be re-read against at delivery time.
///
/// The arm-time group is a snapshot: a pause, an archive or a re-point that happens while the
/// stream runs must take effect on the very next mail (tssdk P0-6/P0-7). The store owns that read;
/// this helper exists so the caller cannot skip the membership check on the way.
pub fn delivery_binding<'a>(
    group: &GroupPlan,
    address: &str,
    candidates: &'a [BindingDoc],
) -> Result<&'a BindingDoc, Skip> {
    let email = route_delivery(group, address)?;
    let found = candidates
        .iter()
        .find(|doc| doc.email() == email)
        .ok_or(Skip::Unknown)?;
    if found.paused() {
        return Err(Skip::Paused);
    }
    if !found.addresses_gateway(&group.gateway_url) {
        return Err(Skip::Unknown);
    }
    Ok(found)
}

#[cfg(test)]
mod tests {
    // Test code may assert hard: a failed expectation is the point.
    #![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

    use serde_json::json;

    use super::*;
    use crate::reconcile::reconcile;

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

    fn snapshot(bindings: &[BindingDoc]) -> Reconcile {
        let active: Vec<BindingDoc> = bindings
            .iter()
            .filter(|doc| {
                doc.armable("z6MkgBP4vw43KWg2aFubmxLMWojscZguXcyXXPxcD4f8FXv1", false)
                    .is_ok()
            })
            .cloned()
            .collect();
        reconcile(&active, bindings)
    }

    #[test]
    fn a_new_address_starts_only_its_own_stream() {
        let a = doc("a@test.local", "https://gw.test", false, "k");
        let before = snapshot(std::slice::from_ref(&a));
        let b = doc("b@test.local", "https://gw.test", false, "k");
        let after = snapshot(&[a.clone(), b]);

        let actions = plan(&before, &after);
        assert_eq!(actions.len(), 1, "one group, one action: {actions:?}");
        match &actions[0] {
            ArmAction::Restart { why, .. } => {
                assert_eq!(*why, "members-changed", "same group, one more member");
            }
            other => panic!("expected a restart of the shared stream, got {other:?}"),
        }
    }

    #[test]
    fn a_second_gateway_starts_its_own_stream_and_the_first_is_kept() {
        let a = doc("a@test.local", "https://gw1.test", false, "k");
        let before = snapshot(std::slice::from_ref(&a));
        let c = doc("c@test.local", "https://gw2.test", false, "k");
        let after = snapshot(&[a, c]);

        let actions = plan(&before, &after);
        assert_eq!(
            actions.iter().map(ArmAction::token).collect::<Vec<_>>(),
            vec!["keep", "start"],
            "the untouched stream must not be restarted: {actions:?}"
        );
    }

    #[test]
    fn a_representative_change_restarts_with_a_reason() {
        let a1 = doc("a@test.local", "https://gw.test", false, "k1");
        let before = snapshot(std::slice::from_ref(&a1));
        // `a` is paused ⇒ the representative becomes the next active member.
        let a1_paused = doc("a@test.local", "https://gw.test", true, "k1");
        let b = doc("b@test.local", "https://gw.test", false, "k2");
        let after = snapshot(&[a1_paused, b]);

        let actions = plan(&before, &after);
        assert_eq!(actions.len(), 1);
        match &actions[0] {
            ArmAction::Restart { plan, why } => {
                assert_eq!(*why, "rep-changed");
                assert_eq!(plan.representative.as_deref(), Some("b@test.local"));
            }
            other => panic!("expected a restart, got {other:?}"),
        }
    }

    #[test]
    fn pausing_everything_stops_the_stream_and_says_it_was_not_removed() {
        let a = doc("a@test.local", "https://gw.test", false, "k");
        let before = snapshot(std::slice::from_ref(&a));
        let paused = doc("a@test.local", "https://gw.test", true, "k");
        let after = snapshot(std::slice::from_ref(&paused));

        let actions = plan(&before, &after);
        assert_eq!(actions.len(), 1);
        match &actions[0] {
            ArmAction::Stop { why, .. } => assert_eq!(*why, "unarmed"),
            other => panic!("expected a stop, got {other:?}"),
        }
    }

    #[test]
    fn removing_the_binding_stops_the_stream_with_a_different_reason() {
        let a = doc("a@test.local", "https://gw.test", false, "k");
        let before = snapshot(std::slice::from_ref(&a));
        let after = snapshot(&[]);
        let actions = plan(&before, &after);
        match &actions[0] {
            ArmAction::Stop { why, .. } => assert_eq!(*why, "removed"),
            other => panic!("expected a stop, got {other:?}"),
        }
    }

    #[test]
    fn an_unchanged_snapshot_keeps_everything() {
        let a = doc("a@test.local", "https://gw.test", false, "k");
        let before = snapshot(std::slice::from_ref(&a));
        let after = snapshot(std::slice::from_ref(&a));
        let actions = plan(&before, &after);
        assert_eq!(
            actions,
            vec![ArmAction::Keep {
                agent_system_id: "z6MkgBP4vw43KWg2aFubmxLMWojscZguXcyXXPxcD4f8FXv1".into(),
                gateway_url: "https://gw.test".into(),
            }]
        );
    }

    #[test]
    fn a_delivery_for_another_mailbox_is_unknown_not_dropped() {
        let a = doc("a@test.local", "https://gw.test", false, "k");
        let snapshot = snapshot(std::slice::from_ref(&a));
        let group = &snapshot.groups[0];
        assert_eq!(
            route_delivery(group, "A@Test.Local"),
            Ok("a@test.local".to_string())
        );
        assert_eq!(
            route_delivery(group, "someone@else.test"),
            Err(Skip::Unknown)
        );
        assert_eq!(route_delivery(group, "  "), Err(Skip::Unknown));
    }

    #[test]
    fn the_delivery_time_reread_sees_a_pause_that_happened_during_the_stream() {
        let a = doc("a@test.local", "https://gw.test", false, "k");
        let snapshot = snapshot(std::slice::from_ref(&a));
        let group = &snapshot.groups[0];

        // The stream is running; the user pauses the address.
        let paused = doc("a@test.local", "https://gw.test", true, "k");
        assert_eq!(
            delivery_binding(group, "a@test.local", std::slice::from_ref(&paused))
                .map(BindingDoc::email),
            Err(Skip::Paused)
        );
        assert_eq!(
            delivery_binding(group, "a@test.local", std::slice::from_ref(&a))
                .map(BindingDoc::email),
            Ok("a@test.local".to_string())
        );
        // And a binding re-pointed at another gateway is not ours any more.
        let moved = doc("a@test.local", "https://other.test", false, "k");
        assert_eq!(
            delivery_binding(group, "a@test.local", std::slice::from_ref(&moved))
                .map(BindingDoc::email),
            Err(Skip::Unknown)
        );
    }
}
