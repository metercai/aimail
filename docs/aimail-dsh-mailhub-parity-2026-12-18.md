# DSH MailHub 与其它 TS 宿主 pull 行为差异核验

- 日期：2026-12-18
- 范围：`tssdk/packages/agent-aimail/src/hosts/dsh/mail-hub.ts` 与 `pi`、`openclaw` 的 pull 入口
- 关联：[H-07 方案 A 评审稿](./aimail-h-07-desktop-fix-proposal.md)、[H/M 修复方案与变更评审](./aimail-hm-remediation-review-2026-12-18.md)

## 结论

DSH 的 `MailHub` **不是第三套传输实现**。它和 Pi/OpenClaw 一样最终调用 `startAgentPull`，并由共享
supervisor 持有内核 `PullService`/`PullRegistry`；没有自己的 `GatewayClient`、`advance()`/`feed()`
循环或 HTTP/SSE 解析。

它“看起来特立独行”有两层原因：

1. **宿主模型差异，属于必要差异**：DSH 是常驻的宿主服务，一个 profile 下可有多个 agent/session
   和多个地址；它没有 Pi 那种单指针语义，需要自己维护 `(AgentSystemId, gateway)` 组的 reconcile、
   status、暂停/解绑，并把 delivery 路由到对应 workspace/session。Pi 是单地址/pointer 宿主，
   OpenClaw 走宿主网关与 per-agent dispatch。这些差异在 `hosts/dsh` 内，不影响传输层。
2. **两个真实的共享语义绕过，属于意外漂移**：`MailHub` 原来直接调用已解析组形式
   `startAgentPull({ gatewayUrl, agentSystemId, members, ... })`，因此没有经过
   `startAgentPullEntries → startAgentSystemGroups` 的公共准入与设置路径：
   - 没有检查 binding provenance，也没有检查本进程的 gateway-refusal；
   - 没有调用 `resolveAgentPullSettings`，所以 `AIMAIL_PULL=0`、`AIMAIL_PULL_INTERVAL_MS`、
     `AIMAIL_PULL_LIMIT` 在 DSH 上不生效（`AIMAIL_PULL_MODE` 只是碰巧由
     `serviceConfigForClient` 读 env）。

第二条是本轮修复的内容。

## 已修复：DSH 也走公共 pool 入口

`MailHub.reconcile` 现在对每个已分组地址集合调用：

```text
startAgentPull({ pool: members, signal, log, onAuthFailure, onEmail })
```

于是 DSH 与 Pi/OpenClaw 使用同一个：

- agent-system-id / V2 / 非 paused / provenance 准入；
- 本进程 gateway-refusal 过滤；
- `resolveAgentPullSettings`（`AIMAIL_PULL` 开关 / interval / limit / mode）；
- `startSystemPull` + 共享 `PullRegistry` 生命周期与 ack 判定。

同时给共享 `StartAgentPullEntriesOptions` 增加了两个**加法式可选字段**：

- `signal?: AbortSignal`：宿主关闭时转发给已经解析的组；
- `onAuthFailure?: (status, streak) => void`：保留 DSH 的可见 auth-failure 行和 `lastError` 状态。

未改变现有 `PullService`、`PullRegistry`、`HttpLink`、`Python PullService` 的 API 或行为；
Pi/OpenClaw 不传这两个新字段时行为不变。

DSH 保留的 host 专属部分：

- 扫描所有 system 但只用本 profile 的 `getAgentSystemId()` 做归属过滤；
- 多 gateway 分组、状态定时器、pause/resume、reconcile 幂等（不结束已存在组）；
- delivery → DSH session/workspace 的映射；
- 每地址的 stream 诊断事件。

这些是宿主能力，不是传输分叉。

## 测试证据

- `pnpm --filter agent-aimail exec vitest run test/dsh test/core/poll-entry.test.ts`：**54 passed**
  （11 个测试文件）。
- 新增 poll-entry ⑧ 用例：显式 `pool` 入口会拒绝没有 provenance 的 binding，并在
  `AIMAIL_PULL=0` 时不武装组；这是 DSH 现在使用的同一路径。
- DSH host-isolation 测试改为断言传入的是 `pool`，而不是旧的自拼 group 参数。

## 仍存在的非传输差异

- DSH 的 `pull.reconcile` 诊断行在启动组之前写出，并按目标组数/全部 active binding 计数；
  Pi/OpenClaw 在武装后按返回的 handle 数计数。两者都不改变投递/ack；如果后续要求日志逐字一致，
  可单独调整 DSH 的状态计数与顺序。
- DSH 没有 pointer 分支（这是多地址/profile 设计的一部分）；不要为了形式一致把 DSH 改成单指针。
- DSH 的 per-address `stream` 事件与其他宿主的日志次序可能不同；事件内容仍来自同一 binding/group
  数据。

## 方案 A 影响

方案 A 只新增 PI-Desktop broker 的独立 Link/NAPI 入口，不改变 DSH 当前使用的
`startSystemPull`/`PullRegistry` 组路径。DSH 仍使用自己的常驻 `MailHub` + 共享组入口；不会因
PI-Desktop 接入 broker 而切换传输、改变 poll/SSE 选择或增加 JS 回调依赖。
