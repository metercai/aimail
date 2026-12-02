# S1（R3-d）— binding 文件字节等价：内核写的和 SDK 写的一模一样

判据：`python3 rust/crates/aimail-store/scripts/compare-binding-bytes.py` 必须 PASS（路径/字节/权限/读改写往返四项全等）；`cargo test -p aimail-store` 47 例。设计要点：`serde_json` 开 `preserve_order`，绑定文件按**有序文档**处理而不是按结构体重排——否则任何一次重写都会把用户已有文件重新排序。

```text
=== S1 (R3-d) binding 字节等价 — evidence (2026-12-02T14:08:27Z) ===
--- 1) 双写逐字节比较（python save_agent_config vs aimail_store::binding）
[binding-bytes] work tree: /tmp/aimail-binding-bytes-01s6k4w_
  · python wrote systems/system-1/Alice_Test.Local/agentmail.json (442 B, 0o600)
  · rust  wrote systems/system-1/Alice_Test.Local/agentmail.json (442 B, 0o600)
  ✓ path layout identical (systems/<sid>/<address>/<binding file>)
  ✓ bytes identical (442 B) — indent, key order, escapes, trailing newline
  ✓ permissions identical (file 0o600, dir 0o700)
  ✓ read → write round trip is byte-stable (order preserved, nothing normalized)
[binding-bytes] PASS — the kernel writes exactly what the SDK writes
--- 2) store 单测（含顺序保留、0600/0700、原子写、扫描容错、armable 理由、fresh_target）
running 47 tests
test result: ok. 47 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 5.43s
running 0 tests
test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s
--- 3) 关键判据名
binding::tests::a_non_object_body_is_corruption_not_absence: test
binding::tests::a_read_write_round_trip_is_byte_identical_and_keeps_order: test
binding::tests::activated_at_accepts_an_iso_timestamp_only: test
binding::tests::armable_reports_the_first_blocking_reason_in_sdk_order: test
binding::tests::dir_name_matches_the_sdk_rule: test
binding::tests::fresh_target_answers_unknown_paused_and_other_gateway: test
binding::tests::group_dedupes_by_address_and_keeps_a_stable_representative: test
binding::tests::paused_is_only_the_json_true: test
binding::tests::read_distinguishes_absent_from_corrupt: test
binding::tests::render_is_the_python_shape: test
binding::tests::scan_is_tolerant_and_sorted_and_skips_keyless_dirs: test
binding::tests::setting_an_existing_field_keeps_its_position_and_a_new_one_is_appended: test
binding::tests::write_is_private_atomic_and_re_readable: test
```
