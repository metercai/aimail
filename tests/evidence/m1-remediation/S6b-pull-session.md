# S6b — pull 句柄：宿主驱动，内核判定

判据：`python3 tests/L0/pysdk/core-smoke.py` 里从 Python 驱动 `PullSession`：`start → probe_accepted →（帧）→ 三次连续掉线降级到 poll → stop`，并断言 `state()` 的 mode/stopped；**无线程、无回调**，所以「进程能退出」不需要额外机制证明——这正是取舍的理由：五个宿主里两个是单线程事件循环（openclaw / pi），内核线程回调 Python 恰是计划点名的 GIL 重入风险，而宿主本来就拥有循环。同时修掉一处会污染运维日志的设计：状态机不再自己写台账行（它没有地址/网关，会写出 `skip {email}: …` 这种未填占位符），台账由持有这些事实的 `pull_run::Sink` 写；`pull_timing.json` 的期望随之去掉 `ledger`。

```text
=== S6b — pull 句柄（PullSession）+ 可退出性 — evidence (2026-12-02T15:18:40Z) ===
--- 1) 句柄从 Python 驱动：probe → stream → 三次掉线降级 → stop（无线程、无回调）
  ✓ abi_version() = (1, 1)
  ✓ anchor_id() matches the conformance vector
  ✓ tool_spec_json() parses and carries 15 tools
  ✓ 10 further export(s) answered on their happy path
  ✓ PullSession: probe → stream → three drops demote → stop, driven from Python
[L0] core smoke: ok
--- 2) 设计取舍：状态机只做判定，不写台账（否则会把未填的 {email} 写进运维日志）
test pull_machine::tests::the_machine_decides_and_does_not_write_the_ledger ... ok
test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 67 filtered out; finished in 0.00s
test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 5 filtered out; finished in 0.00s
--- 3) 向量随之更新（期望里不再有 ledger），并回放通过
[vectors] pull_timing.json: 12 case(s) pass
[vectors] PASS — 251 case(s) across 9 file(s) (--check is the default verdict; writing is not a thing here)
--- 4) 全 workspace + clippy + 冻结面 + L0
workspace: no failures
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 0.22s
[freeze] PASS — 7 frozen surface(s) hold; only additive changes go to abi minor

═══ [L0] PASS — all gates green ═══
```
