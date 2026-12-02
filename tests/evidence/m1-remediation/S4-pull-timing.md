# S4（R3-c）— 时序向量：循环的判定变成可回放的数据

判据：`cargo xtask vectors` 回放 `pull_timing.json` 12 例（8 条分支 + 全序列 + auth fatal + 取消）；把「三次连续掉线才降级」的期望改错后执行器必须红（本次证据里做了这一注入并撤销）；向量文件名已进冻结面清单（8 个），改名或丢文件即红；py/ts 侧以**声明式缺口**登记（不能静默跳过），等 S7 把 SDK 的循环换成内核调用后再由两侧复算。

```text
=== S4 (R3-c) pull_timing 向量 + 执行器 — evidence (2026-12-02T14:18:25Z) ===
--- 1) 12 例回放（8 条分支 + 全序列 + auth fatal + 取消）
[vectors] pull_timing.json: 12 case(s) pass
[vectors] PASS — 222 case(s) across 8 file(s) (--check is the default verdict; writing is not a thing here)
--- 2) 向量必须能红：把「三次连续掉线才降级」的期望改成不掉级，执行器必须抓出来
[vectors] pull_timing.json three consecutive drops demote to polling (the third is the pattern): event #4 (stream_dropped) expected effects ["ledger", "sleep", "open-stream"], got ["ledger", "poll"]
[vectors] FAIL: 1 failing case(s)
--- 3) 撤销注入（改回 ledger,poll）→ 回绿
[vectors] pull_timing.json: 12 case(s) pass
[vectors] PASS — 222 case(s) across 8 file(s) (--check is the default verdict; writing is not a thing here)
--- 4) 冻结面：向量文件名清单已登记（8 个），改名/丢文件会红
[freeze] 7 向量文件命名与结构: holds
[freeze] PASS — 7 frozen surface(s) hold; only additive changes go to abi minor
--- 5) 两侧执行器：新向量以「声明式缺口」登记（不能静默跳过）
.....                                                                    [100%]
5 passed in 0.03s
[I5-ts] GAP pull_timing.json: S4/S7: the pull loop judgement moved to aimail-transport::pull_machine; src/core/address-code.ts still runs its own loop, so a TS replay would assert against a different implementation. Replayed on the Rust side today, and here once S7 replaces the SDK loop with a kernel call
      Tests  4 passed (4)
```
