# H-07 PI-Desktop 拉取修复方案（已实现）

日期：2026-12-18
范围：`tssdk/packages/aimail-desktop-plugin`、`tssdk/packages/agent-aimail` 的客户端签名与内核 PullService 接入
关联审计项：`docs/aimail-code-audit-2026-12-18.md` H-07

> **2026-12-19 状态：方案 A 已实现。** owner 已选方案 A，硬约束见 §4；实际落地为独立的 poll-only Node `BrokerPullService` + ThreadsafeFunction，插件收信恢复，验证/路由/ack 仍在内核。文中 §2/§3 的旧绕过与当时 fail-closed 描述是历史记录，不是当前产物状态。实现与测试见 §6 和 [H/M 修复评审](./aimail-hm-remediation-review-2026-12-18.md)。

## 1. 本次已修的部分：客户端签名输入

`tssdk/packages/agent-aimail/src/com/gateway.ts` 的 `GatewayClient.signedHeaders()` 以前把
anchor 固定为 `''`、把 extra 固定为 `'{}'`，然后才在 `request()` 里 `Object.assign(reqHeaders, this.extraHeaders)`。
因此 `extraHeaders` 里的 `X-Aimail-Client-Id` / `X-Aimail-Anchor` 从未进入内核的
`signedHeadersJson` 签名输入，调用 `/api/v1/aimail-client/*` 时不会产生
`X-Aimail-Client-Signature` / `X-Aimail-Timestamp` / `X-Aimail-Nonce`。

现在 `signedHeaders()` 会：

1. 不区分大小写地从 `extraHeaders` 读取 `X-Aimail-Client-Id` 和 `X-Aimail-Anchor`；
2. 把 anchor 作为 `signedHeadersJson` 的 anchor 参数；
3. 把整个 `extraHeaders` JSON 作为 extra 参数，内核据此识别客户端身份并生成
   `AIMail-ClientSig-v1`；
4. 合并后的结果仍会与 `extraHeaders` 在请求头里合流。

对应回归测试：

- `tssdk/packages/agent-aimail/test/core/gateway-injected-fetch.test.ts`：断言 kernel
  `signedHeadersJson` 收到 client id 与 anchor（不再被丢弃）；
- `tssdk/packages/agent-aimail/test/core/client-signature.test.ts`：使用真实内核和临时
  `AIMAIL_HOME`，断言 `/api/v1/aimail-client/pending` 请求实际带有客户端签名头，并且带 anchor
  claims，不发地址 DID 签名。

注意：内核 `signed_headers_json` 在知道本机绑定目录时会重新解析该 AgentSystemId 的
anchor claims；客户端显式传入的 `X-Aimail-Anchor` 仍会作为参数参与签名/回退。没有本地绑定时
内核不会凭空生成客户端签名，这属于安全失败而不是隐藏回退。

## 2. 修复前的 PI-Desktop 绕过（现已移除）

文件：`tssdk/packages/aimail-desktop-plugin/src/main.ts`

修复前实现（2026-12-18 之前，已从 `src/main.ts` 删除）：

- 自行构造 `GatewayClient`（`pullClient()`），设置
  `pendingPath: '/api/v1/aimail-client/pending'`、`ackPath: '/api/v1/aimail-client/pending/ack'`；
- 在插件内循环 `GET /pending`，解析 `res.batches`，对每个 `delivery.id` 调用
  `inbox.deliver({ body: payload })`；
- 只按 `outcome.ok` 决定是否 ack，然后 `POST /ack { ids: acked }`；
- 完全忽略 `delivery.email`、封装好的邮件的目标地址、绑定暂停/解绑状态；
- 没有走到内核的 `PullService` / `LocalRouter`，因此没有：
  - 封套解开（`open_sealed`）与 DID 验签（`HttpDidVerifier::verify()`）；
  - `did_verdict` 及入站预处理链（meta、附件、搜索索引、thread ledger）；
  - 暂停、解绑、未知地址、gateway 不匹配等 delivery 级的 skip/不 ack 判定；
  - 内核的 ack 语义（内核只有在主机确认接受后才 ack，skip 的邮件留在 pending）。

修复前的功能后果：

- 客户端签名修好后，认证可以通过，但整个入站信任检查仍被跳过。攻击者伪造/篡改的投递只需让
  JS 的 `outcome.ok` 为 true 就会被 ack，项目宣称的验签、封套、暂停/解绑规则全部失效。
- 现有测试（`gateway-injected-fetch.test.ts` 的签名 mock、插件 smoke 的假 broker）没有覆盖真实
  网关上“篡改签名不投递（内核按 N33 落审计副本并 ack）”“暂停地址不投递”“anchor 不匹配拒绝”
  等行为，所以 CI 仍然绿。

因此，不能仅靠“把签名头补上”就宣称 H-07 已修复。2026-12-18 的止血版本曾移除该不安全 JS
拉取路径并暂时关闭收信；2026-12-19 已用本方案 A 的内核 broker 路径替换，插件重新启用收信。

## 3. 现有内核 API 能否直接安全接入？

结论：**没有现成的、可直接让 Electron 沙箱插件安全接入的内核 API**。因此在方案落地前，当前
`main.ts` 选择 fail-closed：没有任何拉取/提交实现，而不是在 JS 里重写验证。

核对结果：

- `aimail-node` 暴露的 `PullService` 是 `PullService<AnyLink>`，`AnyLink` 只有
  `Http(Box<HttpLink>)` 与 `Scripted(Box<ScriptedLink>)` 两种（见
  `rust/crates/aimail-transport/src/service.rs` 的 `AnyLink`、`rust/bindings/aimail-node/src/lib.rs`）。
  HTTP leg 由 Rust 侧 `HttpLink` 自己发请求，不能注入 Electron 的 `pi.net.fetch` broker。
- `PullService` 构造时安装了真实的 `HttpDidVerifier`，但它的 `feed/advance` 契约是完整的
  delivery 判定循环，不是“只验一封邮件”的独立 FFI；而且 `PullService` 的轮询会自己打网络，
  在 Electron 插件沙箱里没有可用的 HTTP 通道。
- `PullRegistry` 只是多组生命周期封装，每个组仍构造 `AnyLink::Http`，同样没有 broker 注入点。
- `GatewayClient` 的注入式 `fetchImpl` 只解决了“请求由宿主 broker 发出”，没有把响应交给内核做
  封套/DID/路由验证。
- `PullService.scripted` 是测试 seam，不能在生产里当拉取实现。
- 内核确实暴露了 `signedHeadersJson`、`httpRequest`、`httpRequestBytes` 等无状态 helper，但它们
  只解决签名/传输，不解决入站信任链。仅用这些 helper 拼一个 JS 循环仍然是绕过。

## 4. 可行方案

### 方案 A（推荐）：给内核 PullService 增加宿主传输回调（需要 Rust + FFI 改动）

目标：让 PI-Desktop 仍然用 `pi.net.fetch`（因为沙箱没有全局 `fetch`、也不能持有 SSE body），
但“请求/响应/验签/路由/ack”全部由内核 `PullService` 决定。

设计要点：

1. 在 `aimail-transport` 增加 `Link` 的宿主代理实现，例如 `BrokerLink` / `InjectedLink`：
   - 内核把一次待发送请求（method、URL/path、headers、body）序列化回宿主；
   - 宿主（Electron 主进程/插件）用 `pi.net.fetch` 发请求；
   - 宿主把 `status/headers/body` 返回内核；
   - `probe` / `poll` / `ack` / `send` 都走同一回调（流式 SSE 暂不支持时强制 `mode: 'poll'`，
     与当前插件能力一致）。
2. 在 `aimail-node` 增加 `PullService` 的 broker 构造/工厂（napi 回调或 ThreadsafeFunction，
   注意不能阻塞 Electron 主线程；若 napi 回调不能同步等待网络，需设计双向请求-应答队列或
   改为异步 `advance`）。
3. 插件侧只做宿主能力：通过 broker 回包，并把内核 `advance()` 返回的已验证 delivery 交给
   `createDesktopInbox / createDesktopDelivery`；主机接受后 `feed({ok:true, sessionId})`，
   拒绝/异常则 `feed` 负结果，由内核决定是否 ack / 留在 pending。
4. 暂停/解绑/未知地址/网关不匹配的判定继续由内核 `LocalRouter` 和 binding store 完成，
   JS 不再自行按 `outcome.ok` ack。
5. 测试必须包含真实网关（或至少脚本化 Link + 生产验证器）：
   - 401/403 → 修复签名后认证成功；
   - anchor claims 正确；
   - 被篡改签名/封套 → 不投递；按既有 N33 内核写审计副本后 ack，不会交给宿主；
   - 已暂停/已解绑地址 → 不投递、不 ack；
   - 插件 IPC broker 下 ack 顺序与内核一致。

### 方案 A 硬约束（owner 2026-12-18 决策）

以下三条是实施方案 A 的硬约束，任何一条不满足都不能合并/发布：

1. **旧 API 零行为变化**
   - 不改现有 `PullService`（`advance`/`feed`/`stats`/`stop`）、`PullRegistry`、`HttpLink`、
     `ScriptedLink` 和 Python `PullService` 的既有调用契约与行为。
   - 不改既有 `ServiceConfig` 字段的语义；新字段必须是可选的，旧 JSON 仍能解析。
   - broker 走独立类型/独立 Node 导出（例如 `BrokerPullService`），不能让其他宿主的
     `PullService` 被迫异步化或依赖 JS 回调。
   - 现有 DSH / Pi / OpenClaw / Hermes / DeerFlow 的 pull、SSE/poll、路由、ack 测试必须原样通过。
   - 如果新增 FFI 需要 ABI/freeze 变更，只允许按项目规则做 additive minor，并同步 ABI 测试；
     不得借方案 A 改变旧导出。

2. **broker 固定 poll 模式**
   - PI-Desktop 的 `pi.net.fetch` 是整包响应，broker 只实现 poll 语义：`mode: 'poll'`；不探测、
     不启动、不模拟 SSE/stream，不把整包响应伪装成事件流。
   - 内核仍负责 `probe`/`poll`/`ack`/`send` 的语义，JS broker 只是请求-响应传输。
   - broker 不可用或失败时必须 fail-closed：停止/不投递、不 ack，绝不回退到旧的 JS
     `GatewayClient` 拉取循环。
   - 验签、封套、暂停/解绑路由、ACK 判定仍在内核；JS 只能在宿主接受后提交 verdict。

3. **现有宿主测试全过**
   - 方案 A 实现后必须跑完整 L0、tssdk 测试、Python 侧测试和现有宿主相关测试；
     DSH/Pi/OpenClaw/Hermes/DeerFlow 的 pull 行为不得变化。
   - 必须有 broker 专属测试：仅 poll、401/403 认证终态、篡改封套/签名不投递、暂停/解绑不 ack、
     broker 失败不 ack；以及“非 PI-Desktop 宿主不会选择 broker”的测试。
   - 在测试未全绿前，插件保持当前的 fail-closed 禁用状态。

### 方案 B：宿主侧可信桥接服务（不改变内核传输层，但要新增宿主 IPC 契约）

如果不想先改 Rust 传输，可由 Electron 主进程或一个不受插件沙箱限制的 host 服务运行内核
`PullService`，插件通过 IPC 只负责“把已验证 delivery 投递到 session”。但这仍需要：

- 一个明确的 host↔plugin 协议，区分“领取已验证 delivery / 上报投递结果 / 确认 ack”；
- 内核侧至少暴露“已验证、待 ack 的 delivery 队列”（或让桥接服务持有 `PullService` 的
  `advance/feed` 状态机）；
- 插件不能拿到原始 HTTP `/pending` 响应并自行 ack，否则仍是当前绕过。
- 若桥接服务运行在 Electron 主进程，还需解决 kernel addon 的加载/更新、状态持久化、与插件
  生命周期同步等问题，改造成本不小于方案 A。

### 方案 C（不推荐作为修复）：在 JS 中复制一套验签/解封/路由

理论上可以在插件里调用内核的低层 helper（例如新增单封邮件验证 FFI）再自己实现入站链，但：

- 需要新增“open sealed + DID verify + verdict + preprocess + local store”的 FFI；
- 与内核 `PullService` 的 router/ledger/暂停语义极容易漂移，正是当前审计指出的风险；
- 除非内核提供**完整**的单封处理 API，否则仍是另一套假实现。

若未来确实需要，也应把它定义为“调用内核单封验证 API”，而不是在 JS 重写验证。当前不建议。

## 5. 落地顺序（owner 已选方案 A，已完成代码实施）

1. owner 已选方案 A；代码实施与本地 broker/plugin gate 已完成，收信 hold 已解除。
2. 按方案 A 的硬约束实施：
   - Rust：给 `aimail-transport` 注入宿主 Link，实现 broker 回调的请求/响应桥；
   - napi：扩展 `PullService` 构造或 async 驱动接口；
   - TS：PI-Desktop 插件改用内核 `PullService` 的 `advance/feed`，保留
     `createDesktopInbox / createDesktopDelivery` 作为宿主会话写入层；
   - 删除/停用插件内自行 `GET pending` + `POST ack` 的循环，或仅作为测试用假实现。
3. 增加真实网关/生产验证器测试与 L2 证据，覆盖：
   - 401 → 成功认证；
   - anchor_mismatch 拒绝；
   - 暂停/解绑地址不投递、不 ack；
   - 篡改签名/封套不投递（N33：审计后由内核 ack）；
   - 多次重试幂等（不重复投递同一 mail）。
4. 插件日志现在由 broker 的 `onLog` 输出内核 ledger，可区分“认证失败”“输入封套/签名验证失败”
   “地址暂停/未知”与“宿主投递拒绝”，不再只打印 `pending answered 403`。

上述 Rust/Node 自动化测试与脚本化 broker 测试已通过；真实 PI-Desktop 宿主上的权限/沙箱和真实
网关 L2 仍需发布环境执行。

## 6. 实现结果（2026-12-19）

- **内核**：`aimail-transport::broker` 提供 `HostHttp` seam、`BrokerLink`、`BrokerAttachments`、
  `BrokerProfiles`；独立 Node `BrokerPullService`（ABI 1.28）在 worker 线程运行
  `PullService<BrokerLink>`，强制 poll，并用 TSFN/请求 id 与宿主往返。旧
  `PullService`/`PullRegistry`/`HttpLink`/Python `PullService` 未改。verifier 的 anchor、
  sender-key 查询和 sealed-failure receipt POST 也通过同一个 broker seam，避免在 Electron
  沙箱里残留直连 socket。
- **插件**：`main.ts` 使用内核 broker 路径（wrapper 在 `agent-aimail/desktop`），verified
  delivery 交给 `createDesktopInbox/createDesktopDelivery`；只有宿主接受才回
  `accepted`，拒绝/异常回 `skipped/failed`，内核决定 ack/留存。旧 JS `GET pending`/`POST ack`
  循环已删除。
- **测试**：Rust broker 14 项 + engine 真实 verifier 4 项；Node 真实 addon 9 项；plugin smoke
  与 L2 gate 1～5 通过。N33 保持：被 verifier drop 的篡改/无效签名不交给宿主，内核落审计副本
  后按既有语义 ack；paused/unbound 不交付且不 ack。
- **发布状态**：代码侧 H-07 hold 已解除；L2 gate 第 6 步打包需先提交工作树。发布工作流的
  `version` job 会执行 H-03 的 `check-release`；chain-owner 定版前生产编译常量为空时只警告并
  使用当前测试根，不阻断发布。真实 PI-Desktop 宿主权限/沙箱与真实网关 L2 仍由发布环境验证。

## 7. DSH MailHub 的“特立独行”核验

DSH 的 `MailHub` 不是另一套传输实现：它仍然调用 `startAgentPull`，使用内核
`PullService`/`PullRegistry`。它的差异来自 DSH 的多 agent/session、无单指针、常驻服务和
workspace/session 路由。核验中发现并修复了两个真实的共享语义绕过：DSH 之前绕过 binding
provenance/gateway-refusal 准入与 `resolveAgentPullSettings`（`AIMAIL_PULL` 等）；现改为共享
显式 `pool` 入口。细节、保留的 host 差异与测试见
[DSH MailHub 差异核验](./aimail-dsh-mailhub-parity-2026-12-18.md)。

对方案 A 的含义：PI-Desktop 的 broker Link 是独立新增路径；DSH 继续走自己的常驻 MailHub 和
共享组路径，不会被改成 broker/poll，也不会获得新的 JS 回调依赖。
