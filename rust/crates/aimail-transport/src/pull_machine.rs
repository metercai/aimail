//! The pull loop's state machine: events in, effects out (S3 / R3-b).
//!
//! The loop itself is I/O — open a stream, read frames, poll, ack, sleep — and that half is now
//! [`crate::http`] plus the host ports. The half that produced every host-matrix disagreement is
//! the *judgement*: when to stop trusting the stream, how long to back off, when to re-probe, when
//! a healthy round resets the streak. That judgement is here, as a pure function of
//! `(state, event)` returning `Effect`s, so eight behaviours can be pinned by eight unit tests
//! instead of by watching five hosts for an hour.
//!
//! Three rules are deliberate and each one is a defect that shipped once:
//!
//! * **A single failure does not demote the transport.** The stream is the preferred path, and one
//!   drop is normal (rotations, proxies). Only `DEGRADE_AFTER_FAILURES` consecutive failures switch
//!   to polling — the alternative cost a user their real-time delivery after one hiccup.
//! * **A healthy round resets the streak.** Without it, a long-lived mailbox degrades eventually
//!   just by living long enough: three drops spread over a day are not three drops in a row.
//! * **`Unknown` is not `Gone` at the ping layer either.** A ping timeout is a transport event; it
//!   must not be reported as an authentication failure (the loop would stop and the mailbox would
//!   silently stop pulling).
//!
//! The machine decides; it does **not** write the ledger. A line like `skip <email>: … (mail stays
//! pending)` needs the delivery's address and the gateway, which the machine does not have (the same
//! machine serves the tests, the vectors and the FFI handle, none of which own a mailbox). The driver
//! that does own them writes the line — `pull_run::Sink::ledger` — so a rendered line never carries
//! an unfilled `{email}` placeholder into an operator's log.
//!
//! The machine never reads a clock and never sleeps: time arrives as `Tick { monotonic_ms }` and
//! waits leave as `Effect::Sleep`, so a whole day of pacing replays in microseconds.

#![forbid(unsafe_code)]

use aimail_contract::ledger::LedgerTemplate;

/// Which transport the loop is trying to use.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// Not decided yet: probe once, then pick.
    Auto,
    /// Server-sent events (the preferred path).
    Stream,
    /// Long polling (the fallback, and the only path a proxy may allow).
    Poll,
}

/// Consecutive stream failures before the transport is demoted to polling.
pub const DEGRADE_AFTER_FAILURES: u32 = 3;

/// How long one stream is kept before it is rotated (monotonic seconds).
///
/// The gateway has been event-driven since v1.0.19 (`SSE-EVENT-DRIVEN`): a delivery inserted after
/// the stream opened IS pushed, so the old "rotate every 20 s or new mail is invisible" reason is
/// gone. That rotation was also a single-slot gap — a stranger could take the slot between close and
/// reopen (measured 2026-12-05: the dsh S9 probe got 200 six seconds after the host acked a mail on
/// the stream). 330 s sits just above the gateway's own `life_s` (300 s), so the server closes first
/// and the client reconnects; the client must not rotate mid-lease. `MAX_STREAM_LIFE_SECS` (300)
/// bounds what a host may *request*; the client's own fallback rotation deliberately outlives it.
pub const STREAM_LIFE_SECS: u64 = 330;

/// How long polling may run before the stream is probed again.
pub const REPROBE_AFTER_SECS: u64 = 600;

/// Stream-drop backoff, in seconds, indexed by consecutive failure (1 → 1 s, 2 → 2 s, …).
pub const STREAM_BACKOFF_SECS: [u64; 3] = [1, 2, 4];

/// What the driver tells the machine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    /// The loop starts (arms the group).
    Start,
    /// The probe answered: the gateway accepts an event stream (carries the content type so a
    /// mislabelled 200 is not mistaken for a stream).
    ProbeAccepted {
        /// The `Content-Type` the gateway answered with.
        content_type: String,
    },
    /// The probe failed or was refused: stay on polling.
    ProbeRejected {
        /// Why, for the ledger.
        reason: String,
    },
    /// The probe was refused with 401/403: this is an authorisation failure, not "no stream".
    ProbeAuthFailed {
        /// Why, for the ledger.
        reason: String,
    },
    /// The stream opened with a 200 `text/event-stream`.
    StreamAccepted,
    /// A frame carrying `mails` deliveries arrived (0 = a ping).
    StreamFrame {
        /// Deliveries in the frame.
        mails: usize,
    },
    /// The stream ended: server close, read error, proxy.
    StreamDropped {
        /// Why, for the ledger.
        reason: String,
    },
    /// Opening/reading the stream was refused with 401/403.
    StreamAuthFailed {
        /// Why, for the ledger.
        reason: String,
    },
    /// No ping within the ping window.
    PingTimeout,
    /// The client closed the stream at its own max life: rotate without counting a failure.
    StreamRotated,
    /// The stream has been open this long (monotonic ms) — drives rotation.
    Tick {
        /// Milliseconds on the monotonic clock.
        monotonic_ms: u64,
    },
    /// The key's slot is held by another client id (409): wait the lease, keep the failure streak.
    SlotOccupied {
        /// The slot policy's wait, in milliseconds.
        wait_ms: u64,
    },
    /// A poll round came back empty.
    PollEmpty,
    /// A poll round delivered `mails` deliveries.
    PollDelivered {
        /// Deliveries in the round.
        mails: usize,
    },
    /// A poll round failed. `auth` = 401/403 (fatal for the whole group).
    PollFailed {
        /// The failure text, for the ledger.
        reason: String,
        /// The gateway rejected the key (fatal).
        auth: bool,
    },
    /// The host or the user asked to stop.
    Stop,
}

/// What the driver must do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Effect {
    /// Probe once for stream support.
    Probe,
    /// Open (or re-open) the event stream.
    OpenStream,
    /// Run one long-poll round.
    Poll {
        /// Batch limit.
        limit: u32,
    },
    /// Wait, then continue. `why` is for the ledger (never parsed).
    Sleep {
        /// Milliseconds.
        ms: u64,
        /// Short stable token: `interval` / `backoff` / `reprobe`.
        why: &'static str,
    },
    /// Append one evidence line.
    Ledger {
        /// A template from `aimail-contract` (never a hand-written string).
        template: LedgerTemplate,
        /// Field values, already rendered to strings.
        fields: Vec<(&'static str, String)>,
    },
    /// Stop the loop. `fatal` means "do not re-arm this group".
    Stop {
        /// Whether the stop is an authorisation failure.
        fatal: bool,
        /// Short reason token.
        why: &'static str,
    },
}

/// The loop's state. Public fields only for the driver's state line (`§8.4`: mode / streaks).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PullState {
    /// Which transport is in use.
    pub mode: Mode,
    /// Consecutive stream failures (reset by a healthy frame).
    pub stream_failures: u32,
    /// Consecutive poll failures (reset by a successful round).
    pub poll_failures: u32,
    /// Monotonic ms when the current stream was opened.
    pub stream_opened_at: Option<u64>,
    /// Monotonic ms of the last probe (drives the re-probe cadence).
    pub last_probe_at: Option<u64>,
    /// Deliveries handed to the host and acked.
    pub delivered: u64,
    /// Whether the loop has stopped.
    pub stopped: bool,
    /// Why it stopped (`""` while running).
    pub stop_reason: &'static str,
}

impl Default for PullState {
    fn default() -> Self {
        Self {
            mode: Mode::Auto,
            stream_failures: 0,
            poll_failures: 0,
            stream_opened_at: None,
            last_probe_at: None,
            delivered: 0,
            stopped: false,
            stop_reason: "",
        }
    }
}

/// The pull state machine.
#[derive(Debug, Clone)]
pub struct PullMachine {
    /// Batch limit for polls.
    pub limit: u32,
    /// Poll interval in milliseconds.
    pub interval_ms: u64,
    /// The transport the caller asked for. `start()` must honour it: resetting to `Auto` here threw
    /// away `AIMAIL_PULL_MODE=stream`, so a host that hit three 409s during a restart demoted itself
    /// to polling and lost the single slot for the rest of the process (measured 2026-12-05: dsh
    /// reconnected every 30 s instead of holding the stream, and the S9 second-client probe got 200).
    pub configured_mode: Mode,
    /// State, exposed for the status line.
    pub state: PullState,
}

impl PullMachine {
    /// A machine for one group: `limit` is the poll batch size, `interval_ms` the poll cadence.
    #[must_use]
    pub fn new(limit: u32, interval_ms: u64) -> Self {
        Self {
            limit: limit.max(1),
            interval_ms: if interval_ms == 0 {
                30_000
            } else {
                interval_ms
            },
            configured_mode: Mode::Auto,
            state: PullState::default(),
        }
    }

    /// Bind the caller's requested transport. `Auto` may degrade to polling; `Stream` and `Poll`
    /// must not (the contract's mode table in `docs/aimail-host-sse-contract-v2.md` §8).
    #[must_use]
    pub fn with_mode(mut self, mode: Mode) -> Self {
        self.configured_mode = mode;
        self
    }

    /// Feed one event, get the effects the driver must perform, in order.
    pub fn on(&mut self, event: Event, now_ms: u64) -> Vec<Effect> {
        if self.state.stopped {
            return Vec::new();
        }
        match event {
            Event::Start => self.start(),
            Event::ProbeAccepted { content_type } => self.probe_accepted(&content_type, now_ms),
            Event::ProbeRejected { reason } => self.probe_rejected(&reason, now_ms),
            Event::ProbeAuthFailed { reason } => self.auth_failed(&reason),
            Event::StreamAccepted => self.stream_accepted(now_ms),
            Event::StreamFrame { mails } => self.stream_frame(mails),
            Event::StreamDropped { reason } => self.stream_lost(&reason),
            Event::StreamAuthFailed { reason } => self.auth_failed(&reason),
            // A rotation is what the client asked for: reopen (and catch up with one poll) but do not
            // touch `stream_failures`, or three healthy rotations would demote a working stream.
            Event::StreamRotated => {
                self.state.stream_opened_at = Some(now_ms);
                vec![Effect::OpenStream, Effect::Poll { limit: self.limit }]
            }
            Event::PingTimeout => self.stream_lost("ping timeout"),
            Event::Tick { monotonic_ms } => self.tick(monotonic_ms),
            Event::PollEmpty => self.poll_round(0, now_ms),
            // C1.7: the slot is a lease, not a broken link. Sleeping the policy's wait keeps
            // `poll_failures` clean (an exponential backoff capped at 300 s would retry *before* the
            // 600 s stream lease it has to outlast).
            Event::SlotOccupied { wait_ms } => vec![Effect::Sleep {
                ms: wait_ms,
                why: "slot",
            }],
            Event::PollDelivered { mails } => self.poll_round(mails, now_ms),
            Event::PollFailed { reason, auth } => self.poll_failed(&reason, auth),
            Event::Stop => self.stop(false, "stopped"),
        }
    }

    fn start(&mut self) -> Vec<Effect> {
        self.state.mode = self.configured_mode;
        match self.configured_mode {
            Mode::Poll => vec![Effect::Poll { limit: self.limit }],
            Mode::Stream | Mode::Auto => vec![Effect::Probe],
        }
    }

    fn probe_accepted(&mut self, content_type: &str, now_ms: u64) -> Vec<Effect> {
        self.state.last_probe_at = Some(now_ms);
        if !content_type.starts_with("text/event-stream") {
            // A 200 that is not a stream is a *refused* probe: opening it would busy-loop on an
            // empty body and never deliver.
            return self.probe_rejected("probe answered 200 but not text/event-stream", now_ms);
        }
        self.state.mode = Mode::Stream;
        self.state.stream_failures = 0;
        self.state.stream_opened_at = Some(now_ms);
        // Open only. A catch-up poll here was tried and reverted: the poll holds the loop (a long-poll
        // is up to 50 s) while the freshly opened stream ages, so the stream was expired the moment it
        // was read and the loop reopened — measured 38 `stream_opened` in 2.5 min instead of 8. The
        // rotation (every STREAM_LIFE_MS) already polls, so the mail that arrives before an open is
        // picked up then.
        vec![Effect::OpenStream]
    }

    fn probe_rejected(&mut self, reason: &str, now_ms: u64) -> Vec<Effect> {
        self.state.last_probe_at = Some(now_ms);
        let _ = reason;
        if self.configured_mode == Mode::Stream {
            // A stream-only host must not silently become a poller: a 404/405 (or a 200 that is not
            // text/event-stream) is retried as a stream probe with the same backoff ladder.
            self.state.stream_failures = self.state.stream_failures.saturating_add(1);
            let index =
                (self.state.stream_failures as usize - 1).min(STREAM_BACKOFF_SECS.len() - 1);
            let backoff = STREAM_BACKOFF_SECS[index];
            return vec![
                Effect::Sleep {
                    ms: backoff * 1_000,
                    why: "backoff",
                },
                Effect::Probe,
            ];
        }
        self.state.mode = Mode::Poll;
        vec![Effect::Poll { limit: self.limit }]
    }

    fn stream_accepted(&mut self, now_ms: u64) -> Vec<Effect> {
        self.state.mode = Mode::Stream;
        self.state.stream_opened_at = Some(now_ms);
        Vec::new()
    }

    fn stream_frame(&mut self, mails: usize) -> Vec<Effect> {
        if mails > 0 {
            // Rule 2: one delivered frame proves the path works; the streak is history.
            self.state.stream_failures = 0;
            self.state.delivered = self.state.delivered.saturating_add(mails as u64);
        }
        Vec::new()
    }

    fn stream_lost(&mut self, reason: &str) -> Vec<Effect> {
        self.state.stream_opened_at = None;
        let _ = reason;
        self.state.stream_failures = self.state.stream_failures.saturating_add(1);
        let mut effects: Vec<Effect> = Vec::new();
        if self.configured_mode == Mode::Auto
            && self.state.stream_failures >= DEGRADE_AFTER_FAILURES
        {
            // Rule 1: only now is the preferred path given up — and only for `Auto`. A host that
            // asked for `stream` keeps reconnecting; demoting it would hand the slot to a poll cadence.
            self.state.mode = Mode::Poll;
            self.state.stream_failures = 0;
            self.state.poll_failures = 0;
            effects.push(Effect::Poll { limit: self.limit });
            return effects;
        }
        let index = (self.state.stream_failures as usize - 1).min(STREAM_BACKOFF_SECS.len() - 1);
        let backoff = STREAM_BACKOFF_SECS[index];
        effects.push(Effect::Sleep {
            ms: backoff * 1_000,
            why: "backoff",
        });
        effects.push(Effect::OpenStream);
        effects
    }

    /// A 401/403 from any leg is terminal for this group: the gateway is the authority and it has
    /// rejected the key/anchor. Never loop on it as if it were a transient network failure.
    fn auth_failed(&mut self, reason: &str) -> Vec<Effect> {
        self.state.stream_opened_at = None;
        if reason.starts_with("anchor") {
            self.stop(true, "anchor-refused")
        } else {
            self.stop(true, "auth-fatal")
        }
    }

    fn tick(&mut self, now_ms: u64) -> Vec<Effect> {
        match self.state.mode {
            Mode::Stream => {
                let Some(opened) = self.state.stream_opened_at else {
                    return Vec::new();
                };
                if now_ms.saturating_sub(opened) >= STREAM_LIFE_SECS * 1_000 {
                    // A stream is rotated before a proxy or a load balancer decides to cut it — and the
                    // rotation is the ONLY chance to catch what the open stream did not push: the
                    // gateway hands out a delivery on the stream it was inserted into, so anything
                    // inserted after `stream_opened` is invisible until a fresh connection or a poll.
                    // Without the Poll here the loop reopens a stream that reports `queued=0` and the
                    // mail stays pending forever (measured: pending=1 while streams rotated every 21 s).
                    self.state.stream_opened_at = Some(now_ms);
                    return vec![
                        Effect::Sleep {
                            ms: 0,
                            why: "rotate",
                        },
                        Effect::OpenStream,
                        Effect::Poll { limit: self.limit },
                    ];
                }
                Vec::new()
            }
            Mode::Poll => {
                let Some(probed) = self.state.last_probe_at else {
                    return vec![Effect::Probe];
                };
                if now_ms.saturating_sub(probed) >= REPROBE_AFTER_SECS * 1_000 {
                    // Rule: a fallback is not a destination — re-probe on a slow cadence.
                    self.state.last_probe_at = Some(now_ms);
                    return vec![Effect::Probe];
                }
                Vec::new()
            }
            // `Auto` means "waiting for the probe answer"; ticking must not start a second one.
            Mode::Auto => Vec::new(),
        }
    }

    fn poll_round(&mut self, mails: usize, now_ms: u64) -> Vec<Effect> {
        self.state.poll_failures = 0;
        self.state.delivered = self.state.delivered.saturating_add(mails as u64);
        if mails > 0 {
            // A busy mailbox must not be throttled by its own interval.
            return vec![Effect::Poll { limit: self.limit }];
        }
        if self.state.mode == Mode::Stream {
            // A catch-up poll that found nothing must NOT schedule another poll: in stream mode the
            // next useful action is reading the stream, and a self-feeding poll chain would starve
            // the frame read (an always-non-empty effect queue is never idle).
            return Vec::new();
        }
        // Keep the re-probe cadence honest even when no tick arrives.
        if let Some(probed) = self.state.last_probe_at {
            if now_ms.saturating_sub(probed) >= REPROBE_AFTER_SECS * 1_000 {
                self.state.last_probe_at = Some(now_ms);
                return vec![Effect::Probe];
            }
        }
        vec![
            Effect::Sleep {
                ms: self.interval_ms,
                why: "interval",
            },
            Effect::Poll { limit: self.limit },
        ]
    }

    fn poll_failed(&mut self, reason: &str, auth: bool) -> Vec<Effect> {
        self.state.poll_failures = self.state.poll_failures.saturating_add(1);
        if auth {
            // The gateway is the authority, but it is telling us WHICH authority failed:
            //   * `anchor_*` — the claim we send no longer covers the group (an address was added or
            //     moved after arm time). The key is fine; the host must re-arm with the current member
            //     set, and treating it as a dead key would force a pointless re-activation.
            //   * anything else — the key itself was rejected: stop, never retryable.
            return self.auth_failed(reason);
        }
        let backoff = self
            .interval_ms
            .saturating_mul(1 << self.state.poll_failures.min(8));
        let _ = reason;
        vec![
            Effect::Sleep {
                ms: backoff.min(300_000),
                why: "backoff",
            },
            Effect::Poll { limit: self.limit },
        ]
    }

    fn stop(&mut self, fatal: bool, why: &'static str) -> Vec<Effect> {
        self.state.stopped = true;
        self.state.stop_reason = why;
        let mut effects = Vec::new();
        let _ = fatal;
        effects.push(Effect::Stop { fatal, why });
        effects
    }
}

#[cfg(test)]
mod tests {
    // Test code may assert hard: a failed expectation is the point.
    #![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

    use super::*;

    fn machine() -> PullMachine {
        PullMachine::new(20, 30_000)
    }

    fn kinds(effects: &[Effect]) -> Vec<&'static str> {
        effects
            .iter()
            .map(|effect| match effect {
                Effect::Probe => "probe",
                Effect::OpenStream => "open-stream",
                Effect::Poll { .. } => "poll",
                Effect::Sleep { .. } => "sleep",
                Effect::Ledger { .. } => "ledger",
                Effect::Stop { .. } => "stop",
            })
            .collect()
    }

    /// 1. Auto detection: a probe decides the transport, once.
    #[test]
    fn a_probe_picks_the_stream_or_falls_back_to_polling() {
        let mut machine = machine();
        assert_eq!(kinds(&machine.on(Event::Start, 0)), vec!["probe"]);
        assert_eq!(machine.state.mode, Mode::Auto);

        let effects = machine.on(
            Event::ProbeAccepted {
                content_type: "text/event-stream; charset=utf-8".into(),
            },
            1_000,
        );
        assert!(kinds(&effects).contains(&"open-stream"));
        assert_eq!(machine.state.mode, Mode::Stream);

        // A 200 that is not a stream is a refused probe, not a stream with no frames.
        let mut machine = self::machine();
        machine.on(Event::Start, 0);
        let effects = machine.on(
            Event::ProbeAccepted {
                content_type: "application/json".into(),
            },
            1_000,
        );
        assert!(kinds(&effects).contains(&"poll"));
        assert_eq!(machine.state.mode, Mode::Poll);
    }

    /// 2. Only consecutive failures demote the transport.
    #[test]
    fn a_single_drop_backs_off_instead_of_demoting() {
        let mut machine = machine();
        machine.on(Event::Start, 0);
        machine.on(
            Event::ProbeAccepted {
                content_type: "text/event-stream".into(),
            },
            0,
        );

        let effects = machine.on(
            Event::StreamDropped {
                reason: "proxy".into(),
            },
            2_000,
        );
        assert_eq!(
            machine.state.mode,
            Mode::Stream,
            "one drop is not a verdict"
        );
        let sleep = effects
            .iter()
            .find_map(|effect| match effect {
                Effect::Sleep { ms, why } => Some((*ms, *why)),
                _ => None,
            })
            .expect("a backoff");
        assert_eq!(sleep, (1_000, "backoff"));
        assert!(kinds(&effects).contains(&"open-stream"));

        machine.on(
            Event::StreamDropped {
                reason: "proxy".into(),
            },
            3_000,
        );
        assert_eq!(machine.state.stream_failures, 2);
        assert_eq!(machine.state.mode, Mode::Stream);

        let effects = machine.on(
            Event::StreamDropped {
                reason: "proxy".into(),
            },
            4_000,
        );
        assert_eq!(
            machine.state.mode,
            Mode::Poll,
            "three in a row is a pattern"
        );
        assert!(kinds(&effects).contains(&"poll"));
    }

    /// 3. A healthy round resets the streak, so drops spread over time never accumulate.
    #[test]
    fn a_delivered_frame_resets_the_failure_streak() {
        let mut machine = machine();
        machine.on(Event::Start, 0);
        machine.on(
            Event::ProbeAccepted {
                content_type: "text/event-stream".into(),
            },
            0,
        );
        for round in 0..6 {
            machine.on(
                Event::StreamDropped {
                    reason: "flaky".into(),
                },
                (round * 10) as u64,
            );
            machine.on(Event::StreamFrame { mails: 1 }, (round * 10 + 1) as u64);
            machine.on(Event::StreamAccepted, (round * 10 + 2) as u64);
        }
        assert_eq!(
            machine.state.mode,
            Mode::Stream,
            "six isolated drops, no degradation"
        );
        assert_eq!(machine.state.stream_failures, 0);
        assert_eq!(machine.state.delivered, 6);
    }

    /// 4. A ping timeout is a transport event, never an auth failure.
    #[test]
    fn a_ping_timeout_is_a_drop_not_an_auth_failure() {
        let mut machine = machine();
        machine.on(Event::Start, 0);
        machine.on(
            Event::ProbeAccepted {
                content_type: "text/event-stream".into(),
            },
            0,
        );
        let effects = machine.on(Event::PingTimeout, 31_000);
        assert!(
            !effects
                .iter()
                .any(|effect| matches!(effect, Effect::Stop { .. })),
            "a quiet stream is not a rejected key"
        );
        assert!(kinds(&effects).contains(&"open-stream"));
    }

    /// 5. A stream is rotated on its own lifetime, not only when it breaks.
    #[test]
    fn a_stream_is_rotated_at_its_lifetime() {
        let mut machine = machine();
        machine.on(Event::Start, 0);
        machine.on(
            Event::ProbeAccepted {
                content_type: "text/event-stream".into(),
            },
            0,
        );
        let life = STREAM_LIFE_SECS * 1_000;
        assert!(machine
            .on(
                Event::Tick {
                    monotonic_ms: life - 1_000
                },
                life - 1_000
            )
            .is_empty());
        let effects = machine.on(Event::Tick { monotonic_ms: life }, life);
        assert!(
            kinds(&effects).contains(&"open-stream"),
            "rotate before the proxy does"
        );
        assert_eq!(machine.state.stream_opened_at, Some(life));
        assert_eq!(
            machine.state.stream_failures, 0,
            "a rotation is not a failure"
        );
    }

    /// 6. Polling paces itself: empty sleeps the interval, a delivered batch does not.
    #[test]
    fn polling_paces_itself_and_never_throttles_a_busy_mailbox() {
        let mut machine = machine();
        machine.on(Event::Start, 0);
        machine.on(
            Event::ProbeRejected {
                reason: "no stream".into(),
            },
            0,
        );
        let effects = machine.on(Event::PollEmpty, 1_000);
        assert_eq!(
            kinds(&effects),
            vec!["sleep", "poll"],
            "an empty poll waits one interval"
        );
        let effects = machine.on(Event::PollDelivered { mails: 3 }, 2_000);
        assert_eq!(
            kinds(&effects),
            vec!["poll"],
            "a busy mailbox is not throttled"
        );
        assert_eq!(machine.state.delivered, 3);
    }

    /// 7. A fallback is not a destination: polling re-probes on a slow cadence.
    #[test]
    fn polling_re_probes_on_its_cadence() {
        let mut machine = machine();
        machine.on(Event::Start, 0);
        machine.on(
            Event::ProbeRejected {
                reason: "no stream".into(),
            },
            1_000,
        );
        assert!(machine
            .on(
                Event::Tick {
                    monotonic_ms: 600_000
                },
                600_000
            )
            .is_empty());
        let effects = machine.on(
            Event::Tick {
                monotonic_ms: 601_000,
            },
            601_000,
        );
        assert_eq!(kinds(&effects), vec!["probe"]);
    }

    /// 8. Cancellation is immediate and never sleeps.
    #[test]
    fn stopping_is_immediate_and_silent_afterwards() {
        let mut machine = machine();
        machine.on(Event::Start, 0);
        let effects = machine.on(Event::Stop, 5);
        assert_eq!(kinds(&effects), vec!["stop"]);
        assert!(machine.state.stopped);
        assert!(
            machine.on(Event::PollEmpty, 6).is_empty(),
            "a stopped loop does nothing"
        );
    }

    #[test]
    fn an_auth_failure_stops_the_group_and_is_never_retried() {
        let mut machine = machine();
        machine.on(Event::Start, 0);
        machine.on(
            Event::ProbeRejected {
                reason: "no stream".into(),
            },
            0,
        );
        let effects = machine.on(
            Event::PollFailed {
                reason: "401 invalid signature".into(),
                auth: true,
            },
            1_000,
        );
        let stop = effects
            .iter()
            .find_map(|effect| match effect {
                Effect::Stop { fatal, why } => Some((*fatal, *why)),
                _ => None,
            })
            .expect("a stop");
        assert_eq!(stop, (true, "auth-fatal"));
        assert!(!effects
            .iter()
            .any(|effect| matches!(effect, Effect::Poll { .. })));
    }

    #[test]
    fn a_stream_403_stops_the_group_instead_of_backing_off() {
        let mut machine = PullMachine::new(20, 30_000);
        machine.on(Event::Start, 0);
        machine.on(
            Event::ProbeAccepted {
                content_type: "text/event-stream".into(),
            },
            0,
        );
        let effects = machine.on(
            Event::StreamAuthFailed {
                reason: "HTTP 403 application/json".into(),
            },
            1_000,
        );
        assert!(effects.iter().any(|effect| matches!(
            effect,
            Effect::Stop {
                fatal: true,
                why: "auth-fatal"
            }
        )));
        assert!(!effects
            .iter()
            .any(|effect| matches!(effect, Effect::OpenStream | Effect::Sleep { .. })));
    }

    #[test]
    fn a_transport_failure_backs_off_exponentially_with_a_ceiling() {
        let mut machine = PullMachine::new(20, 30_000);
        machine.on(Event::Start, 0);
        machine.on(
            Event::ProbeRejected {
                reason: "no stream".into(),
            },
            0,
        );
        let mut last = 0;
        for round in 1..=12u64 {
            let effects = machine.on(
                Event::PollFailed {
                    reason: "timeout".into(),
                    auth: false,
                },
                round * 1_000,
            );
            let ms = effects
                .iter()
                .find_map(|effect| match effect {
                    Effect::Sleep { ms, .. } => Some(*ms),
                    _ => None,
                })
                .expect("a backoff");
            assert!(ms >= last, "backoff must not shrink ({ms} < {last})");
            assert!(ms <= 300_000, "the shipped 300 s ceiling: {ms}");
            last = ms;
        }
    }

    #[test]
    fn the_machine_decides_and_does_not_write_the_ledger() {
        // A ledger line needs the delivery's address and the gateway; this machine has neither, so
        // a line it wrote would carry an unfilled `{email}` into an operator's log. The driver
        // (`pull_run::Sink`) owns that.
        let mut machine = machine();
        machine.on(Event::Start, 0);
        let effects = machine.on(
            Event::ProbeRejected {
                reason: "no stream".into(),
            },
            0,
        );
        assert!(
            !effects
                .iter()
                .any(|effect| matches!(effect, Effect::Ledger { .. })),
            "no ledger effect from the machine: {effects:?}"
        );
        assert!(effects
            .iter()
            .any(|effect| matches!(effect, Effect::Poll { .. })));
    }
}
