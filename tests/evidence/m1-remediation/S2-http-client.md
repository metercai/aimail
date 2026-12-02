# S2（R3-a）— transport HTTP 栈：一个客户端、一个错误信封、一个 client id

判据：本地 `127.0.0.1:0` 一次性服务器驱动真客户端（client id 头 / 200 信封 / 401 致命 / 超时 status=0 / SSE 逐块），加信封归一单测；clippy `-D warnings`、`xtask freeze`、`xtask gen --check` 全绿。依赖用 `reqwest` + `rustls`（四平台不需要 OpenSSL 工具链）。

```text
=== S2 (R3-a) transport http.rs — evidence (2026-12-02T14:08:38Z) ===
--- 1) 本地 socket 集成测试（client id 头 / 200 信封 / 401 致命 / 超时 status 0 / SSE 逐块）
running 5 tests
test the_normaliser_is_shared_with_the_vectors ... ok
test an_event_stream_is_recognised_and_read_chunk_by_chunk ... ok
test a_json_answer_is_normalised_and_the_client_id_is_sent ... ok
test a_rejected_key_is_auth_fatal_not_a_transport_error ... ok
test a_slow_gateway_is_a_timeout_with_status_zero ... ok
test result: ok. 5 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.05s
--- 2) 信封归一单测 + 全 crate
running 53 tests
test result: ok. 53 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.01s
running 5 tests
test result: ok. 5 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.05s
running 0 tests
test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s
--- 3) 依赖选择（rustls 而非 native-tls：四平台不需要 OpenSSL 工具链）
47:reqwest = { version = "0.12", default-features = false, features = ["rustls-tls", "json", "stream"] }
--- 4) clippy -D warnings + 冻结面 + 生成物
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 0.22s
[freeze] PASS — 7 frozen surface(s) hold; only additive changes go to abi minor
[gen] 3 generated file(s) match aimail-contract
```
