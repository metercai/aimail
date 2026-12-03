# L5 第四刀：ts 侧 `manageContacts` / `emailSummary` / `setEmailSummary`

日期：2026-12-03 · L5 7 → **5** · ABI 1.16（无新导出，签名一处收紧）· vitest 380 · pytest 341 · L0 PASS

## 1. 改了什么

| ts 工具 | 之前 | 之后 |
|---|---|---|
| `manageContacts`（60 行，四条分支自建 `GatewayClient`） | 自拼 URL、自判状态、自写审批邮件正文 | `kernel().toolManageContacts(...)` 一次调用；语义在 `aimail-tools::contacts`（与 py 同一份） |
| `emailSummary`（19 行，自己解析 meta → 读 threads 文件 → 自造 `found`） | 三处本地推导 | `kernel().toolEmailSummary(addressDir, mid)`，返回 `{thread_id, summary, found}` |
| `setEmailSummary`（38 行，自己校验 2000 字、自己原子写、自己删文件） | 校验与写盘都在适配层 | `kernel().toolSetEmailSummary(...)` |

结果：ts 侧工具定义 4 → 2（余 `sendMail`、`searchMail`），L5 **7 → 5**，胶水 7 → **9**。

## 2. 两个顺带修掉的真缺陷

### (a) napi 的工具导出会卡住事件循环

`tool_role_calibrator` / `tool_manage_contacts` 在 napi 里本来是同步导出——发 HTTP 时**阻塞 libuv**。
这正是 D1 记录过的坑（py 侧是 `allow_threads`，node 侧必须 `AsyncTask`），只是当时还没被调用到。
两者都改成 `AsyncTask`（`RoleCalibrator` / `ManageContacts` 两个 `Task` 实现，`ts_return_type = Promise<string>`），
`compute()` 里做组合、`resolve()` 里交回字符串。`http_request` 的注释早写了原因：宿主若用**本进程内**的
服务器做替身，同步导出会把事件循环按住直到自家超时。

### (b) 非字符串 summary 被静默变成「删除」

py 适配层写的是 `summary if isinstance(summary, str) else ""`——于是 `summary=123` 走到内核时已经是空串，
`SUMMARY_MUST_BE_STRING` 永远不会触发，而空串的语义是**删除线程**。内核的 `validate_write` 收 `&Value`
正是为了拒绝这种输入，是适配层的强转把校验废掉了。

修法：`tool_set_email_summary` 的第三个参数改为 `summary_json`（JSON 编码值），由内核解析并判定类型。
py 传 `json.dumps(summary)`、ts 传 `JSON.stringify(args.summary)`。方向是 fail-closed：坏类型现在是 refusal，
而不是一次成功的删除。ts 用例 `non-string summary → SUMMARY_MUST_BE_STRING` 因此在改写后仍然通过——它保护
的行为没变，变的是谁在执行。

## 3. 测试怎么改的

`contacts.test.ts` 的 D6 组原本用 `stubKernel` 伪造 `httpRequest`，断言的是**网线**（哪个查询参数、哪个状态码）。
这些事实现在住在 `aimail-tools::contacts`，`contacts.rs` 的 `call_tests` 已逐条钉住四条 intent 的方法/路径/正文；
适配层剩下的只有「把 profile 交出去」和「把内核 JSON 当结果」。所以该组改为：

1. 未配置 → 不抛异常，返回内核的 `aimail not configured for this profile`（**走真内核**，无需网络）；
2. 把 profile / 参数 / `configured` 交给内核（断言实参元组，含 `manager_address` 与 30 s 超时）；
3. `description` 落进审批请求（实参第 8 位）。

`thread.test.ts` 一行未改：它断言的是行为（meta → 线程 id、共享线程、空摘要删文件、2000 字上限、坏类型拒绝），
现在这些都经过真内核执行，路径与分片规则仍由 `threadPath`/`aimail_store` 给出同一答案。

## 4. 判据

| 项 | 值 |
|---|---|
| `pnpm exec vitest run` | **380 passed / 14 skipped**（56 文件） |
| `pnpm exec tsc -b` | 干净 |
| pytest `tests/L0/pysdk` | **341 passed** |
| `python3 tools/check-carrier.py --check` | PASS；L5 **5**（ts 2 / py 3）；胶水 **9**；`carrier-allowed:` 1 |
| 边界 | py-core 6348 → **6347**、ts-core 6433 → **6366**（已 `--update-baseline`） |
| `bash tests/L0/run.sh` | **PASS — all gates green** |
