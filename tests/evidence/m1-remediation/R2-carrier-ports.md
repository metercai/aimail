# R2 — 四个载体端口（F25–F28）+ FakeHost

判据：`cargo test -p aimail-host` / `-p aimail-contract` 全绿、`cargo clippy --all-targets -D warnings` 零告警、`cargo xtask freeze` 七面成立、`HostVerdict` 全仓只有一份定义。

```text
=== R2 carrier ports (F25–F28) — evidence (2026-12-02T13:49:25Z) ===
--- 1) the four ports + FakeHost + ledger templates: unit tests
running 14 tests
test result: ok. 14 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s
running 0 tests
test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s
running 10 tests
test result: ok. 10 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s
running 0 tests
test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s
--- 2) clippy (repo gate: zero warnings) and the port-shape freeze
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 0.14s
[freeze] 2 端口 trait 形状: holds
[freeze] PASS — 7 frozen surface(s) hold; only additive changes go to abi minor
--- 3) the load-bearing rules, named
test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 14 filtered out; finished in 0.00s
--- 4) workspace stays green after the port wiring
workspace: no failures
--- 5) design doc port table (R2-b)
401:### 5.6 载体端口形状表（F25–F28，R2 已落地）
--- 6) the duplicate vocabulary is gone: one HostVerdict, three crates
  rust/crates/aimail-types/src/lib.rs:663:pub enum HostVerdict {
```
