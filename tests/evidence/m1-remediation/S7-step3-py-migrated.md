# 第 3 步（py 收尾）：py 宿主的链与路由删除

日期：2026-12-03 · py-core 6961 → **6489** · L4 41 → **35** · pytest 371 → **335** · ABI **1.12**

## 1. 删掉的 py 代码

| 位置 | 行数 | 为什么 |
|---|---|---|
| `aimail_base.process_inbound_mail` | 32 | 包一层链 + ping/pong；内核已经接管（且 keepalive 由内核回复） |
| `aimail_base.preprocess_mail_payload` | **306** | 13 步链，内核里已完整 |
| `aimail_base.handle_ping_pong` / `send_pong` / `_log_ping_event` | 23 + 31 + 59 | 控制信处理与回包，见 `S7-pong-in-kernel.md` |
| `com/thread.py::resolve_session` | 32 | `new` / `followup` / `anchor-moved` 的决策，内核 `aimail-route` + `aimail-store::thread_ledger` 已有 |
| `deerflow_plugin/runtime.py` 的链调用 + 内联路由 | ~20 | 改用 `mail["body"]` / `mail["session_id"]` / `mail["resolution"]` |
| `hermes_plugin/runtime.py` 同上 | ~20 | 同上（`chat_id` 优先用内核的 session_id） |
| `aimail_agent._default_inbound` | 6 | 直接把内核 payload 交给 `on_agent` |

`render_inbound(enriched)` 保持不变：它的输入从「刚跑完链的结果」换成「内核给的 payload」，语义相同 ——
渲染器不该关心字段从哪来。

## 2. 落地时补了一个字段：`moved_from`

py 的 `anchor` 证据行要写出被放弃的锚点，而内核的 `advance` JSON 只给了 `resolution`。所以：

* 两个绑定都输出 `moved_from`（`DeliveryRoute.moved_from` 已在信封里）；
* ts 的 `parseStep` 多一个 `movedFrom`，py 的投递字典多一个 `moved_from`；
* 两个插件把它写进 `_events.log_event(..., moved_from=…)`。

这是加法 ⇒ **ABI 1.11 → 1.12**，`xtask/src/freeze.rs` 与冻结文档同步改，7 面仍 hold。

## 3. 测试的处置（只删「测被删行为」的，不留空壳）

| 测试 | 处置 |
|---|---|
| `test_role_prompts.py`（11 条） | 删除：测的是链里的 role-prompt 选择，内核有对应单测与向量 |
| `test_prompt_rules.py`（7 条） | 删除：同上 |
| `test_thread_anchor.py` | 只保留 `anchor_of`（两个 py 宿主仍用它）；`resolve_session` 的四种情形由内核用例覆盖 |
| `test_hermes_plugin` / `test_deerflow_plugin` 的 “consumed by pipeline” | 删除：控制信不再到达宿主 |
| `test_hermes_multiplex.test_a_route_change_is_an_anchor_move` | 改写：`_deliver(..., resolution="anchor-moved", moved_from=…)` —— 宿主负责**记录**这次放弃，不再自己发现 |
| `test_agent_level_runtime` 的默认链用例 | 改写为「内核 payload 原样交给 on_agent」 |
| `test_gateway_config_degrade` 的预处理用例 | 删除：配置降级与预处理不再同处 |

## 4. 计数

| | 之前 | 现在 |
|---|---|---|
| py-core | 6961 | **6489**（−472） |
| L4 legacy | 41 | **35** |
| pytest | 371 | **335**（删掉的都是被删行为的用例） |
| vitest | 383 + 14 | 不变 |
| 向量 / freeze | 273 / 7 面 | 不变 / hold（ABI **1.12**） |
| L0 | PASS | **PASS** |

## 5. L4 剩下的 35 是什么

* **措辞 9**：`com/system_pull.py` 8 + `hermes_plugin/__init__.py` 1 —— 内核有模板、缺导出；
* **py 值 13**：`deerflow_plugin/runtime.py` 8、`hermes_plugin/runtime.py` 4、`aimail_tools.py` 1 —— 全是
  `session-gone`/`anchor-moved` 这类**证据词**（日志文本、`resolution` 比较），不是实现；
* **ts 值 10**：`dsh/inbound.ts` 3、`openclaw/inbound.ts` 3、`pi/index.ts` 2、`poll-entry.ts` 1、
  `mail-hub.ts` 1 —— 同上；
* 其余（L1 2 / L2 6 / L3 2 / L5 11）不变。

下一步：导出 reconcile/ledger 行渲染，删掉宿主那 9 处模板 —— 之后 L4 只剩「证据词」，可以按作用域
把它们从门禁的 D2 口径里正名为**值**（或保留计数、不再当作待办）。
