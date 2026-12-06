//! Evidence-line templates — the ledger's byte-level contract (M1 F26 / G-CARRIER L4).
//!
//! Why these live in the contract crate and not in the loop:
//!
//! The pull loop's log lines are asserted by the L2/L3 gates and by five host fixtures
//! (`SSE reconcile: … gateway stream(s) from … binding(s)`, `ack N id(s)`,
//! `skip <addr>: <reason> (mail stays pending)`, …). Today both SDKs spell them out
//! themselves (python `com/system_pull.py`, TS `core/poll-entry.ts` + each host's hub), so a
//! wording change on one side is a contract drift nobody notices until a fixture goes red.
//!
//! The shape here is deliberately awkward for a caller: [`LedgerTemplate`] has a **private**
//! field and can only be obtained from one of the constants in this module, so
//! `port.line(…)` cannot be handed a hand-written string — a host may choose *where* the
//! line goes, never *what* it says. Fields are filled by name; a field the caller forgets
//! stays visible in the output (`{count}`) instead of silently collapsing to empty, which is
//! what makes a missing field a caught bug rather than a blank line in an incident log.

/// One evidence line template.
///
/// The inner value is private on purpose: `LedgerTemplate` values are only constructible
/// inside this module, i.e. from the constants below.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct LedgerTemplate(&'static str);

impl LedgerTemplate {
    /// The template text, with its `{placeholder}` names intact.
    #[must_use]
    pub const fn text(self) -> &'static str {
        self.0
    }

    /// Fill `{name}` placeholders from `fields`; unknown names are ignored, missing ones stay
    /// visible as `{name}`.
    ///
    /// No I/O, no panic: this runs in the kernel's hot path and in tests.
    #[must_use]
    pub fn render(self, fields: &[(&str, &str)]) -> String {
        let mut out = String::with_capacity(self.0.len() + 32);
        let mut rest = self.0;
        while let Some(open) = rest.find('{') {
            out.push_str(&rest[..open]);
            let tail = &rest[open..];
            match tail.find('}') {
                Some(close) => {
                    let name = &tail[1..close];
                    match fields.iter().find(|(key, _)| *key == name) {
                        Some((_, value)) => out.push_str(value),
                        // Visible, never silent: an unfilled field is a bug you can read.
                        None => out.push_str(&tail[..=close]),
                    }
                    rest = &tail[close + 1..];
                }
                None => {
                    out.push_str(tail);
                    rest = "";
                }
            }
        }
        out.push_str(rest);
        out
    }

    /// The placeholder names this template expects, in order of appearance.
    #[must_use]
    pub fn placeholders(self) -> Vec<&'static str> {
        let mut names = Vec::new();
        let mut rest = self.0;
        while let Some(open) = rest.find('{') {
            let tail = &rest[open..];
            let Some(close) = tail.find('}') else { break };
            names.push(&tail[1..close]);
            rest = &tail[close + 1..];
        }
        names
    }
}

/// `[aimail-pull] SSE reconcile: N gateway stream(s) from M binding(s)` — one line per arm.
pub const PULL_RECONCILE: LedgerTemplate = LedgerTemplate(
    "[aimail-pull] SSE reconcile: {streams} gateway stream(s) from {bindings} binding(s)",
);

/// `[aimail-pull] aggregate agent:<asid> gw=<url> members=[…] (rep <addr>, a/b active)`.
pub const PULL_GROUP: LedgerTemplate = LedgerTemplate(
    "[aimail-pull] aggregate agent:{asid} gw={gateway} members=[{members}] (rep {rep}, {active}/{total} active)",
);

/// `[aimail-pull] skip <addr>: <reason> (mail stays pending)` — a delivery that was left pending.
pub const PULL_SKIP: LedgerTemplate =
    LedgerTemplate("[aimail-pull] skip {email}: {reason} (mail stays pending)");

/// `[aimail-pull] ack N id(s) gw=<url>`.
pub const PULL_ACK: LedgerTemplate = LedgerTemplate("[aimail-pull] ack {count} id(s) gw={gateway}");

/// `[aimail-v2] auth fatal on gw=<url> (status=<code>, streak=<n>) — stream stopped`.
pub const PULL_AUTH_FATAL: LedgerTemplate = LedgerTemplate(
    "[aimail-v2] auth fatal on gw={gateway} (status={status}, streak={streak}) — stream stopped",
);

/// `[aimail-pull] no agent-scope binding — polling not started (…)`.
pub const PULL_NO_BINDING: LedgerTemplate = LedgerTemplate(
    "[aimail-pull] no agent-scope binding — polling not started (push path unchanged; address-code activation enables it)",
);

/// `[aimail-pull] aggregate agent:<asid> gw=<url>: all members paused — no stream (members: …)`.
///
/// A paused group is still *reported* (contract §13.1 removes the address from the aggregate set;
/// it does not hide the group), which is the difference between "you paused everything" and
/// "nothing is bound".
pub const PULL_ALL_PAUSED: LedgerTemplate = LedgerTemplate(
    "[aimail-pull] aggregate agent:{asid} gw={gateway}: all members paused — no stream (members: {members})",
);

/// `[aimail-pull] aggregate agent:<asid> gw=<url>: representative has no key — no stream`.
///
/// The second way a group produces no stream: a binding without a key cannot authenticate, and
/// saying so is what stops "mail stopped arriving" from looking like a gateway problem.
pub const PULL_NO_KEY: LedgerTemplate = LedgerTemplate(
    "[aimail-pull] aggregate agent:{asid} gw={gateway}: representative has no key — no stream",
);

/// `[aimail-pull] aggregate agent:<asid> gw=<url>: pull disabled (<reason>) — no stream`.
///
/// The third way a group produces no stream: the host switched polling off for this binding.
pub const PULL_DISABLED: LedgerTemplate = LedgerTemplate(
    "[aimail-pull] aggregate agent:{asid} gw={gateway}: pull disabled ({reason}) — no stream",
);

/// Every template the ledger may carry, for coverage checks and for `xtask freeze`.
pub const ALL: [LedgerTemplate; 9] = [
    PULL_RECONCILE,
    PULL_GROUP,
    PULL_SKIP,
    PULL_ACK,
    PULL_AUTH_FATAL,
    PULL_NO_BINDING,
    PULL_ALL_PAUSED,
    PULL_NO_KEY,
    PULL_DISABLED,
];

#[cfg(test)]
mod tests {
    // Test code may assert hard: a failed expectation is the point.
    #![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

    use super::*;

    #[test]
    fn every_template_starts_with_the_log_prefix_and_declares_its_fields() {
        for template in ALL {
            assert!(
                template.text().starts_with("[aimail-"),
                "template lacks the log prefix: {}",
                template.text()
            );
            if template == PULL_NO_BINDING {
                // The one constant statement: "no agent-scope binding" has no field to fill.
                assert!(template.placeholders().is_empty());
                continue;
            }
            assert!(
                !template.placeholders().is_empty(),
                "template carries no placeholder: {}",
                template.text()
            );
        }
    }
    #[test]
    fn render_fills_named_fields_and_keeps_missing_ones_visible() {
        let line = PULL_RECONCILE.render(&[("streams", "2"), ("bindings", "3")]);
        assert_eq!(
            line,
            "[aimail-pull] SSE reconcile: 2 gateway stream(s) from 3 binding(s)"
        );

        // A forgotten field must stay readable, not vanish.
        let partial = PULL_SKIP.render(&[("email", "a@test.local")]);
        assert_eq!(
            partial,
            "[aimail-pull] skip a@test.local: {reason} (mail stays pending)"
        );
    }

    #[test]
    fn render_matches_the_shipped_python_lines_byte_for_byte() {
        // The Python constants these replaced (pysdk/aimail/com/system_pull.py, now retired).
        // Pinned here so a wording change is a compile-time-visible contract edit, not a log diff
        // in an incident.
        assert_eq!(
            PULL_RECONCILE.render(&[("streams", "5"), ("bindings", "2")]),
            format!(
                "[aimail-pull] SSE reconcile: {} gateway stream(s) from {} binding(s)",
                5, 2
            )
        );
        assert_eq!(
            PULL_ACK.render(&[("count", "7"), ("gateway", "https://gw.test")]),
            "[aimail-pull] ack 7 id(s) gw=https://gw.test"
        );
        assert_eq!(
            PULL_AUTH_FATAL.render(&[("gateway", "gw"), ("status", "401"), ("streak", "3")]),
            "[aimail-v2] auth fatal on gw=gw (status=401, streak=3) — stream stopped"
        );
        assert_eq!(
            PULL_NO_BINDING.render(&[]),
            "[aimail-pull] no agent-scope binding — polling not started \
             (push path unchanged; address-code activation enables it)"
        );
    }

    #[test]
    fn placeholders_are_listed_in_order() {
        assert_eq!(
            PULL_GROUP.placeholders(),
            vec!["asid", "gateway", "members", "rep", "active", "total"]
        );
    }
}
