# pull 走 V2 聚合面 + 账行归内核

日期：2026-12-03 · transport 92 → **94 单测** · L0 PASS · pi 快速档 **PASS 14 / RED 0 / GAP 0**

## 1. 缺陷（真代码，不是环境）

L2 里五个宿主全部「邮件没进入入站链」。网关侧的证据把范围缩到一处：

| 观察 | 含义 |
|---|---|
| 网关 DB `pending_deliveries` 30 条未领取 | 邮件已入队，宿主从未取走 |
| 手工用宿主 key 调 `POST /api/v1/aimail-client/pending` + `X-Aimail-Client-Id` + `X-Aimail-Ancor` → **200 / 3 批 3 封** | 邮件在、网关好的 |
| 调旧的 `/api/v1/admin/pending` → **410 `pull_scope_retired`** | 旧端点已被网关退役 |
| 内核 `service.rs` 常量：`/api/v1/admin/pending`、`/api/v1/pull/stream` | **内核 pull 仍在用退役端点** |

根因两条：

1. **内核 pull 只认识退役端点**：`PENDING_PATH`/`ACK_PATH`/`STREAM_PATH` 写死，V2 聚合面（`/api/v1/aimail-client/pending` 三兄弟）在客户端侧从未实现；适配层也没把 `AgentSystemId` 交给内核（py 传 `system_id: ""`）。
2. **入站/ack 账行没人写**：`event: inbound` 原由宿主侧 `processInboundMail` 写，S7 删掉那条链后一起消失。

## 2. 修复

| 位置 | 改动 |
|---|---|
| `aimail-transport::service` | 新增 `AGENT_SYSTEM_{PENDING,ACK,STREAM}_PATH`；`ServiceConfig.agent_system_id`（JSON 解析已接）+ `pending_path()/ack_path()/stream_path()` 选择器；`signed_headers` 统一带 `X-Aimail-Client-Id`；所有 leg 用选择器而不是常量 |
| 同上（账行） | `append_ledger`：按 store 的目录规则定位地址目录，`Store::append_ledger` 写 `event: inbound`（交付时）与 `event: ack`（`feed` 接受时）——**账本是 SDK 的记录、L2 的判据，措辞归内核** |
| py / ts 适配层 | 只加两个字段：`agent_system_id`、`home`（内核定位账本用）；账行渲染代码全部删除 |

**净变化**：py-core 5728 → **5726**、ts-core 5991（持平）——适配层没有变大，逻辑进了内核。

## 3. 判据

| 项 | 值 |
|---|---|
| `cargo test -p aimail-transport` | **94 passed**（含 2 条新用例：V2 绑定走聚合面且两头都在；V1 绑定仍走 admin 面且不带该头） |
| pytest | 339 |
| carrier / boundary | L1–L5 全 0；py-core 5726 < 5728、ts-core 5991 = baseline |
| L2 pi 快速档 | **PASS 14 / RED 0 / GAP 0**；S3 两半 `inbound stored` + `queued then acked` 都绿 |
| 网关日志 | `Inserted pending delivery` → `aggregate SSE stream opened` → `Agent-system pending acknowledged` |
