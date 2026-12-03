# S7 / D1 收口：宿主侧 HTTP 全部归内核

日期：2026-12-03 · 范围：`http-client` 符号 10 → **0** · ABI **1.10**

## 1. 结论

四条符号线里最后一条未清零的 `http-client` 归零。Python 与 TypeScript 两个 SDK 不再有**任何**自己的
HTTP 客户端：请求、超时、错误封套、进程级 `X-Aimail-Client`、非 2xx 的处理，全部由
`aimail-transport::http` 决定，适配层只剩「签名头怎么拼」和「返回的形状叫什么」。

| 计数（`tools/check-carrier.py --check`） | 之前 | 现在 |
|---|---|---|
| `symbols.http-client` | 10 | **0** |
| `symbols.sse-parse` / `hmac-sign` / `fts-index` | 0 | 0 |
| legacy L1 / L2 / L3 | 2 / 6 / 2 | 2 / 6 / 2 |
| legacy L4 / L5 | 47 / 11 | 47 / 11 |
| py-core | 7275 | **7243** |
| ts-core | 7048 | **7046** |

## 2. 卡了两轮的真因：**GIL**（不是 reqwest，不是 HTTP/1.0）

上一轮把 py `_request` 切到 `_ffi.http_request` 时，`test_activate_address_code_persist.py` 报
`status:0 error:"error sending request for url (http://127.0.0.1:…)"`，当时归因为「内核客户端够不到
测试替身」并回退。这次把它测到底：

| 实验 | 结果 |
|---|---|
| 同一台 `127.0.0.1:<port>` 上的 `http.server`，**另一个进程** | `{"status":200,"ok":true}`（0.00s） |
| 同样的 `http.server`，**同一个 Python 进程的线程** | `status:0`，**耗时 3.00s**（= 传进去的 `timeout_ms`） |
| 纯 Rust 进程里用 `reqwest` 打同一个 Python 服务器 | `ok 200` |

3.00 秒 = 预算耗尽，不是连接被拒。原因：`#[pyfunction]` 没有 `py.allow_threads`，整个阻塞调用
**持有 GIL**，同进程的 `http.server` 线程永远进不了 `accept()`，于是请求躺在 backlog 里等超时。
这同时解释了上一轮「适配器切过去以后 py 套件挂死」——不是网络问题，是自锁。

修法（`rust/bindings/aimail-py/src/lib.rs`）：

* `http_request`、`http_request_bytes`、`PullService::advance`、`PullService::feed` 四个做 I/O 的
  导出加 `py: Python<'_>` 并 `py.allow_threads(...)`；
* 释放 GIL 之后第二个问题立刻暴露：`advance` 在 `&mut self` 期间，另一个线程调 `stats()` 会撞
  pyo3 的借用检查（`RuntimeError: Already mutably borrowed`，`test_stop_event_interrupts_the_sleep_immediately`
  实测）。所以 `PullService` 的状态改放 `Arc<Mutex<PullState>>`，方法收 `&self`：并发读**等锁**，
  不是报错——这也正是宿主的真实用法（一个线程驱动，另一个线程看计数）。

Node 侧同理但机制不同：napi 同步函数会占住 JS 线程，同进程的 `createServer` 替身无法应答。所以
新增的两个导出返回 `AsyncTask`（libuv 线程池），`GatewayClient.request` 本来就是 `async`，调用点不变。

## 3. 迁移清单

### Python

| 位置 | 之前 | 现在 |
|---|---|---|
| `aimail_tools._request` | `urllib.request.Request` + `urlopen` + 自己解 JSON/数组/非 2xx | `_ffi.http_request(...)` 一行（内核已归一化：状态优先、数组→`data`、非 JSON→`body`） |
| `aimail_tools.download_attachment` | 同上，`resp.read()` | `_ffi.http_request_bytes(...)` → `(status, bytes)`，非 2xx 记日志返回 `None` |
| `aimail_base.replay_inbound_delivery` | 同上 + `HTTPError` 分支 | 同上；HMAC 仍留在宿主侧（**宿主自己的** webhook 密钥，带 `carrier-allowed:`） |
| 删除 | `import urllib.request` / `urllib.error`、`_CLIENT_ID`（内核已有进程级 client id） | — |

`http_request_bytes` 的返回值从 `bytes` 改成 `(status, bytes)`：内核给**事实**，错误形状是适配层的
事。而且宿主 webhook 的 body 里 `{"status":"no_agent"}` 是应用数据——`http_request` 会把 `status`
当 HTTP 状态吃掉，所以 replay 必须拿原始字节自己判断。

### TypeScript

| 位置 | 之前 | 现在 |
|---|---|---|
| `gateway.ts` 默认 `fetchImpl` | 全局 `fetch` + `AbortSignal.timeout` | `kernelTransport()`：`native.httpRequest` → 回复 JSON → 还原成 `request()` 要重解析的文本 |
| `gateway.downloadAttachment` | 全局 `fetch`（**绕过** `fetchImpl`：注入了 broker 的宿主，只有这一个调用不被代理） | `native.httpRequestBytes` |
| 删除 | `CLIENT_ID`/`CLIENT_ID_HEADER`（内核有自己的）、`randomUUID` 引入 | — |

`GatewayFetchImpl` 这个注入点保留：插件沙箱宿主用 `pi.net.fetch` 代理出网是**宿主布线**，不是契约
传输；只是默认实现换成了内核。

### 内核侧

* `http.rs::send_raw`：调用方自己带了 `content-type` 就不再加 `application/json`——上传是 multipart，
  线上有两个 `content-type` 会让 body 解析不了（此前 `upload_attachment` 会踩到）。
* `abi 1.10`：Node 面新增两个导出，Python 面 `http_request_bytes` 换了返回形状，都是加法。

## 4. 测试

| 套件 | 结果 |
|---|---|
| pytest（`tests/L0/pysdk`） | **383 passed** |
| vitest（`tssdk`） | **479 passed + 15 skipped** |
| `aimail-transport` | 85 + 5 |
| `cargo xtask freeze` | 7 面全 hold（`abi minor=10`） |
| `bash tests/L0/run.sh` | **PASS — all gates green** |

替身跟着传输搬家：`vi.stubGlobal('fetch', …)` 在内核接管之后**永远不会被调用**，测试于是挂在真实
socket 上超时（5 个文件、24 条用例，全是这个症状）。新增 `test/helpers/kernel.ts`，在**加载器边界**
（`native.setKernelForTests`）替换 addon 对象：被测代码仍然照生产路径调 `kernel()`，断言仍然看
method / path / body / headers。Python 侧不用改：GIL 一放开，原有的 `http.server` 与 `ThreadingHTTPServer`
替身就正常应答了（`test_address_code_error_envelope.py` 等原样通过）。

`tests/L0/pysdk/test_identity_header_contract.py::test_identity_is_put_on_the_wire_when_set` 原来打的是
`urllib.request.urlopen`，改成打 `_ffi.http_request`：适配层的题目是「交给内核哪些头」，线上的事由
`rust/crates/aimail-transport/tests/http_client.rs` 证明。

## 5. 没做的事

* 12+3 条 ts `it.skip` 仍未重写（它们编码的是旧传输语义：3 次失败、退避、传输审计行）。
* L4（47）/ L5（11）未动，见交付说明里的汇总表。
