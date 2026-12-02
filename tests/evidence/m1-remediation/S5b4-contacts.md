# S5b-4 — B1 批量画像：一次往返，顺序即语义

判据：`cargo test -p aimail-preprocess`（42 例，contacts 9 例）——**发送者必须排第一**（端点把第一个地址当入站发送者，顺序错了每封信都会归到别人名下，而且是 200 + 有画像，静默错）；重复地址按首次出现去重、显示名归约为地址；查询串编码与已发布 Python 一致（`quote(safe='@')`：`@` 与 `/` 保留，**逗号也编码成 `%2C`**，网关会解码回来）；非 200 一律「没有画像」而不是半注入；注入只写真正到达的字段。端点常量落在 `aimail-contract::endpoints`，SDK 侧不再自带路径。

```text
=== S5b-4 — B1 批量联系人画像 — evidence (2026-12-02T15:06:46Z) ===
--- 1) 发送者必须排第一（端点把第一个地址当入站发送者）
test contacts::tests::an_empty_contact_set_injects_nothing ... ok
test contacts::tests::a_200_yields_profiles_and_my_profile_is_an_object_in_the_reply ... ok
test contacts::tests::anything_but_a_200_is_no_profiles_at_all ... ok
test contacts::tests::an_empty_profile_object_is_not_a_profile ... ok
test contacts::tests::injection_only_touches_the_fields_that_arrived ... ok
test contacts::tests::the_sender_is_first_because_the_endpoint_reads_the_first_address_as_the_sender ... ok
test contacts::tests::no_sender_and_no_recipients_means_no_request ... ok
test contacts::tests::the_query_keeps_at_signs_and_encodes_everything_else ... ok
test contacts::tests::duplicates_collapse_in_order_and_display_names_are_reduced ... ok
test result: ok. 9 passed; 0 failed; 0 ignored; 0 measured; 33 filtered out; finished in 0.00s
--- 2) 查询串编码与已发布 Python 一致（逗号也编码：quote 的默认安全集只有 _. - ~ @ /）
python: a@x.test%2Cweird%2Btag@y.test
--- 3) 非 200 一律「没有画像」，不半注入
test contacts::tests::anything_but_a_200_is_no_profiles_at_all ... ok
test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 41 filtered out; finished in 0.00s
--- 4) 全 crate + clippy + 冻结面 + L0
running 42 tests
test result: ok. 42 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.01s
running 0 tests
test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 0.22s
[freeze] PASS — 7 frozen surface(s) hold; only additive changes go to abi minor

═══ [L0] PASS — all gates green ═══
```
