# 第 2 步：E1（Direct）进内核

日期：2026-12-03 · route 单测 7 → **11** · transport 单测 89 → **91** · ABI **1.11**

## 1. 补的是哪条规则

设计表里的 **E1 直属回复**：这封信是在回**我们自己发出的一封**，所以它属于"发出那封信的会话"，
而不是"这个线程最近用过的会话"。

| 输入 | 来自哪里 | 谁读 |
|---|---|---|
| 父信 id | payload 的 `in_reply_to`，缺则 `references` **最后一项** | `aimail-preprocess::headers::parent_message_id` |
| 父信是 outbound + 它的 `session_id`/`workspace_path` | 本地记录 `meta/<xx>/<mid>.json` | `aimail-store::meta::read` |

这两件都是**内核已经有的数据**（上一轮刚把入站记录也搬到内核读写的路径上），所以 E1 不再需要
"宿主告诉我它把信放在哪个会话"——那句话是旧文档里的判断，本轮把它改掉并写明原因。

## 2. 优先级（照抄 ts 的 `decideInboundDelivery`）

```
C16 锚点（outrank 一切）> E1 直属 > 线程记录 > 新建
```

* E1 命中且锚点相同 ⇒ `resolution: "direct"`，投递进记录的会话；
* E1 命中但记录里的 `workspace_path` 与当前锚点不同 ⇒ **丢弃这个边**，`resolution: "anchor-moved"`，
  `moved_from` = 那个外来锚点，分配新会话（C16 不关心是哪个边找到的会话）；
* 记录里没有 `workspace_path`（老记录）⇒ 无法判断锚点 ⇒ 按"同锚点"处理（与线程边同一条规矩）。

## 3. 一个刻意的细节：直投**不写线程账本**

E1 命中时路由直接返回，不调用 `resolve_thread`。理由：这封信没有走线程边，把线程的会话改成它是
错的；ts 的 `decideInboundDelivery` 在 `direct` 分支上同样不写线程记录（写的是宿主的 stamp）。
一个"顺手把账本也更新一下"的实现会悄悄改变下一封普通回信的去向。

## 4. 契约面

* `aimail_route::RouteDecision` 增加 `Direct { session_id }`；`RouteInput` 增加
  `current_anchor: String` 与 `direct: Option<DirectEdge>`；`DirectEdge { session_id, anchor }`。
* `route_decide` FFI 导出追加三个**可选**参数（`current_anchor` / `direct_session` / `direct_anchor`），
  旧调用形状不变；返回的 `decision` 多一个 `"direct"` 值。
* ABI **1.10 → 1.11**（枚举加变体 + 输入加字段，都是加法），`xtask/src/freeze.rs` 与
  `docs/aimail-m1-freeze.md` 同步改；冻结 7 面全 hold。

## 5. 用例

| 层 | 用例 | 断言 |
|---|---|---|
| route | `a_reply_to_our_own_mail_goes_to_the_session_that_sent_it` | E1 压过线程边 |
| route | `a_direct_edge_in_another_anchor_is_abandoned_not_used` | 外来锚点 ⇒ `New { abandoned_anchor }` |
| route | `an_unrecorded_anchor_cannot_be_judged_so_the_direct_edge_is_kept` | 无锚点/空锚点 ⇒ 仍直投 |
| route | `a_gone_direct_session_is_recorded_as_gone_rather_than_reused` | `Some(false)` ⇒ `Gone` |
| transport | `a_reply_to_our_own_mail_is_routed_to_the_session_that_sent_it` | 端到端：写一份 outbound 记录 ⇒ `resolution:"direct"`、会话取自记录 |
| transport | `a_direct_reply_whose_record_lives_in_another_anchor_is_abandoned` | 端到端：`resolution:"anchor-moved"`、`moved_from` = 记录的锚点、会话换了 |

## 6. 一处前置重构（同一个提交里的上一个 commit）

meta 文档格式从 `aimail-tools::ids` 搬到 `aimail-store::meta`（`rel_path`、`thread_rel_path`、
`message_id_header`、`thread_id_of`、`local_meta_payload`、`references_of`，外加新的 `read`），
`aimail-tools::ids` 只保留同名再导出。这样上一轮那条"transport → tools"的临时依赖边被删掉，
路由读记录不需要跨越工具层。
