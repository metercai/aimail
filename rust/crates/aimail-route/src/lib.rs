//! Where a delivery goes. Pure decision, no I/O, no host.
//!
//! M1.8's first block: the decision table that `route` owns (design §4.1's `RouteDecision`), built
//! by **composing facts other modules already produced** rather than re-deriving them:
//!
//! | input | produced by |
//! |---|---|
//! | the binding's state (absent / paused / armed) | `aimail-store` |
//! | the thread ledger's answer (`New` / `Followup` / `AnchorMoved`) | `aimail-store::thread_ledger` |
//! | whether the recorded session still exists | the host port, via a probe |
//!
//! The precedence below is the whole content of this crate, and it is ordered by "what the user
//! would least want to be wrong":
//!
//! 1. **no usable binding** ⇒ `Refused`. Nothing else can be decided without an address.
//! 2. **anchor moved** ⇒ `New` with the abandoned edge named. Delivering into a foreign anchor's
//!    session is the one outcome that leaks mail across identities, so it outranks reuse.
//! 3. **recorded session gone** ⇒ `Gone`, carrying the previous id so the marker can name it.
//! 4. **followup, session alive** ⇒ `Followup`.
//! 5. **no edge** ⇒ `New`.
//!
//! `Direct` is deliberately absent: it needs the host's "put it in this exact session" capability,
//! which the M1 host surface does not expose yet. Adding it here without the port would be a
//! decision the kernel cannot carry out.

#![forbid(unsafe_code)]

use aimail_types::Reason;

/// Why a delivery was refused before any session was chosen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RefusalReason {
    /// The address has no binding at all.
    NoBinding,
    /// The binding exists but is paused (a resumed address may take mail later).
    Paused,
    /// The binding has no anchor to route within.
    NoAnchor,
}

/// The facts the decision needs. Every field is produced elsewhere; this crate only orders them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RouteInput {
    /// Does an armed binding exist for this address?
    pub has_binding: bool,
    /// Is it paused?
    pub paused: bool,
    /// Is there an anchor to route within? (`false` for a host that cannot express one.)
    pub has_anchor: bool,
    /// What the thread ledger said.
    pub edge: EdgeState,
    /// Did the host confirm the recorded session still exists? (`None` = could not tell.)
    pub session_alive: Option<bool>,
}

/// What the thread ledger knows about this thread.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EdgeState {
    /// Nothing recorded: a new thread.
    None,
    /// Recorded under the current anchor.
    Followup { session_id: String },
    /// Recorded under another anchor (must be abandoned).
    AnchorMoved {
        session_id: String,
        from_anchor: String,
    },
}

/// Where the delivery goes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RouteDecision {
    /// A new thread (fresh session).
    New {
        /// The foreign anchor that was abandoned, when there was one.
        abandoned_anchor: Option<String>,
    },
    /// An existing thread, in its session.
    Followup {
        /// The recorded session id.
        session_id: String,
    },
    /// The recorded session is gone: start a new one, and say which one was lost.
    Gone {
        /// The session that no longer exists.
        previous: String,
    },
    /// Refused before any session was chosen.
    Refused {
        /// Why.
        reason: RefusalReason,
    },
}

impl RouteDecision {
    /// The mail-layer reason this decision records, if any.
    ///
    /// Refusals and the two downgrades are the cases L2 asserts on; `New`/`Followup` record nothing.
    #[must_use]
    pub fn reason(&self) -> Option<Reason> {
        match self {
            Self::Refused { .. } => Some(Reason::NotVerifiable),
            Self::New {
                abandoned_anchor: Some(_),
            } => Some(Reason::NotVerifiable),
            Self::Gone { .. } => Some(Reason::NotVerifiable),
            Self::New { .. } | Self::Followup { .. } => None,
        }
    }

    /// The marker word the evidence line carries, matching the shipped vocabulary.
    #[must_use]
    pub fn marker(&self) -> Option<&'static str> {
        match self {
            Self::Refused { .. } => Some("refused"),
            Self::New {
                abandoned_anchor: Some(_),
            } => Some("anchor-moved"),
            Self::Gone { .. } => Some("session-gone"),
            Self::New { .. } | Self::Followup { .. } => None,
        }
    }
}

/// Decide where this delivery goes.
#[must_use]
pub fn decide(input: &RouteInput) -> RouteDecision {
    if !input.has_binding {
        return RouteDecision::Refused {
            reason: RefusalReason::NoBinding,
        };
    }
    if input.paused {
        return RouteDecision::Refused {
            reason: RefusalReason::Paused,
        };
    }
    if !input.has_anchor {
        return RouteDecision::Refused {
            reason: RefusalReason::NoAnchor,
        };
    }
    match &input.edge {
        EdgeState::AnchorMoved { from_anchor, .. } => RouteDecision::New {
            abandoned_anchor: Some(from_anchor.clone()),
        },
        EdgeState::Followup { session_id } => match input.session_alive {
            Some(false) => RouteDecision::Gone {
                previous: session_id.clone(),
            },
            // A host that cannot tell (None) keeps the thread: re-creating a session on a probe
            // that failed to answer would fork the conversation for every host without one.
            Some(true) | None => RouteDecision::Followup {
                session_id: session_id.clone(),
            },
        },
        EdgeState::None => RouteDecision::New {
            abandoned_anchor: None,
        },
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

    use super::*;

    fn armed() -> RouteInput {
        RouteInput {
            has_binding: true,
            paused: false,
            has_anchor: true,
            edge: EdgeState::None,
            session_alive: None,
        }
    }

    #[test]
    fn a_missing_or_paused_binding_is_refused_before_anything_else() {
        let mut input = armed();
        input.has_binding = false;
        assert_eq!(
            decide(&input),
            RouteDecision::Refused {
                reason: RefusalReason::NoBinding
            }
        );

        let mut input = armed();
        input.paused = true;
        assert_eq!(
            decide(&input),
            RouteDecision::Refused {
                reason: RefusalReason::Paused
            }
        );

        let mut input = armed();
        input.has_anchor = false;
        assert_eq!(
            decide(&input),
            RouteDecision::Refused {
                reason: RefusalReason::NoAnchor
            }
        );
    }

    #[test]
    fn an_abandoned_anchor_outranks_reuse() {
        let mut input = armed();
        input.edge = EdgeState::AnchorMoved {
            session_id: "sess-old".into(),
            from_anchor: "anchor-foreign".into(),
        };
        input.session_alive = Some(true);
        let decision = decide(&input);
        assert_eq!(
            decision,
            RouteDecision::New {
                abandoned_anchor: Some("anchor-foreign".into())
            },
            "the foreign session must never be reused, even though it is alive"
        );
        assert_eq!(decision.marker(), Some("anchor-moved"));
    }

    #[test]
    fn a_gone_session_is_named_and_a_live_one_is_reused() {
        let mut input = armed();
        input.edge = EdgeState::Followup {
            session_id: "s1".into(),
        };
        input.session_alive = Some(false);
        let decision = decide(&input);
        assert_eq!(
            decision,
            RouteDecision::Gone {
                previous: "s1".into()
            }
        );
        assert_eq!(decision.marker(), Some("session-gone"));

        input.session_alive = Some(true);
        assert_eq!(
            decide(&input),
            RouteDecision::Followup {
                session_id: "s1".into()
            }
        );
    }

    #[test]
    fn a_host_that_cannot_tell_keeps_the_thread() {
        let mut input = armed();
        input.edge = EdgeState::Followup {
            session_id: "s1".into(),
        };
        input.session_alive = None;
        assert_eq!(
            decide(&input),
            RouteDecision::Followup {
                session_id: "s1".into()
            },
            "re-creating on an unanswered probe would fork the conversation on every such host"
        );
    }

    #[test]
    fn a_new_thread_records_nothing() {
        let decision = decide(&armed());
        assert_eq!(
            decision,
            RouteDecision::New {
                abandoned_anchor: None
            }
        );
        assert_eq!(decision.marker(), None);
        assert_eq!(decision.reason(), None);
    }
}
