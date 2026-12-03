# 两处 `carrier-allowed:` 的判决：一处删掉，一处归内核

日期：2026-12-03 · py-core **7243 → 7097**（−146 行）· `carrier-allowed:` **8 → 1** · pytest 383 → 377（删掉的 6 条测的是被删的行为）

## 1. `aimail_base.replay_inbound_delivery` —— 删了

### 它是什么

把一个**拉取到的**投递重新打包成「原始 push 请求」，用 binding 里的 `webhook_secret` 做
`X-Webhook-Signature = hex(HMAC-SHA256(body, secret))`，POST 回宿主自己进程内的入站端点。
它出现在 `start_agent_pull_entry(..., on_email=None)` 的默认回调里：调用方不传投递回调时，
SDK 自己把邮件"送回"给宿主。

### 为什么不再成立

1. **它服务的是已退役的 push 语义。** 网关 push 早就退役（SSE-poll 接管），宿主侧监听器也一个不剩
   （`src` 里 `createServer`/`listen`/`HTTPServer` 全为 0）。这条路径把"拉到的信"再伪装成"推来的信"，
   只为了让旧宿主处理器以为还在被 push。
2. **它是第二条投递路径。** 内核 `PullService` 已经把 preprocess+route 做完并交回 `Step::Deliver`，
   宿主该做的是"映射到 session 并投递"（一个回调）。默认回调等于给同一封邮件准备了第二种投递方式——
   正是"抱残守缺"里最糟的一种：它不会报错，只会在没人注意到的宿主上走一条更弱的路。
3. **生产上不可达。** 唯一的 py 入口 `aimail_agent.py:157/168` 永远传 `on_email=deliver`；
   `on_email=None` 只是历史默认值。它需要的 `target_for` + `resolve_inbound_replay_target` +
   `ensure_binding_webhook_secret` 三个函数，除这条路径外无人调用。
4. **它的密钥只签"自己回自己"。** 文件里连注释都写明"不请求网关、不改云契约"——也就是说它连
   契约运输都不是，却占着 `http-client`/`hmac-sign` 两个家族的口径。

### 删了什么

| 位置 | 内容 |
|---|---|
| `aimail_base.py` | `replay_inbound_delivery`（46 行）、`resolve_inbound_replay_target`（32 行）、`ensure_binding_webhook_secret`（32 行）、`start_agent_pull_entry` 的 `target_for` 分支与 `on_email=None` 回退、`start_agent_pull_entries` 的 `target_for` 形参、相关注释段（10 行） |
| 行为变化 | `on_email` 现在是**必填**：为 `None` 时直接 `ValueError`（"this SDK has one delivery route"），不再静默回退 |
| 测试 | 删 `test_agent_pull_entry.py` 第 6 节整段（自助 provision 4 条 + "no local inbound endpoint" 1 条 + `resolve_inbound_replay_target` 1 条，共 6 条），以及 `_good_target` 桩；`test_address_lifecycle.py` 两处补上 `on_email` |

保留但**待裁定**：`webhook_secret` 字段本身仍由激活流程生成并同步到网关行
（`aimail_tools.py:585-587`、`635-664`）。它现在没有任何本地消费者，属于旧 push 注册面；
删它要跨仓库确认 CLI/bridge 是否还读这个字段，所以这一轮只删了消费端。

## 2. DeerFlow run API —— 迁到内核客户端，不再豁免

### 它是什么（不是契约运输，但确实是 HTTP）

`deerflow_plugin/runtime.py` 通过 DeerFlow 自己的 HTTP API 把邮件交进宿主会话：

| 调用 | 用途 |
|---|---|
| `GET /api/threads/{id}` | 会话存活探针（C17 的 `session-gone` 必须是可观测事实，不是猜的） |
| `POST /api/threads` | 确保会话存在（宿主侧幂等） |
| `POST /api/threads/{id}/runs` | 投递（带 `Idempotency-Key`） |
| `GET /api/threads/{id}/runs/{run_id}` | 落地读回（"已投递"vs"已接管"） |

默认 `http://127.0.0.1:8001`，可被 `AIMAIL_DEERFLOW_API` 覆盖——**DeerFlow 进程自己的端口**，
不是 aimail 网关。

### 判决：socket 归内核，policy 留宿主

原来那 5 行 `carrier-allowed:` 的理由（"宿主本地"）只对了一半：它确实是其它服务的 API，
但 **D1 说的是内核拥有 HTTP**，不是"内核只拥有网关的 HTTP"。所以改成：

* `_post` / `_get` → 一个 `_call`，走 `_ffi.http_request_bytes`（绝对 URL 作为 path，空 base）；
* 留给宿主的：URL、宿主自己的 auth 头、`Idempotency-Key`、uvicorn 启动窗口重试
  （`_post_when_ready`）、以及**返回值语义**——404 且 detail 提到 thread/run ⇒ `gone`；
  读回 401/403 ⇒ "admission 接受但不verified"。这些是 DeerFlow 的契约，内核不该知道。

为什么用 `http_request_bytes` 而不是 `http_request`：前者原样返回 `(status, bytes)`。
DeerFlow 的 run 记录里 `status`/`run_id` 是它自己的字段，而 `http_request` 会把 body 里的
`status` 当 HTTP 状态吃掉（`http.rs:418` `fields.shift_remove("status")`）。

新增用例 `test_host_api_calls_go_through_the_kernel_client` 固定这条接线：断言 method、绝对 URL、
`Idempotency-Key` 透传、`timeout_ms` 换算，并证明 body 原样保留（`status` 字段没被改写）。

**代价（写清楚）**：内核客户端会给每个请求加 `X-Aimail-Client`，这个头现在会出现在一个非 aimail
服务的请求上。对方忽略它，所以无害；但它是"共享一个客户端"的必然结果，不是笔误。

## 3. 剩下的唯一豁免

`tssdk/.../openclaw/inbound.ts:130`：`POST http://127.0.0.1:<端口>/hooks/agent` —— OpenClaw
宿主自己的 hooks 端口。它和 DeerFlow 那四行是同一类（"投递进会话"用宿主 HTTP 表达），
本可以同样迁到 `native.httpRequestBytes`；本轮没动它，因为在 ts 侧这一处需要先把
`deliverInbound` 的宿主预处理删掉（见 L4 汇总），否则只是换个客户端发同一份重复工作。

## 4. 数字

| 计数 | 之前 | 现在 |
|---|---|---|
| `carrier-allowed:` 行 | 8 | **1** |
| `http-client` / `hmac-sign` | 0 / 0 | 0 / 0 |
| py-core | 7243 | **7097** |
| pytest | 383 | 377（−6，删的都是被删行为） |
| L1 其余 / L2 / L3 / L4 / L5 | 2 / 6 / 2 / 47 / 11 | 不变 |
