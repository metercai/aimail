# `aimail_address`：两端的共同契约与宿主边界（内核执行层落地）

日期：2026-12-03 · tools 单测 85 → **98** · L0 PASS · 尚无新 FFI 导出（宿主行为未变）

## 1. 先把两份实现摊开：共同点与**已经分叉的三处**

py `aimail_tools.aimail_address`（242 行）与 ts `core/address-code.ts::aimailAddress`（约 200 行，
同一文件里还有 `findBindingByEmail`/`setBindingPaused`/`archiveBinding`/`restoreBinding`/
`clearPointerIfEmailMatch`/`lifecyclePointerWrite`）逐条对齐后：

**共同契约（必须同源）**

| 项 | 两端一致的规则 |
|---|---|
| 动作集 | `bind` / `pause` / `resume` / `unbind` |
| 参数拒绝 | `bad-action`（点名可选项）、`missing-email`（`email is required — the mailbox this acts on`） |
| 定位 | `<home>/systems/*/<clean_addr>/agentmail.json`；扫描时 email **大小写不敏感**，动手前 **精确** 比对（R2） |
| bind ① | 已有 key ⇒ `already_bound`：0 网关调用、code 不消耗、key 不轮换；**pointer 仍写**（自我修复） |
| bind ② | 有归档 ⇒ rename 恢复 + **清 `paused`** + 写 pointer，0 网关调用 |
| bind ③ | 无 code ⇒ `NO_ACTIVATION_CONTEXT`；无 gateway ⇒ `gateway-url-required`；单地址宿主 ⇒ `second-address`/`SINGLE_ADDRESS_HOST`/`failed: wake` |
| 激活落盘 | binding（`binding_source=activate-address-code`、`activated_at`、`expires_at`、`manager_address`、`agent_system_id`、`workspace_path`）+ 系统连接文件（仅缺失时创建）+ pointer |
| pause/resume | 本地翻 `paused`；`already-paused`/`already-active` 幂等；`email-mismatch` 拒绝；note 措辞逐字一致 |
| unbind | 归档 rename（`.unbound`，key 字节保留）+ **仅当 pointer 的 email 匹配**才清除；note 逐字一致 |
| 归档后缀 | `BINDING_ARCHIVED_SUFFIX = ".unbound"` |

**已分叉（这次要消掉的）**

| # | 规则 | py | ts |
|---|---|---|---|
| 1 | 带 code 时是否仍走归档恢复 | **走**（code 不消耗） | **不走**：有 code 一定兑换（契约 §13.4） |
| 2 | 单地址拒绝的字段 | `error_code`/`failed`/`error`/`hint`/`retryable`/`existing_emails` | `error_code`/`failed`/`error`/`existing_email` |
| 3 | `move` 动作 | 无 | 有（拒绝：`re-activation-required`） |

三处都按 ts/契约 §13.4 为准落进内核（code 胜出、`move` 存在、拒绝同时带 `existing_email` 与
`existing_emails`），py 侧的行为会在接上 FFI 时随之对齐——这是**有意**的行为修正，不是回归。

## 2. 已经落地的部分（本轮）

新模块 `aimail-tools/src/lifecycle.rs`（**98 单测，其中 13 个新用例**）：

| 函数 | 作用 |
|---|---|
| `traces(home, email) -> Traces` | 跨 system 定位 active + archive；目录名规则取 `aimail_store::binding::BindingFile::dir_name`，email 比较大小写不敏感，动手前精确 |
| `other_active_addresses(home, email)` | 单地址宿主用：其它 **未暂停** 的地址（暂停的不算） |
| `pointer_write` / `pointer_clear` | `POINTER_FILE` 的写与「仅匹配才删」；`profile_dir` 为空 ⇒ 无副作用（既有降级语义） |
| `set_paused` / `archive` / `restore` | 本地文件操作，返回 shipped reason（`paused`/`already-paused`/`archived`/`already-archived`/`email-mismatch`/`rename-failed`/`not-archived`…） |
| `lifecycle(request, host, activation)` | 五个动作的完整执行；封装复用 `address::already_bound/restored/paused/resumed/unbound/activation_failure`，不重写信封 |
| `activate(...)`（内部） | 激活成功的落盘三件套 + 单地址/无 code/无 gateway 的拒绝顺序 |

**端口**：`Activation::activate(code, email, gateway_url, agent_system_id, workspace_path) -> Value`。
网络仍是 transport 的，crate 里没有 socket。

**宿主侧保留（本轮未动，也是下一轮接线时唯一的适配面）**：profile 目录解析（`~`/相对路径）、
`address_model` 与 binding context provider、**热加/热停回调**（内核用 `Outcome.added` /
`Outcome.removed` 说「何时」，宿主决定「做什么」）、`AIMAIL_GW_URL`。

## 3. 判据

| 项 | 值 |
|---|---|
| `cargo test -p aimail-tools` | **98 passed**（+13：参数拒绝、幂等相关、归档恢复清 paused、code 胜归档、单地址（暂停不算）、激活落盘三件套、403 映射、pause/resume 幂等、无 binding 提及归档、unbind 只清自己的 pointer、move 拒绝、无 profile 无 pointer） |
| `cargo clippy --all-targets` | 0 warning |
| `bash tests/L0/run.sh` | **PASS — all gates green**（pytest 339 / vitest 375 / vectors 273 不变：本轮无行为变化） |

## 4. 下一步（接线，纯机械）

1. FFI `tool_aimail_address(action, email, code, gateway_url, home, profile_dir, address_model, agent_system_id, workspace_path, env_gateway_url, now)` → 两绑定（napi `AsyncTask`）；
2. 绑定里实现 `Activation`：签名 `POST /api/v1/activate-address-code` + `blocking::request`；
3. py/ts 适配层收敛成「resolver → provider → 一次调用 → 按 `added`/`removed` 触发自己的 hot-add/hot-stop」；
4. `test_address_lifecycle.py`（18 例）与 ts `address-*` 用例作验收；py 的两处行为修正（code 胜归档、`move`）同步改断言。
