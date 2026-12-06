//! The pull loop's two decisions: what interval to run at, and whether a failure is fatal.
//!
//! Transcribed from `pysdk/aimail/com/system_pull.py`'s `_run`. The loop itself is I/O (threads,
//! sleeps, sockets); what is worth transcribing into the kernel is the judgement around it, because
//! both judgements show up as evidence lines that L2 asserts on.
//!
//! # 1. Interval resolution
//!
//! `interval` (seconds) wins if present; otherwise `interval_ms / 1000`, defaulting to 30 s; the
//! batch limit defaults to 20. Both defaults mirror `aimail_base.DEFAULT_PULL_INTERVAL_MS` /
//! `DEFAULT_PULL_LIMIT` — kept as constants here rather than magic numbers at the call site.
//!
//! # 2. Failure classification — the load-bearing one
//!
//! The shipped rule: an exception whose text contains `auth` (case-insensitive) is **fatal for the
//! whole group**, and the gateway is treated as the authority on the binding's claims — every
//! member stops being armable until it is re-bound with an activation code. Any other exception is
//! a stream failure: log it, keep the group alive, retry on the next tick.
//!
//! Getting this backwards is expensive in both directions: classifying a network blip as fatal
//! disarms a user's mailbox for no reason, and classifying a rejected key as retryable means the
//! SDK hammers the gateway forever while silently never delivering.

#![forbid(unsafe_code)]

/// Default poll interval (milliseconds), mirroring `aimail_base.DEFAULT_PULL_INTERVAL_MS`.
use aimail_types::HostVerdict;

pub const DEFAULT_PULL_INTERVAL_MS: i64 = 30_000;

/// Default batch size, mirroring `aimail_base.DEFAULT_PULL_LIMIT`.
pub const DEFAULT_PULL_LIMIT: u32 = 20;

/// The resolved pull settings for one group.
#[derive(Debug, Clone, PartialEq)]
pub struct PullSettings {
    /// Whole seconds between polls.
    pub interval_secs: f64,
    /// Maximum mails per request.
    pub limit: u32,
    /// Transport mode the gateway reported (`sse` / `poll`), when it said.
    pub mode: Option<String>,
}

impl Default for PullSettings {
    fn default() -> Self {
        Self {
            interval_secs: (DEFAULT_PULL_INTERVAL_MS as f64) / 1000.0,
            limit: DEFAULT_PULL_LIMIT,
            mode: None,
        }
    }
}

impl PullSettings {
    /// Resolve settings from what the gateway reported.
    ///
    /// `interval` (seconds) wins over `interval_ms`; a non-positive or unparsable value falls back
    /// to the default rather than producing a zero-delay busy loop — a poll loop with a 0 s
    /// interval is indistinguishable from a denial-of-service against the gateway.
    #[must_use]
    pub fn resolve(
        interval: Option<f64>,
        interval_ms: Option<i64>,
        limit: Option<u32>,
        mode: Option<&str>,
    ) -> Self {
        let mut settings = Self::default();
        if let Some(secs) = interval {
            if secs.is_finite() && secs > 0.0 {
                settings.interval_secs = secs;
            }
        } else if let Some(ms) = interval_ms {
            if ms > 0 {
                settings.interval_secs = (ms as f64) / 1000.0;
            }
        }
        if let Some(limit) = limit {
            if limit > 0 {
                settings.limit = limit;
            }
        }
        settings.mode = mode.map(str::to_string);
        settings
    }
}

/// What a failed tick means for the group.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PullFailure {
    /// The gateway rejected the key. The group is disarmed until the address is re-bound.
    AuthFatal {
        /// The gateway's status, when the caller has one.
        status: Option<u16>,
    },
    /// Anything else: log, keep the group alive, retry on the next interval.
    Transient {
        /// The error text, for the log line.
        detail: String,
    },
}

impl PullFailure {
    /// Classify one failed tick.
    ///
    /// The `auth` substring rule is the shipped one; it is written as a classifier rather than a
    /// string check at the call site so the "fatal vs transient" branch exists in exactly one place.
    #[must_use]
    pub fn classify(detail: &str, status: Option<u16>) -> Self {
        if detail.to_lowercase().contains("auth") {
            Self::AuthFatal { status }
        } else {
            Self::Transient {
                detail: detail.to_string(),
            }
        }
    }

    /// Whether the group must stop polling.
    #[must_use]
    pub fn is_fatal(&self) -> bool {
        matches!(self, Self::AuthFatal { .. })
    }

    /// Whether the members must be disarmed (only an auth rejection does that).
    #[must_use]
    pub fn disarms_members(&self) -> bool {
        self.is_fatal()
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

    use super::*;

    #[test]
    fn defaults_mirror_the_shipped_constants() {
        let settings = PullSettings::default();
        assert_eq!(settings.interval_secs, 30.0);
        assert_eq!(settings.limit, 20);
        assert_eq!(settings.mode, None);
    }

    #[test]
    fn interval_seconds_win_over_milliseconds() {
        let s = PullSettings::resolve(Some(5.5), Some(90_000), None, Some("sse"));
        assert_eq!(
            s.interval_secs, 5.5,
            "the seconds field is authoritative when present"
        );
        assert_eq!(s.limit, 20);
        assert_eq!(s.mode.as_deref(), Some("sse"));

        let ms_only = PullSettings::resolve(None, Some(15_000), Some(50), None);
        assert_eq!(ms_only.interval_secs, 15.0);
        assert_eq!(ms_only.limit, 50);
    }

    #[test]
    fn a_zero_or_negative_interval_never_becomes_a_busy_loop() {
        for bad in [Some(0.0), Some(-1.0), Some(f64::NAN)] {
            assert_eq!(
                PullSettings::resolve(bad, None, None, None).interval_secs,
                30.0,
                "a non-positive interval falls back to the default, not to zero: {bad:?}"
            );
        }
        assert_eq!(
            PullSettings::resolve(None, Some(0), None, None).interval_secs,
            30.0
        );
        assert_eq!(PullSettings::resolve(None, None, Some(0), None).limit, 20);
    }

    #[test]
    fn an_auth_rejection_is_fatal_and_disarms_the_members() {
        for detail in [
            "401 unauthorized",
            "AUTH failed",
            "gateway: bad auth header",
        ] {
            let failure = PullFailure::classify(detail, Some(401));
            assert!(failure.is_fatal(), "{detail}");
            assert!(
                failure.disarms_members(),
                "the gateway is the authority on the claims"
            );
            assert_eq!(failure, PullFailure::AuthFatal { status: Some(401) });
        }
    }

    #[test]
    fn everything_else_is_transient_and_keeps_the_group_alive() {
        for detail in [
            "connection reset",
            "timeout after 30s",
            "500 internal error",
        ] {
            let failure = PullFailure::classify(detail, Some(500));
            assert!(!failure.is_fatal(), "{detail}");
            assert!(
                !failure.disarms_members(),
                "a network blip must not disarm a mailbox"
            );
        }
        assert_eq!(
            PullFailure::classify("connection reset", None),
            PullFailure::Transient {
                detail: "connection reset".into()
            }
        );
    }
}

/// The four counters the pull loop reports, and the one line it prints when the stream ends.
///
/// Transcribed from `system_pull.py`: `pulled / acked / errors / skipped`. L2 reads these from the
/// log and asserts the delivery actually happened, so the counters are not diagnostics — they are
/// the evidence surface. Two rules follow from that:
///
/// * a tick that pulled nothing is **not** an error: `errors` counts failures, not empty polls,
///   otherwise a quiet mailbox would look broken;
/// * `acked` counts per-mail ids, not per-tick calls: the shipped `ACK_LINE` ("ack %d id(s)")
///   reports how many mails were acknowledged, and a batch of 3 acked in one call is 3.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PullStats {
    /// Mails handed to the host.
    pub pulled: u64,
    /// Mail ids acknowledged.
    pub acked: u64,
    /// Failed ticks.
    pub errors: u64,
    /// Mails deliberately not delivered (filtered, duplicates, unverifiable-but-flagged).
    pub skipped: u64,
}

impl PullStats {
    /// One batch delivered to the host.
    pub fn record_pulled(&mut self, mails: u64) {
        self.pulled = self.pulled.saturating_add(mails);
    }

    /// One ack call that acked `ids` mails. `0` is allowed and changes nothing.
    pub fn record_acked(&mut self, ids: u64) {
        self.acked = self.acked.saturating_add(ids);
    }

    /// One skipped mail (deliberate, not a failure).
    pub fn record_skipped(&mut self, mails: u64) {
        self.skipped = self.skipped.saturating_add(mails);
    }

    /// One failed tick. Empty polls are not errors and must not be recorded here.
    pub fn record_error(&mut self) {
        self.errors = self.errors.saturating_add(1);
    }

    /// The summary fields, in the shipped order: `pulled=… acked=… errors=… skipped=…`.
    #[must_use]
    pub fn summary(&self) -> String {
        format!(
            "pulled={} acked={} errors={} skipped={}",
            self.pulled, self.acked, self.errors, self.skipped
        )
    }

    /// The ack line, printed only when something was actually acked.
    ///
    /// `None` when `acked == 0`: the shipped code guards the line with `if stats.get("acked")`, and
    /// printing "ack 0 id(s)" on every idle stream would train a reader to ignore it.
    #[must_use]
    pub fn ack_line(&self, gateway: &str) -> Option<String> {
        if self.acked == 0 {
            None
        } else {
            Some(format!(
                "[aimail-pull] ack {} id(s) gw={gateway}",
                self.acked
            ))
        }
    }

    /// Whether the group did anything at all (used to decide if a resume is worth logging).
    #[must_use]
    pub fn is_idle(&self) -> bool {
        self.pulled == 0 && self.acked == 0 && self.errors == 0 && self.skipped == 0
    }
}

#[cfg(test)]
mod stats_tests {
    #![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

    use super::*;

    #[test]
    fn counters_accumulate_per_mail_not_per_call() {
        let mut stats = PullStats::default();
        stats.record_pulled(3);
        stats.record_acked(3);
        stats.record_pulled(2);
        stats.record_acked(2);
        stats.record_skipped(1);
        assert_eq!(stats.summary(), "pulled=5 acked=5 errors=0 skipped=1");
    }

    #[test]
    fn an_empty_poll_is_not_an_error() {
        let mut stats = PullStats::default();
        assert!(stats.is_idle());
        // an empty batch records nothing at all
        stats.record_pulled(0);
        assert_eq!(stats.errors, 0, "a quiet mailbox must not look broken");
        assert!(stats.is_idle());
        stats.record_error();
        assert!(!stats.is_idle());
        assert_eq!(stats.errors, 1);
    }

    #[test]
    fn the_ack_line_only_prints_when_something_was_acked() {
        let mut stats = PullStats::default();
        assert_eq!(stats.ack_line("gw-1"), None, "no acked mails ⇒ no line");
        stats.record_acked(2);
        assert_eq!(
            stats.ack_line("gw-1").as_deref(),
            Some("[aimail-pull] ack 2 id(s) gw=gw-1")
        );
    }

    #[test]
    fn counters_saturate_instead_of_wrapping() {
        let mut stats = PullStats {
            pulled: u64::MAX,
            ..Default::default()
        };
        stats.record_pulled(10);
        assert_eq!(
            stats.pulled,
            u64::MAX,
            "a wrapper here would report a negative mail count"
        );
    }
}

/// How long to wait after a round, and why (cursor/backoff half of the pull loop).
///
/// Transcribed from `start_polling`'s documented pacing:
///
/// * a **non-empty** round does **not** sleep — a continuous mail flow must not be throttled by the
///   poll interval, or a busy mailbox falls behind the interval it chose;
/// * an **empty** round sleeps one interval;
/// * a **failed** round backs off exponentially: `interval * 2^failures`, capped at 300 s (the
///   shipped cap). Reset on any success, so a recovered gateway is not punished for the outage.
///
/// Not modelled here on purpose: the mid-stream transport-drop backoff (1→30 s). That one belongs to
/// the connection, not to the round, and folding the two series together would make a reconnect
/// look like a failed poll.
#[derive(Debug, Clone, PartialEq)]
pub struct PullPacing {
    /// Base interval in seconds (from [`PullSettings`]).
    pub interval_secs: f64,
    /// Consecutive failed rounds; drives the exponential.
    pub failures: u32,
    /// Hard ceiling for the backoff (the shipped cap).
    pub cap_secs: f64,
}

/// What one poll round did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RoundOutcome {
    /// Delivered `n` mails.
    Delivered(usize),
    /// Polled, nothing there.
    Empty,
    /// The round failed (already classified by [`PullFailure`]).
    Failed,
}

impl PullPacing {
    /// Pacing with the shipped 300 s ceiling.
    #[must_use]
    pub fn new(interval_secs: f64) -> Self {
        Self {
            interval_secs: if interval_secs.is_finite() && interval_secs > 0.0 {
                interval_secs
            } else {
                (DEFAULT_PULL_INTERVAL_MS as f64) / 1000.0
            },
            failures: 0,
            cap_secs: 300.0,
        }
    }

    /// Record a round and return the seconds to wait before the next one.
    #[must_use]
    pub fn after_round(&mut self, outcome: RoundOutcome) -> f64 {
        match outcome {
            RoundOutcome::Delivered(n) if n > 0 => {
                self.failures = 0;
                0.0
            }
            RoundOutcome::Delivered(_) | RoundOutcome::Empty => {
                self.failures = 0;
                self.interval_secs
            }
            RoundOutcome::Failed => {
                self.failures = self.failures.saturating_add(1);
                let factor = 2f64.powi(i32::try_from(self.failures.min(16)).unwrap_or(16));
                (self.interval_secs * factor).min(self.cap_secs)
            }
        }
    }
}

#[cfg(test)]
mod pacing_tests {
    #![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

    use super::*;

    #[test]
    fn a_non_empty_round_does_not_sleep() {
        let mut pacing = PullPacing::new(30.0);
        assert_eq!(
            pacing.after_round(RoundOutcome::Delivered(3)),
            0.0,
            "mail flow is not throttled"
        );
        assert_eq!(pacing.failures, 0);
    }

    #[test]
    fn an_empty_round_sleeps_one_interval() {
        let mut pacing = PullPacing::new(15.0);
        assert_eq!(pacing.after_round(RoundOutcome::Empty), 15.0);
        assert_eq!(
            pacing.after_round(RoundOutcome::Empty),
            15.0,
            "not cumulative"
        );
    }

    #[test]
    fn failures_double_and_cap_at_three_hundred_seconds() {
        let mut pacing = PullPacing::new(30.0);
        assert_eq!(pacing.after_round(RoundOutcome::Failed), 60.0, "30 * 2^1");
        assert_eq!(pacing.after_round(RoundOutcome::Failed), 120.0, "30 * 2^2");
        assert_eq!(pacing.after_round(RoundOutcome::Failed), 240.0, "30 * 2^3");
        assert_eq!(
            pacing.after_round(RoundOutcome::Failed),
            300.0,
            "capped, not 480"
        );
        assert_eq!(
            pacing.after_round(RoundOutcome::Failed),
            300.0,
            "stays capped"
        );
    }

    #[test]
    fn any_success_resets_the_backoff() {
        let mut pacing = PullPacing::new(30.0);
        let _ = pacing.after_round(RoundOutcome::Failed);
        let _ = pacing.after_round(RoundOutcome::Failed);
        assert_eq!(pacing.failures, 2);
        assert_eq!(
            pacing.after_round(RoundOutcome::Empty),
            30.0,
            "recovered ⇒ back to the interval"
        );
        assert_eq!(
            pacing.failures, 0,
            "a recovered gateway is not punished for the outage"
        );
    }

    #[test]
    fn a_bad_interval_falls_back_instead_of_busy_looping() {
        for bad in [0.0, -5.0, f64::NAN] {
            let pacing = PullPacing::new(bad);
            assert_eq!(
                pacing.interval_secs, 30.0,
                "interval {bad} must not become a 0 s loop"
            );
        }
    }
}

/// What the host said it did with one delivery, and what the loop must do about it.
///
/// The verdict itself lives in `aimail-types` ([`aimail_types::HostVerdict`]) because the host port
/// produces it, this loop judges it, and the engine records it: one vocabulary, three readers.
/// What is local here is the *decision*: this is the pending→ack chain's only decision point,
/// where "acknowledge", "retry", and "leave it for next round" are told apart.
/// What the loop does after one delivery.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AckDecision {
    /// Ack this id now.
    pub ack: bool,
    /// Count it as an error.
    pub error: bool,
    /// Keep it in the dedup set (so the next round does not re-deliver it).
    ///
    /// `skip` clears it on purpose: a paused address that gets resumed must be able to take the
    /// mail later. Without that, a paused target looks like a delivery failure and is retried as an
    /// error forever — the defect the TS client fixed when `skip` was introduced.
    pub keep_seen: bool,
}

impl AckDecision {
    /// Decide for one host verdict.
    ///
    /// The judgement itself lives on `HostVerdict` (one vocabulary for host/loop/engine); this is
    /// the loop's view of the same three questions.
    #[must_use]
    pub fn of(verdict: &HostVerdict) -> Self {
        Self {
            ack: verdict.requires_ack(),
            error: verdict.counts_as_error(),
            keep_seen: verdict.keep_seen(),
        }
    }

    /// The loop's full pass over one batch's verdicts.
    ///
    /// Returns `(ids_to_ack, errors, ids_to_forget)` — the caller acks by id, counts errors, and
    /// drops the forgotten ids from its dedup set. Ack ids are what N33 cares about: an accepted
    /// mail is acked, and nothing else is.
    #[must_use]
    pub fn summarise(
        verdicts: impl IntoIterator<Item = (u64, HostVerdict)>,
    ) -> (Vec<u64>, u64, Vec<u64>) {
        let mut acks = Vec::new();
        let mut errors = 0u64;
        let mut forget = Vec::new();
        for (id, verdict) in verdicts {
            let decision = Self::of(&verdict);
            if decision.ack {
                acks.push(id);
            }
            if decision.error {
                errors = errors.saturating_add(1);
            }
            if !decision.keep_seen {
                forget.push(id);
            }
        }
        (acks, errors, forget)
    }
}

#[cfg(test)]
mod ack_tests {
    #![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

    use super::*;

    fn accepted() -> HostVerdict {
        HostVerdict::Accepted {
            detail: String::new(),
        }
    }

    #[test]
    fn accepted_is_acked_and_stays_seen() {
        let decision = AckDecision::of(&accepted());
        assert!(decision.ack && !decision.error && decision.keep_seen);
    }

    #[test]
    fn an_unconfirmed_delivery_is_still_acked() {
        // §8.3: the host took the mail but cannot prove it. The risk was accepted at activation,
        // so the mail must not be pulled again just because the proof is missing.
        let decision = AckDecision::of(&HostVerdict::Unconfirmed {
            detail: "queued".into(),
        });
        assert!(decision.ack && decision.keep_seen && !decision.error);
    }

    #[test]
    fn a_skip_is_neither_acked_nor_an_error_and_is_forgotten() {
        let verdict = HostVerdict::Skipped {
            reason: "paused".into(),
        };
        let decision = AckDecision::of(&verdict);
        assert!(!decision.ack, "a paused address has not taken the mail");
        assert!(!decision.error, "paused is not a failure");
        assert!(
            !decision.keep_seen,
            "forgetting is what lets a resumed address take the mail later"
        );
        // `unknown` behaves the same way.
        assert_eq!(
            AckDecision::of(&HostVerdict::Skipped {
                reason: "unknown".into()
            }),
            decision
        );
    }

    #[test]
    fn a_failure_is_not_acked_and_is_retried() {
        let decision = AckDecision::of(&HostVerdict::Failed {
            detail: "host blew up".into(),
        });
        assert!(!decision.ack, "nothing landed, so nothing is acked (N33)");
        assert!(decision.error);
        assert!(!decision.keep_seen, "the next round must re-deliver it");
    }

    #[test]
    fn an_unsupported_host_is_visible_as_an_error() {
        let decision = AckDecision::of(&HostVerdict::Unsupported {
            detail: "no session model".into(),
        });
        assert!(!decision.ack);
        assert!(
            decision.error,
            "a host that cannot deliver must show up in the state line, not vanish"
        );
        assert!(!decision.keep_seen);
    }

    #[test]
    fn a_mixed_batch_acks_only_what_landed() {
        let (acks, errors, forget) = AckDecision::summarise([
            (1, accepted()),
            (
                2,
                HostVerdict::Skipped {
                    reason: "paused".into(),
                },
            ),
            (
                3,
                HostVerdict::Failed {
                    detail: "boom".into(),
                },
            ),
            (4, accepted()),
        ]);
        assert_eq!(
            acks,
            vec![1, 4],
            "only the deliveries that landed are acked"
        );
        assert_eq!(errors, 1);
        assert_eq!(
            forget,
            vec![2, 3],
            "skip and failure both leave the dedup set"
        );
    }
}
