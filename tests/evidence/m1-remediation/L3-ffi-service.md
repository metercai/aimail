# L3-ffi — 入站服务的 FFI 面收紧到 5 个调用（ABI 1.8）

日期 2026-12-02。

## 面

| 调用 | 作用 |
|---|---|
| `PullService(config_json)` | 真实网关；配置一个文档（base_url/api_key/identity/anchor/system/host/mode/interval/limit/超时/month） |
| `PullService.scripted(config_json, script_json)` | 同一循环 + 脚本化链路（**唯一**测试接缝） |
| `advance() -> JSON` | `{step: deliver|idle|stop, ...}`：`deliver` 带 `payload`/`ctx`/`rolePrompt`/`attachments(Md)`/`sessionId`/`resolution`/`threadRoot` |
| `feed(verdict_json)` | `{status, reason?, detail?, sessionId?}`；有 `sessionId` 时内核写 thread ledger |
| `stop()` / `stats()` | 停止 / 计数 |

没有第六个方法：传输、预处理、附件、路由、节奏、记账全在里面，宿主只剩"把信封放进会话"。

## 收紧掉的旧面（迁移时删）

| 现有导出 | 为什么不再需要 |
|---|---|
| `PullSession`（step/stop/state，微步） | 被 `advance` 的三态取代；微步是"一块块迁移"的产物 |
| `SseReader` | SSE 由内核 `HttpLink` 自己读；SDK 不再解析帧 |
| `StreamHandle` | 同上；也没有 SDK 需要自己开流 |
| `http_request` / `http_request_bytes` | **保留**：工具层（send/contacts/附件按需下载）仍需要通用请求 |

## 收紧掉的其它东西

- **ledger 不再走 FFI**：`Effect::Ledger` 直接写进地址目录的 ledger 文件（`Store::append_ledger`），
  宿主既拿不到也不会丢；内存副本只留给没有 home 的调用方/测试。
- **转换器不外露**：`aimail-preprocess::attachments::converted_markdown(name, bytes)` 是内核内部能力，
  当前占位返回 `None`（等价于"未安装转换器"），签名固定，将来填实现不改调用方；SDK 里
  `convertToMarkdown` 那套外部工具调用随迁移删除。
- **service 变成 `Send + Sync`**（`RefCell`→`Mutex`、`Router: Send + Sync`），
  这样两个绑定的 `#[pyclass]`/`#[napi]` 都能直接持有它，也允许宿主把它放到自己的工作线程上。

## 复验

`tests/L0/pysdk/core-smoke.py` 新增一段，跑的是**真实循环**：

```
PullService.scripted(...) → advance() = {"step":"deliver","delivery_id":7,...}
                          → feed({"status":"accepted"}) → advance() = idle/stop
                          → stats() = {delivered:1, acked:1}
```

断言了 `payload.subject == "hi"`（证明交付的是**已预处理**的信封而不是原文），也证明 ack 只发生在
`feed` 之后。

## 验证

```
cargo test -p aimail-transport    # 84 + 5 passed
cargo clippy --all-targets        # 0 warning
cargo xtask gen && cargo xtask freeze
python3 tests/L0/pysdk/core-smoke.py   # ✓ PullService: scripted poll → deliver → feed → ack
bash tests/L0/run.sh              # PASS — all gates green（SDK 仍未改）
```
