# S5b-5 — 提示词链：只认一个命中，半匹配要报出来

判据：`cargo test -p aimail-preprocess`（49 例，prompt_chain 7 例）——优先级严格 `[WHOAMI]` > 校准（`update persona` 或完整 welcome）> board（`board_id` 与 `board_role` 必须同时存在）> 网关 `X-AIMail-Prompt` 头；**只认一个命中**（两个都认会让 board 角色覆盖校准提示）；**半匹配的 welcome 一律不注入**并报 `Mismatch`（marker 与三个 body label 必须同时成立），因为模板漂移应当可见而不是静默降级；`common.md` 只对 board 通道开放；board 命中同时给出 `a2a:<board_id>:<sender>` 会话键。读角色文件与渲染分别由 S5b-1 的 `roles` 与 S5a 的 `fill_template` 完成——本模块只判「该读哪个」。

```text
=== S5b-5 — 提示词链（whoami > 校准 > board > 网关头）— evidence (2026-12-02T15:09:40Z) ===
--- 1) 优先级严格：只认一个命中，谁都不能覆盖谁
test prompt_chain::tests::a_complete_welcome_mail_is_the_calibrator ... ok
test prompt_chain::tests::a_half_matching_welcome_is_reported_not_injected ... ok
test prompt_chain::tests::a_persona_update_instruction_is_the_calibrator ... ok
test prompt_chain::tests::the_gateway_header_is_the_last_word_and_never_the_first ... ok
test prompt_chain::tests::a_plain_mail_fires_no_channel ... ok
test prompt_chain::tests::whoami_wins_over_everything_else ... ok
test prompt_chain::tests::the_board_channel_needs_both_fields_and_builds_the_session_key ... ok
test result: ok. 7 passed; 0 failed; 0 ignored; 0 measured; 42 filtered out; finished in 0.00s
--- 2) 关键判据：半匹配的 welcome 不注入（marker 与三个 label 必须同时成立）
test prompt_chain::tests::a_half_matching_welcome_is_reported_not_injected ... ok
test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 48 filtered out; finished in 0.00s
--- 3) 全 crate + clippy + 冻结面 + L0
running 49 tests
test result: ok. 49 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.01s
running 0 tests
test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 0.22s
[freeze] PASS — 7 frozen surface(s) hold; only additive changes go to abi minor

═══ [L0] PASS — all gates green ═══
```
