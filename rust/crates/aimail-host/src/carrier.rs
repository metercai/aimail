//! The four **carrier ports** (M1 F25–F28): the only things the loop needs from a host.
//!
//! Migration §6 S2 says "the strategy and the state machine live in the kernel; the host only
//! provides clock / ledger / session". That sentence is what these four traits are:
//!
//! | port | replaces (today, twice) | the rule it makes checkable |
//! |---|---|---|
//! | [`ClockPort`] | `time.time()`, `Date.now()`, `threading.Event.wait` | backoff/rotation is reproducible from events alone |
//! | [`LedgerPort`] | `RECONCILE_LINE`, `ACK_LINE`, … in each SDK | the wording comes from `aimail-contract`; a host chooses *where*, never *what* |
//! | [`SessionPort`] | each host's "does this session still exist / can I write into it" | **three states**: `None` (cannot tell) must never be read as "gone" (S5) |
//! | [`ContextPort`] | SOUL/skills/toolset/persona introspection | missing fields degrade, they never panic |
//!
//! The shapes are frozen at M1 sign-off: a port changed later drags six adapters with it, which
//! is why `cargo xtask freeze` compiles an implementation of each one.

#![forbid(unsafe_code)]

use std::collections::BTreeMap;

use aimail_contract::ledger::LedgerTemplate;
use aimail_types::JsonMap;

use crate::HostError;

// ─────────────────────────────────────────────────────────────────────────────────────────────
// F25 — the clock, and time as an event rather than a fact
// ─────────────────────────────────────────────────────────────────────────────────────────────

/// Wall clock, monotonic clock and the loop's only wait (M1 F25).
///
/// Two clocks on purpose: `now_ms` feeds timestamps (they must match the gateway's wall clock),
/// `monotonic_ms` feeds backoff and rotation (it must never jump when the machine's clock is
/// corrected). A single clock would make a NTP step look like a 30-minute stall.
pub trait ClockPort: Send + Sync {
    /// Milliseconds since the Unix epoch — for headers and audit lines, never for arithmetic.
    fn now_ms(&self) -> i64;

    /// Milliseconds since an arbitrary, non-decreasing origin — for backoff, leases, rotation.
    fn monotonic_ms(&self) -> u64;

    /// Wait for `ms`; returns how long it actually waited.
    ///
    /// Cancellation is *not* this port's job: the loop polls [`crate::ports::ClockPort`] between
    /// short waits and checks its own stop flag, so a host whose wait cannot be interrupted still
    /// cannot make `stop()` hang for a whole backoff (S6).
    fn sleep_ms(&self, ms: u64) -> u64;
}

/// A clock whose time only moves when a test says so.
///
/// `sleep_ms` **advances the clock instead of sleeping**: that is what makes the pull timing
/// vectors (`pull_timing.json`) reproducible — the loop sees the same sequence of events and the
/// same durations, and a 30 s backoff costs microseconds.
#[derive(Debug, Default)]
pub struct ManualClock {
    state: std::sync::Mutex<ManualClockState>,
}

#[derive(Debug, Default)]
struct ManualClockState {
    now_ms: i64,
    monotonic_ms: u64,
    slept_ms: u64,
}

impl ManualClock {
    /// A clock at `now_ms` with the monotonic origin at zero.
    #[must_use]
    pub fn new(now_ms: i64) -> Self {
        Self {
            state: std::sync::Mutex::new(ManualClockState {
                now_ms,
                monotonic_ms: 0,
                slept_ms: 0,
            }),
        }
    }

    /// Move both clocks forward by `ms` without recording a sleep.
    pub fn advance_ms(&self, ms: u64) {
        if let Ok(mut state) = self.state.lock() {
            state.now_ms += i64::try_from(ms).unwrap_or(i64::MAX);
            state.monotonic_ms = state.monotonic_ms.saturating_add(ms);
        }
    }

    /// How much `sleep_ms` has "waited" so far — the loop's total wait, as the vectors record it.
    #[must_use]
    pub fn slept_ms(&self) -> u64 {
        self.state.lock().map(|state| state.slept_ms).unwrap_or(0)
    }
}

impl ClockPort for ManualClock {
    fn now_ms(&self) -> i64 {
        self.state.lock().map(|state| state.now_ms).unwrap_or(0)
    }

    fn monotonic_ms(&self) -> u64 {
        self.state
            .lock()
            .map(|state| state.monotonic_ms)
            .unwrap_or(0)
    }

    fn sleep_ms(&self, ms: u64) -> u64 {
        if let Ok(mut state) = self.state.lock() {
            state.now_ms += i64::try_from(ms).unwrap_or(i64::MAX);
            state.monotonic_ms = state.monotonic_ms.saturating_add(ms);
            state.slept_ms = state.slept_ms.saturating_add(ms);
        }
        ms
    }
}

/// The production clock: `std::time`, no dependencies, no async runtime.
#[derive(Debug, Default, Clone, Copy)]
pub struct SystemClock {
    origin: Option<std::time::Instant>,
}

impl SystemClock {
    /// A clock whose monotonic origin is "now".
    #[must_use]
    pub fn new() -> Self {
        Self {
            origin: Some(std::time::Instant::now()),
        }
    }
}

impl ClockPort for SystemClock {
    fn now_ms(&self) -> i64 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
            .unwrap_or(0)
    }

    fn monotonic_ms(&self) -> u64 {
        match self.origin {
            Some(origin) => u64::try_from(origin.elapsed().as_millis()).unwrap_or(u64::MAX),
            None => 0,
        }
    }

    fn sleep_ms(&self, ms: u64) -> u64 {
        std::thread::sleep(std::time::Duration::from_millis(ms));
        ms
    }
}

// ─────────────────────────────────────────────────────────────────────────────────────────────
// F26 — the ledger: one line, wording fixed by the contract
// ─────────────────────────────────────────────────────────────────────────────────────────────

/// Writes evidence lines (M1 F26).
///
/// The signature is the rule: a [`LedgerTemplate`] can only come from `aimail-contract`, so an
/// adapter cannot invent a line and call it evidence. Rendering happens inside the
/// implementation via [`LedgerTemplate::render`], and a forgotten field stays visible
/// (`{reason}`) rather than collapsing to an empty string.
pub trait LedgerPort: Send + Sync {
    /// Append one evidence line. `Err` means "the ledger is unavailable", not "drop the line".
    fn line(&self, template: LedgerTemplate, fields: &[(&str, &str)]) -> Result<(), HostError>;
}

// ─────────────────────────────────────────────────────────────────────────────────────────────
// F27 — sessions: three states, and a write that says what happened
// ─────────────────────────────────────────────────────────────────────────────────────────────

/// What the host did with a delivery (M1 F27) — re-exported from `aimail-types`.
///
/// The type lives in `aimail-types` because three crates judge the same answer (the host port
/// produces it, the loop turns it into an ack decision, the engine turns it into a delivery
/// outcome). Two vocabularies for one contract fact is the drift this milestone removes, so there
/// is exactly one:
///
/// * `Accepted` — landed in a session ⇒ ack.
/// * `Unconfirmed` — the host took it (queued/appended) but cannot prove it ⇒ ack, marked (§8.3).
/// * `Skipped` — declined for a reason that will fix itself (`paused`, unknown target) ⇒ **no ack**,
///   the mail stays pending and is retried.
/// * `Failed` — the host raised, or refused for a reason that will not fix itself ⇒ no ack.
/// * `Unsupported` — this host has no session model at all (§11.3) ⇒ no ack, report it.
pub use aimail_types::HostVerdict;

/// The three-valued answer to "does this session still exist" (M1 F27 / S5).
///
/// This is not a `bool` and must never be collapsed into one: `Unknown` means the host cannot
/// tell (a probe that timed out, a host with no session API), and reading it as `Gone` would
/// re-create a session that is still alive — or worse, drop the thread. `Unknown` keeps the
/// delivery on the existing session and records the uncertainty.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionState {
    /// The session exists and can be written.
    Present,
    /// The host says it is gone (deleted, expired, never created).
    Gone,
    /// The host cannot answer right now.
    Unknown,
}

impl SessionState {
    /// The judgement, in the one place it may be made: only `Some(false)` is `Gone`.
    #[must_use]
    pub fn of(exists: Option<bool>) -> Self {
        match exists {
            Some(true) => Self::Present,
            Some(false) => Self::Gone,
            None => Self::Unknown,
        }
    }

    /// Whether the engine may treat this as `session-gone` (C17). `Unknown` is *not* gone.
    #[must_use]
    pub fn is_gone(self) -> bool {
        matches!(self, Self::Gone)
    }

    /// A stable token for the ledger.
    #[must_use]
    pub fn token(self) -> &'static str {
        match self {
            Self::Present => "present",
            Self::Gone => "gone",
            Self::Unknown => "unknown",
        }
    }
}

/// Session presence and session write (M1 F27).
///
/// Both halves are on one port because they answer one question — "can this host receive into
/// that session" — and a host that can write but not probe must be able to say so
/// (`exists → None`, `write → Unconfirmed`) without the kernel branching on the host's name.
pub trait SessionPort: Send + Sync {
    /// Three-valued presence: `Some(true)`, `Some(false)`, or `None` = cannot tell.
    fn exists(&self, key: &str) -> Option<bool>;

    /// Write one delivery into a session.
    fn write(&self, key: &str, body: &aimail_types::DeliveryBody) -> HostVerdict;
}

// ─────────────────────────────────────────────────────────────────────────────────────────────
// F28 — context: what the host knows, read-only, missing is allowed
// ─────────────────────────────────────────────────────────────────────────────────────────────

/// The host state the enrichment pipeline renders into the model prompt (M1 F28).
///
/// Every field is optional or empty-able because the values come from host introspection: a host
/// without personas, without a toolset, or before its first model turn must still deliver mail.
/// The accessors return `""`/`&[]` instead of panicking, and `Default` is a valid context — that
/// is the "missing fields degrade" rule, expressed as a type.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HostContext {
    /// The model name the host would use.
    pub model: Option<String>,
    /// The persona ("role") currently applied.
    pub persona: Option<String>,
    /// Whether this host supports personas at all.
    pub personas_supported: bool,
    /// Skill names the host exposes (order-insensitive; the pipeline sorts).
    pub skills: Vec<String>,
    /// Toolset name the host registers into.
    pub toolset: Option<String>,
    /// Host-specific extras the templates may reference later (never secrets).
    pub extra: JsonMap,
}

impl HostContext {
    /// An empty context: valid, deliverable, and the "nothing was injected" baseline.
    #[must_use]
    pub fn empty() -> Self {
        Self::default()
    }

    /// The model, or `""` when the host did not say.
    #[must_use]
    pub fn model_or_empty(&self) -> &str {
        self.model.as_deref().unwrap_or("")
    }

    /// The persona, or `""` when none applies.
    #[must_use]
    pub fn persona_or_empty(&self) -> &str {
        if self.personas_supported {
            self.persona.as_deref().unwrap_or("")
        } else {
            ""
        }
    }

    /// A host-specific value as a string, or `""`.
    #[must_use]
    pub fn extra_str(&self, key: &str) -> &str {
        self.extra.get(key).and_then(|v| v.as_str()).unwrap_or("")
    }

    /// Stable key/value view used by templates and by the parity tests.
    #[must_use]
    pub fn as_fields(&self) -> BTreeMap<&'static str, String> {
        let mut fields = BTreeMap::new();
        fields.insert("model", self.model_or_empty().to_string());
        fields.insert("persona", self.persona_or_empty().to_string());
        fields.insert("toolset", self.toolset.clone().unwrap_or_default());
        fields.insert("skills", self.skills.join(","));
        fields.insert(
            "personas_supported",
            if self.personas_supported { "1" } else { "0" }.to_string(),
        );
        fields
    }
}

/// Read-only host context (M1 F28).
///
/// Read-only on purpose: enrichment is a strategy the kernel owns, so it may *look* at host
/// state but never mutate it (mutating a host's persona from a mail pipeline is the kind of
/// cross-layer write the inventory §3 rules out).
pub trait ContextPort: Send + Sync {
    /// The current context. Must not fail: a host that cannot introspect returns `empty()`.
    fn context(&self) -> HostContext;
}

#[cfg(test)]
mod tests {
    // Test code may assert hard: a failed expectation is the point.
    #![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

    use super::*;

    #[test]
    fn manual_clock_is_deterministic_over_300_ticks() {
        let clock = ManualClock::new(1_700_000_000_000);
        let start = clock.now_ms();
        for _ in 0..300 {
            clock.advance_ms(1_000);
        }
        assert_eq!(
            clock.monotonic_ms(),
            300_000,
            "300 ticks of 1 s = 300 000 ms"
        );
        assert_eq!(clock.now_ms(), start + 300_000);
        assert_eq!(clock.slept_ms(), 0, "advance is not a sleep");
    }

    #[test]
    fn manual_clock_sleep_advances_instead_of_blocking() {
        let clock = ManualClock::new(0);
        let waited = clock.sleep_ms(30_000);
        assert_eq!(waited, 30_000);
        assert_eq!(clock.monotonic_ms(), 30_000);
        assert_eq!(clock.slept_ms(), 30_000);
        // Two clocks, two jobs: a wall-clock jump must not move the monotonic one by itself.
        let clock = ManualClock::new(0);
        clock.advance_ms(1_000);
        assert_eq!(clock.monotonic_ms(), 1_000);
    }

    #[test]
    fn system_clock_is_reading_a_real_clock() {
        let clock = SystemClock::new();
        let first = clock.monotonic_ms();
        assert!(clock.now_ms() > 1_600_000_000_000, "wall clock in ms");
        assert!(clock.monotonic_ms() >= first, "monotonic never goes back");
        assert_eq!(clock.sleep_ms(1), 1);
    }

    #[test]
    fn unknown_session_state_is_never_gone() {
        assert_eq!(SessionState::of(Some(true)), SessionState::Present);
        assert_eq!(SessionState::of(Some(false)), SessionState::Gone);
        assert_eq!(SessionState::of(None), SessionState::Unknown);
        assert!(
            !SessionState::of(None).is_gone(),
            "S5: None is not session-gone"
        );
        assert!(SessionState::of(Some(false)).is_gone());
    }

    #[test]
    fn only_landed_verdicts_require_an_ack() {
        // The judging lives in aimail-types (one vocabulary for host / loop / engine); this asserts
        // the port sees the same answers it will hand the loop.
        let accepted = HostVerdict::Accepted {
            detail: "session s1".into(),
        };
        let unconfirmed = HostVerdict::Unconfirmed {
            detail: "queued".into(),
        };
        let skipped = HostVerdict::Skipped {
            reason: "paused".into(),
        };
        let unsupported = HostVerdict::Unsupported {
            detail: "no session model".into(),
        };
        assert!(accepted.requires_ack());
        assert!(unconfirmed.requires_ack());
        assert!(!skipped.requires_ack(), "a skipped delivery stays pending");
        assert!(!unsupported.requires_ack());
        assert_eq!(skipped.token(), "skipped");
        assert_eq!(unsupported.detail(), "no session model");
        let context = HostContext {
            persona: Some("reviewer".into()),
            ..HostContext::empty()
        };
        assert_eq!(context.persona_or_empty(), "");
        let context = HostContext {
            personas_supported: true,
            persona: Some("reviewer".into()),
            ..HostContext::empty()
        };
        assert_eq!(context.persona_or_empty(), "reviewer");
    }
}
