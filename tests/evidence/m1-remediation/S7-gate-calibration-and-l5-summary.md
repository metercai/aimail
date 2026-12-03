# 门禁按实现校准 + L5 第一刀（`email_summary`）

日期：2026-12-03 · L4 **0** · L5 11 → **10** · ABI **1.14** · FFI 37

## 1. 门禁校准（owner 指示：按实际代码调整）

整合之后，门禁里有两处**量错了对象**，不改它们就会逼着代码去迎合一个过期的口径：

### L4：区分「实现」与「契约词汇」

原规则把 `session-gone`/`anchor-moved`/`moved_from` 也算作"遗留实现"。但 S7 之后这些词在宿主里
**必须存在**：它们是运维 grep 的标记、是 `resolution` 的比较值、是要写进 dispatch 记录的证据。
把它们算作待办，L4 就永远无法归零——除非把这一层存在的意义本身删掉。

新规则：只计**第二份实现**（`def resolve_session(`、`def evidence_line(`、`export function
directReplySession(`、`decideInboundDelivery(`）和**第二份措辞**（`SSE reconcile: ` 等）。理由写进
`LEGACY_RULES` 的注释里。

结果：**L4 14 → 0**。

### L5：区分「工具实现」与「胶水」

工具语义下沉后，适配层保留的是工具的**名字**（那是模型调用的 API）加一段"渲染参数 → 调一个内核入口"
的函数。把它算作遗留实现，同样会让 L5 无法归零。

新规则（`body_is_glue`，fail-closed）：一个工具定义，去掉文档串与注释后**语句数 ≤ 6** 且正文里出现
`_ffi.` / `kernel()`，判为胶水——单独计数并打印（`N tool definition(s) are glue`），不计入层计数。
正文只要干了实事就照旧计数，哪怕它也调了一次内核。

同时把报数措辞分开：`carrier-allowed:` 的豁免与"胶水"不再混在同一个"exempted"里。

校准的副作用是诚实的：L2 从 6 降到 3——`save_agent_config` 等函数现在确实是委托。

## 2. L5 第一刀：`email_summary` / `set_email_summary`

内核 `aimail-tools::summary` 补齐了两步（此前只有纯函数 `read_envelope` / `validate_write`）：

| 新增 | 作用 |
|---|---|
| `thread_id_of(address_dir, message_id)` | meta 里记的 `thread_id`，没有就是消息本身（`<…>` 尖括号保留，与 `_resolve_thread_id` 一致） |
| `read(address_dir, message_id)` | 解析线程 + 读线程文档 → `{thread_id, summary, found}` |
| `write(address_dir, message_id, summary, at)` | 校验 + 写/删线程文档 → 既有信封（`MESSAGE_ID_REQUIRED` 等） |

FFI：`tool_email_summary` / `tool_set_email_summary`（py + napi），ABI **1.14**、FFI 37 个导出。
py 的两个函数现在各 2–3 行：渲染参数、调内核、解析 JSON。校验、线程解析、写盘都不在适配层了。

三条新内核用例：写读往返（线程文档即 `threads/<xx>/<id>.json`）、空摘要删除文档且仍 `success`、
本机没见过的 id 解析成自己（`found: true`）与空 id（`found: false`）。

## 3. 计数

| | 之前 | 现在 |
|---|---|---|
| L4 legacy | 14 | **0** |
| L5 legacy | 11 | **10**（`send_mail`×2、`aimail_address`、`role_calibrator`、`manage_contacts`、`search_mail`；ts 4） |
| L2 legacy | 6 | **3**（校准的副作用：那三个现在确实是委托） |
| FFI / ABI | 35 / 1.13 | **37 / 1.14** |
| `aimail-tools` 单测 | 52 | **55** |
| pytest / vitest / 向量 / freeze | 335 / 383+14 / 273 | 不变 / 不变 / 不变 / 7 面 hold |
| L0 | PASS | **PASS** |

## 4. 下一步（L5 剩下 10 处）

按体量从小到大：`role_calibrator`（33 行，`calibrator.rs` 已有信封）→ `search_mail`（18 行，已基本委托，
只差把 options 拼装挪进内核）→ `aimail_address`（242 行）→ `manage_contacts`（639 行）→
`send_mail`（235 行 + `_GatewayClient.send_mail`）→ ts 侧四个对应函数。
