# S5c-2 — hot-add 与逐封路由：只动变化的流，别人的信不动

判据：`cargo test -p aimail-engine`（22 例，其中 arm 8 例）——hot-add 只动变化的那条流（新增地址 ⇒ 同组仅因成员变化而 restart；新网关 ⇒ 老流 keep + 新流 start；代表变更 ⇒ restart 带原因；全暂停 ⇒ stop(unarmed)；绑定删除 ⇒ stop(removed)）；逐封路由先查本组成员关系，别人的信是 `unknown`（保持 pending）而不是丢弃，并在投递时重读 binding（暂停⇒`paused`、改网关⇒`unknown`）。

```text
=== S5c-2 — hot-add 与逐封路由 — evidence (2026-12-02T14:41:50Z) ===
--- 1) hot-add：只动变化的那条流（新增地址 / 新网关 / 代表变更 / 暂停 / 删除 / 未变）
test arm::tests::an_unchanged_snapshot_keeps_everything ... ok
test arm::tests::a_second_gateway_starts_its_own_stream_and_the_first_is_kept ... ok
test arm::tests::a_delivery_for_another_mailbox_is_unknown_not_dropped ... ok
test arm::tests::a_representative_change_restarts_with_a_reason ... ok
test arm::tests::pausing_everything_stops_the_stream_and_says_it_was_not_removed ... ok
test arm::tests::a_new_address_starts_only_its_own_stream ... ok
test reconcile::tests::nothing_to_arm_says_so_instead_of_printing_zero_streams_only ... ok
test arm::tests::removing_the_binding_stops_the_stream_with_a_different_reason ... ok
test reconcile::tests::a_keyless_representative_is_reported_not_armed ... ok
test arm::tests::the_delivery_time_reread_sees_a_pause_that_happened_during_the_stream ... ok
test reconcile::tests::the_state_follows_what_was_armed_and_what_arrived ... ok
test result: ok. 11 passed; 0 failed; 0 ignored; 0 measured; 11 filtered out; finished in 0.01s
--- 2) 逐封路由：别人的信是 unknown（保持 pending），不是丢弃
test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 22 filtered out; finished in 0.00s
--- 3) 全 crate + clippy + 冻结面
running 22 tests
test result: ok. 22 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.01s
running 0 tests
test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 0.22s
[freeze] PASS — 7 frozen surface(s) hold; only additive changes go to abi minor
--- 4) L0 全套

═══ [L0] PASS — all gates green ═══
```
