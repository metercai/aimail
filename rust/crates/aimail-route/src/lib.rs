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
//! **E1 (`Direct`)** joined the table in S7: a reply to one of this mailbox's own mails goes to the
//! session that sent it. The fact comes from the local record (`direction=outbound` + the session it
//! was stamped with), so it is a decision the kernel can make and the host can carry out — the
//! earlier note here said the opposite because the record was not yet the kernel's to read.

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
    /// The anchor this mailbox is routing in today (`""` when the host has none). Recorded edges
    /// are only reusable inside it.
    pub current_anchor: String,
    /// The session the *sender* of this mail recorded for it, when the mail is a direct reply to
    /// something this mailbox sent (`E1` in the design's table).
    ///
    /// It outranks the thread ledger because a reply to a specific outgoing mail belongs with the
    /// conversation that sent it, not with whatever session the thread most recently used. It is a
    /// fact the caller reads (local meta + the `In-Reply-To` chain), not a decision.
    pub direct: Option<DirectEdge>,
    /// What the thread ledger said.
    pub edge: EdgeState,
    /// Did the host confirm the recorded session still exists? (`None` = could not tell.)
    pub session_alive: Option<bool>,
}

/// A direct reply's recorded session, plus the anchor it belonged to.
///
/// `anchor` is the workspace the outgoing mail was sent from, as the record kept it. Empty means the
/// mailbox recorded none, and then the anchor cannot be judged — the same rule the thread ledger's
/// edges follow.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DirectEdge {
    /// The session that sent the mail being answered.
    pub session_id: String,
    /// The anchor that session belonged to at send time (`""` when unrecorded).
    pub anchor: String,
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
    /// A direct reply to a mail this mailbox sent: the session that sent it.
    Direct {
        /// The session that sent the mail being answered.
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
            Self::New { .. } | Self::Followup { .. } | Self::Direct { .. } => None,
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
            Self::New { .. } | Self::Followup { .. } | Self::Direct { .. } => None,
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
            Self::Followup { .. }
            | Self::Direct { .. }
            | Self::New { .. }
            | Self::Refused { .. } => None,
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
    // E1 first: a reply to one of our own mails belongs with the session that sent it. Its anchor
    // still has to hold, so a foreign-anchor direct edge is abandoned exactly like a foreign thread
    // edge — the leak C16 forbids does not care which edge found the session.
    if let Some(direct) = &input.direct {
        let foreign = !direct.anchor.is_empty()
            && !input.current_anchor.is_empty()
            && direct.anchor != input.current_anchor;
        if foreign {
            return RouteDecision::New {
                abandoned_anchor: Some(direct.anchor.clone()),
            };
        }
        return match input.session_alive {
            Some(false) => RouteDecision::Gone {
                previous: direct.session_id.clone(),
            },
            Some(true) | None => RouteDecision::Direct {
                session_id: direct.session_id.clone(),
            },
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
            current_anchor: "ws-a".to_string(),
            direct: None,
            edge: EdgeState::None,
            session_alive: None,
        }
    }

    fn direct(session: &str, anchor: &str) -> DirectEdge {
        DirectEdge {
            session_id: session.to_string(),
            anchor: anchor.to_string(),
        }
    }

    #[test]
    fn a_reply_to_our_own_mail_goes_to_the_session_that_sent_it() {
        let mut input = armed();
        input.direct = Some(direct("sess-sent", "ws-a"));
        // The thread ledger would say something else; E1 outranks it because a reply to one mail
        // belongs with the conversation that wrote it, not with the thread's most recent user.
        input.edge = EdgeState::Followup {
            session_id: "sess-thread".to_string(),
        };
        assert_eq!(
            decide(&input),
            RouteDecision::Direct {
                session_id: "sess-sent".to_string()
            }
        );
    }

    #[test]
    fn a_direct_edge_in_another_anchor_is_abandoned_not_used() {
        let mut input = armed();
        input.direct = Some(direct("sess-foreign", "ws-b"));
        assert_eq!(
            decide(&input),
            RouteDecision::New {
                abandoned_anchor: Some("ws-b".to_string())
            },
            "C16 does not care which edge found the session"
        );
    }

    #[test]
    fn an_unrecorded_anchor_cannot_be_judged_so_the_direct_edge_is_kept() {
        let mut input = armed();
        input.direct = Some(direct("sess-sent", ""));
        assert_eq!(
            decide(&input),
            RouteDecision::Direct {
                session_id: "sess-sent".to_string()
            }
        );
        // A host with no anchor at all behaves the same way: nothing to compare against.
        let mut input = armed();
        input.current_anchor = String::new();
        input.direct = Some(direct("sess-sent", "ws-b"));
        assert_eq!(
            decide(&input),
            RouteDecision::Direct {
                session_id: "sess-sent".to_string()
            }
        );
    }

    #[test]
    fn a_gone_direct_session_is_recorded_as_gone_rather_than_reused() {
        let mut input = armed();
        input.direct = Some(direct("sess-sent", "ws-a"));
        input.session_alive = Some(false);
        assert_eq!(
            decide(&input),
            RouteDecision::Gone {
                previous: "sess-sent".to_string()
            }
        );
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
