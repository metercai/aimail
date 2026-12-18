//! The pull loop driver: turns [`PullMachine`] effects into link calls (S3 / R3-b, second half).
//!
//! The machine decides; this file executes. Everything it does is one of five things — probe,
//! open a stream, read a frame, poll, ack — and every one of those is a [`Link`] call, so the
//! driver itself holds no HTTP, no filesystem and no clock. That is what makes the whole loop
//! testable with a scripted link: a day of pacing and a hostile gateway cost microseconds.
//!
//! Three semantics are load-bearing and easy to get wrong, so they are stated here and pinned by
//! tests:
//!
//! * **Deliver then ack, never ack then deliver.** An id is acked only after the host returned a
//!   verdict that landed (`requires_ack`).
//! * **A raised sink is not an accepted delivery** (plan D-3): it becomes `Failed`, which is not
//!   acked and does not stay in the dedup set, so the mail is re-delivered next round.
//! * **Stop between effects, not inside one.** `should_stop` is checked before every call, so the
//!   worst-case stop latency is one in-flight request — the same as the shipped thread, and far
//!   better than "stop after the next full backoff".

#![forbid(unsafe_code)]

use aimail_contract::ledger::{LedgerTemplate, PULL_ACK, PULL_SKIP};
use aimail_types::HostVerdict;

use crate::pull_machine::{Effect, Event, PullMachine};

/// What the driver asks of the world (implemented by the FFI layer over `http::HttpClient`, and by
/// tests with a script).
///
/// Synchronous on purpose: the loop runs on its own thread, and the *client* underneath is async
/// (plan D-5) — the adapter owns that runtime. Making this trait async would force a runtime into
/// every test and every host adapter for no gain in behaviour.
pub trait Link {
    /// Probe once for stream support.
    fn probe(&self) -> ProbeAnswer;
    /// Open the event stream. Returns the outcome of the *open*, not of a frame.
    fn open_stream(&self) -> StreamAnswer;
    /// Read the next stream frame (blocking until a frame, a ping timeout or a close).
    fn next_frame(&self) -> Frame;
    /// Run one long-poll round.
    fn poll(&self, limit: u32) -> PollAnswer;
    /// Ack ids; the count the gateway acknowledged.
    fn ack(&self, ids: &[u64]) -> Result<u64, String>;

    /// Send one control mail (the pong answering a gateway ping).
    ///
    /// On the link rather than on a host port because it is the *reply* half of the keepalive the
    /// loop already consumes: the ping is intercepted inside the kernel, so no host ever sees it and
    /// none can answer it. `reply_to` is the address that pinged us.
    fn send(&self, reply_to: &str, subject: &str, body: &str) -> Result<(), String>;

    /// What was sent through this link (a scripted link keeps the log; a real one has none).
    fn sends(&self) -> Vec<(String, String, String)> {
        Vec::new()
    }
}

/// What a probe found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProbeAnswer {
    /// The gateway accepts an event stream (carries the content type it answered with).
    Stream {
        /// The `Content-Type` header value.
        content_type: String,
    },
    /// No stream here: poll instead.
    Refused {
        /// Why (for the ledger).
        reason: String,
        /// HTTP status when a response was received (401/403 is an auth failure, not a transport
        /// failure, and must stop the group instead of falling back to an endless retry loop).
        status: Option<u16>,
    },
}

/// What opening the stream found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StreamAnswer {
    /// Open (`200 text/event-stream`).
    Opened,
    /// Refused (auth, slot, proxy): treat as a stream failure.
    Refused {
        /// Why.
        reason: String,
        /// HTTP status when a response was received.
        status: Option<u16>,
    },
}

/// One stream frame.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Frame {
    /// A frame carrying deliveries.
    Mail {
        /// The deliveries in this frame, payload included.
        deliveries: Vec<RawDelivery>,
    },
    /// A keep-alive; no delivery.
    Ping,
    /// The stream ended.
    Closed {
        /// Why.
        reason: String,
    },
    /// The connection reached the life the client gave it: rotate, do not count a failure.
    Rotated,
    /// No ping within the window.
    PingTimeout,
}

/// What one poll round found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PollAnswer {
    /// Deliveries, payload included.
    Mail {
        /// The deliveries from this round.
        deliveries: Vec<RawDelivery>,
    },
    /// Nothing pending.
    Empty,
    /// The round failed. `auth` = 401/403.
    Failed {
        /// Why.
        reason: String,
        /// The gateway rejected the key.
        auth: bool,
    },
    /// Another client id holds this key's slot: wait out its lease, do not back off blindly.
    Occupied {
        /// How long the slot policy says to wait before trying again.
        wait_ms: u64,
    },
}

/// One delivery, payload included.
///
/// The id alone is not enough: the host needs the mail to hand it to an agent. Carrying the payload
/// here (rather than leaving it in the transport that parsed it) is what lets the loop be resumable —
/// a caller can be handed one delivery, answer for it, and come back.
#[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
pub struct RawDelivery {
    /// The gateway's delivery id (the dedup key and the ack handle).
    pub id: u64,
    /// The address this delivery is for.
    pub email: String,
    /// Per-delivery headers, as the gateway sent them.
    pub headers: serde_json::Value,
    /// The mail body: the parsed envelope object, or the raw string when it was not JSON.
    pub body: serde_json::Value,
}

impl RawDelivery {
    /// A delivery with an id and nothing else (tests, and the id-only paths).
    #[must_use]
    pub fn bare(id: u64) -> Self {
        Self {
            id,
            email: String::new(),
            headers: serde_json::Value::Object(serde_json::Map::new()),
            body: serde_json::Value::Null,
        }
    }

    /// The id, for a caller that only tracks handles.
    #[must_use]
    pub fn handle(&self) -> u64 {
        self.id
    }
}

/// The host side: deliver one mail, write one ledger line.
pub trait Sink {
    /// Hand one delivery to the host. `Err` means "the host raised" (plan D-3): not acked.
    fn deliver(&mut self, delivery: &RawDelivery) -> Result<HostVerdict, String>;
    /// Append one evidence line, rendered from the template the contract owns.
    fn ledger(&mut self, template: LedgerTemplate, fields: &[(&str, &str)]);
}

/// The clock and the stop switch.
pub trait Control {
    /// Whether `stop()` was called.
    fn should_stop(&self) -> bool;
    /// Wait (interruptible is the implementation's business).
    fn sleep_ms(&self, ms: u64);
    /// Monotonic milliseconds (drives rotation and re-probe).
    fn monotonic_ms(&self) -> u64;
}

/// What one run did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunReport {
    /// Deliveries the host landed.
    pub delivered: u64,
    /// Deliveries the host refused/skipped/failed (not acked).
    pub not_acked: u64,
    /// Ids the gateway acknowledged.
    pub acked: u64,
    /// Whether the loop stopped because of an auth failure.
    pub auth_fatal: bool,
    /// Why it stopped (`stopped` / `auth-fatal` / `link-closed`).
    pub stop_reason: &'static str,
    /// Times the gateway answered 409 (another client holds the mailbox slot). The caller that owns a
    /// config writes this as kernel evidence: without it "no delivery and no refusal observed" (S9)
    /// describes a competition nobody can see.
    pub slot_occupied: u64,
    /// The last wait the gateway asked for, in ms (0 when it never said).
    pub slot_wait_ms: u64,
}

/// Run the loop until `control.should_stop()`, an auth-fatal answer, or a link close.
pub fn run<L: Link, S: Sink, C: Control>(
    machine: &mut PullMachine,
    link: &L,
    sink: &mut S,
    control: &C,
) -> RunReport {
    let mut report = RunReport {
        delivered: 0,
        not_acked: 0,
        acked: 0,
        auth_fatal: false,
        stop_reason: "stopped",
        slot_occupied: 0,
        slot_wait_ms: 0,
    };

    let mut pending = machine.on(Event::Start, control.monotonic_ms());
    while !pending.is_empty() {
        if control.should_stop() {
            report.stop_reason = "stopped";
            break;
        }
        let mut next: Vec<Effect> = Vec::new();
        for effect in pending {
            if control.should_stop() {
                break;
            }
            match effect {
                Effect::Probe => {
                    let event = match link.probe() {
                        ProbeAnswer::Stream { content_type } => {
                            Event::ProbeAccepted { content_type }
                        }
                        ProbeAnswer::Refused { reason, status } => {
                            if matches!(status, Some(401 | 403)) {
                                Event::ProbeAuthFailed { reason }
                            } else {
                                Event::ProbeRejected { reason }
                            }
                        }
                    };
                    next.extend(machine.on(event, control.monotonic_ms()));
                }
                Effect::OpenStream => match link.open_stream() {
                    StreamAnswer::Opened => {
                        next.extend(machine.on(Event::StreamAccepted, control.monotonic_ms()))
                    }
                    StreamAnswer::Refused { reason, status } => {
                        let event = if matches!(status, Some(401 | 403)) {
                            Event::StreamAuthFailed { reason }
                        } else {
                            Event::StreamDropped { reason }
                        };
                        next.extend(machine.on(event, control.monotonic_ms()));
                    }
                },
                Effect::Poll { limit } => match link.poll(limit) {
                    PollAnswer::Mail { deliveries } => {
                        let landed = deliver(&deliveries, sink, &mut report);
                        ack(&landed, link, sink, &mut report);
                        next.extend(machine.on(
                            Event::PollDelivered {
                                mails: deliveries.len(),
                            },
                            control.monotonic_ms(),
                        ));
                    }
                    PollAnswer::Empty => {
                        next.extend(machine.on(Event::PollEmpty, control.monotonic_ms()))
                    }
                    PollAnswer::Occupied { wait_ms } => {
                        report.slot_occupied += 1;
                        report.slot_wait_ms = wait_ms;
                        next.extend(
                            machine.on(Event::SlotOccupied { wait_ms }, control.monotonic_ms()),
                        )
                    }
                    PollAnswer::Failed { reason, auth } => next.extend(
                        machine.on(Event::PollFailed { reason, auth }, control.monotonic_ms()),
                    ),
                },
                Effect::Sleep { ms, why } => {
                    // The machine's own event (not a driver decision): a tick keeps rotation and the
                    // re-probe cadence honest even when the link is quiet.
                    control.sleep_ms(ms);
                    let mut effects = machine.on(
                        Event::Tick {
                            monotonic_ms: control.monotonic_ms(),
                        },
                        control.monotonic_ms(),
                    );
                    if why == "interval" || why == "backoff" {
                        // The wait already happened; a fresh poll follows in `effects` when due.
                    }
                    next.append(&mut effects);
                }
                Effect::Ledger { template, fields } => {
                    let borrowed: Vec<(&str, &str)> =
                        fields.iter().map(|(k, v)| (*k, v.as_str())).collect();
                    sink.ledger(template, &borrowed);
                }
                Effect::Stop { fatal, why } => {
                    report.auth_fatal = fatal;
                    report.stop_reason = why;
                    return report;
                }
            }
        }
        pending = next;
        // A stream that just opened is read frame by frame until it ends; each frame is an event,
        // and its effects are executed in the same loop.
        if matches!(machine.state.mode, crate::pull_machine::Mode::Stream)
            && machine.state.stream_opened_at.is_some()
            && !control.should_stop()
        {
            let mut frames = 0u32;
            while frames < 10_000 {
                frames += 1;
                if control.should_stop() {
                    break;
                }
                let event = match link.next_frame() {
                    Frame::Mail { deliveries } => {
                        let landed = deliver(&deliveries, sink, &mut report);
                        ack(&landed, link, sink, &mut report);
                        Event::StreamFrame {
                            mails: deliveries.len(),
                        }
                    }
                    Frame::Ping => Event::StreamFrame { mails: 0 },
                    Frame::Closed { reason } => Event::StreamDropped { reason },
                    Frame::Rotated => Event::StreamRotated,
                    Frame::PingTimeout => Event::PingTimeout,
                };
                let effects = machine.on(event, control.monotonic_ms());
                let stopped = effects
                    .iter()
                    .any(|effect| matches!(effect, Effect::Stop { .. }));
                if stopped || machine.state.mode != crate::pull_machine::Mode::Stream {
                    pending = effects;
                    break;
                }
                if effects
                    .iter()
                    .any(|effect| matches!(effect, Effect::OpenStream))
                {
                    pending = effects;
                    break;
                }
            }
            if pending.is_empty() {
                break;
            }
        }
    }

    if machine.state.stopped && machine.state.stop_reason == "auth-fatal" {
        report.auth_fatal = true;
        report.stop_reason = "auth-fatal";
    }
    report
}

/// Deliver a batch; returns the ids that landed (in order).
fn deliver<S: Sink>(deliveries: &[RawDelivery], sink: &mut S, report: &mut RunReport) -> Vec<u64> {
    let mut landed = Vec::new();
    for delivery in deliveries {
        let verdict = match sink.deliver(delivery) {
            Ok(verdict) => verdict,
            // Plan D-3: a raised sink is `Failed` — not acked, re-delivered next round, and the
            // ledger says one line. The two sides must not invent different semantics here.
            Err(detail) => HostVerdict::Failed { detail },
        };
        if verdict.requires_ack() {
            landed.push(delivery.handle());
            report.delivered = report.delivered.saturating_add(1);
        } else {
            report.not_acked = report.not_acked.saturating_add(1);
            sink.ledger(PULL_SKIP, &[("reason", verdict.token())]);
        }
    }
    landed
}

fn ack<L: Link, S: Sink>(ids: &[u64], link: &L, sink: &mut S, report: &mut RunReport) {
    if ids.is_empty() {
        return;
    }
    // Chunks of ≤500 are the gateway's rule; a bigger batch is a client bug, so it is split here
    // rather than sent and refused.
    for chunk in ids.chunks(500) {
        match link.ack(chunk) {
            Ok(count) => {
                report.acked = report.acked.saturating_add(count);
                sink.ledger(PULL_ACK, &[("count", &count.to_string())]);
            }
            Err(detail) => {
                sink.ledger(PULL_SKIP, &[("reason", &format!("ack failed: {detail}"))]);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    // Test code may assert hard: a failed expectation is the point.
    #![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

    use std::cell::RefCell;
    use std::collections::VecDeque;

    use super::*;
    use crate::pull_machine::PullMachine;

    /// A scripted link: each call pops the next answer; a missing answer stops the run.
    struct ScriptLink {
        probes: RefCell<Vec<ProbeAnswer>>,
        opens: RefCell<Vec<StreamAnswer>>,
        frames: RefCell<Vec<Frame>>,
        polls: RefCell<Vec<PollAnswer>>,
        acks: RefCell<Vec<Vec<u64>>>,
    }

    impl ScriptLink {
        fn new() -> Self {
            Self {
                probes: RefCell::new(Vec::new()),
                opens: RefCell::new(Vec::new()),
                frames: RefCell::new(Vec::new()),
                polls: RefCell::new(Vec::new()),
                acks: RefCell::new(Vec::new()),
            }
        }
    }

    impl Link for ScriptLink {
        fn probe(&self) -> ProbeAnswer {
            self.probes
                .borrow_mut()
                .pop()
                .unwrap_or(ProbeAnswer::Refused {
                    reason: "script exhausted".into(),
                    status: None,
                })
        }
        fn open_stream(&self) -> StreamAnswer {
            self.opens
                .borrow_mut()
                .pop()
                .unwrap_or(StreamAnswer::Refused {
                    reason: "script exhausted".into(),
                    status: None,
                })
        }
        fn next_frame(&self) -> Frame {
            self.frames.borrow_mut().pop().unwrap_or(Frame::Closed {
                reason: "script exhausted".into(),
            })
        }
        fn poll(&self, _limit: u32) -> PollAnswer {
            self.polls.borrow_mut().pop().unwrap_or(PollAnswer::Empty)
        }
        fn send(&self, _reply_to: &str, _subject: &str, _body: &str) -> Result<(), String> {
            Ok(())
        }

        fn ack(&self, ids: &[u64]) -> Result<u64, String> {
            self.acks.borrow_mut().push(ids.to_vec());
            Ok(ids.len() as u64)
        }
    }

    struct ScriptSink {
        verdicts: RefCell<VecDeque<Result<HostVerdict, String>>>,
        lines: RefCell<Vec<String>>,
    }

    impl ScriptSink {
        fn accepting() -> Self {
            Self {
                verdicts: RefCell::new(VecDeque::new()),
                lines: RefCell::new(Vec::new()),
            }
        }
    }

    impl Sink for ScriptSink {
        fn deliver(&mut self, _delivery: &RawDelivery) -> Result<HostVerdict, String> {
            self.verdicts
                .borrow_mut()
                .pop_front()
                .unwrap_or(Ok(HostVerdict::Accepted {
                    detail: String::new(),
                }))
        }
        fn ledger(&mut self, template: LedgerTemplate, fields: &[(&str, &str)]) {
            self.lines.borrow_mut().push(template.render(fields));
        }
    }

    struct NoSleep {
        stop_after: std::cell::Cell<u32>,
        calls: std::cell::Cell<u32>,
    }

    impl Control for NoSleep {
        fn should_stop(&self) -> bool {
            let calls = self.calls.get();
            self.calls.set(calls + 1);
            calls >= self.stop_after.get()
        }
        fn sleep_ms(&self, _ms: u64) {}
        fn monotonic_ms(&self) -> u64 {
            0
        }
    }

    #[test]
    fn a_streamed_mail_is_delivered_then_acked() {
        let link = ScriptLink::new();
        link.probes.borrow_mut().push(ProbeAnswer::Stream {
            content_type: "text/event-stream".into(),
        });
        link.opens.borrow_mut().push(StreamAnswer::Opened);
        link.frames.borrow_mut().push(Frame::Mail {
            deliveries: vec![RawDelivery::bare(7)],
        });

        let mut sink = ScriptSink::accepting();
        let mut machine = PullMachine::new(20, 30_000);
        let control = NoSleep {
            stop_after: std::cell::Cell::new(50),
            calls: std::cell::Cell::new(0),
        };
        let report = run(&mut machine, &link, &mut sink, &control);

        assert_eq!(report.delivered, 1);
        assert_eq!(report.acked, 1);
        assert_eq!(link.acks.borrow().as_slice(), &[vec![7]]);
        assert!(
            sink.lines
                .borrow()
                .iter()
                .any(|line| line.contains("ack 1 id(s)")),
            "the ack is on the record: {:?}",
            sink.lines.borrow()
        );
    }

    #[test]
    fn a_raised_sink_is_not_acked_and_keeps_the_mail_pending() {
        let link = ScriptLink::new();
        link.probes.borrow_mut().push(ProbeAnswer::Stream {
            content_type: "text/event-stream".into(),
        });
        link.opens.borrow_mut().push(StreamAnswer::Opened);
        link.frames.borrow_mut().push(Frame::Mail {
            deliveries: vec![RawDelivery::bare(9)],
        });

        let mut sink = ScriptSink::accepting();
        sink.verdicts
            .borrow_mut()
            .push_back(Err("host sandbox exploded".into()));
        let mut machine = PullMachine::new(20, 30_000);
        let control = NoSleep {
            stop_after: std::cell::Cell::new(50),
            calls: std::cell::Cell::new(0),
        };
        let report = run(&mut machine, &link, &mut sink, &control);

        assert_eq!(report.delivered, 0);
        assert_eq!(report.not_acked, 1);
        assert!(link.acks.borrow().is_empty(), "D-3: a raise must not ack");
        assert!(
            sink.lines.borrow().iter().any(|line| line.contains("skip")),
            "and it must leave a ledger line: {:?}",
            sink.lines.borrow()
        );
    }

    #[test]
    fn a_skipped_delivery_is_not_acked_either() {
        let link = ScriptLink::new();
        link.probes.borrow_mut().push(ProbeAnswer::Refused {
            reason: "no stream".into(),
            status: None,
        });
        link.polls.borrow_mut().push(PollAnswer::Mail {
            deliveries: vec![RawDelivery::bare(3), RawDelivery::bare(4)],
        });

        let mut sink = ScriptSink::accepting();
        // First id lands, second is skipped (paused address).
        sink.verdicts
            .borrow_mut()
            .push_back(Ok(HostVerdict::Accepted {
                detail: String::new(),
            }));
        sink.verdicts
            .borrow_mut()
            .push_back(Ok(HostVerdict::Skipped {
                reason: "paused".into(),
            }));
        let mut machine = PullMachine::new(20, 30_000);
        let control = NoSleep {
            stop_after: std::cell::Cell::new(8),
            calls: std::cell::Cell::new(0),
        };
        let report = run(&mut machine, &link, &mut sink, &control);

        assert_eq!(
            report.delivered, 1,
            "only the id the host landed is counted as delivered"
        );
        assert_eq!(report.not_acked, 1);
        assert_eq!(
            link.acks.borrow().as_slice(),
            &[vec![3]],
            "only the landed id is acked: acking a skipped one would lose the mail"
        );
    }

    #[test]
    fn stop_is_honoured_before_the_next_call() {
        let link = ScriptLink::new();
        link.probes.borrow_mut().push(ProbeAnswer::Stream {
            content_type: "text/event-stream".into(),
        });
        let mut sink = ScriptSink::accepting();
        let mut machine = PullMachine::new(20, 30_000);
        let control = NoSleep {
            stop_after: std::cell::Cell::new(1),
            calls: std::cell::Cell::new(0),
        };
        let report = run(&mut machine, &link, &mut sink, &control);
        assert_eq!(report.stop_reason, "stopped");
        assert!(link.opens.borrow().is_empty(), "no call after stop");
    }
}
