# S7 架构复验：入站链路的内核/宿主边界（固化）

日期 2026-12-02。目的：把"从 SSE-pull 进站到 `Deliver` 之前的每一步都在核内，宿主只做 session 映射"
这条结构从**代码**上复验一遍，并指出哪些宿主差异是"绑定激活时预置的数据"、哪些确实是宿主代码。

## 复验一：入站路径逐段

| 阶段 | 代码位置 | 拥有的东西 | 绝不做什么 |
|---|---|---|---|
| 拉取 | `aimail_transport::service::HttpLink::poll` / `next_frame` | 长轮询与 SSE、`timeout_ms` 持有、签名、帧解析（`sse::SseReader`） | 不碰文件、不知道地址 |
| 解析载荷 | `service::deliveries_from_batches` | 网关信封 `[{body, deliveries[]}]` → `RawDelivery{id,email,headers,body}` | 不做业务判断 |
| 控制信拦截 | `service::preprocess` 开头（`PING_PREFIX`/`PONG_PREFIX`） | keepalive 识别；命中即 ack、记账、**不回调** | 不为 ping 启 agent |
| 预处理（CPU 半） | `service::chain` | id 归一化、persona/sys_name、`recipients` 折装、thread root + summary、`ctx`、role prompt | 不访问网络 |
| 预处理（I/O 半） | `service::preprocess` 的 `thread::scope` | 附件并行下载（≤4 线程），与 CPU 半**同时**进行；join 后才继续 | 不串行等 N 个附件 |
| 附件落地 | `aimail_store::attachments::save` + `markdown_twin_text` | `0700`/`0600`/原子写、文本附件内联 | 不因单个附件失败而丢信 |
| 路由 | `service::LocalRouter::route`（`engine::arm::delivery_binding` 规则 + `Store::resolve_thread`） | 绑定归属、paused、gateway 归属、new/followup/anchor-moved、session id | 不让宿主重算 |
| 交付 | `Step::Deliver { Box<(Envelope, DeliveryRoute)> }` | 送达点：已加工的信 + 已解析的会话 | — |
| 回执 | `feed(&HostVerdict)` + `record_session` | ack 只给"落地的"；ledger 由内核写 | 不替宿主判断会话是否存在 |
| 节奏 | `PullMachine` + `advance() -> Idle(ms)` | 退避、间隔、重探 cadence、409、三次降落降级 | 不阻塞宿主线程 |

结论：**宿主在整条链上只出现在最后一步**（把 `Envelope` 放进 `route.session_id` 并给判决），
与设计描述一致。复验未见内核里残留的"宿主专属分支"。

## 复验二：宿主差异 = 激活时预置的数据

`ServiceConfig` 的字段就是全部差异面（`identity`、`anchor`、`system_id`、`system_name`、`mode`、
`interval_ms`、`limit`、超时、`home`），加上运行时由宿主声明的 `HostContext`
（`personas_supported`/`skills`/`toolset`/`soul`/`model`）。

- 地址、锚点、系统名 → **绑定文档**（激活码换来的），不是代码分支；
- persona 是否支持、skills/toolset/SOUL → **宿主启动时声明**的运行时事实；
- 会话如何映射（dsh 的 session key、openclaw 的 `agent:{id}:hook:aimail`、pi/deerflow 的等价物）
  → **确实属于宿主代码**，且只发生在 `Deliver` 之后的适配层（`openclaw/inbound.ts` 等）。

这三类分开后，"泛化"是成立的：换宿主只需换配置与一个 session 映射函数，不需要动链路。

## 复验三：并行

`preprocess` 用 `std::thread::scope`：N 个附件在 ≤4 个工作线程上并发拉取，**同时**本线程跑
`chain()`（解析/persona/thread/ctx/prompt），两者都完成后才 join、保存、内联，最后才 `Deliver`。
用例 `attachment_downloads_run_on_worker_threads` 断言两次 fetch 落在**不同线程**上（串行实现会失败）。

## 复验中发现的缺口（登记，不假装已解决）

1. **`HostContext` 目前由调用方填**，尚无"绑定激活时把宿主事实写进绑定文档"的路径。
   若要让同一台机器上的多宿主共享一份配置，应把 `personas_supported`/skills/toolset 落到绑定旁的
   一份 host 文档里（不是本次范围内）。
2. **`.docx/.xlsx/.html` 的转换器**仍是宿主工具调用（产物可回灌 `markdown_twin_text`），故意不内核化。
3. **`pong` 的发出**尚未接线：拦截已识别并 ack，但"回一封 pong"需要 `aimail-tools::send`（已在核内），
   属下一步。
