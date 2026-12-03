//! The inbound pipeline: four stages, a fixed order, and the rule for who may consume a mail.
//!
//! M1 groundwork F19 (master §5.3 / M1 §3.4). The order is `SystemMail → PingPong → DidVerdict →
//! Enrich` and it is **not** a preference: a system mail must never be judged as user mail (its
//! sender is the platform), and an enrichment must never run on a mail that was already consumed —
//! both are how a "reply to the gateway's own notification" ends up in a user's thread.
//!
//! Two properties are load-bearing and are encoded here rather than left to the caller:
//!
//! * **consumption is terminal**: once a stage says `Consumed`, no later stage runs. A stage that
//!   consumed and then let enrichment run has produced an enriched copy of a mail the user will
//!   never see — pure cost, and it hides the consumption in the evidence;
//! * **M1's `DidVerdict` is pass-through**: with `VerdictPolicy::Off` the stage exists in the order
//!   but decides nothing. That is why the enum has the stage before the behaviour: the wiring is
//!   frozen now, the judgement arrives in M2 with its own vectors.

#![forbid(unsafe_code)]

pub mod attachments;
pub mod contacts;
pub mod enrich;
pub mod headers;
pub mod prompt_chain;
pub mod roles;
pub mod thread;

use aimail_types::VerdictPolicy;

/// The stages of the inbound pipeline, in order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Stage {
    /// Platform/system mail: consumed or passed on, never judged as user mail.
    SystemMail,
    /// Ping-pong / auto-reply detection.
    PingPong,
    /// The trust verdict (pass-through while the policy is `Off`).
    DidVerdict,
    /// Enrichment: contacts, threads, attachments.
    Enrich,
}

impl Stage {
    /// The stages, in the order they must run.
    pub const ALL: [Self; 4] = [
        Self::SystemMail,
        Self::PingPong,
        Self::DidVerdict,
        Self::Enrich,
    ];

    /// The next stage, or `None` at the end.
    #[must_use]
    pub fn next(self) -> Option<Self> {
        match self {
            Self::SystemMail => Some(Self::PingPong),
            Self::PingPong => Some(Self::DidVerdict),
            Self::DidVerdict => Some(Self::Enrich),
            Self::Enrich => None,
        }
    }

    /// Whether this stage decides anything under the given policy.
    ///
    /// Only the verdict stage is policy-gated: with `Off` it must behave exactly as if it were not
    /// there (M1's contract is "no behaviour change"), while the other three always run.
    #[must_use]
    pub fn is_active(self, policy: VerdictPolicy) -> bool {
        match self {
            Self::DidVerdict => !matches!(policy, VerdictPolicy::Off),
            _ => true,
        }
    }
}

/// What a stage did with the mail.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StageOutcome {
    /// The mail continues to the next stage.
    Continue,
    /// The mail is consumed: no later stage runs.
    Consumed,
}

/// The stages that actually ran, in order — the evidence a caller records.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PipelineRun {
    /// Stages that ran, in order.
    pub ran: Vec<Stage>,
    /// The stage that consumed the mail, if any.
    pub consumed_by: Option<Stage>,
}

impl PipelineRun {
    /// Whether the mail reached the end of the pipeline.
    #[must_use]
    pub fn reached_enrich(&self) -> bool {
        self.ran.contains(&Stage::Enrich)
    }
}

/// Walk the pipeline, stopping at the first `Consumed`.
///
/// `step` is called only for stages that are active under `policy`, so a caller cannot accidentally
/// run the verdict stage while the policy is `Off`.
pub fn run<F>(policy: VerdictPolicy, mut step: F) -> PipelineRun
where
    F: FnMut(Stage) -> StageOutcome,
{
    let mut run = PipelineRun::default();
    for stage in Stage::ALL {
        if !stage.is_active(policy) {
            continue;
        }
        run.ran.push(stage);
        if step(stage) == StageOutcome::Consumed {
            run.consumed_by = Some(stage);
            break;
        }
    }
    run
}

#[cfg(test)]
mod tests {
    #![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

    use super::*;

    #[test]
    fn the_order_is_fixed_and_system_mail_comes_first() {
        assert_eq!(
            Stage::ALL,
            [
                Stage::SystemMail,
                Stage::PingPong,
                Stage::DidVerdict,
                Stage::Enrich
            ]
        );
        assert_eq!(Stage::SystemMail.next(), Some(Stage::PingPong));
        assert_eq!(Stage::Enrich.next(), None);
    }

    #[test]
    fn consumption_is_terminal() {
        let run = run(VerdictPolicy::Record, |stage| match stage {
            Stage::SystemMail => StageOutcome::Continue,
            Stage::PingPong => StageOutcome::Consumed,
            _ => StageOutcome::Continue,
        });
        assert_eq!(run.ran, vec![Stage::SystemMail, Stage::PingPong]);
        assert_eq!(run.consumed_by, Some(Stage::PingPong));
        assert!(
            !run.reached_enrich(),
            "an enriched copy of a consumed mail is cost with no reader"
        );
    }

    #[test]
    fn the_verdict_stage_is_skipped_while_the_policy_is_off() {
        let run = run(VerdictPolicy::Off, |_| StageOutcome::Continue);
        assert_eq!(
            run.ran,
            vec![Stage::SystemMail, Stage::PingPong, Stage::Enrich]
        );
        assert!(run.reached_enrich());
        assert!(
            !run.ran.contains(&Stage::DidVerdict),
            "M1's contract is no behaviour change: the stage must not be entered at all"
        );
    }

    #[test]
    fn the_verdict_stage_runs_once_the_policy_is_on() {
        for policy in [VerdictPolicy::Record, VerdictPolicy::Enforce] {
            let run = run(policy, |_| StageOutcome::Continue);
            assert_eq!(
                run.ran,
                vec![
                    Stage::SystemMail,
                    Stage::PingPong,
                    Stage::DidVerdict,
                    Stage::Enrich
                ],
                "{policy:?}"
            );
        }
    }

    #[test]
    fn a_full_pass_records_every_stage_in_order() {
        let run = run(VerdictPolicy::Enforce, |_| StageOutcome::Continue);
        assert_eq!(run.ran.len(), 4);
        assert_eq!(run.consumed_by, None);
        assert!(run.reached_enrich());
    }
}
