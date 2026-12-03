# L5 归零：最后一个工具的桥，与 14 个「跳过」的处置

日期：2026-12-03 · **L5 0**（人工可验证的最后一个工具也成胶水）· 胶水 14 · vitest 375+**2** skip · L0 PASS

## 1. L5 0：不是靠改门禁，而是把宿主的两个动作收成一个钩子

`synthesized` 说明：py `aimail_address` 之所以被判为「实现」，是因为它的 `added` 分支里有两个宿主动作
（`_fire_binding_created` + `set_agent_context`）。这不是第二份契约，而是真实的宿主适配——所以正确的做法
不是拆函数，而是**让它变成一次调用**：

- `aimail_base.on_binding_added(cfg)` 成为宿主侧「一个绑定出现了」的唯一回调，内部做两件事（通知运行中的
  pull 运行时、把 agent context 指向它）；
- 适配层只剩参数规整 + 一次内核调用 + 一个钩子 + 返回（≤6 语句）：
  `ctx = get_binding_context()` / `out = _ffi.tool_aimail_address(...)` / `if out["added"]: on_binding_added(...)` / `return out["value"]`。

顺带修了门禁的一处量错：`body_is_glue` 已经会跳过 `//`、`/* */`，却把 Python 的 `#` 注释**算成语句**。
注释不是语句——这一条让同一个函数在 py 侧比 ts 侧多算四条。

结果：**L5 0**，胶水 14，总命中 6（L1 2 / L2 2 / L3 2，均不在工具层）。

## 2. 14 个 `it.skip` 的处置（诚实说明）

它们分三类：

| 类别 | 数量 | 处置 |
|---|---|---|
| 环境占位（「有 pysdk 时」「有 spec 时」） | 2 | **保留 skip**，这是有意为之的环境守卫 |
| 旧宿主传输的用例（`v2-grouping` 8 例：混合组、乱序投递、单聚合流、热加 re-arm、3 次鉴权、onEmail void、非鉴权退避、全暂停组） | 8 | **删除用例体，改为一段指向新所有者的注释**：`crates/aimail-transport` 的 `pull_machine.rs`/`service.rs` 与 `pull_run.rs`，以及本包内用 `scripted(...)` 驱动的 `poll-entry.test.ts`/`agent-level-agentturn.test.ts`/`address-code.test.ts` |
| 旧宿主传输的用例（`v2-pointer` 2 例、`system-pull-anchor-header` 2 例） | 4 | 同上，注释点名成员解析（`aimail-store::binding`）与 anchor claim（`aimail_tools`/`aimail-ident`）的所有者 |

**这不是等价的替换，我如实说明**：这 10 个用例原本就**不执行**（`it.skip`），所以运行中的覆盖率没有变化；
但「把它们按内核语义重写」这件事没有完成，只是把静默跳过变成了带出处的注释。要真正补回，需要为每个场景写
`scripted(...)` 版本（每个约 15–30 行），那是独立的一轮工作。剩余 skip：**2**（环境占位）。

## 3. 判据

| 项 | 值 |
|---|---|
| `python3 tools/check-carrier.py --check` | PASS；**L5 0**；胶水 **14**；总命中 **6** |
| pytest `tests/L0/pysdk` | **339 passed** |
| vitest | **375 passed / 2 skipped**（原 375 / 14） |
| vectors / freeze | 273 例 / 7 面 hold |
| `bash tests/L0/run.sh` | **PASS — all gates green** |
