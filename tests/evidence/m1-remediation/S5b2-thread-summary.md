# S5b-2 — B2 thread 摘要预载：本地、可缺、不造空值

判据：`cargo test -p aimail-preprocess`（24 例，thread 6 例）——线程 id 的推导与**写路径**一致（`References[0]` / 字符串形态按空白切 / 退化为 `message_id`），文件路径走 `aimail-tools::ids::thread_rel_path`（不再写第二份），三种「没有摘要」（无文件 / 空摘要 / 半个 JSON）都是 miss 而不是异常，且**不写空字段**——否则每封首信都会让提示词声称该线程有摘要。

```text
=== S5b-2 — B2 thread 摘要预载 — evidence (2026-12-02T15:00:17Z) ===
--- 1) 线程 id 的推导与写路径一致（References[0] / 字符串形态 / 退化为 message_id）
test thread::tests::the_thread_id_is_the_first_reference_else_the_message_id ... ok
test thread::tests::the_thread_key_is_the_sanitised_id_the_file_is_named_after ... ok
test thread::tests::three_ways_of_having_nothing_are_all_a_miss ... ok
test thread::tests::the_reference_path_is_what_selects_the_file ... ok
test thread::tests::preload_attaches_the_summary_only_when_there_is_one ... ok
test thread::tests::a_stored_summary_is_read_through_the_same_path_derivation_as_the_writer ... ok
test result: ok. 6 passed; 0 failed; 0 ignored; 0 measured; 18 filtered out; finished in 0.00s
--- 2) 关键判据：三种「没有摘要」都是 miss，且不写空字段
test thread::tests::three_ways_of_having_nothing_are_all_a_miss ... ok
test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 23 filtered out; finished in 0.00s
test thread::tests::preload_attaches_the_summary_only_when_there_is_one ... ok
test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 23 filtered out; finished in 0.00s
--- 3) 全 crate + clippy + 冻结面 + L0
running 24 tests
test result: ok. 24 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.01s
running 0 tests
test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 0.23s
[freeze] PASS — 7 frozen surface(s) hold; only additive changes go to abi minor

═══ [L0] PASS — all gates green ═══
```
