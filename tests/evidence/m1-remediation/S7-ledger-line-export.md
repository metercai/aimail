# 审计行归内核：`ledger_line` 导出，宿主只剩「这行写哪儿」

日期：2026-12-03 · L4 35 → **14** · ABI **1.13** · FFI 35 个导出

## 1. 之前是什么状态

`aimail-contract::ledger` 早就把 8 条审计行的模板连同**私有字段**（只能从常量取，不能手写）一起冻结了，
冻结面 5 也把它们钉住。但**没有任何导出**：两边 SDK 各自把同一句话抄了一遍——

```python
RECONCILE_LINE = "[aimail-pull] SSE reconcile: %d gateway stream(s) from %d binding(s)"
GROUP_LINE     = "[aimail-pull] aggregate agent:%s gw=%s members=[%s] (rep %s, %d/%d active)"
...
```

ts 侧更散：`pi/index.ts`、`openclaw/inbound.ts`、`dsh/mail-hub.ts` 三处各写一遍同一个模板。模板改了，
它们不会一起改——这正是「措辞漂移没人发现」的形状。

## 2. 现在的形状

* FFI 增加 **`ledger_line(name, fields_json)`**（py + napi 各一个），`name` 是稳定标识
  （`pull.reconcile` / `pull.group` / `pull.skip` / `pull.ack` / `pull.auth_fatal` /
  `pull.no_binding` / `pull.all_paused` / `pull.no_key` / 新增 `pull.disabled`）；
* 未知名字是 `ValueError`，不是空串——拼错会响；
* 契约里补了 `PULL_DISABLED`（「pull 被关掉」这条之前根本没有模板，宿主只好自己写），`ALL` 从 8 条变 9 条，冻结面 5 仍是同一份清单；
* 宿主改成 `_ffi.ledger_line(...)` / `kernel().ledgerLine(...)`：**它决定这行写去哪儿，不决定它说什么**；
* 5 个 py 常量、4 处 ts 模板全部删除。

## 3. 剩下的 14 处 L4 命中：全是**值**，不是实现

| 类别 | 处数 | 例子 |
|---|---|---|
| 证据词（日志文本 / dispatch 的 reason） | 6 | `"[aimail-deerflow] session-gone: …"`、`logDispatch(out, 'session-gone', …)` |
| 契约字段名 / 比较值 | 8 | `delivery.resolution === 'anchor-moved'`、`"moved_from": step.get("moved_from")` |

这些词**必须**出现在宿主里：它们是给运维看的标记，`resolution` 的比较要与内核的取值同名。它们不是第二套
实现——没有任何一处据此做决策（决策在 `aimail-route`）。

一个建议（等你点头）：把门禁的 L4 从「任何 `session-gone`/`anchor-moved` 字样都算待办」改成
「**除证据词与契约取值外**必须为 0」，即给这两类加与 `carrier-allowed:` 同等的显式分类（仍然计数、
仍然可见），否则 L4 永远无法归零，而它现在的 14 处已经不再对应任何可删的代码。

## 4. 计数

| | 之前 | 现在 |
|---|---|---|
| L4 legacy | 35 | **14** |
| FFI 导出 | 34 | **35** |
| ABI | 1.12 | **1.13**（加法导出） |
| py-core | 6489 | **6476** |
| pytest / vitest / 向量 / freeze | 335 / 383+14 / 273 | 不变 / 不变 / 不变 / 7 面 hold |
| L0 | PASS | **PASS** |

## 5. 下一步

* L5（11）：工具的语义下沉（每个工具一个导出，宿主只留胶水）；
* 若同意上面的分类口径，L4 就以「证据词 + 契约取值」收口；
* 之后是 14 条 skip 的 ts 用例与 D3（四平台产物）。
