# S6a — FFI 导出集合、ABI 1.1、L0 core 冒烟

判据：`python3 tests/L0/pysdk/core-smoke.py`（已接进 L0，**不跑 maturin**）——扩展用 `importlib` 直接加载，断言 `abi_version()==(1,1)`、`anchor_id` 等于 `ident.json` 的向量值、`tool_spec_json()` 可解析且 15 个工具，其余 10 个导出各调一次 happy path；`cargo xtask freeze` 的 FFI 面按**名字**钉住 13 个导出（改清单 = 改冻结面 + 抬 minor）。本轮还修掉冻结面自己的一个解析缺陷：`#[pyo3(signature=…)]` 夹在装饰器与 `fn` 之间时，旧解析会把 `#[pyo3` 当成函数名——结果是**两个导出被漏看**而门禁仍然「holds」。

```text
=== S6a — FFI 导出集合 + ABI 1.1 + L0 core 冒烟 — evidence (2026-12-02T15:14:20Z) ===
--- 1) 扩展能被 import（不经 maturin），ABI 与向量值都对
  ✓ abi_version() = (1, 1)
  ✓ anchor_id() matches the conformance vector
  ✓ tool_spec_json() parses and carries 15 tools
  ✓ 10 further export(s) answered on their happy path
[L0] core smoke: ok
--- 2) ABI minor 抬到 1：版本三线与冻结面同步（改期望值是「改冻结面」的规范动作）
[freeze] 3 FFI 用例集与 JSON 键名: holds
[freeze] 6 版本三线: holds
[freeze] PASS — 7 frozen surface(s) hold; only additive changes go to abi minor
[gen] 3 generated file(s) match aimail-contract
--- 3) 导出集合被冻结面按名字钉住（新增/删除都要改清单 + 抬 minor）
2
285:const FFI_EXPORTS: [&str; 13] = [
286-    "abi_version",
287-    "anchor_header",
288-    "anchor_id",
--- 4) 全 workspace + clippy + L0 全套
workspace: no failures
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 1.10s
   Duration  22.03s (transform 21.03s, setup 0ms, collect 54.03s, tests 58.09s, environment 21ms, prepare 7.91s)

═══ [L0] PASS — all gates green ═══
```
