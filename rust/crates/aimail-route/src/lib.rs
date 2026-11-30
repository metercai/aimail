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

/// Which edge an anchor-move was detected on.
///
/// The design's C16 line carries it as `edge=direct|thread`. `Direct` is not producible in M1
/// (the host surface has no "put it in this exact session" capability), so the variant exists
/// so the *line* is complete when it is: a log format that gains a value later is a format
/// every log parser has to be changed for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EdgeKind {
    /// The host can name the session directly.
    Direct,
    /// The edge was found through the thread ledger (the M1 case).
    Thread,
}

impl EdgeKind {
    /// The word the evidence line carries.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Direct => "direct",
            Self::Thread => "thread",
        }
    }
}

/// The C16 evidence line: a thread that belongs to another anchor is abandoned, not reused.
///
/// The format is the design's (`[aimail-route] anchor-moved edge=… from=… to=… thread=…`),
/// because L2 asserts on it by text. `from` and `to` are the anchors, and an empty anchor is
/// rendered as `(none)` rather than as an empty field — a truncated log line that reads
/// `to=` is indistinguishable from a bug in the caller.
#[must_use]
pub fn anchor_moved_line(
    edge: EdgeKind,
    from_anchor: &str,
    to_anchor: &str,
    thread: &str,
) -> String {
    format!(
        "[aimail-route] anchor-moved edge={} from={} to={} thread={}",
        edge.as_str(),
        or_none(from_anchor),
        or_none(to_anchor),
        or_none(thread)
    )
}

/// The C17 evidence line: the recorded session is gone and the thread is rehung.
///
/// `previous` is the session that disappeared, `rehang` the one the thread moves to — the pair
/// is what makes an otherwise silent redirect auditable (contract §9.3).
#[must_use]
pub fn session_gone_line(previous: &str, rehang: &str, thread: &str) -> String {
    format!(
        "[aimail-route] session-gone previous={} rehang={} thread={}",
        or_none(previous),
        or_none(rehang),
        or_none(thread)
    )
}

fn or_none(value: &str) -> &str {
    if value.is_empty() {
        "(none)"
    } else {
        value
    }
}

impl RouteDecision {
    /// The C16/C17 evidence line this decision produces, if any.
    ///
    /// `rehang` is the session the thread moves to and is therefore known only *after* the
    /// host allocates it — hence the parameter rather than a field. A refusal has no line here:
    /// it never reaches the host, and its evidence is the pull loop's skip/refuse record.
    #[must_use]
    pub fn evidence_line(
        &self,
        thread: &str,
        current_anchor: &str,
        rehang: Option<&str>,
    ) -> Option<String> {
        match self {
            Self::New {
                abandoned_anchor: Some(from),
            } => Some(anchor_moved_line(
                EdgeKind::Thread,
                from,
                current_anchor,
                thread,
            )),
            Self::Gone { previous } => {
                Some(session_gone_line(previous, rehang.unwrap_or(""), thread))
            }
            Self::Followup { .. } | Self::New { .. } | Self::Refused { .. } => None,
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
    fn the_c16_line_is_the_designs_format() {
        assert_eq!(
            anchor_moved_line(
                EdgeKind::Thread,
                "anchor-old",
                "anchor-new",
                "<root@test.local>"
            ),
            "[aimail-route] anchor-moved edge=thread from=anchor-old to=anchor-new \
             thread=<root@test.local>"
        );
        assert_eq!(
            anchor_moved_line(EdgeKind::Direct, "a", "b", ""),
            "[aimail-route] anchor-moved edge=direct from=a to=b thread=(none)",
            "an empty field must read (none), never a dangling `thread=`"
        );
    }

    #[test]
    fn the_c17_line_names_both_sessions() {
        assert_eq!(
            session_gone_line("sess-old", "sess-new", "<root@test.local>"),
            "[aimail-route] session-gone previous=sess-old rehang=sess-new \
             thread=<root@test.local>"
        );
        assert_eq!(
            session_gone_line("", "sess-new", ""),
            "[aimail-route] session-gone previous=(none) rehang=sess-new thread=(none)"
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
