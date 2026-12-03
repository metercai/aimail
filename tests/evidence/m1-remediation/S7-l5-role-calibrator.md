# L5 第二刀：`role_calibrator`（一次签名欢迎请求）

日期：2026-12-03 · L5 10 → **9** · ABI **1.15** · FFI 38 · pytest 335 · L0 PASS

## 1. 为什么这个工具「小」却不好搬

`role_calibrator` 在宿主里只有 30 行：读 config、发一个 `POST /api/v1/system/welcome`、把三个 id 包成
信封。它没有本地状态，所以看起来不值得下沉——但它恰好是**最容易悄悄跑偏**的那个：

| 契约细节 | 搬走之前住在哪 | 搬走之后 |
|---|---|---|
| 没 key 就不许发请求（先拒绝再调用） | 适配层 `if not config` | `aimail-tools::calibrator::not_activated()`，导出前一判 |
| `{"to": []}` 这个网关会忽略的 schema 形状 | 适配层字面量 | `calibrator::welcome_body()`（crate 内断言字节） |
| 签名头（Accept/identity/timestamp/signature/anchor 的顺序与参与串） | `aimail_transport::service::signed_headers`（私有） | `signed_headers_for(base_url, api_key, identity, anchor, method, path, body)`，**同一条规则**给绑定用 |
| 2xx→三 id / 非 2xx→网关原话或 `welcome request failed (status N)` | 适配层 | `calibrator::envelope(status, fields)` |

关键决定：**请求组装留在绑定层，语义留在 crate**。绑定是组合根（它同时依赖 transport 与 tools），
所以它调 `transport::blocking::request` 发那一次请求；但**签名规则**没有第二份——`service.rs` 里
本来就有一份私有实现，这里只是把它变成公开的一个入口，而不是在绑定里重抄一遍头。

路径与请求体也放进了 crate（`WELCOME_PATH`、`welcome_body()`），由一个 `#[test]` 钉住字节，
这样「网关会忽略 `to`」这条契约事实不再靠人记得。

## 2. 改动

| 位置 | 改动 |
|---|---|
| `rust/crates/aimail-transport/src/service.rs` | `signed_headers` → 公开的 `signed_headers_for(..)`，服务内部改为调它（仍是一处实现） |
| `rust/crates/aimail-tools/src/calibrator.rs` | `WELCOME_PATH`、`welcome_body()`、`not_activated()`、`envelope()` + 3 个单测 |
| `rust/bindings/aimail-py/src/lib.rs` | `tool_role_calibrator(base_url, api_key, identity, anchor="", timeout_ms=30_000)`，`py.allow_threads` 里发请求（D1 的 GIL 教训） |
| `rust/bindings/aimail-node/src/lib.rs` | 同名导出，`AsyncTask`（libuv 线程），与 py 完全相同的一份 JSON |
| `python/aimail/aimail_tools.py` | `role_calibrator()` 只剩读 config + 一次 `_ffi.tool_role_calibrator(...)` |
| `python/aimail/_ffi.py` | 一行包装 |
| `tests/L0/pysdk/test_role_calibrator.py`、`test_identity_header_contract.py` | 断言从「补丁 `_GatewayClient`」改为「补丁 `_ffi.tool_role_calibrator`」——那才是现在的接缝 |

ABI 由 1.14 抬到 **1.15**（加法导出，minor）；`xtask::freeze` 的 `FFI_EXPORTS` 37 → **38**，
`tool_role_calibrator` 按字母序落在 `tool_email_summary` 与 `tool_set_email_summary` 之间。

## 3. 门禁校准：语句 ≠ 物理行

下沉完成后 `role_calibrator` 仍然被 L5 计入——因为 `body_is_glue` 数的**物理行**：

```python
return json.loads(_ffi.tool_role_calibrator(
    str(config.get("gateway_url") or ""),    # ← 被当成一条语句
    str(config.get("api_key") or ""),        # ← 又来一条
    ...
))
```

一个 4 条语句的委托函数被读成 8 条。这不叫「阈值太严」，而是门禁量错了对象：它声称数**语句**。
修法不是抬阈值，而是把括号内的续行折进它所属的那一条（`statements()`，按 `()[]{}` 深度）。

结果：`role_calibrator` 判为胶水；L5 **10 → 9**，胶水 4 → **5**（新增 `aimail_tools.py:1094`），
其余四条胶水集合不变（`aimail_base.py:669`、`config.ts:64`、`config.ts:197`、`aimail_tools.py:1993`）。
阈值的 fail-closed 方向没有变：正文超过 6 条语句照样计数。

## 4. 判据

| 项 | 值 |
|---|---|
| `python3 tools/check-carrier.py --check` | PASS；symbols 全 0；L1 2 / L2 3 / L3 2 / L4 0 / **L5 9**；`carrier-allowed:` 1；胶水 5 |
| 边界 | py-core 6494 → **6451**（已 `--update-baseline`）；py-plugins 1297、ts-core 6433、ts-runtime 209、ts-hosts 4418 不变 |
| `cargo xtask freeze` | **7/7 holds**，ABI minor 15 / `FFI_EXPORTS` 38 |
| `cargo xtask gen` | `_contract_generated.py`、`contract-generated.ts`、`tool-spec.json` 无实质变化 |
| pytest `tests/L0/pysdk` | **335 passed** |
| `bash tests/L0/run.sh` | **PASS — all gates green** |
