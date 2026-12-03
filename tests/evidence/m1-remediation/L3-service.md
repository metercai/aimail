# L3-service — SSE-poll 闭环成一体（内核侧完成，SDK 未动）

日期 2026-12-02。按"先定边界、完整实现、再整体迁移"重做 L3：不再把解析/HTTP/循环切开。

## 边界（唯一出口三个）

`aimail-transport::service::PullService` 拥有：签名、HTTP、SSE 解析、探测/开流/读帧/长轮询、
409 抢占、三次掉落降级、健康轮换重置 streak、10 分钟重探 cadence、ack 分组、ledger 行。

宿主只承担三件，对应 `advance()` 的三种返回：

| 返回 | 宿主职责 |
|---|---|
| `Deliver(RawDelivery{id,email,headers,body})` | 交给 agent，把 verdict 回灌 `feed()`；`Skipped`/`Failed` 都**不 ack** |
| `Idle(ms)` | 睡 ms（可被打断），再调 `advance()`——退避/间隔/重探节奏全在内核 |
| `Stop{reason,fatal}` | 收工；`fatal`（401/403）表示这组要重新激活码绑定 |

为什么不是内核线程回调宿主：5 个宿主里 2 个是单线程循环，跨 FFI 回调要 GIL/队列。
所以用**可恢复驱动**：交一封信 → 收回判决 → 继续。

## 关键改动

- `RawDelivery` 打通 `Link`/`Sink`（此前只有 id，能 ack 不能投递）——`3420db43`。
- `HttpLink`：实现 `Link`，签名（`X-Api-Identity`/`X-Api-Timestamp`/`X-Api-Signature`/`X-Aimail-Anchor`）、
  探测（只读 open，不读 body）、开流、读帧（SSE → `Frame::Mail{deliveries}`）、长轮询
  （`{limit, timeout_ms: 50000}`）、ack；`deliveries_from_batches` 把网关的
  `[{body, deliveries:[{id,email,headers}]}]` 拍平成 deliveries（`body` 是字符串时尝试解析，失败保留原文）。
- `PullService::new(config, link)` + `PullService::http(config)`；`advance()/feed()/stop()/stats()/drain_ledger()`。

## 场景测试（每条对应 py 循环踩过的一个坑）

7 条全绿：poll 轮投递后 ack、skip 不 ack、failed 不 ack 且下轮重投、空轮返回 interval、
401 致命停、探测被拒降级到 poll、stream 帧投递后 ack。

## 验证

```
cargo test -p aimail-transport     # 78 + 5 passed
cargo clippy --all-targets         # 0 warning
bash tests/L0/run.sh               # PASS — all gates green（SDK 未改，py 443 / ts 516 不变）
```

## 迁移前最后两件（下一步）

1. **FFI 类**：`PullService`（pyo3/napi）+ `scripted(script_json)` 构造器，作为整套测试替身的那**一个**接缝。
2. **整体替换**：删 py `start_polling`/`_stream_round`/`_probe_stream`/`_deliver_batches`/`pull_list`/`pull_ack`
   与 ts `startPolling`/`streamRound`/`probe`/`pullList`/`pullAck`/`SseStream`，改成
   `advance() → on_email → feed()`；测试替身同时换成 `scripted`。
   预期：`http-client` 16→0、`sse-parse` 11→0、legacy 层 3 11→0。
