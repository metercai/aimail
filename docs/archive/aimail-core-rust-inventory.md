# AIMail 共享内核调研：哪些公共代码可以下沉到 Rust

状态：调研稿（2026-11-30）。

> **角色**：本文件是**现状盘点与判定证据**（哪些代码可以下沉、哪些不能、为什么），已被总体规划取代为决策入口。
> 决策与实施看 [`aimail-core-master-plan.md`](aimail-core-master-plan.md)；基础构件详规看
> [`aimail-core-rust-design.md`](aimail-core-rust-design.md)。判据来源：
> [`aimail-host-sse-contract-v2.md`](aimail-host-sse-contract-v2.md)（现行 v2.6 契约）、两个 SDK 的源码、
> [`agent-adapter-playbook.md`](agent-adapter-playbook.md)（适配点 P1–P10）。
以及 [`agent-adapter-playbook.md`](agent-adapter-playbook.md)（适配点 P1–P10）。

> 一句话结论：两个 SDK 合计约 **2.3 万行**运行时代码，其中约 **1.2 万行是同一份契约的两遍实现**
> （常量、身份派生、签名/传输/pull 状态机、本地状态、富化管线、路由、工具语义），**只该写一次**；
> 约 **6 千行是宿主形态差异**（会话 API、锚点取值、身份解析、工具注册、安装位置），**必须留在适配层**；
> 其余约 5 千行是装配/外壳（注册、MCP、provisioning），逐项复核后再定。
> Rust 共享库的边界就画在这条线上：**“契约说了什么 + 怎么算 + 怎么收发”进内核，“宿主怎么落库”留在宿主侧。**

---

## 0. 现状规模（实测）

| 侧 | 路径 | 行数 | 说明 |
|---|---|---|---|
| PY核心 | `pysdk/aimail_base.py` | 3311 | 预处理、配置、绑定生命周期、pull 入口、注入点 |
| PY核心 | `pysdk/aimail_tools.py` | 2877 | `_GatewayClient`（215–1206）+ 15 工具语义 + 本地 meta/search |
| PY核心 | `pysdk/aimail_board.py` | 171 | board 6 工具 |
| PY v2 | `pysdk/com/*.py` | 1120 | agent_system_id / anchor / binding / pull_client / system_pull / thread / outbound / events |
| PY 适配 | `pysdk/hermes_plugin/*` + `deerflow_plugin/*` | 1531 | 两个宿主适配（含各自内联的投递/路由） |
| PY 其他 | `aimail_agent.py` / `aimail_mcp_server.py` / `tool_spec.py` / `gateway_api.py` / `aimail_contract.py` / `__init__.py` / 两个 bootstrap | 1380 | agent-level 组装、MCP 外壳、spec 投影、契约常量 |
| TS 核心 | `tssdk/.../src/core/*.ts` | 7776 | 含 `generated/tool-spec.ts` 394 行 |
| TS 运行时抽象 | `tssdk/.../src/runtime/*.ts` + `mail/index.ts` | 618 | routing / session-router / stream plan / workspace binding |
| TS 适配 | `dsh/` + `openclaw/` + `pi/` + `desktop/` + `hosts/` | 4738 | 四个宿主面 + 注册表/探测 |
宿主面共 6 个（TS 4：dsh、openclaw、pi、PI-Desktop；PY 2：hermes、deer-flow）。若把 PI-Desktop 视作 pi 引擎的
另一种承载形态（契约附 E 明确二者判定不同：裸 pi 落 S、PI-Desktop 落 M），则是 5 个 agent 系统 + 1 个桌面承载入口，
因此下面按“宿主面”计数，端口实现可复用、入口保持分离（见设计文档 §5.3）。
其中 PI-Desktop 复用 pi 的 agent 语义但走 `desktop/` 这条独立投递面。

---

## 1. 判定口径

每条公共代码只问三个问题，任一为“否”就不下沉：

1. **契约是否规定了它？** 契约正文/附 A–C 里有 MUST/SHOULD 断言，或 L0/L2 门禁把它当作字节级证据
   （端点、头名、字段名、常量数值、日志行、优先级顺序）。
2. **它是否与宿主 API 无关？** 只看“邮件/网关/本地布局”事实，不碰宿主的会话、注册表、配置补丁。
3. **它今天是否已经在两个 SDK 里各写了一遍？** 只有重复实现才值得收敛；单侧独有的东西先留在原处。

三问全过 ⇒ **下沉**；1 过 2 不过 ⇒ **下沉“策略”，宿主提供“动作”**（端口/trait）；
2 过 3 不过 ⇒ **暂不下沉**（候选，登记待办）。

---

## 2. 可下沉清单（8 个面）

“下沉模块”指设计文档里的 crate；LOC 是该面在两个 SDK 里的**实现行数合计**（重复成本）。

### A. 契约常量与词表 —— `aimail-contract`

| 项 | 现状位置（两侧） | 判定 |
|---|---|---|
| 命名面 4 值（skill/toolset 名、binding/pointer 文件名） | `pysdk/aimail_contract.py`；`src/core/contract.ts` | 下沉（唯一常量表） |
| 6 个聚合/单键端点 | `com/pull_client.py`；`core/pull-contract.ts`、`core/agent-system-client.ts`、`core/gateway.ts` | 下沉 |
| 头名（`X-Api-Identity`/`X-Api-Timestamp`/`X-Api-Signature`/`X-Agent-System-Id`/`X-Aimail-Anchor`/`X-Aimail-Client`） | `aimail_base.py:31-62`、`aimail_tools.py:236-254`、`com/anchor.py`；`core/api-signature.ts`、`core/anchor-id.ts`、`core/gateway.ts` | 下沉 |
| pull 数值（hold 50s、HTTP 65s、read 90s、ping 30s、re-probe 600s、interval 30s、limit 20/200、ack ≤500、`AUTH_FATAL_STREAK=3`、backoff 序列） | `aimail_base.py:1991-2071`；`core/pull-contract.ts`（151 行） | 下沉 |
| 激活码错误码映射（`_ACTIVATE_ERROR_MAP` 等） | `aimail_tools.py:172-214`；`core/address-code.ts`、`core/tools.ts` | 下沉 |
| binding 必填字段集 + `binding_source`/`activated_at` 戳 | `com/binding.py:38-56`；`core/binding-provenance.ts`（88 行） | 下沉 |
| ping/pong 前缀 | `aimail_base.py:1020-1032`；`core/preprocess.ts:54-55` | 下沉 |
| skip/refusal 原因词表（`paused`/`unknown`/`no-binding`/`anchor-moved`/`session-gone`/`host-refused`/`no-target`） | `com/binding.py:29-30`、`com/thread.py`；`core/poll-entry.ts`、`runtime/routing.ts` | 下沉 |
| 审计行模板（`SSE reconcile` / `aggregate agent:` / `skip %s:` / `ack %d id(s)` / `auth fatal` 等） | `com/system_pull.py:44-53`；`core/poll-entry.ts`、`dsh/mail-hub.ts` | 下沉（字节级，见设计文档 §7.2） |
| 15 工具语义 spec（`tool-spec.json`） | `pysdk/tool-spec.json` + `tool_spec.py`；`src/generated/tool-spec.ts`（394 行，build 生成） | 下沉（唯一 JSON 编译进内核，两侧改由 FFI 读） |

合计约 **1.6k 行**（含生成的 394 行 TS）。

### B. 身份与纯派生 —— `aimail-ident`

| 项 | 现状（两侧） | 判定 |
|---|---|---|
| `AgentSystemId` 派生 + 硬件指纹 + 三个 env seam | `com/agent_system_id.py`（132）；`core/agent-system-id.ts`（100） | 下沉（纯函数） |
| 锚点标识 `sha256(lower(email)+NUL+anchor)` 与 `X-Aimail-Anchor` 组装 | `com/anchor.py`（53）；`core/anchor-id.ts`（56） | 下沉 |
| 地址清洗（`cleanAddr` / `_clean_agent_dir_name`）、`systemIdForEmail` 扫描 | `aimail_base.py:879-895`；`core/config.ts:17-40` | 下沉 |
| thread root / 直接父消息 / message-id 规范化 | `com/thread.py:46-70`；`runtime/session-router.ts`（98） | 下沉 |
| 确定性会话键（hermes `chat_id`、deerflow `thread_id`、desktop `externalId`） | `com/thread.py:71-118`；`runtime/session-router.ts`、`desktop/inbox.ts` | 下沉（同一派生规则，三个值域） |
| board_id 派生 `sha256(lower(addr))[:20]` | `aimail_board.py`；`core/board.ts` | 下沉 |

合计约 **0.7k 行**。

### C. 签名与传输 —— `aimail-auth` + `aimail-transport`

| 项 | 现状（两侧） | 判定 |
|---|---|---|
| v1 HMAC 三头签名（base string 规则） | `aimail_base.py:31-62`；`core/api-signature.ts`（50）；网关/bridge 另有 Rust 实现 | 下沉 |
| SSE 增量帧解析（`\n\n` 边界、坏帧跳过、`: ping`） | `aimail_tools.py:107-166`；`core/gateway.ts`（`SseParser`） | 下沉 |
| HTTP 客户端（错误信封归一、`{status, error, ...body}`、超时、`X-Aimail-Client` 进程稳定 id） | `aimail_tools.py:215-305`；`core/gateway.ts:1-200` | 下沉 |
| 聚合客户端唯一构造函数（端点 + 聚合头 + 锚点头 + 成员解析） | `com/pull_client.py`（81）；`core/agent-system-client.ts`（124） | 下沉 |
| pull 状态机（auto 探测、连续失败才降级、健康轮重置 streak、ping 超时、300s 轮换、poll 自持间隔、10 分钟重探） | `_GatewayClient.start_polling`（181 行）+ `aimail_base.py:2017-2071`；`core/pull-contract.ts` + `core/address-code.ts::startPolling` | 下沉（含决策函数与状态机本体） |
| ack 分片 ≤500、`{acked:N}` 语义、越权 id 静默 0 | `aimail_tools.py:875-885`、`1040-1206`；`core/address-code.ts::pullAck` | 下沉 |
| 错误分类（401/403 致命、409 单槽、429 限流、403 `anchor_*` 三态） | 散落两侧 pull 循环 | 下沉，成为**唯一的错误类型** |

合计约 **1.9k 行**。

### D. 绑定与本地状态 —— `aimail-store`

| 项 | 现状（两侧） | 判定 |
|---|---|---|
| `~/.aimail` 路径布局 + 0700/0600 + 原子写 | `aimail_base.py:824-858`、`919-940`；`core/config.ts`（230） | 下沉 |
| binding 读写/扫描/去重/按 `(asid,gateway)` 分组/代表地址 | `com/binding.py`（249）+ `aimail_base.py:1928-2016`；`core/config.ts`、`core/poll-entry.ts::startAgentSystemGroups` | 下沉 |
| armable 判定（V2 标记 + key + paused + 归属 + 网关拒绝记忆 + provenance） | `com/binding.py:118-160`；`core/poll-entry.ts::isV2AgentScopeBinding`、`core/binding-provenance.ts` | 下沉 |
| pause/resume/archive/restore/unbind/pointer 收敛 | `aimail_base.py:2337-2600`；`core/address-code.ts:976-1436` | 下沉 |
| 本地 meta / thread summary / inbound-outbound 快照 | `aimail_tools.py:1998-2060`、`2340-2434`；`core/meta.ts`（312） | 下沉 |
| 出站别名索引（`outbound-aliases.json`，reply-to-our-reply 回溯） | `com/outbound.py`（187）；`runtime/session-router.ts::recordOutboundAlias/resolveThreadRoot` | 下沉 |
| 本地全文检索（snapshot + FTS5/trigram，降级为扫描） | `aimail_tools.py:2553-2877`；`core/search.ts`（357） | 下沉（引擎侧用 rusqlite） |
| 审计台账（`agentmail.log` 每地址一行 JSON）<!-- contract-allowed: 引用现有账本文件名，值由命名面常量定义 --> | `com/events.py`（63）+ `aimail_base.py:1129-1205`；`core/log.ts`（92） | 下沉 |
| 每 thread 锚点台账（py 独有 `anchor/<xx>/<root>.json`，ts 用 meta 的 `workspace_path`） | `com/thread.py:132-219` | 下沉并**统一为一份** |

合计约 **2.4k 行**。

### E. 入站富化管线 —— `aimail-preprocess`

| 项 | 现状（两侧） | 判定 |
|---|---|---|
| 13 步富化（头解析→recipients/sender→persona→direct_message/mentioned→B1 画像批量→B2 thread 摘要→附件下载转 md→board 邀请/凭据→ping/pong 拦截→prompt_rules→`build_ctx` 模板） | `aimail_base.py:1237-1645`（约 408 行）+ `1205-1236`；`core/preprocess.ts`（869） | 下沉（管线本体） |
| 宿主能力注入（SOUL/skills/toolset/personas/persona_supported） | `aimail_base.py:369-440`；`core/preprocess.ts:402-476` | **不下沉**（端口）→ 见 §2.1 |
| 渲染文本（`[AIMail inbound]` 信封） | `hermes_plugin/runtime.py:35-60`、`deerflow_plugin/runtime.py:43-70` | 下沉为默认实现，宿主可覆盖 |
| HMAC 入站验签（v1 push 残留路径） | `aimail_base.py:1036-1058`；`core/preprocess.ts:862` | 随 v1 退役删除，不迁移 |

### F. 投递路由（E1/E2/E3 + C16/C17）—— `aimail-route`

这是**最该下沉、也最缺一份实现**的一面：

| 项 | 现状（两侧） | 判定 |
|---|---|---|
| E1 直属（`In-Reply-To`，缺失取 `References` 末项；只在 outbound 记录命中时成立） | TS：`runtime/session-router.ts::directReplySession` + `runtime/routing.ts`；PY：**无共享实现**（hermes 内联、deerflow 内联，且都不做 outbound 命中校验） | 下沉 |
| E2 thread（root → 该锚点内 active 会话） | TS：`runtime/routing.ts`；PY：`com/thread.py::resolve_session` | 下沉 |
| C16 锚点隔离 + `anchor-moved` 记账（放弃哪条边、来自哪个锚点） | TS：`routing.ts`（`AnchorMove`）+ `dsh/inbound.ts` 日志；PY：`com/thread.py` 返回 `moved_from`，hermes 打印 | 下沉（含日志行） |
| C17 `session-gone`（探测会话存在性→重挂 thread→投递→才 ack） | TS：`routing.ts` 的 `sessionExists` 端口 + `kind:'gone'`；PY：**没有该概念**（hermes 无探测、deerflow 靠 404 文本 `_detail`） | 下沉（端口 `SessionProbe`） |
| ack 闸门（Target 且投递成功 ⇒ ack；Refusal ⇒ 不 ack） | TS：`startPolling` 回调语义；PY：`system_pull._deliver` + `binding.accepted_result/skip_result` | 下沉（引擎统一） |

合计约 **0.9k 行**（其中 TS 0.35k 是唯一现成的共享实现，PY 近 0.4k 是两份内联重复）。

### G. 投递编排 —— `aimail-engine`

| 项 | 现状（两侧） | 判定 |
|---|---|---|
| 绑定→分组→每组一条流→reconcile 统计行 | `com/system_pull.py`（273）+ `aimail_base.py:2643-2867`；`core/poll-entry.ts`（610）、`core/system-pull.ts`（140）、`dsh/mail-hub.ts`（561） | 下沉 |
| 逐封重新读 binding（pause/archive 立刻生效）+ skip 语义 | `com/binding.py::fresh_target`；`core/poll-entry.ts::freshDeliveryTarget/deliverySkipCheck` | 下沉 |
| hot-add（激活后不重启即挂流） | `aimail_base.py:2956-2981`；`core/binding-hooks.ts`（59） | 下沉 |
| 网关拒绝后的进程内停用（不再重试死 key） | `com/binding.py`（`_REFUSED_BY_GATEWAY`）；`core/poll-entry.ts` | 下沉 |
| §8.4 状态面（mode/asid/gateways/lastEventAt/lastError） | 两侧都薄 | 下沉（统一结构） |

合计约 **1.0k 行**。

### H. 工具语义 —— `aimail-tools`

15 个工具的**语义**（参数校验、报文构造、线程头、幂等键、本地落库顺序）与宿主无关：

| 工具组 | 现状（两侧） | 判定 |
|---|---|---|
| `send_mail`（线程头、message-id 生成、快照+meta+别名、重试终止语义） | `aimail_tools.py:1599-1833`（235）+ `_build_message_id`/`_record_outbound_alias`；`core/tools.ts::sendMail` | 下沉 |
| `manage_contacts` / `contact_profile` / `set_contact_profile` | `aimail_tools.py:1834-1975`；`core/tools.ts` | 下沉 |
| `email_summary` / `set_email_summary` | `aimail_tools.py:2488-2560`；`core/tools.ts` + `core/meta.ts` | 下沉 |
| `search_mail` | `aimail_tools.py:2747-2877`；`core/search.ts` | 下沉 |
| `board_*` 6 个 | `aimail_board.py`（171）；`core/board.ts`（198） | 下沉 |
| `aimail_address`（bind/pause/resume/unbind/move）+ `activateAddressCodePersist` | `aimail_tools.py:1324-1543`（219）、`619-851`（233）、`aimail_base.py:2337-2600`；`core/address-code.ts`（1436 含 pull/lifecycle）、`core/tools.ts::aimailAddressTool` | 下沉（工具语义） |
| `role_calibrator`（welcome 触发 + persona 应用判定） | `aimail_tools.py:1566-1599`；`core/tools.ts::roleCalibrator` | 下沉 |

合计约 **3.6k 行**（两侧合计；TS `address-code.ts` 里 pull/lifecycle 部分按 A/C/D 面已计入，此处只计工具语义约 2.2k）。

### 2.1 部分下沉：策略进内核、动作留宿主

| 面 | 进内核的“策略” | 留宿主的“动作” |
|---|---|---|
| 富化上下文 | 模板占位符语义、空值兜底（uninjected ⇒ `""`/`[]`）、调用顺序 | SOUL/skills/toolset/personas 的**取值**（读宿主状态） |
| 锚点 | 标识算法、`email;hash` 组装、只填空值不覆盖 | 锚点**字符串本身**（workspace / `~/.pi/agent` / profile home / project） |
| 资源释放 | 幂等复制策略（缺失或更新才写） | 目标目录（`~/.openclaw/skills/`、`$DSH_HOME/skills`、`~/.pi/agent/skills`、wheel 内 skills） |
| 工具注册 | 名字/描述/参数 schema（来自内核 spec） | 注册格式（defineTool / registerTool / TypeBox / PluginContribution / MCP） |
| 技能暴露 | “注册了就必须可见”的校验规则 | 宿主补丁层（dsh `cordis.patch.yml` 的 `skill-expose` 等） |

---

## 3. 不可下沉清单（宿主适配需求）

以下 12 项**必须**留在 `tssdk/src/{dsh,openclaw,pi,desktop}/`、`pysdk/{hermes_plugin,deerflow_plugin}/`，
或作为宿主实现的端口：

| # | 适配点 | 为什么不能下沉 | 代表实现 | 现规模 |
|---|---|---|---|---|
| 1 | **会话分配/写入/探测** | 每个宿主的会话 API 不同且能力不同（pi 后台不能建会话、openclaw 只能入队、desktop 只能 import+append） | `dsh/inbound.ts`、`openclaw/inbound.ts`、`pi/index.ts`、`desktop/delivery.ts`、`hermes_plugin/adapter.py`、`deerflow_plugin/runtime.py` | ~2.3k |
| 2 | **锚点取值** | 同一规则在不同宿主的锚点是不同对象（dsh workspace、pi `~/.pi/agent`、openclaw agentId 工作区、hermes profile home、deerflow 会话存储） | `dsh/workspace.ts`、`pi/identity.ts::piAnchor`、`hermes_plugin/identity.py::workspace_path` | ~0.4k |
| 3 | **agent home / 身份解析 / pointer** | 家目录与身份源由宿主决定（`DSH_HOME`+`DSH_PROFILE`、`~/.openclaw/.agentmail`、`~/.pi/.agentmail`、`HERMES_HOME`、`DEERFLOW_HOME`）<!-- contract-allowed: 逐字引用 pointer 文件名以指明宿主路径，值由命名面常量定义 --> | `*/identity.ts`、`hermes_plugin/identity.py`、`deerflow_plugin/identity.py` | ~0.8k |
| 4 | **上下文提供者**（SOUL/skills/toolset/personas） | 值来自宿主状态内省，契约明确要求“宿主实际状态” | `dsh/skills.ts`、`openclaw/skills.ts`、`pi/index.ts`、`pysdk` 注入点 | ~0.4k |
| 5 | **工具注册格式与宿主命名怪癖** | 注册 API、参数 schema 形状、工具名改写（deerflow 对工具名做 `ext_*_<hash>`）都在宿主侧 | `dsh/tools.ts`、`openclaw/tools.ts`、`pi/tools.ts`、`deerflow_plugin/tools.py`、`aimail_mcp_server.py` | ~0.6k |
| 6 | **安装/技能落点与宿主 opt-in** | 宿主加载机制不同（`pi.extensions`、`openclaw.plugin.json`、`cordis.patch.yml`、pip entry points） | `hosts/registry.ts`、`hosts/activate.ts`、`dsh/host-layout.ts`、各 `index.ts` | ~0.5k |
| 7 | **能力声明（L1/L2/L3、single/multi、投递确认类）** | 契约 §11.2 要求“由探测得出并在每次激活前复验”，探测只能用宿主 API | `core/host-capabilities.ts`（81）+ 各宿主声明 | ~0.15k |
| 8 | **投递确认证据形态** | `probe` / `unconfirmed` / `no-session-model` 由宿主 API 决定（§8.3 风险接受档） | `desktop/delivery.ts`、`deerflow_plugin/runtime.py::_landing_problem`、`hermes_plugin/runtime.py` | ~0.3k |
| 9 | **宿主入站载荷/回执语义差异** | deerflow run 记录终态、openclaw 200=入队、pi fire-and-forget 的判定语义是宿主事实 | 同上 | ~0.3k |
| 10 | **宿主进程生命周期** | 插件加载/卸载、后台线程归属、Electron 沙箱（`pi.net.fetch` 整包响应、只能 poll） | `aimail-desktop-plugin/src/main.ts`、各 `index.ts` | ~0.3k |
| 11 | **平台专有 provisioning** | `core/provision.ts`（232 行）是 dsh 自助开通路径，契约 §3.1 明确宿主不得暴露系统激活；不属于共享契约 | `core/provision.ts`、`dsh/system-core.ts` | 0.26k |
| 12 | **MCP / JSON-RPC 外壳与传输** | 协议壳（stdio JSON-RPC、`inputSchema` 投影）是宿主面，语义在内核 | `aimail_mcp_server.py`（336） | 0.34k |

> 注：上表行数是“该适配点在各宿主里的实现量”，同一条能力在 4–6 个宿主里各写一遍；
> 下沉的收益之一是把这些实现压成**每个宿主一次端口实现**（见设计文档 §5）。

---

## 4. 已存在的漂移（下沉的直接理由，均为实测）

1. **路由一份 vs 三份**：TS 有共享 `runtime/routing.ts` + `session-router.ts`（含 `AnchorMove`、`sessionExists`、`kind:'gone'`）；
   PY 没有共享实现 —— `hermes_plugin/runtime.py:94-162`（`deliver`）与 `deerflow_plugin/runtime.py:205-305` 各写一份，
   且都**没有** outbound 命中校验、**没有** `session-gone`。
2. **C17 在 PY 侧不可判**：`runtime/routing.ts` 通过注入 `sessionExists` 探测；deerflow 只能用 HTTP 404 的
   `detail == "thread not found"` 文本区分“线程已删”和“路由不存在”（`deerflow_plugin/runtime.py::_detail`），
   hermes 完全没有判据 —— 同一契约条款，两个 SDK 的证据强度不同。
3. **同语义两套存储**：thread→session 的锚点归属，TS 记在 `core/meta.ts` 的 `workspace_path`，
   PY 另立 `anchor/<xx>/<root>.json` 台账（`com/thread.py:132-219`）。
4. **预处理靠人肉同步**：PY `preprocess_mail_payload`（约 408 行）与 TS `processInboundMail`（349 行）
   步骤逐条对应，注释互相写 “mirror Python …”，B1/B2/附件/board 任一处改动都要两边改。
5. **同名函数三份**：`activateAddressCode` 在 `core/address-code.ts`、`core/provision.ts`、`core/tools.ts`（re-export）各有一份。
6. **常量靠跨语言测试兜底**：`pull-contract.ts` 与 `aimail_base.py` 的数字、决策函数由
   `test/core/pull-stream-state-machine.test.ts` 起子进程跑 Python 逐项 diff —— 说明“同一份契约写了两遍，只能事后比对”。
7. **日志行是字节级契约却两侧各自维护**：`com/system_pull.py:44-53` 的 5 条模板 vs `core/poll-entry.ts`/`dsh/mail-hub.ts` 的行内字面值，L2 门禁靠 grep。
8. **渲染信封重复**：`INBOUND_MARKER` + `render_inbound` 在 hermes/deerflow 各一份（38 + 22 行）。
9. **确定性会话键三处派生**：`chat_id_for`（12 hex）、`thread_id_for`（uuid5）、desktop `externalId`（消息 id/正文指纹）。
10. **single-source 门禁已经是“双语镜像”模式**：`check-contract-single-source.py` 规则 (a) 比对
    `pysdk/aimail_contract.py` ↔ `core/contract.ts`，并在输出里把 Rust 侧登记为 GAP —— 常量本来就该有第三处（网关）。

---

## 5. 量化结论

| 类别 | 现状行数（两 SDK 合计） | 下沉后 | 备注 |
|---|---|---|---|
| 契约常量/词表/日志行/tool-spec | ~1.6k | 一处 | 生成两侧薄 shim |
| 身份与纯派生 | ~0.7k | 一处 | 纯函数，零 I/O |
| 签名/传输/pull 状态机 | ~1.9k | 一处 | 含 SSE 与错误分类 |
| 绑定/本地状态/检索/台账 | ~2.4k | 一处 | 唯一会写磁盘的部分 |
| 入站富化管线 | ~1.4k | 一处（策略）+ 宿主提供取值 | |
| 路由 E1/E2/E3 + C16/C17 + ack 闸门 | ~0.9k | 一处 | 今天最不一致的一面 |
| 投递编排/状态面 | ~1.0k | 一处 | |
| 15 工具语义 | ~2.2k | 一处 | 注册格式留宿主 |
| **可下沉合计** | **≈12.1k** | **≈1 份实现** | |
| 宿主适配（不可下沉） | ≈6.3k（TS 4.7k + PY 1.5k，含少量与 §2.1 交叉的重叠） | 压缩为每宿主一套端口实现 | 见 §3 |
| 其余（装配/bootstrap/MCP 壳/注册格式/provisioning/生成物） | ≈5.1k | 保留并逐步收窄 | 逐项复核后可能再减 |
| **合计（与 §0 一致）** | **≈23.5k** | 内核 ≈1 份 12k + 适配 ≈6k + 外壳 ≈5k | |

---

## 6. 未来新条目的判定规则（写给下一个加宿主/加功能的人）

1. 能把这段话写成“契约条款 + 与宿主无关的输入输出” ⇒ **进内核**；否则留在适配层。
2. 需要在两侧各写一遍才算“实现” ⇒ 说明边界画错了，重画。
3. 只有一侧需要（例如 dsh provisioning） ⇒ 先留在该侧，**不要**为了“对称”抬进内核。
4. 宿主差异只是**取值不同**（锚点、家目录、目录位置） ⇒ 端口返回数据，内核不分支。
5. 宿主差异是**能力有无**（不能建会话、不能探测） ⇒ 端口返回 `Option`/能力声明，内核走契约 §11.3 的退化路径，
   不允许 `if host == "pi"`。

---

## 7. 需要 owner 决策的开放问题

| # | 问题 | 影响 | 建议 |
|---|---|---|---|
| O1 | Rust 内核是否**硬依赖**（加载失败即宿主不可用），还是保留一门语言的纯实现回退？ | 回退=第二份实现=漂移源，与本次目标冲突 | 硬依赖 + 明确的 ABI 版本校验与可诊断报错 |
| O2 | 是否顺便把网关侧那份 Rust 的签名/常量也收敛到同一 crate？ | 需要网关仓配合，跨仓版本对齐 | 先做 SDK 侧，crate 设计成网关可复用（无 SDK 特有 I/O） |
| O3 | PY 侧 `gateway_api.py` / `core/provision.ts` 的 provisioning 是否随本次一并退役？ | 契约 §3.1 已禁止宿主暴露系统激活 | 退役，不迁移 |
| O4 | PI-Desktop 与 pi 是否合并为一个宿主面（同一端口实现、两套入口）？ | 影响端口数量与测试矩阵 | 复用同一端口实现，入口保持分离 |
| O5 | 分发形态：PY 走独立 `aimail-core` 原生 wheel，还是把 `pyproject.toml` 换成 maturin？ | 影响现有 hatchling force-include 表与 `test_wheel_manifest.py` | **已改判（见下）**：maturin 单 wheel 内嵌 |

### 决策记录（owner，2026-11-30）

| # | 决定 | 落地位置 |
|---|---|---|
| O1 | **硬依赖**：原生模块缺失/ABI 不匹配即失败，不做纯语言回退 | 设计文档 §9.4、不变式 I1/I5 |
| O2 | **对齐**：与网关/CLI 侧 Rust 收敛同一套契约事实；具体 15 项清单与归属见设计文档 **附录 D** | 附录 D |
| O3 | **退役 provisioning**：无任何保留价值，且与契约 §3.1/§15 冲突；精确删除/收编清单见设计文档 **附录 E**（含两个顺带修掉的缺陷） | 附录 E、阶段 P0.6 |
| O4 | **共用端口实现、入口分离**（PI-Desktop 与 pi 同一套 `SessionPort` 实现，两个宿主入口） | 设计文档 §5.3 |
| O5 | **maturin 单 wheel**（否掉独立 `aimail-core`）：代价是 `pysdk/` → `pysdk/aimail/` 重构 + 15 个文件路径替换；收益是一个分发物、无版本 lockstep 双维护 | 设计文档 §9.2/§9.2.1、阶段 P0.5 |

> 对 O5 的反向记录：独立 wheel 的唯一真实优势是“不重构源码树”，以及“内核可被非 aimail 的 Python 项目单独复用”；
> 后者在本项目里没有需求，前者用 P0.5 一次性付清即可。
---

## 附：本次调研的取证方式

- 逐文件读源码（`pysdk/` 与 `tssdk/packages/agent-aimail/src/` 全量，含 `runtime/`、`hosts/`、四个宿主目录）；
- 抽样读适配层关键路径：`dsh/inbound.ts`、`dsh/mail-hub.ts`、`openclaw/inbound.ts`、`pi/index.ts`、
  `desktop/delivery.ts`、`hermes_plugin/runtime.py`、`deerflow_plugin/runtime.py`；
- 读门禁与契约资产：`tests/L0/contract/check-contract-single-source.py`、`check-file-ownership.py`、
  `check-legacy-push-scope.py`、`tests/L0/pysdk/test_sdk_language_boundary.py`、`test_wheel_manifest.py`、
  `check-version-consistency.sh`、`tests/L0/contract/c8-thread-vectors.json`、
  `test/core/pull-stream-state-machine.test.ts`；
- 行数为 `wc -l` 实测，函数区间为脚本按 `def`/`class` 边界统计。

---

## 附二：后续增强（DID / VC / 内容加密）与本次下沉的关系

规范条文见 [`aimail-protocol-spec.md`](aimail-protocol-spec.md)（邮件地址真实性、内容完整性、服务商不可冒充；
含 R1–R42 职责、字节契约、N1–N33 不变量）。它对本文件的影响只有一条，但很关键：

**三特性所需的“客户端签名 / 独立验签 / 封套”全部只能落在内核里** —— 否则四个前端（PyPI / npm /
PI-Desktop / CLI）乘以三特性就是十余份实现，恰好是本次要消灭的漂移源。

因此本文件 §2 对 DID 面给出的判定是：

| DID 面 | 判定 | 落点 |
|---|---|---|
| 邮件层字节（`Content-v1`、`DID-Signature`、签名对象） | 下沉，**唯一实现方是 `aimail-protocol`（本仓，L1）**；did-sdk 只提供通用原语 | `aimail-protocol::mail` + `aimail-crypto`（裁决） |
| 锚点层（`EmailBinding`/`DomainControl` preimage、生命周期） | 下沉到**可发布 crate**（与网关共用） | `aimail-protocol::anchor` |
| 密钥目录 / VC 落盘 / 拒收审计 / 非重放索引 | 下沉 | `aimail-store` |
| DID HTTP 认证方案切换 | 下沉 | `aimail-protocol::httpsig` + `aimail-transport::auth` |
| 网关 MTA 侧（R12–R18）与发行侧（R32–R39） | 不下沉（不在 SDK 内） | 网关仓 |
| 四前端的密钥位置、确认方式、传输约束 | 不下沉（端口） | `aimail-host`（Keystore / Confirm / AnchorResolver） |

落地方案按逻辑线分四处，不再设“专项方案”文档：目标与顺序见
[`aimail-core-master-plan.md`](aimail-core-master-plan.md)（§3 目标、§8 里程碑与依赖关系）；
字节与判据见 [`aimail-protocol-spec.md`](aimail-protocol-spec.md)；crate 与端口见
[`aimail-core-rust-design.md`](aimail-core-rust-design.md) §2 与 §5.5；24 项地基与阶段步骤见
[`aimail-m1-carrier-migration.md`](aimail-m1-carrier-migration.md) §3。

其中“拒收必须 ack”（拉取模型特有，规范 N33）与“能力编译进同一 wheel 而非可选 extra”两条，
会反过来修订本文件已定的分发与 ack 语义。
