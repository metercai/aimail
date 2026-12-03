# `aimail_address` 接线：两端各剩一段桥，主体在内核

日期：2026-12-03 · L5 **1**（唯一残留，见 §4）· ABI **1.18** · FFI **41** · pytest 339 · vitest 375+14 · L0 PASS

## 1. 这一轮做了什么

| 位置 | 改动 |
|---|---|
| `aimail-tools::lifecycle` | 上一轮已落地的执行层，本轮修三处按真实网关行为对齐：**成功判定 = 有 `raw_key`**（激活端点回 200 + body，不是 `success:true`）；`profile_dir` 的 `~` 展开**且相对路径绝对化**（否则 pointer 落到进程 cwd）；成功封套同时给 `email_address`（`activate_address_code_persist` 的历史字段）与 `email` |
| `aimail-py` | `tool_aimail_address(...)` + `ActivateCode`（`POST /api/v1/activate-address-code`，body `{code,email_address,anchor_id?}`，头 `X-Agent-System-Id`，`anchor_id = aimail_ident::anchor_id(email, workspace)`；无 key 无 identity，与 shipped 一致） |
| `aimail-node` | 同名导出，`AsyncTask` + 同一份 `ActivateCode` |
| py 适配层 | 242 行 → **约 45 行**：取 host context（`address_model`/`agent_system_id`/`workspace_path`）、resolver 决定 pointer 归属、一次调用、按 `added` 触发热加 + `set_agent_context`。删掉 `_lifecycle_pointer_write`、`_activate_failure_envelope` 的调用路径、以及 `bad-action`/`missing-email` 两句本地拒绝（内核已答） |
| ts 适配层 | `aimailAddress` → `kernel().toolAimailAddress(...)`；`getAddressModel`/`getAgentSystemId`/`lifecycleProfileDir` 仍在本侧；`added`/`removed` 分别触发 `fireBindingCreated`/`fireBindingRemoved`。`GatewayClient`、`otherActiveAddress`、`lifecyclePointerWrite` 的导入与实现删除 |

## 2. 两侧必须一致、现在只剩一处的规则

- 成功判定：`raw_key` 存在（不是状态码，也不是 `success` 字段）；
- 参数拒绝措辞：`action must be one of bind|pause|resume|unbind|move`、`email is required — the mailbox this acts on`；
- 单地址拒绝：`reason=second-address`、`error_code=SINGLE_ADDRESS_HOST`、`failed=wake`，并同时给 `existing_email` 与 `existing_emails`（py 与 ts 原本各给一个）；
- 带 code 的 bind：**兑 code**，不恢复归档（契约 §13.4；py 原来反着做）；
- `move`：拒绝，理由写清「网关持有 anchor，重新绑定需要新的激活码」；
- 归档后缀、pointer 归属（谁的对话谁的 pointer）、`paused` 不跨重绑、`email-mismatch` 的精确比对。

## 3. 宿主侧（刻意保留）

`profile_dir` 解析（`~`/相对路径 → 宿主决定）、`address_model` 与 binding context、`set_agent_context`、**热加/热停回调**（内核用 `added`/`removed` 说「何时」）、`AIMAIL_GW_URL`。

## 4. 为什么 L5 仍是 1

`python/aimail/aimail_tools.py::aimail_address` 仍被判为「实现」而非胶水：它的函数体除一次内核调用外，还在 `added` 分支里做两件宿主动作（`_fire_binding_created` + `set_agent_context`），语句数超过胶水阈值（≤6）。这是**真实的宿主适配**（不是第二份契约），所以按门禁的 fail-closed 方向如实计数，不再靠改写代码去迎合阈值。若要把这 1 降到 0，需要把两个 hook 收成一个 `on_binding_added(doc)` 单调用 —— 记录为待办，不与本轮混做。

## 5. 判据

| 项 | 值 |
|---|---|
| `cargo test -p aimail-tools` | **98 passed** |
| `cargo xtask freeze` | 7/7 holds，FFI **41**、ABI **1.18** |
| pytest `tests/L0/pysdk` | **339 passed**（含 `test_address_lifecycle.py` 18 例与 `test_activate_address_code_persist.py` 14 例，全部走真内核 + 回环网关） |
| vitest | **375 passed / 14 skipped**（`aimail-address-anchor.test.ts` 改为本进程真网关，断言 `anchor_id` 真的进了请求体与 binding） |
| carrier | L5 **1**、胶水 **12**、总命中 8 |
| 边界 | py-core 5893→**5722**、ts-core 6271→**5991** |
| `bash tests/L0/run.sh` | **PASS — all gates green** |
