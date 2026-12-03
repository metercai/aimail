# L5 第三刀：`manage_contacts`（白名单：先验证，再按内核给的请求发）

日期：2026-12-03 · L5 9 → **7** · ABI **1.16** · FFI 39 · pytest 341 · L0 PASS

## 1. 这个工具的真实内容是「图什么请求」和「这个状态算什么」

宿主里它有约 90 行：check / add / remove / update 四条分支，每条自建 `_GatewayClient`、自拼 URL、
自判状态码。搬完之后只有两类东西值得留在契约里：

| 契约细节 | 搬走之前 | 搬走之后 |
|---|---|---|
| 未配置先拒绝、每个 action 缺哪个参数就点哪个名 | 适配层四个 `if` | `contacts::manage_contacts(...) -> Result<ContactIntent, Value>`（已有） |
| `add` 不是写白名单，而是给 manager 发**审批邮件**，正文最后两行是网关解析的命令 | 适配层 f-string | `contacts::approval_request_body`（已有，字节被测试钉住） |
| `check` 的路径与三个查询参数名 | 适配层 f-string | `contacts::check_path` |
| delete / update 用 `domain_addr` + `value` 复合键 | 适配层 f-string ×2 | `contacts::entry_path`（含「网关把它当 domain」的既有告警） |
| 204 = 成功、404 = 不在表里（**另一句话**）、其余 = 失败并引用网关原话 | 适配层三处 | `contacts::removed` / `updated` / `approval_sent` / `checked` |
| `add` 成功后的 note 要带上 manager 地址 | 适配层 f-string | `contacts::approval_sent(status, body, manager)` |

**新增的一层抽象**：`contacts::Call` + `call_for(intent, email)` + `finish(intent, status, body, manager)`。
理由写进代码：这个工具要发什么请求（方法、路径、查询参数名、命令体）和「状态码是什么意思」是同一个契约事实，
放进 crate 后两个绑定各自只剩三步（拿 intent → 发 `call_for` 给的请求 → `finish`），不可能出现
py 发 `GET /whitelists/check?...` 而 ts 发 `POST` 这种分叉。`Call` 由 `call_tests` 里的两个用例逐条钉住。

## 2. 删掉的东西

| 位置 | 删除 |
|---|---|
| `python/aimail/aimail_tools.py` | `manage_contacts` 主体 78 行（4 条分支、两个 `_GatewayClient` 实例）→ 15 行胶水 |
| `_GatewayClient` | `check_whitelist_value`、`update_whitelist_by_value`、`delete_whitelist_by_value`（各带上自己的 URL 与状态判断） |
| 适配层副作用 | 不再构造 identity/超时，不再 `result.pop("status")` |

保留：`list_whitelists_by_domain`、`delete_whitelist_entry_by_id`、`get_contact`、`get_contacts_by_name`
——它们服务 `contact_profile` 等尚未下沉的工具，且是不同形状的请求。

## 3. 门禁第三处量错：多行签名不是函数体

`manage_contacts` 下沉后仍被 L5 计入。原因还是同一类：`body_is_glue` 从 `def` 那行开始**收集**，但
`def manage_contacts(` 这一行本身被当作「签名」跳到下一行，它打开的括号深度没人记——于是签名里的
4 行参数（`action: str,` 等）各自被当成一条语句，2 条语句的委托读成 7 条。

修法：括号深度决定「签名还是函数体」。`def` 行打开的深度为正时，续行属于签名，不计语句；TypeScript 的
`…: string {` 末尾那个 `{` 是**函数体**的开括号而不是签名的一部分，所以要从深度里减掉——这一条不加就会
反过来把 `config.ts:64` 这类单行委托漏掉（改动过程中确实漏掉过一次，被 L2 由 3 涨到 5 的回归抓到）。

结果：`manage_contacts` 判为胶水，L5 **9 → 7**；胶水 5 → **7**；L1/L2/L3/L4 不变。

## 4. 判据

| 项 | 值 |
|---|---|
| `cargo test -p aimail-tools` | **62 passed**（+2：`call_for` 四条分支的请求、`finish` 读回 intent） |
| `cargo xtask freeze` | **7/7 holds**，ABI minor 16、`FFI_EXPORTS` 39 |
| pytest `tests/L0/pysdk` | **341 passed**（+6：`test_manage_contacts_tool.py`） |
| `python3 tools/check-carrier.py --check` | PASS；L5 **7**；胶水 7；`carrier-allowed:` 1 |
| 边界 | py-core 6451 → **6348**（已 `--update-baseline`） |
| `bash tests/L0/run.sh` | **PASS — all gates green** |
