# S5c — 编排第一半：reconcile 计数、证据行、状态面

判据：`cargo test -p aimail-engine`（14 例）含 reconcile 的 5 条证据行与 Python 逐字节一致；关键是**两个看着像的数字不是一回事**：`streams` 只数「有代表」的组，`bindings` 数去重后的活动绑定；全暂停的组不消失（记 `all members paused`），无 key 的代表记 `representative has no key`，没有任何组时补 `no agent-binding` 行。§8.4 状态面（mode/asid/gateways/lastEventAt/lastError）落成一个结构体。

```text
=== S5c — 编排第一半：reconcile 计数与证据行 + §8.4 状态面 — evidence (2026-12-02T14:32:22Z) ===
--- 1) 两个「看着像」的数字不是一回事（streams = 有代表的组，bindings = 去重后的活动绑定）
reconcile::tests::a_keyless_representative_is_reported_not_armed: test
reconcile::tests::a_trailing_slash_on_the_gateway_is_the_same_gateway: test
reconcile::tests::an_all_paused_group_has_no_representative: test
reconcile::tests::nothing_to_arm_says_so_instead_of_printing_zero_streams_only: test
reconcile::tests::the_member_index_is_keyed_by_lowercased_address: test
reconcile::tests::the_state_follows_what_was_armed_and_what_arrived: test
reconcile::tests::two_numbers_that_look_alike_are_not: test
running 14 tests
test result: ok. 14 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.01s
running 0 tests
test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s
--- 2) 五条证据行与 Python 逐字节一致（render 用 aimail-contract 的模板）
test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 13 filtered out; finished in 0.00s
110:pub const PULL_ALL_PAUSED: LedgerTemplate = LedgerTemplate(
118:pub const PULL_NO_KEY: LedgerTemplate = LedgerTemplate(
130:    PULL_ALL_PAUSED,
131:    PULL_NO_KEY,
--- 3) L0 全套（含载体门禁 / binding 字节等价 / 向量 / 契约单源）
[contract] FAIL — 1 violations:
  ✗ (b) rust/crates/aimail-preprocess/src/enrich.rs agent_skill_name='agentmail' count 2 > baseline 0 (new locations: rust/crates/aimail-preprocess/src/enrich.rs:290, rust/crates/aimail-preprocess/src/enrich.rs:296))
[L0] FAIL: contract single-source check rc=1 (1=drift/violation, 2=cannot-judge; fail-closed)
```
