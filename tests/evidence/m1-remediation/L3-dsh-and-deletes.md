# L3 收尾 — dsh hub 迁到服务，宿主侧传输完全删除

日期 2026-12-02。原则：**宿主侧不再需要的，就删掉**，不保留"以后可能用"的壳。

## dsh mail-hub

`startStream`（SSE 循环 + `handleBatch`）与 `drain`（`pullList` + `handleBatch`）都改成驱动内核服务：

- `startStream` → 每 arm 一个 `PullService`，`advance → handleDelivery → feed`；`stop()` 直接调服务的 `stop()`；
- `drain` → 有界的 `advance` 循环，遇到 `Idle` 即返回（节奏由内核决定）；
- `handleBatch` 折叠成 `handleDelivery(email, body, headers)`：找绑定 → paused/未知 → skip（不 ack）→ `deliverInbound` → accepted/failed；
- **anchor claim 仍由 dsh 提供**：`anchorHeader(members)` 塞进服务配置，内核把它作为 `X-Aimail-Anchor` 发出（L2 缺陷那条不能回退）。

## 删掉的宿主侧传输

| 删除 | 原因 |
|---|---|
| `gateway.ts`: `SseStream`、`streamRound`、`streamProbe`、`StreamReadTimeout`、`withReadTimeout`、`gatewayErrorCode` | SSE 解析、探测、读帧全在内核 |
| `address-code.ts`: `pullList`、`pullAck`、`deliverBatches`、`PULL_HOLD_MAX_MS` 导入 | 长轮询与 ack 在内核 |
| pyo3/napi: `PullSession`、`SseReader`、`StreamHandle` 三个类（含 `effects_json`/`pull_event` 辅助） | 三个职责都并入了 `PullService` |
| `_ffi.py` / `native.ts` 的对应导出 | 同上 |
| 测试：`pullList/pullAck`、`streamProbe`、`PullSession` 驱动、`SseStream` 解析、状态机、传输审计 | 主题已不存在或已在内核 |

## 计数

| 指标 | 前 | 后 |
|---|---|---|
| `sse-parse` | 6 | **0** |
| `http-client` | 12 | **10**（py 工具层 8 处、ts `gateway.request` 2 处） |
| legacy 层 3 | 5 | **2** |
| ts-core 行数 | 7223 | **7048** |
| ts-hosts 行数 | 4501 | **4488** |
| vitest | 484+15 | **479 + 15 skipped** |
| ABI | 1.8 | **1.9**（三个类的移除发生在 freeze 之前） |

`bash tests/L0/run.sh` → `PASS — all gates green`。

## 剩下的（L3 之外）

- 15 条 skip 用例（12 条旧传输语义 + 3 条既有）；
- `http-client` 剩余 10 处：py 的 `aimail_tools`/`aimail_base` 工具层请求（send/contacts/whoami 等）与 ts `gateway.request`；它们要变成内核的 `http_request` 才能归零，属下一步工具层收口；
- L4（47）/L5（11）尚未开始。
