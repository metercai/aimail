//! The **client half** of Appendix C.1 (the single-slot lease): given the current state and one
//! transport event, what is the next hop.
//!
//! # Why this lives in the kernel and not in each SDK
//!
//! The combination rule is one sentence — *SSE and the long-poll are one client, so falling back is a
//! continuation and must never be mistaken for releasing the slot* — but each SDK that re-implements
//! it gets a different answer at the edges: one treats `409 occupied` as "retry immediately", one as
//! "the mailbox is gone", one drops the stream on a stall and calls it a fresh client. That is how a
//! host matrix ends up with five different C15 verdicts for one contract. So the decision table is
//! here, once, with executable vectors (`vectors/slot_policy.json`), and the SDKs are consumers.
//!
//! # The constants are the contract's, not the gateway's implementation detail
//!
//! Appendix C.1 C1.7 fixes two TTLs because the two transports prove liveness by different
//! signals: a stream by its connection (renewed at every rotation, so the lease must exceed the
//! stream life), a poll by each request (renewed by polling, so it must exceed one hold). The
//! values below MUST equal the gateway's `SLOT_STREAM_LEASE_SECS` / `SLOT_POLL_LEASE_SECS` — the
//! L2 lease conformance asserts the gateway side against the same numbers.
//!
//! # What this module deliberately does not do
//!
//! It does not retry, sleep, or open sockets: it answers "next hop", and the caller owns the loop.
//! A decision that carries a duration carries the *contract's* number, never a backoff that was
//! tuned locally — that is what keeps five hosts on one behaviour.

#![allow(clippy::module_name_repetitions)]

/// Stream lease: **≥** the 300 s stream life, so a healthy stream can never be displaced mid-stream.
pub const STREAM_LEASE_SECS: u64 = 600;
/// Poll lease: **≥** one long-poll hold plus an immediate re-poll.
pub const POLL_LEASE_SECS: u64 = 120;
/// Server-side max life of one SSE response (the gateway rotates here, so this is the renewal period).
pub const MAX_STREAM_LIFE_SECS: u64 = 300;
/// Server-side cap on one long-poll hold (the renew interval for the poll transport).
pub const POLL_HOLD_MAX_MS: u64 = 50_000;

/// Which transport a client is currently on. `None` = nothing opened yet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Transport {
    Stream,
    Poll,
}

/// One thing that happened to the client's transport.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SlotEvent {
    /// The stream connect was accepted: the slot is ours.
    StreamAccepted,
    /// The stream connect answered `409 occupied`: **someone else** holds the slot.
    StreamOccupied,
    /// The stream ended at its max life. This is a rotation, not a failure.
    StreamRotated,
    /// The stream connect failed (DNS/TCP/stall) — not a slot answer at all.
    StreamDropped,
    /// A long-poll round was served.
    PollAccepted,
    /// A long-poll round answered `409 occupied`.
    PollOccupied,
    /// A long-poll round failed in transport with `consecutive` failures so far (1-based).
    PollFailed { consecutive: u32 },
    /// The credential was rejected (401/403). Never a slot question.
    AuthRejected,
}

/// What the caller should do next.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decision {
    /// Stay on the open stream.
    KeepStreaming,
    /// Reconnect the stream **now** with the SAME client id (rotation keeps the lease).
    RotateStream,
    /// Fall back to the long-poll. This is a continuation: it MUST NOT be read as "released".
    FallBackToPoll,
    /// Stay on the long-poll loop.
    StayOnPoll,
    /// Someone else holds the slot; wait this long before trying again. The number is the lease of
    /// the transport we were refused on, i.e. the contract's TTL — shorter retries cannot succeed.
    WaitForLease { seconds: u64 },
    /// Transport-level poll failure: back off, then keep polling.
    RetryPoll { backoff_seconds: u64 },
    /// Probe the stream again after this many poll failures (a fallback is not a destination).
    ProbeStreamAgain,
    /// Stop: the key is refused, retrying cannot help.
    StopAuthRejected,
}

/// Client-side slot state. Deliberately tiny: what transport, and whether the slot is ours.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct SlotState {
    pub transport: Option<Transport>,
    pub holding: bool,
}

impl SlotState {
    /// True when the client believes it holds the slot. Callers use this to decide whether a
    /// fallback request is a continuation (holding) or a fresh claim (not holding).
    #[must_use]
    pub fn lease_is_ours(&self) -> bool {
        self.holding
    }
}

/// How long a client must wait before a client id that is *not* the current holder can take over.
///
/// `silent_secs` is how long the current holder has been silent as far as we can tell (`None` when we
/// cannot tell, which must read as "just now", not as "long ago").
#[must_use]
pub fn takeover_wait_secs(transport: Transport, silent_secs: Option<u64>) -> u64 {
    let lease = match transport {
        Transport::Stream => STREAM_LEASE_SECS,
        Transport::Poll => POLL_LEASE_SECS,
    };
    lease.saturating_sub(silent_secs.unwrap_or(0))
}

/// The policy. Returns the next hop and the state it leaves behind.
#[must_use]
pub fn decide(state: SlotState, event: SlotEvent) -> (Decision, SlotState) {
    match event {
        SlotEvent::AuthRejected => (
            Decision::StopAuthRejected,
            SlotState {
                transport: state.transport,
                holding: false,
            },
        ),
        SlotEvent::StreamAccepted => (
            Decision::KeepStreaming,
            SlotState {
                transport: Some(Transport::Stream),
                holding: true,
            },
        ),
        SlotEvent::StreamRotated => (
            // Rotation is the healthy case: same client id re-acquires, the mailbox stays ours.
            Decision::RotateStream,
            SlotState {
                transport: Some(Transport::Stream),
                holding: true,
            },
        ),
        SlotEvent::StreamDropped => (
            // A dropped stream is not a slot answer. If we were holding, this is a continuation, so
            // the fallback must not be treated as a new claim; if we were not, the poll is simply
            // the next transport to try.
            Decision::FallBackToPoll,
            SlotState {
                transport: Some(Transport::Poll),
                holding: state.holding,
            },
        ),
        SlotEvent::StreamOccupied => {
            // Someone else holds it. Retrying sooner than the lease cannot succeed, and retrying in a
            // spin is what turns one stuck host into a reconnect storm.
            (
                Decision::WaitForLease {
                    seconds: STREAM_LEASE_SECS,
                },
                SlotState {
                    transport: Some(Transport::Stream),
                    holding: false,
                },
            )
        }
        SlotEvent::PollAccepted => (
            Decision::StayOnPoll,
            SlotState {
                transport: Some(Transport::Poll),
                holding: true,
            },
        ),
        SlotEvent::PollOccupied => (
            Decision::WaitForLease {
                seconds: POLL_LEASE_SECS,
            },
            SlotState {
                transport: Some(Transport::Poll),
                holding: false,
            },
        ),
        SlotEvent::PollFailed { consecutive } => {
            let holding = state.holding;
            if consecutive >= 3 {
                // Three transport failures in a row is not a slot problem: probe the stream again
                // rather than living on the fallback forever (a fallback is not a destination).
                (
                    Decision::ProbeStreamAgain,
                    SlotState {
                        transport: Some(Transport::Poll),
                        holding,
                    },
                )
            } else {
                (
                    Decision::RetryPoll {
                        backoff_seconds: 1 << (consecutive.saturating_sub(1)).min(4),
                    },
                    SlotState {
                        transport: Some(Transport::Poll),
                        holding,
                    },
                )
            }
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]
    use super::*;

    fn st(transport: Transport, holding: bool) -> SlotState {
        SlotState {
            transport: Some(transport),
            holding,
        }
    }

    #[test]
    fn rotation_keeps_the_lease_and_the_same_client_id() {
        let (d, s) = decide(st(Transport::Stream, true), SlotEvent::StreamRotated);
        assert_eq!(d, Decision::RotateStream);
        assert!(
            s.lease_is_ours(),
            "rotation must not look like a release (C1.2)"
        );
    }

    #[test]
    fn a_dropped_stream_falls_back_without_dropping_the_claim() {
        let (d, s) = decide(st(Transport::Stream, true), SlotEvent::StreamDropped);
        assert_eq!(d, Decision::FallBackToPoll);
        assert!(
            s.lease_is_ours(),
            "the fallback is a continuation, not a release (C1.3/C1.4)"
        );
    }

    #[test]
    fn a_stranger_waits_a_whole_lease_because_shorter_retries_cannot_win() {
        let (d, _) = decide(st(Transport::Stream, false), SlotEvent::StreamOccupied);
        assert_eq!(
            d,
            Decision::WaitForLease {
                seconds: STREAM_LEASE_SECS
            }
        );
        let (d, _) = decide(st(Transport::Poll, false), SlotEvent::PollOccupied);
        assert_eq!(
            d,
            Decision::WaitForLease {
                seconds: POLL_LEASE_SECS
            }
        );
    }

    #[test]
    fn takeover_honours_the_per_transport_ttl() {
        assert_eq!(
            takeover_wait_secs(Transport::Stream, None),
            STREAM_LEASE_SECS
        );
        assert_eq!(takeover_wait_secs(Transport::Poll, None), POLL_LEASE_SECS);
        assert_eq!(
            takeover_wait_secs(Transport::Poll, Some(100)),
            POLL_LEASE_SECS - 100
        );
        // A holder silent for longer than the lease can be displaced at once.
        assert_eq!(takeover_wait_secs(Transport::Poll, Some(500)), 0);
    }

    #[test]
    fn a_fallback_is_not_a_destination() {
        let (d, _) = decide(
            st(Transport::Poll, true),
            SlotEvent::PollFailed { consecutive: 3 },
        );
        assert_eq!(d, Decision::ProbeStreamAgain);
        let (d, _) = decide(
            st(Transport::Poll, true),
            SlotEvent::PollFailed { consecutive: 1 },
        );
        assert_eq!(d, Decision::RetryPoll { backoff_seconds: 1 });
    }

    #[test]
    fn auth_rejection_is_never_a_slot_answer() {
        let (d, _) = decide(st(Transport::Stream, true), SlotEvent::AuthRejected);
        assert_eq!(d, Decision::StopAuthRejected);
    }

    // The two relationships the contract depends on, checked at compile time: a healthy stream must
    // never be displaced between rotations, and a healthy poll loop must never look dead between two
    // rounds. `const { assert!() }` keeps them out of the test runtime where clippy rightly calls a
    // constant assertion dead weight.
    const _: () = assert!(STREAM_LEASE_SECS >= MAX_STREAM_LIFE_SECS * 2);
    const _: () = assert!(POLL_LEASE_SECS * 1000 >= POLL_HOLD_MAX_MS * 2);
}
