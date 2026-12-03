# L3-py — Python 侧整体迁移到内核服务

日期 2026-12-02。SDK 的入站循环换成 `PullService`，**一次整体迁移**（不切片）。

## 删掉的（py）

| 删除 | 之前职责 |
|---|---|
| `_StreamEvents` | SSE 帧解析（内核 `HttpLink` + `sse::SseReader` 负责） |
| `_probe_stream` / `_stream_round` | 探测、开流、读帧、409、"stay"/"drop"/"error" 判定 |
| `_deliver_batches` | 投递 + ack + skip + 去重 + audit 事件 |
| `pull_list` / `pull_ack` | 长轮询与 ack 的 HTTP |
| `start_polling` 的 300 行状态机 | 退避、间隔、重探 cadence、三次降级 |
| `socket` / `urllib.request` 导入、`PULL_*` 复用导入 | 传输 |

## 现在的 `start_polling`（约 70 行）

```python
service = _ffi.PullService(config)          # 或测试注入 scripted
while not stop:
    step = json.loads(service.advance())    # deliver / idle / stop
    if idle: _poll_sleep(ms); continue
    verdict = 调 on_email(delivery) ...     # None/void → accepted；skip → skipped；抛 → failed
    service.feed(json.dumps(verdict))
return stats                                # 来自 service.stats()
```

`on_email` 收到的 `body` 现在是**已预处理**的 payload（信封：`message_id` 已归一化、`my_aimail_addr`/`persona`/`sys_name`/`recipients` 已装好、thread summary 已注入），附件已落盘并给了 `attachments`/`attachments_md`。

`max_rounds` 语义改变并在 docstring 里写清：**步数**上界（一轮 N 封信 = N+1 步），仅供测试。

## 测试

| 文件 | 处理 |
|---|---|
| `test_pull_stream_state_machine.py`（62 条，假 SSE 服务器 + parser） | **删除**：行为属内核，已有 13 条内核场景测试 |
| `test_pull_stream_chunked_read.py` | 删除（同上） |
| `test_start_polling.py`（monkeypatch `pull_list`/`pull_ack`） | 删除：同覆盖已被内核场景 + 新文件覆盖 |
| **新增** `test_pull_service.py`（6 条） | 宿主契约：投递到 `on_email`、accepted→ack、skip 不 ack、抛异常不 ack 且不中断、idle 不结束循环、stop_event/max_rounds |
| `test_agent_pull_entry.py`（62 条） | `ScriptedTransport` 改成**内核服务**（`PullService.scripted`），`ack_calls` 断言换成 `stats()["acked"]`；补上"已 ack 的 id 不会再下发"的脚本语义 |
| `test_v2_...`、`test_audit_log_events.py` | 三处白盒 `_deliver_batches` 改成跑真实循环（`max_rounds` 放宽到步数） |

结果：**382 passed in 29.8s**（迁移前 443 条 55 秒——少了的是搬到内核的那些循环用例，且不再有假服务器）。

## 门禁

| 指标 | 迁移前 | 迁移后 |
|---|---|---|
| `http-client` | 16 | **12** |
| `sse-parse` | 11 | **6**（py 已 0，剩全在 ts） |
| legacy 层 3 | 11 | **6**（py 1，ts 5） |
| py-core 行数 | 7861 | **7589** |

D1/D2 余量随之下降；ts 侧迁移完成后这三项归零。

## 一处刻意的行为差异

内核的 `Idle` 来自状态机，`interval_ms: 0` 会被钳到默认 30 s（生产正确）。测试因此用 `interval_ms: 1` 并配合 `max_rounds`——已在测试文件里注释，避免下次有人用 0 又踩到 30 秒睡眠。
