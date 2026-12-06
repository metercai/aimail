# 第 3 步（上）：dsh 只做「映射会话 + 投递」，以及一处被这份工作暴露的契约裂缝

日期：2026-12-03 · ts-core 7042 → **7001** · vitest 476+15 · L4 47 → **45**

## 1. dsh：删掉宿主侧的预处理与路由

| 之前 | 现在 |
|---|---|
| `mail-hub` 只把 `step.payload` 传下去，`session_id`/`resolution`/`thread_root` 丢掉 | 整个 step 传给 `handleDelivery` → `deliverInbound` |
| `deliverInbound` 先跑 `processInboundMail`（13 步，**再下载一次附件**） | 直接用内核预处理好的 payload；`_role_prompt` 也由内核写进 payload |
| 再跑 `decideInboundDelivery` 重新选会话（E1/E2/E3 + C16） | 读 `delivery.resolution`/`delivery.sessionId`；`new`/被放弃的锚点用内核给的会话 id（宿主只在**没有** id 时才自己分配） |
| 会话存活由 `sessionExists` 探针 + 决策层判断 | 仍是宿主的事，但形式上变成「投递本身就是探针」：resume 失败 ⇒ 新会话 + 记录 redirect |

用例按新契约重写：`inbound-session-gone.test.ts` 现在测的是**宿主那一半**（放进哪个会话、看不见的会话怎样降级、拒绝创建时 `ok:false` 不上报成功），路由本身由 Rust 侧用例与 `S7-route-e1.md` 钉住。三条断言 dsh 源码必须含 `decideInboundDelivery` 的用例改成断言它**不含**。

## 2. 暴露出来的契约裂缝：两个绑定打印的 key 拼写不同

写 `parseStep` 时发现：**pyo3 的 `advance()` 输出 snake_case，napi 的输出 camelCase**（`session_id` vs `sessionId`）。而 ts 侧三处内联类型都按 camelCase 声明，且从 JSON 上强转——所以每一处读到的都是 `undefined`：delivery id 到手是 `0`，会话 id 从来没有经 `feed` 回到内核。

修法是让**一个事件只有一种拼写**，以 Python 侧为准（它是被 pin 住的那个面）：

* napi 的 `advance()` 改输出 snake_case（`delivery_id`/`session_id`/`thread_root`/`message_id`/`recipients_text`/`role_prompt`/`attachments_md`），`feed` 读 `session_id`；
* ts 的 `parseStep()` 统一解析（放在 `src/native.ts`，紧挨它解析的那个 addon 表面——这也是为什么 ts-core 反而降了 41 行）；
* 新增用例 `the step JSON one event, one spelling`：断言脚本化 step 有 `delivery_id` 且**没有** `deliveryId`，防止再裂开；
* `tests/L0/node/core-smoke.mjs` 同步改读 `delivery_id`。

`verdict` 方向同样统一：`address-code` 现在发 `session_id`（与 py 一致）。

## 3. pi / openclaw：还没迁完，且是明确留案

两者仍调用 `processInboundMail`，并把内核 payload 当 `body` 传进去（行为与迁移前一致）。没在这一轮机械改写，原因是它们的会话模型不是「一个 session id」：

* **openclaw** 的投递键是宿主的 `session_key`（`threadSessionKey` 派生 + hooks 策略白名单），内核账本记的是 session id，两者不是改名关系；
* **pi** 是 `admission-only`（契约附 E：交给 `pi.sendUserMessage`，没有「投递进某个会话」这回事），内核的 `sessionId` 对 pi 没有落点。

两处都在代码里写明，并由 `inbound-pipeline-parity.test.ts` 的新断言固定：`dsh` 不得出现 `decideInboundDelivery`/`processInboundMail`，`openclaw` 仍会（它迁完那天这条会自动失败）。

## 4. 计数

| | 之前 | 现在 |
|---|---|---|
| ts-core | 7042 | **7001** |
| ts-hosts | 4488 | **4482** |
| L4 legacy（路由/措辞） | 47 | **45** |
| vitest | 479 + 15 | **476 + 15**（dsh 的 3 条源码断言合并/改为反向断言；新增 1 条 key 拼写用例） |
| pytest / L0 | 371 / PASS | 371 / **PASS** |
| 向量 / ABI | 273 / 1.11 | 不变 |

## 5. 下一步（第 3 步下半）

1. **openclaw**：把 `session_key` 与内核 `session_id` 的关系定下来（最省的做法：内核账本额外记 `session_key`，或 openclaw 用 `session_id` 作为 key 的来源），删 `decideInboundDelivery` + `processInboundMail`；
2. **pi**：确认它只需要「payload 到手就 `sendUserMessage`」，删 `deliverPiInbound` 里的链；
3. 之后才可删 `preprocess.ts`(857)、`runtime/routing.ts`、`runtime/session-router.ts`、py `preprocess_inbound`、`com/thread.py::resolve_session` —— 现在它们还有两个调用者，删了会把 pi/openclaw 打空。
