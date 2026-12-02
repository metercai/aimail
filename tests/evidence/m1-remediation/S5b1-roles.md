# S5b-1 — role 模板查找：三级优先，common.md 是特权不是默认

判据：`cargo test -p aimail-preprocess`（18 例，roles 7 例）——地址级覆盖 > 系统级 > `common.md`，且 `common.md` 只对 board 通道开放（whoami / 校准 / prompt_rules 传 `allow_common=false`）；未命中返回空文本 + 按顺序记录 tried paths（对应 Python 的「no injection, chain continues」日志），不抛异常。

```text
=== S5b-1 — role 模板查找（prompt_rules 的落点）— evidence (2026-12-02T14:44:47Z) ===
--- 1) 优先级：地址级 > 系统级 > common.md（且 common 只对 board 通道开放）
test roles::tests::without_an_address_the_override_directory_is_not_searched ... ok
test roles::tests::a_miss_reports_what_it_searched_in_order ... ok
test roles::tests::common_md_is_a_board_privilege_not_a_default ... ok
test roles::tests::the_name_is_case_insensitive_and_the_file_is_lowercased ... ok
test roles::tests::an_empty_system_id_uses_the_default_system_directory ... ok
test roles::tests::the_system_level_file_is_the_second_choice ... ok
test roles::tests::the_address_override_wins_over_the_system_level_file ... ok
test result: ok. 7 passed; 0 failed; 0 ignored; 0 measured; 11 filtered out; finished in 0.00s
--- 2) 关键判据：common.md 是 board 的特权，不是默认（否则校准/WhoAmI 会答成通用角色）
test roles::tests::common_md_is_a_board_privilege_not_a_default ... ok
test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 17 filtered out; finished in 0.00s
--- 3) 全 crate + workspace + clippy + 冻结面
running 18 tests
test result: ok. 18 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.01s
running 0 tests
test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 0.22s
[freeze] PASS — 7 frozen surface(s) hold; only additive changes go to abi minor
--- 4) L0 全套

═══ [L0] PASS — all gates green ═══
```
