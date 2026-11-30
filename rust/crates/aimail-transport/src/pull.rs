//! The pull loop's two decisions: what interval to run at, and whether a failure is fatal.
//!
//! Transcribed from `python/aimail/v2/system_pull.py`'s `_run`. The loop itself is I/O (threads,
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
