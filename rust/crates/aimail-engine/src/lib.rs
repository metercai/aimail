//! The delivery chain, as a pure step: route decision + host verdict → what happened, and whether
//! it must be acked.
//!
//! # The question this crate had to answer first
//!
//! Two rules looked contradictory:
//!
//! * `DeliverOutcome::Dropped` **requires an ack** (N33: landed ⇒ ack, and a rejection copy counts as
//!   landed);
//! * the host verdict **skip** (`paused` / `unknown`) is explicitly **not acked**.
//!
//! The shipped (now retired) Python loop settled it: its `_deliver_batches` acked
//! `[i for i in deliveries if i is not None]`, and skipped deliveries never entered that list. So a
//! skip produces **no outcome at all** — the mail is neither delivered nor dropped nor refused, it
//! is simply still pending, and the loop forgets the id so the next round re-evaluates it.
//!
//! That is why [`DeliveryPlan::outcome`] is an `Option`: `None` means "nothing happened yet, retry
//! later". Modelling a skip as `Dropped` would have acked a mail nobody took; modelling it as
//! `Refused` would have told the sender it was rejected. Both are lies, and both are permanent in an
//! audit trail.

#![forbid(unsafe_code)]

pub mod arm;
pub mod reconcile;

use aimail_route::RouteDecision;
use aimail_transport::pull::PullFailure;
use aimail_types::{DeliverOutcome, HostVerdict, Reason};

/// What one delivery attempt amounts to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeliveryPlan {
    /// What happened, or `None` when the mail is still pending (skip).
    pub outcome: Option<DeliverOutcome>,
    /// Whether the loop must ack — derived from the outcome, never decided separately (A4).
    pub ack: bool,
    /// Retry on the next round.
    pub retry: bool,
    /// The evidence marker (`anchor-moved` / `session-gone` / `refused` / `deferred`).
    pub marker: Option<&'static str>,
}

impl DeliveryPlan {
    /// Compose one attempt.
    #[must_use]
    pub fn of(decision: &RouteDecision, verdict: &HostVerdict) -> Self {
        // A refusal never reaches the host: there is nothing to deliver into.
        if let RouteDecision::Refused { .. } = decision {
            return Self {
                outcome: Some(DeliverOutcome::Refused {
                    reason: Reason::NotVerifiable,
                }),
                ack: false,
                retry: false,
                marker: decision.marker(),
            };
        }

        match verdict {
            // `Unconfirmed` is a delivered mail that the host cannot prove (§8.3): the outcome is
            // the same one, with the caveat carried by `decision.reason()`.
            HostVerdict::Accepted { .. } | HostVerdict::Unconfirmed { .. } => {
                let outcome = DeliverOutcome::Delivered {
                    reason: decision.reason(),
                };
                Self {
                    ack: outcome.requires_ack(),
                    outcome: Some(outcome),
                    retry: false,
                    marker: decision.marker(),
                }
            }
            HostVerdict::Skipped { .. } => Self {
                // No outcome: the mail is still pending, and the sender must not be told anything.
                outcome: None,
                ack: false,
                retry: true,
                marker: Some("deferred"),
            },
            HostVerdict::Failed { .. } | HostVerdict::Unsupported { .. } => Self {
                outcome: None,
                ack: false,
                retry: true,
                marker: Some("deferred"),
            },
        }
    }

    /// Compose one attempt from a failed tick (no host involvement at all).
    #[must_use]
    pub fn from_failure(failure: &PullFailure) -> Self {
        Self {
            outcome: None,
            ack: false,
            retry: !failure.is_fatal(),
            marker: Some(if failure.is_fatal() {
                "auth-fatal"
            } else {
                "deferred"
            }),
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

    use super::*;
    use aimail_route::{RefusalReason, RouteDecision};

    fn accepted() -> HostVerdict {
        HostVerdict::Accepted {
            detail: String::new(),
        }
    }

    fn followup() -> RouteDecision {
        RouteDecision::Followup {
            session_id: "s1".into(),
        }
    }

    #[test]
    fn an_accepted_delivery_is_acked() {
        let plan = DeliveryPlan::of(&followup(), &accepted());
        assert_eq!(
            plan.outcome,
            Some(DeliverOutcome::Delivered { reason: None })
        );
        assert!(plan.ack, "landed ⇒ ack (A4)");
        assert!(!plan.retry);
        assert_eq!(plan.marker, None);
    }

    #[test]
    fn a_skip_has_no_outcome_and_is_not_acked() {
        let plan = DeliveryPlan::of(
            &followup(),
            &HostVerdict::Skipped {
                reason: "paused".into(),
            },
        );
        assert_eq!(
            plan.outcome, None,
            "nothing happened: not delivered, not dropped, not refused"
        );
        assert!(!plan.ack, "the shipped loop acks only ids the host took");
        assert!(
            plan.retry,
            "a resumed address must be able to take the mail later"
        );
        assert_eq!(plan.marker, Some("deferred"));
    }

    #[test]
    fn a_failure_is_not_acked_and_retries() {
        let plan = DeliveryPlan::of(
            &followup(),
            &HostVerdict::Failed {
                detail: "boom".into(),
            },
        );
        assert_eq!(plan.outcome, None);
        assert!(!plan.ack);
        assert!(plan.retry);
    }

    #[test]
    fn a_refusal_never_reaches_the_host() {
        let plan = DeliveryPlan::of(
            &RouteDecision::Refused {
                reason: RefusalReason::Paused,
            },
            // even if a host somehow said it accepted
            &accepted(),
        );
        assert_eq!(
            plan.outcome,
            Some(DeliverOutcome::Refused {
                reason: Reason::NotVerifiable
            }),
            "a refusal is decided before the host is asked"
        );
        assert!(!plan.ack, "nothing landed, so nothing is acked");
        assert_eq!(plan.marker, Some("refused"));
    }

    #[test]
    fn a_moved_anchor_is_acked_but_marked() {
        let plan = DeliveryPlan::of(
            &RouteDecision::New {
                abandoned_anchor: Some("anchor-old".into()),
            },
            &accepted(),
        );
        assert!(plan.ack, "the mail did land (in a new session)");
        assert_eq!(
            plan.outcome,
            Some(DeliverOutcome::Delivered {
                reason: Some(Reason::NotVerifiable)
            }),
            "delivered with a mark, not a fourth state"
        );
        assert_eq!(plan.marker, Some("anchor-moved"));
    }

    /// C16/C17 are the two evidence lines L2 greps for; they are produced from the decision,
    /// so a delivered-and-marked mail cannot exist without its line.
    #[test]
    fn the_evidence_line_follows_the_decision() {
        let moved = RouteDecision::New {
            abandoned_anchor: Some("anchor-old".into()),
        };
        assert_eq!(
            moved.evidence_line("<root@test.local>", "anchor-new", None),
            Some(
                "[aimail-route] anchor-moved edge=thread from=anchor-old to=anchor-new \
                 thread=<root@test.local>"
                    .to_string()
            )
        );

        let gone = RouteDecision::Gone {
            previous: "sess-old".into(),
        };
        let plan = DeliveryPlan::of(&gone, &accepted());
        assert_eq!(plan.marker, Some("session-gone"));
        assert_eq!(
            gone.evidence_line("<root@test.local>", "anchor-new", Some("sess-new")),
            Some(
                "[aimail-route] session-gone previous=sess-old rehang=sess-new \
                 thread=<root@test.local>"
                    .to_string()
            )
        );

        assert_eq!(
            followup().evidence_line("<root@test.local>", "anchor", Some("s1")),
            None,
            "an ordinary follow-up is not evidence"
        );
        assert_eq!(
            RouteDecision::Refused {
                reason: RefusalReason::Paused
            }
            .evidence_line("<root@test.local>", "anchor", None),
            None,
            "a refusal never reaches the host, so it has no route line"
        );
    }

    #[test]
    fn an_auth_failure_stops_the_group_but_a_transient_one_retries() {
        let fatal = DeliveryPlan::from_failure(&PullFailure::AuthFatal { status: Some(401) });
        assert!(!fatal.retry && !fatal.ack);
        assert_eq!(fatal.marker, Some("auth-fatal"));

        let transient = DeliveryPlan::from_failure(&PullFailure::Transient {
            detail: "reset".into(),
        });
        assert!(transient.retry && !transient.ack);
        assert_eq!(transient.marker, Some("deferred"));
    }
}
