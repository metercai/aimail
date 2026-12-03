# L3a — SSE 解析下沉（`sse-parse` 17 → 11，ABI 1.6）

日期 2026-12-02。L3 拆两步：先解析（自足、可对着已有向量验证），再 HTTP（要跨 FFI 传流）。

## 判据

帧解析是**公共逻辑**（py `_SseParser`、ts `SseParser`、bridge 三份，注释里自己写着 "byte-parity"），
要求**完全一致**（同一条 SSE 规则集）。内核 `aimail-transport::sse` 本来就是 py 那份的逐字转写，
且带着同一批向量的单测——所以下沉只是把它露出来，没有重新设计。

## 实现

- `SseReader` 两个绑定各一个类（pyo3 `#[pyclass]` / napi `#[napi]`）：`feed(Buffer) -> JSON`，
  事件形如 `[{"kind":"mail","batches":[…]},{"kind":"ping"}]`，外加 `buffered()`。
- 适配层：
  - py `_SseParser`（60 行含 `_parse_frame`）→ `_StreamEvents`（15 行，只做 JSON→tuple 的翻译）。
  - ts `SseParser`（60 行含 `parseFrame`）→ `SseStream`（12 行，同理）。
  - 两边测试里的类名与"byte-parity"措辞同步改掉：门禁按字面量认 `SseParser`，留着名字会让计数器说谎。

## 计数

| 组 | 改前 | 改后 |
|---|---|---|
| `sse-parse` | 17 | **11** |
| legacy 层 3 | 12 | 11 |
| py-core 行数 | 7584 | **7546** |
| ts-core 行数 | 7419 | **7385** |

剩下 11 个 `sse-parse` 命中全是 **`text/event-stream` 字面量 + 探测/开流调用点**（py 5、ts 5、address-code 1），
它们不是解析，而是"谁来发这个请求"——正是 L3b（HTTP 客户端下沉）要带走的东西。

## 验证

```
cargo clippy --all-targets              # 0 warning（顺带补了 napi 的 Default，clippy new_without_default）
cargo xtask gen && cargo xtask freeze   # PASS
python3 -m pytest tests/L0/pysdk -q     # 443 passed（含 62 条 stream 状态机用例）
cd tssdk && npx vitest run              # 516 + 3 skipped（含 56 条 stream/SseStream 用例）
bash tests/L0/run.sh                    # PASS — all gates green
```

## 下一半（L3b）

`aimail-transport::http::HttpClient` 已经在核里（reqwest + rustls，`Reply` 归一化、`open_stream`、
`is_slot_occupied`/`is_auth_fatal` 都齐），缺的是 FFI 面：一个通用 `http_request(...) -> Reply JSON`
和一个流句柄（`open` / `next_chunk(timeout)` / `close`）。做完之后：

- py `_request` / `_probe_stream` / `_stream_round`、ts `GatewayClient.request` / `streamRound` / `probe`
  全部改调内核 → `http-client` 16 → 0、`sse-parse` 11 → 0、legacy 层 3 的 11 → 0（`pull_list`/`pull_ack`
  变成一次 `http_request`）；
- 状态机已经在核里（`PullMachine` + `PullSession`），那时两侧循环只剩"取效应 → 调内核 → 喂结果"。
