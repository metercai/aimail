# L3b-1 — 内核 HTTP 能力就位，适配层切换暂缓（ABI 1.7）

日期 2026-12-02。

## 已经做完（内核侧，全部有单测）

- `aimail-transport::blocking`：同步门面。单 current-thread runtime（懒建，`OnceLock`）、
  按 `base_url|timeout` 缓存 `HttpClient`（`reqwest::Client` 自带连接池，按请求重建等于每轮轮询重做
  TLS 握手）。失败一律折成 reply（`status: 0` + `error`），不 panic。
- `HttpClient::request_bytes` / `send_raw`：二进制应答（附件下载），不再把 `.docx` 过一遍字符串。
- `HttpClient::open_stream_with_timeout` + `read_chunk`：空闲预算改成**调用方给的**（30s 是探测门槛，
  90s 只是默认值），并把"服务器关闭 / 停滞 / 重置"三种结局分开——循环对三者的决策不同。
- 导出：`http_request`（归一化 reply 的扁平 dict，`status` 优先于体内 `status`）、
  `http_request_bytes`（非 2xx 抛 `OSError`）、`StreamHandle`（`status`/`content_type`/
  `is_event_stream`/`next_chunk` 抛 `TimeoutError`=停滞、`OSError`=重置、`None`=关闭）。

ABI 1.6 → **1.7**，FFI 32 → **34**，`cargo xtask freeze` PASS，clippy 0 warning。

## 为什么适配层没跟着切

试着把 py `_request` / `_probe_stream` / `_stream_round` / `download_attachment` 换成内核调用后：

- `PYTHONPATH=python/aimail pytest tests/L0/pysdk -q` 从 **55 秒 443 全绿** 变成 **挂住**；
- 单个流用例 `test_stream_primary_delivers_and_acks` 跑满 **60 秒** 且 `got == []`，假服务器那一侧
  抛出 "Exception occurred during processing of request"。

根因是**测试替身的语义变了**，不是实现错了：

| 替身 | 依赖的旧行为 | 换到内核后 |
|---|---|---|
| `test_identity_header_contract.py`（3 例） | monkeypatch `urllib.request.urlopen` 抓 header | 补丁失效，请求真发出去 → `KeyError: 'headers'` |
| `tests/L0/pysdk` 的假 SSE 服务器 | 按 urllib 的请求形状写（HTTP/1.0、无 gzip、无 keep-alive 行为假设） | reqwest 的请求形状不同，服务端抛异常、帧发不出来 |

这就是"一次改两层"的代价：传输换了，测试的注入点也必须换，否则要么静默不测，要么真连网络等超时。
**回滚范围只是适配层那一层**（`git checkout python/aimail/aimail_tools.py`），内核侧全部保留——
它们是纯加法、有单测、且是后续必须的东西。

## 下一步（L3b-2）的具体做法

1. **换注入点**：把测试的替身从 `urllib.request.urlopen` 改到 `_ffi.http_request` / `_ffi.StreamHandle`
   （`monkeypatch.setattr(aimail_tools._ffi, "http_request", fake)`）。这是**一个 fixture 的事**，
   不是逐用例改：替身返回归一化 dict，与内核 reply 同形状。
2. **假 SSE 服务器改成 reqwest 友好**（HTTP/1.1 + 明确的 `Content-Length` 或 chunked、无 gzip），
   或者干脆用第 1 条的假 `StreamHandle` 替代真服务器——后者更快、更稳，也更能表达"停滞/关闭/重置"三态。
3. 适配层切换（py 四个函数 + ts `GatewayClient.request`/`probe`/`streamRound`）→ `http-client` 16→0、
   `sse-parse` 11→0。
4. 最后才是循环本体（`pull_list`/`pull_ack`/`start_polling` → `PullSession`），清 legacy 层 3 的 11。

## 当前门禁状态

```
bash tests/L0/run.sh        # PASS — all gates green
pytest tests/L0/pysdk -q    # 443 passed in 54.80s
check-carrier --check       # http-client 16 / sse-parse 11 / fts-index 0 / hmac-sign 0；
                            # legacy 2/6/11/47/11；D1/D2 余 104
```
