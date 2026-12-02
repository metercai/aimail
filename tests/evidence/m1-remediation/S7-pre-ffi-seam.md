# S7 前置 — 源码 checkout 的内核加载缝

判据：`python3 -m pytest tests/L0/pysdk/test_ffi_source_checkout.py` —— `aimail._ffi` 在**源码 checkout** 里能 import（走与 wheel 相同的 `aimail/_core.abi3.so` 路径），ABI 主版本与 `_contract_generated` 一致，staged 产物被 `.gitignore` 忽略且未跟踪。实现取舍：staging 放在**测试脚手架**（`tests/L0/pysdk/core_stage.py` + conftest）而不是 `_ffi` 里的运行时回退——后者会在「wheel 丢了扩展」这种真实故障上同样生效，正好绕过 import 期 ABI 检查；也不跑 maturin（分钟级，与 R4-c 的取舍冲突）。全 pytest 443 例与 L0 仍全绿，说明加这一层没有改变任何既有语义。

```text
=== S7 前置 — 源码 checkout 能加载内核（_ffi 可 import）— evidence (2026-12-02T15:31:43Z) ===
--- 1) 新套件：import 走 wheel 同一条路径、ABI 与生成常量一致、staged 产物未被 git 跟踪
...                                                                      [100%]
3 passed in 0.04s
--- 2) staged 产物（gitignore）
   -rwxr-xr-x 58171704 python/aimail/_core.abi3.so
   .gitignore:48:python/aimail/_core.abi3.so	python/aimail/_core.abi3.so
--- 3) 全 pytest（含新套件）仍然全绿
...........                                                              [100%]
443 passed in 47.02s
--- 4) L0 全套

═══ [L0] PASS — all gates green ═══
--- 5) 载体棘轮现状（L1 仍是下一步的靶子）
[carrier] PASS (ratchet holds) — D1/D2 NOT met: 190 hit(s) left; they must reach 0 by R5's last layer before R7 re-signs
```
