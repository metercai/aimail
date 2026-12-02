# S3（R3-b）— pull 状态机与驱动：8 条时序分支各有判据

判据：`cargo test -p aimail-transport pull_machine`（8 条分支，11 例）与 `pull_run`（4 例）全绿。设计要点：状态机是纯函数（事件进、Effect 出），时间以 `Tick{monotonic_ms}` 进入、等待以 `Effect::Sleep` 离开，因此一整天的心跳/退避/轮换可以在微秒内回放；驱动只做五件事（probe/open_stream/next_frame/poll/ack），并且**先投递后 ack**、sink 抛异常按 D-3 记 `Failed`（不 ack、保持 pending、留一行台账）。

```text
=== S3 (R3-b) pull 状态机 + 驱动 — evidence (2026-12-02T14:13:37Z) ===
--- 1) 8 条时序分支（每支一例）
test pull_machine::tests::a_probe_picks_the_stream_or_falls_back_to_polling ... ok
test pull_machine::tests::a_single_drop_backs_off_instead_of_demoting ... ok
test pull_machine::tests::a_ping_timeout_is_a_drop_not_an_auth_failure ... ok
test pull_machine::tests::effects_carry_contract_templates_not_hand_written_lines ... ok
test pull_machine::tests::a_transport_failure_backs_off_exponentially_with_a_ceiling ... ok
test pull_machine::tests::an_auth_failure_stops_the_group_and_is_never_retried ... ok
test pull_machine::tests::a_stream_is_rotated_at_its_lifetime ... ok
test pull_machine::tests::a_delivered_frame_resets_the_failure_streak ... ok
test pull_machine::tests::polling_paces_itself_and_never_throttles_a_busy_mailbox ... ok
test pull_machine::tests::polling_re_probes_on_its_cadence ... ok
test pull_machine::tests::stopping_is_immediate_and_silent_afterwards ... ok
test result: ok. 11 passed; 0 failed; 0 ignored; 0 measured; 57 filtered out; finished in 0.00s
test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 5 filtered out; finished in 0.00s
--- 2) 驱动语义（投递→ack、sink 抛异常不 ack、skip 不 ack、取消立即生效）
test pull_run::tests::a_streamed_mail_is_delivered_then_acked ... ok
test pull_run::tests::a_raised_sink_is_not_acked_and_keeps_the_mail_pending ... ok
test pull_run::tests::stop_is_honoured_before_the_next_call ... ok
test pull_run::tests::a_skipped_delivery_is_not_acked_either ... ok
test result: ok. 4 passed; 0 failed; 0 ignored; 0 measured; 64 filtered out; finished in 0.00s
test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 5 filtered out; finished in 0.00s
--- 3) 全 crate + clippy
running 68 tests
test result: ok. 68 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.02s
running 5 tests
test result: ok. 5 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.05s
running 0 tests
test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 0.58s
--- 4) 设计约束：状态机不读时钟、不 sleep（时间以 Tick 事件进入，等待以 Sleep 效果离开）
227:    pub fn on(&mut self, event: Event, now_ms: u64) -> Vec<Effect> {
rust/crates/aimail-transport/src/pull_machine.rs:0
rust/crates/aimail-transport/src/pull_run.rs:0
```
