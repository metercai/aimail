//! `FakeHost` — the four carrier ports in one object, for tests and for the timing vectors.
//!
//! Why one object instead of four fakes: a pull-loop scenario is a *sequence* — connect, frame,
//! deliver, ack, drop, poll, takeover, stop — and every step reads the clock, writes a ledger
//! line and may touch a session. Four separately-seeded fakes make that sequence hard to read and
//! easy to desynchronise; one scripted host keeps the whole event order in one place, which is
//! what `pull_timing.json` records.
//!
//! Everything here is deterministic: no threads, no real time, no filesystem.

use std::collections::BTreeMap;
use std::sync::Mutex;

use aimail_contract::ledger::LedgerTemplate;
use aimail_types::DeliveryBody;

use crate::carrier::{
    CarrierContext, ClockPort, ContextPort, HostVerdict, LedgerPort, ManualClock, SessionPort,
};
use crate::HostError;

/// A scripted host: manual clock, in-memory ledger, scripted sessions, static context.
#[derive(Debug, Default)]
pub struct FakeHost {
    clock: ManualClock,
    ledger: Mutex<Vec<String>>,
    /// `Some(true)` present, `Some(false)` gone, absent ⇒ `None` (cannot tell) by default.
    sessions: Mutex<BTreeMap<String, Option<bool>>>,
    /// Sessions this host was asked to write into, in order, with the verdict it returned.
    writes: Mutex<Vec<(String, HostVerdict)>>,
    verdict: Mutex<Option<HostVerdict>>,
    context: Mutex<CarrierContext>,
}

impl FakeHost {
    /// A host with an empty ledger, no sessions and an empty context.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// The clock, so a test can advance it explicitly (a `sleep_ms` on the port advances it too).
    #[must_use]
    pub fn clock(&self) -> &ManualClock {
        &self.clock
    }

    /// Script what `SessionPort::exists` answers for one key.
    pub fn set_session(&self, key: &str, exists: Option<bool>) {
        if let Ok(mut sessions) = self.sessions.lock() {
            sessions.insert(key.to_string(), exists);
        }
    }

    /// Script the verdict every `write` returns (default: `Accepted`).
    pub fn set_verdict(&self, verdict: HostVerdict) {
        if let Ok(mut slot) = self.verdict.lock() {
            *slot = Some(verdict);
        }
    }

    /// Replace the context the host reports.
    pub fn set_context(&self, context: CarrierContext) {
        if let Ok(mut slot) = self.context.lock() {
            *slot = context;
        }
    }

    /// Every ledger line written so far, in order.
    #[must_use]
    pub fn ledger_lines(&self) -> Vec<String> {
        self.ledger
            .lock()
            .map(|lines| lines.clone())
            .unwrap_or_default()
    }

    /// Every session write so far, in order: `(session key, verdict)`.
    #[must_use]
    pub fn writes(&self) -> Vec<(String, HostVerdict)> {
        self.writes
            .lock()
            .map(|writes| writes.clone())
            .unwrap_or_default()
    }
}

impl ClockPort for FakeHost {
    fn now_ms(&self) -> i64 {
        self.clock.now_ms()
    }

    fn monotonic_ms(&self) -> u64 {
        self.clock.monotonic_ms()
    }

    fn sleep_ms(&self, ms: u64) -> u64 {
        self.clock.sleep_ms(ms)
    }
}

impl LedgerPort for FakeHost {
    fn line(&self, template: LedgerTemplate, fields: &[(&str, &str)]) -> Result<(), HostError> {
        let rendered = template.render(fields);
        let mut ledger = self
            .ledger
            .lock()
            .map_err(|_| HostError::failed("fake ledger poisoned"))?;
        ledger.push(rendered);
        Ok(())
    }
}

impl SessionPort for FakeHost {
    fn exists(&self, key: &str) -> Option<bool> {
        self.sessions
            .lock()
            .ok()
            .and_then(|sessions| sessions.get(key).copied())
            .flatten()
    }

    fn write(&self, key: &str, body: &DeliveryBody) -> HostVerdict {
        let verdict = self
            .verdict
            .lock()
            .ok()
            .and_then(|slot| slot.clone())
            .unwrap_or_else(|| HostVerdict::Accepted {
                detail: format!("fake session {key} ({} bytes)", body.bytes.len()),
            });
        if let Ok(mut writes) = self.writes.lock() {
            writes.push((key.to_string(), verdict.clone()));
        }
        verdict
    }
}

impl ContextPort for FakeHost {
    fn context(&self) -> CarrierContext {
        self.context
            .lock()
            .map(|context| context.clone())
            .unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    // Test code may assert hard: a failed expectation is the point.
    #![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

    use super::*;
    use aimail_contract::ledger;
    use aimail_types::BodyForm;

    fn body(text: &str) -> DeliveryBody {
        DeliveryBody {
            bytes: text.as_bytes().to_vec(),
            form: BodyForm::Plain,
        }
    }

    #[test]
    fn all_four_ports_answer_from_one_object() {
        let host = FakeHost::new();
        assert_eq!(host.now_ms(), 0);
        host.line(
            ledger::PULL_RECONCILE,
            &[("streams", "1"), ("bindings", "1")],
        )
        .expect("ledger");
        assert_eq!(
            host.ledger_lines(),
            vec!["[aimail-pull] SSE reconcile: 1 gateway stream(s) from 1 binding(s)".to_string()]
        );

        host.set_session("s1", Some(true));
        assert_eq!(host.exists("s1"), Some(true));
        assert_eq!(host.exists("unknown"), None);

        let accepted = host.write("s1", &body("hello"));
        assert!(accepted.requires_ack());
        assert_eq!(host.writes().len(), 1);
        assert_eq!(host.context(), CarrierContext::empty());
    }

    #[test]
    fn a_failed_write_stays_pending() {
        let host = FakeHost::new();
        host.set_verdict(HostVerdict::Failed {
            detail: "host policy".into(),
        });
        let verdict = host.write("s1", &body("x"));
        assert!(
            !verdict.requires_ack(),
            "a failed delivery must not be acked"
        );
        assert_eq!(host.writes()[0].1.token(), "failed");
    }

    #[test]
    fn sleep_advances_the_scripted_clock() {
        let host = FakeHost::new();
        host.sleep_ms(30_000);
        assert_eq!(host.monotonic_ms(), 30_000);
        assert_eq!(host.clock().slept_ms(), 30_000);
    }
}
