# 第 3 步（下）：三个宿主都只做「映射 + 投递」，宿主侧两套链删除

日期：2026-12-03 · ts-core 7001 → **6433** · ts-runtime 473 → **209** · ts-hosts 4482 → **4409** · L4 45 → **41**

## 1. 三个宿主现在的分工

| 宿主 | 它确定的事 | 它不再做的事 |
|---|---|---|
| **dsh** | 放进 `delivery.sessionId`（内核没给才自己分配）；resume 失败即视为「会话不在」并记录 redirect | 13 步预处理、路由决定 |
| **openclaw** | 自己的 `session_key` 字符串（内核给的 id 优先，新建时用本机 thread 派生），并把**实际用的 key** 放进 verdict 的 `session_id` 回给内核 | 同上 |
| **pi** | `pi.sendUserMessage(payload)` —— admission-only，没有会话可放 | 同上（且 ping/pong 由内核吞掉，宿主根本看不到） |

**openclaw 的 key 归属**是这一轮定下的关键口径：会话句柄由**拥有会话的宿主**选（它才懂 hooks 前缀
白名单），内核只记住这个字符串；E1（回我们自己发的信）走本地 meta 的 `session_id`，E2（线程复用）走
线程账本 —— 两条都落在同一个字符串上，不需要内核理解 openclaw 的 key 形状。为此
`PullDeliveryResult.accepted` 增加可选的 `session_id`：宿主用了哪个就报哪个，内核记哪个。

## 2. 删掉的宿主侧代码

| 删除 | 行数/内容 |
|---|---|
| `core/preprocess.ts` 的 `processInboundMail` 及其专属 helper（`downloadAttachments`/`parseHeaderAddrs`/`toList`/`buildBoardCtx`/`readRoleFile`/`sendPong`/`convertToMarkdown`/`setPersonaSupport`/`setPersonasProvider`/`headerValue`/`recipientsText`） | 857 → **约 200**，只剩宿主仍合法需要的：路由头、persona 数学、`{{KEY}}` 填充、prompt 规则表、ping/pong 日志 |
| `runtime/routing.ts`（E1/E2/E3 + C16 的宿主实现） | 整份删除 |
| `runtime/session-router.ts`（`threadRoot`/`parentMessageId`/`directReplySession`…） | 整份删除；两处 `threadRoot` 调用改成内核的 `kernel().threadRoot(...)` |
| 上述两模块的用例：`runtime-routing`、`runtime-direct-reply`、`runtime-router` | 删除（语义已由 Rust 侧 `aimail-route` + `S7-route-e1` 覆盖） |
| 宿主链用例：`preprocess.test`、`preprocess-align.test`、`persona-parity.test`、`inbound-index.test` | 删除（测的是被删的那条链；其语义由内核单测/向量承担） |
| `prompt-rules.test` 的 “selection chain” 段 | 删除，保留 loader 的用例（那是宿主自己的配置读取） |

`preprocess_enrich.json` 的 TS 侧 file-level gap 也随之作废：TS 已经没有那条链可回放。

## 3. 防线换成「不再长出第二套」

`inbound-pipeline-parity.test.ts` 现在断言的是反向的东西：

* `dsh/inbound.ts` 与 `openclaw/inbound.ts` **不得**出现 `decideInboundDelivery`/`processInboundMail`，
  也不得自带排序（`anchorMoved`/`sessionExists(`/`previousSessionId`）；
* `runtime/routing.ts` 与 `runtime/session-router.ts` **必须保持不存在**；
* `pi/index.ts` 不含 `processInboundMail`，且仍以 `sendUserMessage` 交付。

一条只写「检查现状」的用例救不了漂移，一条会在漂移时失败的用例才行。

## 4. 计数

| | 之前 | 现在 |
|---|---|---|
| ts-core | 7001 | **6433**（−568） |
| ts-runtime | 473 | **209** |
| ts-hosts | 4482 | **4409** |
| L4 legacy | 45 | **41** |
| 其余 legacy（L1/L2/L3/L5） | 2/6/2/11 | 不变 |
| vitest | 476 + 15 | **383 + 14**（删掉的是被删实现的用例，不是覆盖率下降） |
| pytest / 向量 / freeze / ABI | 371 / 273 / 7 面 / 1.11 | 不变 |
| L0 | PASS | **PASS** |

## 5. L4 剩下的 41 在哪

* **py 路由 22**：`deerflow_plugin/runtime.py` 8、`hermes_plugin/runtime.py` 5、`com/thread.py` 7、`com/events.py` 2 —— py 宿主还在跑自己的 `resolve_session`；
* **ts 10**：`dsh/inbound.ts` 3、`openclaw/inbound.ts` 3、`pi/index.ts` 2、`poll-entry.ts` 1、`dsh/mail-hub.ts` 1 —— 这些是**值**（`session-gone` 的 detail 文本、`delivery.resolution` 的比较）而非宿主实现，门禁按行计数；
* **措辞 9**：`com/system_pull.py` 8 + `hermes_plugin/__init__.py` 1 —— 内核有模板、缺导出。

下一步就是把 py 那 22 处（`preprocess_inbound` + `resolve_session` + 两个插件的内联路由）删掉，
再导出 reconcile/ledger 行渲染收掉措辞 9。
