# S5b-3 — 入站附件：落盘策略下沉，下载留在调用方

判据：`cargo test -p aimail-preprocess`（33 例，attachments 9 例）——落盘目录是**按消息**分片（`<home>/<YYYYMM>/attch/<净化的 message id>/`），文件名取 basename（`../../.ssh/authorized_keys` ⇒ `authorized_keys`，空名 ⇒ `unnamed_attachment`），因此两封同名 `invoice.pdf` 不会互相覆盖；转换白名单只有 docx/xlsx/html/htm（PDF 不假装能抽出文本），三种跳过（非对象 / 无 id / 非列表 attachments）都不让投递失败。月份由调用方时钟注入，内核不读 `now()`。

```text
=== S5b-3 — 入站附件落盘策略 — evidence (2026-12-02T15:03:04Z) ===
--- 1) 按消息分目录 + 文件名 basename 守卫（防 ../ 逃逸）+ 三种跳过
test attachments::tests::the_id_can_be_spelled_either_way_and_the_name_too ... ok
test attachments::tests::an_empty_message_id_still_gets_its_own_directory ... ok
test attachments::tests::the_directory_is_per_message_and_sharded_by_month ... ok
test attachments::tests::an_empty_or_dot_name_falls_back_to_the_shipped_default ... ok
test attachments::tests::a_non_list_attachments_field_is_not_an_error ... ok
test attachments::tests::a_hostile_filename_cannot_escape_the_message_directory ... ok
test attachments::tests::convertible_documents_get_a_markdown_twin_and_pdf_does_not ... ok
test attachments::tests::three_ways_of_skipping_an_entry_are_all_skips ... ok
test attachments::tests::two_messages_with_the_same_filename_do_not_collide ... ok
test result: ok. 9 passed; 0 failed; 0 ignored; 0 measured; 24 filtered out; finished in 0.00s
--- 2) 关键判据：两份同名附件不互相覆盖；PDF 不假装能转文本
test attachments::tests::two_messages_with_the_same_filename_do_not_collide ... ok
test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 32 filtered out; finished in 0.00s
(转换判据已在第 1 节 convertible 用例中覆盖)
--- 3) 全 crate + clippy + 冻结面 + L0
running 33 tests
test result: ok. 33 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.01s
running 0 tests
test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 0.22s
[freeze] PASS — 7 frozen surface(s) hold; only additive changes go to abi minor

═══ [L0] PASS — all gates green ═══
```
