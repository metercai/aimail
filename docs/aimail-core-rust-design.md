# AIMail 共享内核（Rust）代码布局与规范设计

状态：基础构件详规 v2（2026-11-30）。

> **角色**：本文件是**基础构件的唯一详规**（crate 布局、依赖方向、FFI 面、端口 trait、审计行、门禁改造、分发）。
> 战略与阶段口径在 [`aimail-core-master-plan.md`](aimail-core-master-plan.md)；里程碑步骤与检验在
> [`aimail-m1-carrier-migration.md`](aimail-m1-carrier-migration.md) 等四份里程碑文档；验收在
> [`aimail-core-acceptance.md`](aimail-core-acceptance.md)。本文件与其冲突时以上述文档为准。
> 适配层规则的来源：DID/加密的规范侧边界见 [`aimail-protocol-spec.md`](aimail-protocol-spec.md) §0（权威边界）
> 与 §11（外部规范修订请求）；[`agent-adapter-playbook.md`](agent-adapter-playbook.md) 第 2 条铁律的修正见 §12.1。

规范词：MUST / SHOULD / MAY 按 RFC 2119。

---

## 1. 目标、非目标与不变式

### 1.1 目标

- **G1 一份契约实现**：端点、头名、字段名、常量、状态机、路由优先级、富化管线、工具语义只在 Rust 里写一次；
  Python 与 TypeScript 通过绑定调用它，不再各自实现。
- **G2 契约漂移结构性不可能**：把“两侧各写一份 + 事后跨语言比对”换成“只有一处 + 生成物闸门”。
- **G3 宿主差异显式化**：宿主差异收敛为**端口 trait** 的实现，内核里没有 `if host == "pi"`。
- **G4 证据面稳定**：审计行、日志行、拒绝原因、状态面由内核产出，宿主只负责打印/透传。
- **G5 现存行为不变**：迁移期每个阶段都要求 L0/L2 现有门禁保持绿，行为差异只允许出现在被判定为缺陷的地方。

### 1.2 非目标

- 不做“通用邮件库”（不支持 IMAP/SMTP 收信、不做 MIME 完整解析）；入站载荷仍由网关给。
- 不把宿主 UI/会话存储搬进内核；不接管宿主的模型调用。
- 不做双实现回退（见 §9.4）：回退等于第二份实现，直接违背 G1/G2。
- 不改网关侧协议；内核只是“契约的客户端实现”。

### 1.3 不变式（门禁可判）

| ID | 不变式 |
|---|---|
| I1 | 两个 SDK 内 MUST NOT 出现契约字面值（端点路径、头名、日志行模板、常量数值、binding 字段名） |
| I2 | 两个 SDK 内 MUST NOT 出现 HTTP 客户端、SSE 解析、HMAC 签名、FTS 建表（符号级闸门） |
| I3 | 适配层 MUST 只通过端口 trait 与内核交互；内核不 import 任何宿主 SDK |
| I4 | 生成物（py/ts shim、tool-spec 投影）== `cargo xtask gen --check` 输出 |
| I5 | 三语言（Rust/Python/TS）对同一金向量 MUST 给出同一结果 |
| I6 | 契约相关数据（binding/meta/pointer/alias/台账）的路径、权限、原子写语义由内核唯一决定 |
| I7 | 两个 SDK MUST NOT 持有或使用系统/域作用域密钥（契约 §3.1/§15）；这类端点不进入内核常量表（附录 E） |
| I8 | 内核 MUST NOT 依赖任何宿主 SDK；`rust/` MUST NOT 出现 Python/TypeScript 源码，反之亦然（§12.1） |

> 协议级不变量（DID / 加密 / 身份 / 投递收尾）**不在本节重复**：条文与判据见
> [`aimail-protocol-spec.md`](aimail-protocol-spec.md) §9.5（N26–N33）。本节 I 系列只是**工程闸门**（可被脚本判定），
> 与协议不变量是两件事，不得混用编号。

---

## 2. 仓库布局

Rust 放在**仓库根**（语言中立区，与 `publish-npm.sh`、`check-version-consistency.sh` 同级），
不放进 `pysdk/` 或 `tssdk/` —— 那会违背 `tests/L0/pysdk/test_sdk_language_boundary.py` 守护的
“SDK 目录只含本语言代码”原则（该原则建议显式扩展到 Rust，见 §12.1）；

```text
aimail/
├── rust/                                  # 新增：语言中立共享内核
│   ├── Cargo.toml                         # workspace
│   ├── rust-toolchain.toml                # 固定工具链（可复现构建）
│   ├── Cargo.lock                         # 必须入库（release 可复现）
│   ├── crates/
│   │   ├── aimail-contract/               # 常量、词表、日志行、错误码、tool-spec.json（编译期内嵌）
│   │   ├── aimail-types/                  # 跨 FFI 数据模型（serde），无逻辑
│   │   ├── aimail-ident/                  # 纯派生：AgentSystemId / 锚点 / thread root / 确定性 id
│   │   ├── aimail-auth/                   # v1 HMAC 三头签名（网关 parity 的可复用实现）
│   │   ├── aimail-store/                  # ~/.aimail 布局：binding/pointer/meta/thread/alias/snapshot/fts/台账
│   │   ├── aimail-transport/              # GatewayClient + SSE + pull 状态机 + ack + 错误分类
│   │   ├── aimail-preprocess/             # 入站富化管线（策略；取值靠 Provider 端口）
│   │   ├── aimail-route/                  # E1/E2/E3 + C16/C17 决策（纯决策，含记账）
│   │   ├── aimail-tools/                  # 15 工具语义
│   │   ├── aimail-host/                   # 端口 trait + 能力声明 + 错误映射
│   │   ├── aimail-protocol/               # 【预留 M1，与网关共用】aimail 字节契约：mail / anchor / httpsig / sealed（纯函数，无磁盘无网络）
│   │   ├── aimail-anchor/                 # 【预留 M1】锚点层门面（实现收敛到 aimail-protocol::anchor）
│   │   ├── aimail-crypto/                 # 【预留 M1】SDK 侧适配（协议字节 + did-sdk 原语 → 裁决）+ 密钥目录 + sealed 编解
│   │   └── aimail-conformance/             # 金向量执行器 + 假宿主（Rust/PY/TS 共用同一批向量）
│   ├── bindings/
│   │   ├── aimail-py/                     # PyO3（abi3-py39）→ 模块 aimail._core（maturin 单 wheel）
│   │   └── aimail-node/                   # napi-rs → @aimail/core-<platform>
│   ├── ffi/                               # 绑定共用的 ABI 说明与 JSON 形状（文档 + 生成）
│   └── xtask/                             # 生成器 + 自定义校验（gen / check / vectors）
├── python/                                # 原 pysdk/（P0.5 重构，§9.2.1）：maturin 的 python-source
│   └── aimail/                            # 真正的包目录（包内保持平铺 + sys.path 自举）
│       ├── _core.abi3.so                  # 构建产物（gitignored）
│       ├── _ffi.py                        # 新增：唯一 import aimail._core 的模块（ABI 校验 + 错误映射）
│       ├── ...（既有模块逐步改为调用内核）
│       └── hermes_plugin/ deerflow_plugin/ # 保留，宿主端口实现
├── tssdk/packages/agent-aimail/src/
│   ├── core/                              # 变薄：仅注册/装配/宿主格式翻译
│   ├── runtime/                           # 退化为端口实现 + 类型
│   ├── {dsh,openclaw,pi,desktop}/         # 保留
│   └── native/                            # 新增：唯一加载 @aimail/core-* 的模块
├── cli/                                   # 【后续】独立 CLI（Rust 二进制，直接链 crate，不过 FFI）
└── tests/L0/...                           # 门禁改造（§10）
```

### 2.1 依赖方向（单向，禁止反向与环）

```text
contract ← types ← ident
              ↑        ↑
           auth → transport
                     ↑
      store ──────────┤
       ↑              │
   preprocess → route → tools → engine → host(端口) → bindings

【预留 M1：F20–F22 端口形状见 docs/aimail-m1-carrier-migration.md §3.2】
did-sdk + keyvault-core → crypto → engine
contract → anchor → crypto
```

- `aimail-contract`：零依赖（无 `std::fs`、无网络、无 async）。
- `aimail-ident`：仅 `contract` + `sha2`。
- `aimail-store` / `aimail-transport`：可依赖 `contract/types/ident/auth`，**互不依赖**。
- `aimail-preprocess`：可依赖 `store`/`transport`（读摘要、拉联系人、下附件）。
- `aimail-route`：只依赖 `store`（读 meta/alias）+ `host` 的 `SessionProbe` **接口类型**（由 engine 注入）。
- `aimail-tools`：依赖 `transport`/`store`。
- `aimail-engine`：依赖以上全部 + `host`。
- `aimail-anchor`（预留）：只依赖 `contract`/`types` + `blake2`；**不碰磁盘、不联网**（锚定查询走端口）。
- `aimail-crypto`（预留）：依赖 `did-sdk`+`keyvault-core`+`types`+`contract`；**不依赖 store、不依赖任何语言绑定**——
  这条是四个前端共用同一实现的前提（端口纪律见 §5.4 的 R1–R4）。
- `bindings/*`：只依赖 `engine`/`host`/`tools`/`contract`（FFI 面向“用例”，不暴露内部模块）。

同一 crate 内部分层用 `pub(crate)`；跨 crate 只暴露 trait/struct，不暴露实现细节。

### 2.2 各 crate 公开面（节选，示意）

| crate | 主要公开项 |
|---|---|
| `aimail-contract` | `AGENT_SKILL_NAME`、`BINDING_FILE`、`POINTER_FILE`、`paths::*`、`headers::*`、`pull::*`、`log_lines::*`、`reasons::*`、`error_codes::*`、`tool_spec()` |
| `aimail-ident` | `agent_system_id(home, fp)`、`hardware_fingerprint()`、`anchor_id(email, anchor)`、`anchor_header(&[Binding])`、`clean_addr()`、`thread_root()`、`parent_message_id()`、`chat_id()`、`thread_id()` |
| `aimail-auth` | `sign(api_key, method, path, body, ts) -> SigHeaders`、`verify(...)` |
| `aimail-store` | `Store::open(root)`、`bindings::iter/load/save/pause/archive/restore`、`meta::*`、`alias::*`、`search::*`、`ledger::append` |
| `aimail-transport` | `Client::new(opts)`、`aggregate_client(...)`、`SseParser`、`pull::run(control, sink)`、`Ack`、`GatewayError` |
| `aimail-preprocess` | `enrich(input, probe, providers) -> Enriched`、`render_inbound(&Enriched)` |
| `aimail-route` | `decide(&RouteInput, &Store, &dyn SessionProbe) -> RouteDecision` |
| `aimail-tools` | `send_mail(...)`、`search_mail(...)`、`board_*`、`address(...)`、`role_calibrator(...)` |
| `aimail-host` | `trait HostPort`、`HostDescriptor`、`Capabilities`、`SessionPort`、`ContextPort`、`Clock`、`HostError`；【M1 预留】`Keystore`、`AnchorResolver`、`RecipientKeyResolver`、`Confirm` |
| `aimail-engine` | `Engine::start(host, opts) -> EngineHandle`、`EngineHandle::{status, stop, join}`；`DeliverOutcome::{Delivered, Dropped, Refused}` |
| `aimail-conformance` | `run_vectors(dir) -> Report`、`FakeHost` |
| `aimail-protocol`（预留 M1，与网关共用） | `mail::{content_v1, signing_input, header, results}`、`anchor::{email_binding_preimage, domain_control_preimage, key_encryption_preimage, lifecycle}`、`httpsig::{canonical_request, verify}`、`sealed::{KemSlot, Envelope}` |
| `aimail-crypto`（预留 M1） | `trait MailLayer`（`content_v1`、`signing_input`、`header_codec`、`sign`、`verify`）、`verdict(&VerifyInput) -> Verdict`、`sealed::{SealedEnvelope, KemSlot, open, seal}`（M3 实现前只报 `sealed_unsupported`） |

---

## 3. 规范：契约常量与代码生成（消除“双语镜像”）

### 3.1 唯一来源迁移

- `python/aimail/aimail_contract.py`（原 `pysdk/aimail_contract.py`，P0.5 后路径，下同）与
  `tssdk/.../core/contract.ts` 的**权威**上移到 `crates/aimail-contract/src/`。
- `pysdk/tool-spec.json` 上移到 `crates/aimail-contract/tool-spec.json`，用 `include_str!` 编译进内核；
  运行时通过 `contract::tool_spec()` 暴露（Python/TS 不再各留一份 JSON/生成物）。
- 两侧留下的必须是**生成物**，文件头写 `@generated by cargo xtask gen — do not edit`：
  - `python/aimail/aimail_contract.py`（薄常量 shim，保持既有 `import aimail_contract` 不破）
  - `tssdk/.../src/core/contract.ts`（同上）
  - `tssdk/.../src/generated/tool-spec.ts` **删除**，改为运行时 `native.contract().toolSpec`

### 3.2 生成器契约

```bash
cargo xtask gen            # 生成 shim / 日志行表 / 错误码表 / 向量索引
cargo xtask gen --check    # 校验工作区与生成器一致（CI 用；非零即红）
```

生成器 MUST：

1. 从 Rust 源（`const` + `strum`/宏）反射出值，**不读 md、不读 JSON 副本**；
2. 输出顺序稳定、无时间戳（可 diff）；
3. 输出 `file:line` 级别的差异报告（沿用现有门禁的诊断风格）。

### 3.3 门禁改造（`tests/L0/contract/check-contract-single-source.py`）

| 现有规则 | 改造 |
|---|---|
| (a) py ↔ ts 常量逐项相等 | 改为“py shim / ts shim == `cargo xtask gen --check`”，并把 Rust 侧从 GAP 变为**白名单唯一来源** |
| (b) 字面值棘轮（只减不增） | 白名单换成 `rust/crates/aimail-contract/src/**`；`python/`、`tssdk/` 新增命中直接红 |
| (c) SKILL.md frontmatter 名 == 常量 | 保留（值改从生成的 shim 读） |
| (d) playbook 逐字引用 | 保留 |

---

## 4. 规范：数据类型与 FFI 边界

### 4.1 数据模型（`aimail-types`，全 `serde`）

```rust
pub struct Binding {                  // == 每地址 binding 文件（字段名即契约 §7.1，文件名见契约 §7.3 命名面）
    pub email: String,
    pub gateway_url: String,
    pub domain: String,
    pub system_id: String,            // GatewaySystemId
    pub agent_system_id: String,      // AgentSystemId
    pub api_key: String,              // 只在 binding 里
    pub agent_id: String,
    pub expires_at: Option<String>,
    pub manager_address: Option<String>,
    pub paused: Option<bool>,
    pub workspace_id: Option<String>,
    pub workspace_path: Option<String>,
    pub binding_source: Option<String>,
    pub activated_at: Option<String>,
    pub system_name: Option<String>,
    #[serde(flatten)] pub extra: Map<String, Value>,   // 未知字段原样保留（前向兼容）
}

pub struct Delivery {                 // 网关一笔投递
    pub id: i64,
    pub email: String,
    pub headers: Map<String, Value>,
    pub body: Value,                  // 原始邮件 object
}

pub struct Enriched { /* recipients/sender/my_aimail_addr/direct_message/mentioned/
                         my_profile/sender_profile/recipients_profile/thread_summary/
                         attachments/custom 一律与今天的 payload 键同名 */ }

pub enum RouteDecision {
    Direct   { session: SessionRef, parent: String, anchor_moved: Option<AnchorMove> },
    Followup { session: SessionRef, root: String, anchor_moved: Option<AnchorMove> },
    New      { anchor: AnchorRef, root: String, anchor_moved: Option<AnchorMove> },
    Gone     { previous: SessionRef, anchor: AnchorRef, root: String, anchor_moved: Option<AnchorMove> },
    Refused  { reason: RefusalReason, edge: Edge },  // no-binding/paused/no-target/host-refused
}
```

**规则 F1（键名即契约）**：`Enriched`、`Binding`、`Status`、`HostError` 的 JSON 键名 MUST 与今天的 payload/文件同名字段
一致（例如 `my_aimail_addr`、`direct_message`、`workspace_path`），这样宿主的渲染代码与既有断言无需改动。

**规则 F2（未知字段透传）**：所有从磁盘/网关读出的对象 MUST 保留未知字段（`flatten`），内核升级不得吃掉宿主/网关后续新增字段。

**规则 F3（不放密钥进日志/异常）**：`api_key`、激活码、签名头 MUST NOT 出现在 `Display`/`Debug`/日志行；
实现上用 `Secret<String>` 包装并 `Debug` 打码（沿用契约 §15）。

### 4.2 FFI 面（“用例式”，不是“模块式”）

绑定层只暴露 6 组调用，参数/返回都是 JSON-able 结构（避免把 Rust 类型系统硬塞进两种语言）：

| 用例 | Python | TypeScript | 说明 |
|---|---|---|---|
| 契约面 | `aimail._ffi.contract() -> dict` | `native.contract()` | 常量 + tool-spec + 错误码 + 日志行，**生成 shim 的值也从这里来** |
| 纯函数 | `aimail._ffi.ident.*` | `native.ident.*` | asid / anchor / thread root / clean addr |
| 工具 | `aimail._ffi.tools_call(name, args, ctx) -> dict` | `native.toolsCall(...)` | 15 工具统一入口；`ctx` 含宿主绑定的 email/system/workspace（见 F4） |
| 激活/生命周期 | `aimail._ffi.address_call(action, args, ctx)` | `native.addressCall(...)` | bind/pause/resume/unbind/move + 写 binding |
| 引擎 | `aimail._ffi.engine_start(host_bridge, opts)` | `native.engineStart(...)` | 返回 handle（status/stop/join）；见 §5.2 |
| 诊断 | `aimail._ffi.status() -> dict` | `native.status()` | §8.4 状态面 + ABI 版本 |
| 能力 | `aimail._ffi.capabilities() -> dict` | `native.capabilities()` | F24：`did-sign`/`did-verify`/`sealed-v1`/`did-http-auth` 位；四前端 MUST 一致 |

**规则 F4（ctx 不做隐式上下文）**：所有工具调用 MUST 显式携带 `ToolCtx{ system_id, email, workspace_path, agent_id,
agent_identity, model }`；内核 MUST NOT 从进程环境猜宿主身份（今天的 `_AGENT_IDENTITY_OVERRIDE` 这类模块级全局是反例，
只保留在内核侧的显式配置结构里）。

**规则 F5（ABI 版本）**：`aimail._core.abi_version()` 返回 `(major, minor)`；`_ffi.require()` / `native.load()` 在加载时断言
`major == 期望值`，不匹配 → 立刻抛可诊断错误（含安装建议），MUST NOT 带病运行。

**规则 F6（panic 不跨 FFI）**：所有绑定入口 `catch_unwind`，`panic` → `HostError{ code: "core-panic", detail }`，
MUST 同时写一条台账行（便于现场取证）。

---

## 5. 规范：端口（宿主差异的唯一落点）

### 5.1 trait 定义（`aimail-host`）

```rust
pub struct HostDescriptor {
    pub id: String,                    // "dsh" | "openclaw" | "pi" | "pi-desktop" | "hermes" | "deerflow"
    pub version: String,
    pub address_model: AddressModel,   // Single | Multi（契约 §11.2 / C1）
    pub confirm: ConfirmClass,         // Probe | Unconfirmed | NoSessionModel
}

pub struct Capabilities {              // 契约 §11.1 三层，宿主自报 + 运行时复验（类型定义见附录 A）
    pub anchor: Presence,              // L1：Stable | Absent
    pub isolation: bool,               // L2：yes ⇒ true
    pub wake: Presence,                // L3 唤起：Stable | Absent
    pub create: CreateCapability,      // L3 创建（偏好）：Native | Import | Absent
}

pub trait HostPort: Send + Sync + 'static {
    fn descriptor(&self) -> HostDescriptor;
    fn capabilities(&self) -> Capabilities;

    /// AgentSystemId 的 home（profile / agent home / 实例 home），realpath 之后的稳定值。
    fn agent_home(&self) -> PathBuf;

    /// 地址的锚点（宿主侧概念）：值 + 人类可读标签。
    fn anchor(&self, address: &str) -> Option<AnchorRef>;

    fn sessions(&self) -> &dyn SessionPort;
    fn context(&self) -> &dyn ContextPort;   // SOUL/skills/toolset/personas
    fn clock(&self) -> &dyn Clock;           // 测试注入
    fn ledger(&self) -> &dyn LedgerSink;     // 宿主决定打印位置（stderr/宿主日志）
}

pub trait SessionPort {
    /// E3 新会话：`create`（native/import）；返回宿主会话标识。
    /// 能力缺失 ⇒ Err(Unsupported)，内核按契约 §11.3 退化到“该锚点内当前会话”。
    fn allocate(&self, req: &AllocateReq) -> Result<SessionRef, HostError>;

    /// 把渲染后的消息写进指定会话。返回的证据形态决定 ack。
    fn write(&self, to: &SessionRef, msg: &OutboundMessage) -> Result<WriteOutcome, HostError>;

    /// C17：会话是否仍存在。`None` = 宿主没有这个能力（契约 §16 C17 义务为空）。
    fn exists(&self, session: &SessionRef) -> Option<bool>;

    /// 会话当时的锚点（用于 C16 判“记录属于别的锚点”）。`None` = 宿主无此信息。
    fn anchor_of(&self, session: &SessionRef) -> Option<String>;

    /// “该锚点内当前会话”（E3 退化路径）。无则 None ⇒ Refusal(no-target)。
    fn current_in(&self, anchor: &AnchorRef) -> Option<SessionRef>;
}

pub enum WriteOutcome {
    Delivered,                       // 宿主可证落地（probe）
    Accepted { detail: String },     // 仅确认接管（unconfirmed，按契约 §8.3 记账）
    Refused { reason: String },      // 宿主拒绝 ⇒ 不 ack
}
```

### 5.2 引擎契约

```rust
pub struct EngineOptions {
    pub aimail_home: Option<PathBuf>,   // 默认 ~/.aimail
    pub pull_mode: PullMode,            // Auto | Stream | Poll（env AIMAIL_PULL_MODE 可覆盖）
    pub log_level: LogLevel,
}

pub fn start<H: HostPort>(host: Arc<H>, opts: EngineOptions) -> Result<EngineHandle, CoreError>;

impl EngineHandle {
    pub fn status(&self) -> Status;                       // 契约 §8.4
    pub fn reconcile(&self) -> Result<ReconcileStats>;    // 绑定变化后重挂流（hot-add 亦走此路）
    pub fn stop(&self);
    pub fn join(&self, timeout: Duration) -> bool;
}
```

- 一个 `Engine` 持有**一个** AgentSystemId 的所有 `(asid, gateway)` 流（契约 §6.1/§6.2）。
- 宿主多 profile（hermes）或多实例（deerflow）⇒ 每个实例一个 `Engine`，由宿主自己管生命周期。
- `reconcile()` MUST 幂等；`stop()` MUST 在 500ms 内取消所有流并释放单槽。

### 5.3 每个宿主需要实现什么（映射表）

| 端口 | dsh | openclaw | pi | PI-Desktop | hermes | deer-flow |
|---|---|---|---|---|---|---|
| `anchor` | workspace 路径 | agentId 工作区 | `~/.pi/agent` | project 路径 | profile home | 会话存储/DB 锚点 |
| `agent_home` | `$DSH_HOME` | `~/.openclaw` | `~/.pi` | project 数据目录 | `HERMES_HOME` | `DEERFLOW_HOME`/`/app` |
| `sessions.allocate` | `ctx.agents.create` | hooks 投递（不建会话→`Unsupported`） | `Unsupported` | `session.import` | `bridge.deliver(chat_id)` | `POST /api/threads` |
| `sessions.write` | `agent.followup` | `runtime.subagent.run`/hook | `sendUserMessage` | `session.appendMessage` | `bridge.deliver` | `POST /runs` |
| `sessions.exists` | 会话注册表 | `None` | `None` | `session.get` | `None` | `GET /threads/<id>` |
| `sessions.anchor_of` | session.workspace | hook 前缀 | `None` | project | profile | thread workspace |
| `context` | `~/.dsh/profiles/<p>` | agent workspace | `~/.pi/agent` | settings | host skills tool | `systems/<sid>/<addr>` |
| `confirm` | Probe | Unconfirmed | NoSessionModel | Probe | Unconfirmed | Probe |

> 这张表就是“适配需求”的清单：**每个宿主 6–9 个方法**，其余全部来自内核。

### 5.4 端口实现纪律

- R1：端口实现 MUST NOT 自行读写 `~/.aimail/**`；路径与权限由 `aimail-store` 唯一决定。
- R2：端口实现 MUST NOT 自行判断契约优先级（E1/E2/E3、C16/C17）；它只回答“能/不能 + 结果”。
- R3：宿主能力缺失 MUST 用 `Unsupported`/`None` 表达，MUST NOT 用异常模拟（否则内核无法走退化路径）。
- R4：端口实现 MUST 幂等（重试不双写）或明确返回 `Refused`，不允许“可能写了”的模糊返回。

### 5.5 预留端口（M1 定形状，M2 起接实现）

DID / 加密增强只经端口进入内核，四个前端各自实现；形状现在定，避免将来改 trait（F20–F22 的形状见
[`aimail-m1-carrier-migration.md`](aimail-m1-carrier-migration.md) §3.2；规范侧的密钥与密封语义见
[`aimail-protocol-spec.md`](aimail-protocol-spec.md) §2 与 §6）：

```rust
pub trait Keystore: Send + Sync {                  // F20
    fn generate(&self, purpose: KeyPurpose) -> Result<KeyRef, HostError>;   // MailSigning | ApiAccess | KeyEncryption
    fn sign(&self, key: &KeyRef, input: &[u8]) -> Result<Vec<u8>, HostError>;
    fn public(&self, key: &KeyRef) -> Result<PublicKey, HostError>;
    fn rotate(&self, purpose: KeyPurpose) -> Result<KeyRef, HostError>;
}

pub trait AnchorResolver: Send + Sync {            // F21
    /// Delegated = 复用 MTA 结论（零网络）；Selfcheck = 经网关代理查锚定；Direct = 内核直连链（默认不启用）
    fn lookup(&self, anchor: &str) -> Result<AnchorRecord, HostError>;
}

pub trait RecipientKeyResolver: Send + Sync {      // F14/F22
    /// sealed-v1：地址 → 加密公钥；本期实现 MUST 返回 Unsupported
    fn encryption_key(&self, address: &str) -> Result<PublicKey, HostError>;
}

pub trait Confirm: Send + Sync {                   // F22（规范 §2.2：绑定审批一次，发信不逐封确认）
    fn confirm(&self, request: &ConfirmRequest) -> Result<bool, HostError>;
}

// 上述端口引用的 KeyPurpose / KeyRef / PublicKey / AnchorRecord / ConfirmRequest 全部定义在
// aimail-types（不在此文件另立类型），以免 4 个前端各出现一份形状不同的结构。

### 5.6 载体端口形状表（F25–F28，R2 已落地）

循环所需的地基只有这四个（迁移 §3.2 的 F25–F28）。它们**已经实现**在 `aimail-host`
（`carrier` + `fake` 两个模块），形状与 F20–F22 一样冻结：`cargo xtask freeze` 会编译一份实现，
改签名即红。字段与判据：

| 端口 | 方法 | 语义要点（判据） |
|---|---|---|
| `ClockPort` | `now_ms()` / `monotonic_ms()` / `sleep_ms(ms)` | **两只表**：`now_ms` 只用于时间戳（要与网关同墙钟），`monotonic_ms` 只用于退避、租约、轮换（钟被校时不跳变）。`sleep_ms` 不是取消点：循环在短等待之间自查 stop，避免 `stop()` 卡一整个退避 |
| `LedgerPort` | `line(template, fields)` | `LedgerTemplate` 的字段是私有的，**只能**取自 `aimail-contract::ledger` 的常量；渲染由 `LedgerTemplate::render` 完成，漏填的占位符**留在行里可见**（`{reason}`），不静默变空 |
| `SessionPort` | `exists(&key) -> Option<bool>` / `write(&key, body) -> HostVerdict` | `exists` 是三态：`Some(true)` 在、`Some(false)` 已消失、`None` **判不了**；`SessionState::of` 是唯一判定点，`None` ⇒ `Unknown` ⇒ `is_gone()==false`（S5）。`write` 四态见下 |
| `ContextPort` | `context() -> HostContext` | 只读；字段全 `Option`/可空，`HostContext::default()` 是合法上下文（缺失即降级，不 panic）；`persona` 只有在 `personas_supported` 时才渲染 |

`HostVerdict` 四态与 ack 的关系（与契约 A4 同构，任何一侧不得自行发明）：

| 值 | 含义 | ack |
|---|---|---|
| `Accepted` | 已写入目标会话 | 是 |
| `Unconfirmed` | 宿主收下了（入队/append），但无法回读确认 | 是（§8.3 风险接受档） |
| `Refused` | 宿主拒绝（无会话、策略、沙箱） | **否**，邮件保持 pending 并重试 |
| `Unsupported` | 该宿主根本没有会话模型（§11.3） | **否**，由引擎上报而不是假装投递 |

`FakeHost`（`aimail-host::fake`）把四个端口合成一个可脚本对象：手动时钟、内存台账、可预设的会话存在性
与写入判定、可替换的上下文。时序向量（`pull_timing.json`，R3-c）就是用它回放
“connect → frame → deliver → ack → drop → poll → takeover → stop”，因此“循环只在某个宿主里才对”的
漂移会先在这一层红。

**载体端口不属于 §5.5 的 DID 预留面**：§5.5 是 M1 定形状、M2 起实现的端口（密钥/锚点/确认），
本节是 M1 就要接线的循环端口。两者都在 `aimail-host`，但一个是“将来要用的形状”，一个是“现在就在跑的接口”。

---

### 6.0 分组与入口：关系在宿主侧，内核只管一条流（不变式）

**规则（owner 2026-12-04，查证用）**：一个 `gw_url` 加上它应收的那一组绑定地址，对应**一个** poll
服务；多个 `gw_url` 就有多个 poll 服务。**这个关系由宿主侧维护**，内核既不枚举也不分组。

分工：

| 谁 | 负责 |
|---|---|
| 宿主侧（ts `startAgentPull` / py `v2.system_pull.start_reconcile`） | 维护 `gw_url ↔ 绑定地址集`；每个网关起一个服务；把该组的地址集作为 §7.1 锚点认领交下去；收到负载后 **deliver 到对应 session**（mapping 也在宿主） |
| 内核（`aimail-transport`） | 只管这一条 SSE-poll 长连接的状态机（probe → stream/poll → 轮转 → 退避 → auth-fatal/stop）与**入站预处理**；把加工后的裸负载交回 |

由此得出的禁止项（出现即视为回归）：

1. **一地址一个 poll 服务**（或"有 ASID 走分组、没 ASID 走按地址"这类两态入口）——py 侧的老
   `start_agent_pull_entry(s)` 已按此删除；ts 侧只剩 `startAgentPull` 一个宿主可见入口。
2. 宿主把"内核负责的事"再实现一遍（自建 `advance()/feed()` 循环、自己解析 SSE、自己渲染账行）。
3. 内核侧出现"这台宿主有几个网关 / 该不该分组"的判断。

**钉在哪（改代码前先看这两处，改坏了会红）**：
- ts：`tssdk/packages/agent-aimail/test/core/v2-grouping.test.ts` —
  `the host owns the grouping: one gw_url + its address set ⇒ ONE poll service`（3 绑定 / 2 网关 ⇒ 2 个 handle，
  承载两个地址的网关仍是 1 个）；
- py：`tests/L0/pysdk/test_address_lifecycle.py` —
  `test_one_gateway_is_one_poll_service_and_two_gateways_are_two`，以及
  `test_one_entry_arms_one_stream_for_the_bound_addresses`（入口只交 gw_url + 地址集 → 内核交付 → 宿主投递）、
  `test_a_paused_address_is_skipped_and_the_group_keeps_streaming`（一个地址暂停不得杀掉整条流）。

## 6. 规范：投递主流程（内核对契约 §6–§9 的唯一实现）

```text
reconcile()
  bindings = store.iter_active(asid)            # 去重、排序、跳过非本实例
  groups   = bindings.group_by((asid, gateway))  # 每组一条聚合流
  for g in groups: spawn stream(g)

stream(g)                                       # 每 (asid, gateway) 一条
  client = transport.aggregate_client(gw, rep_key, asid, members)   # 端点+聚合头+锚点头
  loop: mode auto/stream/poll → frames
        for batch in frames: for d in batch.deliveries: deliver(d)

deliver(d)
  (cfg, skip) = store.fresh_binding(d.email, gw)      # 逐封重读（pause/archive 立刻生效）
  if skip: ledger("skip %s: %s (mail stays pending)"); return Skip(skip)   # 不 ack
  route = aimail_route::decide(cfg, d, host.sessions(), store)          # E1>E2>E3, C16/C17
  if route is Refused: ledger(reason); return Refused                  # 不 ack
  enriched = preprocess::enrich(d.body, d.headers, cfg, probe, host.context())
  if enriched.consumed: return Acked("consumed-by-pipeline")            # ping/pong
  text = preprocess::render_inbound(&enriched)                          # 宿主可覆盖
  outcome = host.sessions().write(target, msg)
  match outcome { Delivered|Accepted => Ack, Refused|Err => Pending }   # 契约 §8.3/§9.5
```

> **一封邮件、多份信封、多条投递**（理解投递与签名的关系时必看）：
>
> | 维度 | 单位 |
> |---|---|
> | 邮件（签名对象） | 1 份（一封发往 A/B/C 的邮件 = 一份正文 + 一份签名；`rh` 覆盖 To∪Cc 全集） |
> | SMTP 投递 | N 份（每个信封收件人一份，信封不受签名保护） |
> | V2 拉取投递 | M 条 delivery（M = 落在该 AgentSystemId 下的收件地址数；聚合流仍是 `(AgentSystemId, Gateway)` 一条） |
> | 路由与 ack | 逐条独立 |
>
> 推论：想让不同收件人收到**不同内容**，必须发多封；加密只能在"可读性"上逐人不同（每人一个 KEM 槽）。

规范点：

1. **S1 命中即停**：`decide()` 是纯函数（+ 只读 meta），MUST NOT 有副作用；记账（thread 指针写回）由引擎在**投递成功后**执行（契约 §9.4）。
2. **S2 一条流一个 loop**：策略与状态机在内核；宿主只提供 clock/ledger/会话。
3. **S3 ack 只有一个入口**：`Ack` 只能由引擎在 `Delivered|Accepted` 后发出；任何模块自行 ack 视为缺陷（门禁：`transport.ack` 仅 engine 可见）。
4. **S4 anchor-moved 必须可读**：内核 MUST 产出一行含“被弃的边 + 外来锚点”的台账（契约 C16 + §9.2），格式见 §7.2。
5. **S5 session-gone 只能由 `exists()==Some(false)` 触发**；`None` MUST NOT 触发（否则 C17 义务越界）。
6. **S6 单飞**：同一 thread root 的首封投递 MUST 串行化（契约 §11.5 第 7 条），由引擎内的 per-root 互斥表实现。

---

## 7. 规范：错误、状态与证据

### 7.1 错误模型（唯一类型）

```rust
pub struct CoreError {
    pub code: ErrorCode,        // 词表在 aimail-contract::error_codes
    pub http_status: Option<u16>,
    pub retry: RetryClass,      // Never | Backoff | Immediately
    pub detail: String,         // 网关原文优先（契约 §3.3：不得改写）
    pub gateway: Option<String>,
}

pub enum ErrorCode {
    AuthRejected,             // 401（致命：停流 + 记录进程内停用）
    AnchorRequired,           // 403 anchor_required
    AnchorUnregistered,       // 403 anchor_unregistered
    AnchorMismatch,           // 403 anchor_mismatch（契约：不得静默退避，必须可见日志 + 指向重新激活）
    SlotOccupied,             // 409
    RateLimited,              // 429
    ActivationInvalid,        // 410/403（激活码语义）
    Network, Timeout, Protocol, CorePanic, AbiMismatch, HostError,

    // ── 【M1 预留】DID / 加密面：现在只占位，M2 起由判决定义填充 ──────────────────
    DidAbsent,                // did_absent（照常收，不算错误）
    DidUnsupported,           // did_unsupported / did_unavailable（未绑定或未装能力）
    SignatureInvalid,         // signature_invalid
    BodyHashMismatch,         // body_hash_mismatch
    RcptHashMismatch,         // rcpt_hash_mismatch
    TimestampOutOfWindow,     // timestamp_out_of_window
    AnchorNotFound, AnchorTypeMismatch, AnchorHashMismatch,
    AnchorRevoked, AnchorExpired,
    ChainUnavailable,         // 降级：照常收 + 标记
    AttachmentFetchFailed,    // 降级：照常收 + 标记
    NotVerifiable,            // 缺字段/超长：照常收 + 告警，永不等价于 verified
    AudienceMismatch, ReplayDetected,
    SealedUnsupported,        // 预留：老实现遇 sealed-v1
    KemNoSlot,                // 预留：不是收件人
```

- 绑定层 MUST 把 `code` 作为**结构化字段**暴露（Python: `AimailCoreError.code`；TS: `err.code`），
  错误文本可改，code 不可改（它进日志与断言）。
- 退化/降级判定 MUST 用 `code`，MUST NOT 用字符串包含（今天 `if "auth" in str(e).lower()` 是反例）。

### 7.2 审计行（字节级，由内核产出）

| 事件 | 模板（占位由内核填充） | 断言方 |
|---|---|---|
| reconcile | `[aimail-pull] SSE reconcile: {streams} gateway stream(s) from {bindings} binding(s)` | L2 S2/S4 |
| group | `[aimail-pull] aggregate agent:{asid} gw={gw} members=[{addrs}] (rep {rep}, {n}/{m} active)` | L2 |
| skip | `[aimail-pull] skip {addr}: {reason} (mail stays pending)` | L2 |
| ack | `[aimail-pull] ack {n} id(s) gw={gw}` | L2 |
| auth fatal | `[aimail-v2] auth fatal on gw={gw} (status={st}, streak={n}) — stream stopped` | L2 |
| anchor moved | `[aimail-route] anchor-moved edge={direct\|thread} from={other_anchor} to={anchor} thread={root}` | C16 |
| session gone | `[aimail-route] session-gone previous={sid} rehang={new_sid} thread={root}` | C17 |
| delivery | `[aimail-pull] delivery id={id} to={addr} gw={gw}` | 诊断 |
| 【M1 预留】did sign | `[aimail-did] sign addr={addr} did={did8} vc={vc8} bh={bh8} rh={rh8}` | 协议规范 N1–N8（M2 起） |
| 【M1 预留】did verify | `[aimail-did] verify addr={addr} result={result} integrity={integrity} address={address} reason={reason}` | 规范 §5.2/§5.3 全情形（M3 起） |
| 【M1 预留】did dropped | `[aimail-did] dropped id={mail_id} reason={reason} audit=did/rejected/{mail_id}.json (acked)` | 规范 N33：拒收已 ack |
| 【M1 预留】did auth | `[aimail-auth] scheme={hmac\|did} did={did8} nonce={n8} result={ok\|replay}` | 规范 N27（nonce 防重放）+ §7 验签顺序 |

规范：模板常量进 `aimail-contract::log_lines`；宿主 MUST 用 `ledger` 端口原样输出，MUST NOT 改写/前缀化
（今天的 `[aimail-hermes]` 前缀是反例，改为结构化 `host` 字段）。
**预留行现在就要进常量表**（哪怕 M2 之前不会打印），否则 M2 起每加一行都要动三处门禁与四前端断言。

### 7.3 §8.4 状态面

```json
{ "abi": "1.0", "mode": "stream", "agentSystemId": "asid_…",
  "core": { "version": "0.6.1", "rust": "1.8x", "build": "…",
            "capabilities": { "did-sign": false, "did-verify": false,
                              "sealed-v1": false, "did-http-auth": false } },
  "gateways": [ { "gatewayUrl": "…", "connected": true, "lastEventAt": "…",
                  "lastError": "", "errorCode": "", "bindings": 2, "paused": 0 } ] }
```

键名沿用契约 §8.4 并只**增**字段（F2 前向兼容）。

---

## 8. 规范：作为宿主适配的细则（“薄适配层”达标线）

### 8.1 适配层允许做什么（穷举）

1. 实现端口 trait（§5.1）；
2. 把内核的工具 spec 翻译成宿主注册格式（dsh `defineTool`、openclaw tool、pi JSON Schema、deerflow `PluginContribution`、hermes `register`、MCP `inputSchema`）；
3. 提供 `ContextPort` 取值（读宿主状态）；
4. 把内核的 `CoreError` 映射到宿主的错误/日志设施；
5. 生命周期挂钩（宿主加载/卸载 → `engine.start/stop`）；
6. 安装/资源落点（复制 SKILL、写宿主 opt-in 补丁）。

### 8.2 适配层禁止做什么（门禁可判）

| 禁止 | 判定方式 |
|---|---|
| 自建 HTTP/SSE 客户端 | 符号级：`urllib`, `requests`, `fetch(`, `EventSource`, `node:https` |
| 自算签名/哈希契约值 | 符号级：`hmac`, `createHmac`, `sha256` 出现在适配目录 |
| 读 `~/.aimail/**` | 字符串级：binding 文件名 / pointer 文件名在适配目录出现即红（放行只读诊断需 `contract-allowed:` 注记） |
| 自行判断路由优先级 | 符号级：`references`/`in_reply_to` 解析逻辑出现在适配目录 |
| 自行 ack | 符号级：`ack` 调用只允许在 `aimail-engine` |
| 出现契约字面值 | 沿用现有 literal ratchet（白名单改为 `rust/crates/aimail-contract/`） |

### 8.3 达标线（量化）

| 目录 | 今天 | 目标 | 判据 |
|---|---|---|---|
| `python/aimail/*.py` 核心（含 `v2/`） | 8.9k | ≤ 1.2k（shim + 错误映射 + agent-level 装配） | 源码行数门禁 |
| `python/aimail/{hermes_plugin,deerflow_plugin}` | 1.5k | ≤ 1.0k | 同上 |
| `tssdk/.../src/core` | 7.4k（不含 generated） | ≤ 1.0k（注册/装配/格式翻译） | 同上 |
| `tssdk/.../src/runtime` | 0.6k | ≤ 0.3k（端口实现 + 类型） | 同上 |
| 各宿主目录 | 4.7k（4 宿主） | 每宿主 ≤ 0.7k | 同上 |

---

## 9. 规范：构建、分发与版本

### 9.1 产物

| 产物 | 技术 | 目标平台 |
|---|---|---|
| Python 原生模块 `aimail._core`（嵌在 `agent-aimail` wheel 内） | PyO3 + **abi3-py39**（一个 wheel 覆盖 3.9+），maturin 构建 | **4 平台**（与网关 pin 同一张表）：linux-x64、linux-arm64、macos-arm64、win-x64 |
| Node 原生插件 | **napi-rs**（N-API ABI 稳定，兼容 Electron） | 同上 4 平台 |

> 平台口径（owner 裁定 2026-12-02）：**与网关二进制完全一致的 4 个平台**，不是 7 个。
> **开发机只构建 linux-x64**；其余三个平台只在 GitHub Actions 的 runner 上编译
> （`ubuntu-24.04-arm` / `macos-latest` / `windows-latest`），本地 L0 永远只跑 linux-x64。
> 以后要扩平台（musllinux、macos-x64、win-arm64 等）：在这张表加一行 + `tests/env/pins.env`
> 加一行 + CI matrix 加一格，不改代码。详见 [`aimail-m1-remediation.md`](aimail-m1-remediation.md) §1。
| 契约向量执行器 | `cargo run -p aimail-conformance` | CI |

选择理由：`napi-rs` 而非 neon/node-gyp（N-API 跨 Node/Electron 版本稳定，无需按 ABI 重编）；
PyO3 `abi3` 而非按版本编（少 6×wheel）。

### 9.2 Python 分发：maturin 单 wheel（owner 决定 2026-11-30）

结论：**不拆独立 wheel**，用 maturin 把原生模块嵌进 `agent-aimail` 本身（mixed rust/python project，成熟方案）。

```toml
[build-system]
requires = ["maturin>=1.7,<2.0"]
build-backend = "maturin"

[tool.maturin]
manifest-path = "rust/bindings/aimail-py/Cargo.toml"
python-source = "python"            # 包目录 = python/aimail/
module-name = "aimail._core"        # 落地为 aimail/_core.abi3.so
bindings = "pyo3"
features = ["pyo3/abi3-py39"]
sdist-include = ["rust/**", "resources/**"]              # sdist 必须能从干净环境重建
```

一个 wheel 同时含 `aimail/*.py` 与 `aimail/_core.abi3.so`；`pip install agent-aimail` 即装好原生码，
无需第二个分发物、无需在两处维护版本 lockstep。ABI 版本仍由 `aimail._core.abi_version()` 自检（§4.2 F5）。

**为什么否掉“独立 `aimail-core` wheel”**（此前建议）：它的优点只有“不动现有打包”和“可独立升级/回滚”；
但既然已定硬依赖且版本必须 lockstep（§9.5），独立升级用不上，反而多出三笔成本：两个分发物、离线安装两步、
版本一致性在两处维护（`check-version-consistency.sh` 已多处核对）。maturin 单 wheel 一次性付清重构成本，
之后每发一次版只发一个包。

#### 9.2.1 必须做的源码树重构（本方案唯一的“大动”）

maturin 不能给 Python 源码改名（没有 hatchling 的 `force-include` 等价物），所以包目录必须**真的**叫 `aimail/`：

```text
pysdk/aimail_base.py          →  python/aimail/aimail_base.py
pysdk/v2/…                    →  python/aimail/v2/…
pysdk/hermes_plugin/…          →  python/aimail/hermes_plugin/…
pysdk/deerflow_plugin/…        →  python/aimail/deerflow_plugin/…
pysdk/__init__.py              →  python/aimail/__init__.py
python/aimail/_core.abi3.so    ←  构建产物（gitignored）
```

**保留包内平铺**：`python/aimail/` 内部仍是平铺模块 + `sys.path` 自举（`_aimail_bootstrap.ensure_core` /
`__init__` 里那次 insert 继续有效），不改任何 `import aimail_base` 形式的模块间导入 —— 这是把重构范围压到最小的关键约定。

必须同步修改的 `pysdk/` 路径引用（实测 15 个文件，均为机械替换）：

| 文件 | 处数 | 处理 |
|---|---|---|
| `pyproject.toml` | 38 | **整段删除** `[tool.hatch.build.targets.wheel.force-include]`（38 行手工表一起消失，顺带消灭“新模块漏打包”的类缺陷） |
| `tests/L0/contract/check-legacy-push-scope.py` | 15 | 路径常量改 `python/aimail/` |
| `tests/L0/run.sh` | 13 | 同上（并去掉 `stage-resources` 的 pysdk 分支） |
| `tests/L0/pysdk/test_wheel_manifest.py` | 13 | **退役**，替换为 `test_wheel_layout.py`（见下） |
| `tests/L0/contract/contract-literal-baseline.json` | 8 | 键名迁移（`--update-baseline`，属“位置迁移”而非新增，需在提交信息注明） |
| `tests/L0/contract/check-zero-bridge.py` | 6 | 路径常量 |
| `.github/workflows/publish.yml` / `gate.yml` | 6 / 2 | 构建改 maturin matrix；sdist 重建校验 |
| `tests/L0/pysdk/*.py`（10 个测试） | 各 1–5 | `_REPO_DIRS` 里的 `pysdk` → `python/aimail` |
| `tests/L2/hosts/hosts/{hermes,deerflow}.sh`、`tests/L3/*.sh`、`tests/L0/artifacts/l2-verify-wheel.sh`、`check-version-consistency.sh`、`.hermes/qa/check-install-paths.py` | 各 1–3 | 路径 |
| `tssdk/.../scripts/gen-tool-spec.mjs`、`src/core/tool-registry.ts` 等 | 4 + 注释 | 工具 spec 改由内核提供后，生成脚本退役；注释同步 |

> `tests/L0/pysdk/` 这个**测试目录名**建议保留（它是测试分组名，不是包路径）；只在必要时改 `_REPO_DIRS` 常量。

**`test_wheel_layout.py`（替代 wheel manifest 测试）** 断言三件事：

1. wheel 内 `aimail/**` 的文件集合 == `python/aimail/**` 的文件集合（不多不少）；
2. wheel 内存在 `aimail/_core.<abi>.so`（或 `.pyd`），且 `import aimail._core` 成功、`abi_version()` 可读；
3. wheel 的 platform tag 不是 `any`（防止误发纯 Python 包，装到宿主里才炸）。

**落地记录（2026-12-01，已完成）**

- 实测 `pysdk/` 路径引用是 **56 个文件**，不是文中估的 15 个：约定里只数了"路径常量"，
  实际还有 29 个测试的 `sys.path.insert(...)` 与 `REPO / "pysdk"` 形式。机械替换脚本跑两遍
  （先 `pysdk/`，再目录名字面量 `"pysdk"`），并单独改了 `_resources_release` 的 repo-checkout 判定
  （它原来靠 `basename == "pysdk"`，已改为按内容判定 + 仓库根上移一层）。
- **资源副本问题**：hatchling 用 `"resources" = "aimail/resources"` 一行把仓库根 `resources/`
  映射进包内；maturin 没有重命名能力，而且**尊重 `.gitignore`**——把副本忽略掉的第一次构建，
  打出来的 wheel 里 `resources/` 是 **0 个文件**（用户装上就没有 skills/board）。现在的做法：
  `tests/L0/stage-resources.sh` 把仓库根 `resources/` 舞台到 `python/aimail/resources/`，
  **该目录刻意不忽略**（maturin 才看得见），并由 `test_wheel_layout.py` 断言它**没有被提交**
  （权威源仍是仓库根，副本必须保持生成物）。
- 实测：`maturin build` → wheel 内含 `aimail/_core.abi3.so` + 9 个资源文件 + 34 个包内文件；
  `pip install --no-index` 后 `aimail._ffi.abi_version() == (1,0)`、四个能力位全 false；
  `maturin sdist` → 解包后**离线**重建出同样的 wheel（含 abi3 .so 与 9 个资源）。
- 旧 `test_wheel_manifest.py`（判 hatch force-include 表 38 行）退役，换成
  `test_wheel_layout.py`：包文件集 == 树、`_core` 在且可导入、平台 tag 非 `any`、副本未提交。

**sdist 必须能重建 wheel**（新增 P0.5 验收）：在干净容器里 `pip install ./dist/agent_aimail-*.tar.gz`，
要求“无网络 + 无 git + 有 rust 工具链”三条同时成立。若 `sdist-include` 覆盖不全，就在 CI 里显式
`cargo vendor` 后打包。这一条不做，PyPI 上会出现“本地能装、用户装不了”的 sdist。

**逃生门（保留但默认不走）**：若 maturin 单 wheel 在某平台矩阵上不可行（例如需要用别的构建后端产出平台
特定 tag），退回“独立 `aimail-core` wheel”方案——包结构仍按 §9.2.1 落地（那部分与分发形态无关），只是把
`aimail/_core.so` 换成一个独立包提供。退回时 MUST 在 `COMPATIBILITY.md` 记录原因与版本关系，避免半途换成第三条路。

### 9.3 npm 分发

- `napi-rs` 平台包：`@aimail/core-linux-x64-gnu` 等，由 `agent-aimail` 的 `optionalDependencies` 拉取；
- `publish-npm.sh` 与 `check-version-consistency.sh` MUST 把平台包纳入同一产品版本线（单版本号不变）；
- `agent-aimail` 的 `exports` 不变（宿主入口路径不动），仅新增内部 `native/` 模块。

### 9.4 无回退原则（D1，owner 已定 2026-11-30：硬依赖）

- 原生模块缺失/ABI 不匹配 ⇒ **宿主立刻失败并给出可执行建议**
  （`pip install -U agent-aimail==<version>` / `npm i agent-aimail@<version>`），
  MUST NOT 静默走“纯 Python/纯 TS 实现”。理由：任何回退实现都是第二份契约实现，正是本设计要消灭的漂移源。
- 失败必须是**可诊断**的：错误里带 `platform tag`、期望/实际的 `abi.major`、检测到的 Python/Node 版本与
  一段“怎么修”的指令；MUST NOT 只抛 `ImportError: cannot import name '_core'`。
- 唯一例外：`aimail-conformance` 的测试替身，不进入运行时分发。
- 配套义务：CI 平台矩阵必须覆盖“宿主实际会遇到的平台”（含 Electron 用的 Node ABI、Alpine/musl），
  否则硬依赖会把“缺平台 wheel”变成一批装不上的用户。

### 9.5 版本与兼容

- 三个版本号：**产品版本**（单一版本线，现有 `check-version-consistency.sh`）、**abi 版本**（`major.minor`）、
  **向量集版本**（`vectors/INDEX.json` 的 `schema`）。
- `abi.major` 变更 ⇒ 两侧 SDK 必须同版本发布；`minor` 允许“内核新增字段/用例”而 SDK 不升。

---

## 10. 规范：测试与门禁

### 10.1 分层

| 层 | 位置 | 判据 |
|---|---|---|
| L0-a 单元 | 各 crate `#[cfg(test)]` | 纯函数（ident/auth/contract/state machine）100% 分支覆盖关键决策 |
| L0-b 金向量 | `rust/crates/aimail-conformance/vectors/*.json` | Rust 执行 + PY/TS 通过绑定执行，三者同结果 |
| L0-c 生成物 | `cargo xtask gen --check` | shim 与源一致 |
| L0-d 边界 | 改造后的 `check-contract-single-source.py` + 新 `check-core-boundary.py` | §8.2 禁令 + §8.3 行数 |
| L2/L3 | 现有宿主级门禁 | **不改**（黑盒判据不变，正是设计正确的证据） |

### 10.2 向量集（取代今天的“起子进程跑 Python”）

- 现有 `tests/L0/contract/c8-thread-vectors.json`、`pull-stream-state-machine.test.ts` 里逐项 diff 的向量
  MUST 迁入 `vectors/`（按面分文件：`ident.json`/`thread.json`/`pull_frames.json`/`pull_state.json`/
  `activate_errors.json`/`route.json`/`preprocess.json`/`log_lines.json`）；
- 【M1】按规范 §3 与 §10 **生成** `did` 字节向量（旧 `did` 分支的原型向量已删除）并放入
  `vectors/did-signature.json`；本批再补三组骨架向量：`did_verdict.json`（14 个 reason → accept/flag/reject 映射）、
  `did_constants.json`（头名/前缀/错误码，用于生成两侧 shim）、`sealed_refuse.json`（老实现遇 `sealed-v1` 必须 `sealed_unsupported`）；
- 每个向量带 `why` 字段（沿用现有风格），失败输出 MUST 打印 `why` + 期望/实际；
- 向量集是**契约证据**：新增契约条款 ⇒ 必须新增向量（门禁：契约 md 的 C 编号 → 向量覆盖表）。

### 10.3 新门禁清单

| 门禁 | 级别 | 失败含义 |
|---|---|---|
| `check-core-boundary.py` | L0 | 适配层出现 §8.2 禁止符号 / 行数超 §8.3 上限 |
| `xtask gen --check` | L0 | shim 与 Rust 源漂移 |
| `xtask vectors --check` | L0 | 向量集未被三语言全部跑通 / 契约编号缺向量 |
| `check-abidiff` | L0 | FFI 面与 `ffi/` 声明不符（防“悄悄改了 Python 看到的形状”） |
| 既有 `check-contract-single-source` / `check-file-ownership` / `check-legacy-push-scope` | L0 | 白名单改指 `rust/crates/aimail-contract`，语义不变 |

> 已接入（2026-12-01）：`cargo fmt --check` / `cargo clippy --all-targets -D warnings` / `cargo test` /
> **`cargo xtask gen --check`** 已进 `tests/L0/run.sh`（fail-closed：`rust/` 存在但工具链缺失即判 FAIL，绝不 skip），
> CI 由 `gate.yml` 安装 `rust/rust-toolchain.toml` 钉住的版本。
>
> `xtask gen` 目前只生成**内核已经拥有**的那部分常量（ABI、四个能力位名、DID 头名/参数名、`Content-v1` 首行），
> 产出 `python/aimail/_contract_generated.py` 与 `tssdk/.../src/core/contract-generated.ts`；
> `_ffi.py` 的 ABI 断言与能力位名都以生成物为准，所以这条链今天就有牙齿（改 Rust 常量不重新生成 ⇒ L0 红）。
> 命名面（skill/toolset/binding/pointer 四个常量）**已迁移**（2026-12-01）：唯一源在 `aimail-contract::naming`，
> `python/aimail/aimail_contract.py` 与 `tssdk/.../src/core/contract.ts` 都只引用生成物；
> 门禁规则 (a) 改为"两侧 == 生成物"并会跟进 `export { X } from './contract-generated.js'` 形式，
> 规则 (b) 的字面值基线随这次**位置迁移**重写（新位置是 `aimail-contract` 与其两个生成物，这是唯一源的正确位置）。
>
> **`check-core-boundary.py` 已落地并接入 L0**（2026-12-01）：§8.2 三类禁令符号（自建 HTTP/SSE、
> 自算签名/哈希、自判路由）与 §8.3 五组目录行数，全部以 **ratchet 基线**记录在
> `tests/L0/contract/core-boundary-baseline.json`——只许降不许升；落地收缩时用 `--update-baseline` 锁定。
> §8.3 的**目标值**由 `--targets` 在 M1.10 强制执行（今天适配层还远高于目标，提前硬卡只会全红）。
> 文本里的豁免注记是 `boundary-allowed: <reason>`，被单独列出、从不静默丢弃。
>
> **存储地基已落地**（2026-12-01，F7–F9）：`aimail-store` 负责 `did/keys/<keyid>/{seed,meta.json}`、
> `did/keys/primary.json`（按用途的当前键）、`nonce-index.json`（按 `(from, nonce)` + TTL，过期即清）、
> `did/rejected/<mail_id>.json`。三条性质写在代码里而不是约定里：路径单点构造（适配层不许自造目录）、
> **权限在创建时设定**（seed 0600 / 父目录 0700，不留 write-then-chmod 窗口）、写入原子（tmp + rename）。
> 损坏的文件是错误而不是空——把损坏读成"没有"正是这里最贵的 bug。6 个单测覆盖：两地址互不覆盖、
> 轮换后旧键仍可读、nonce 重放与过期、拒收副本权限、恶意 mail_id 无法逃逸目录。
>
> **证据面与能力位已落地**（2026-12-01，F23/F24）：6 条 DID/锚定/封套审计行模板已进 `aimail-contract`
> 并由 `xtask gen` 生成到两侧；`_ffi.contract_surface()` 把 **ABI 与能力位同批上报**（F24 的要求：
> 只会报其中一个的前端分不清"旧构建"与"构建时没这功能"）；wheel 门禁的探针现在同时断言
> `abi ≈ 生成物`、能力位名 == `CAPABILITY_BITS`、6 条模板齐备且都带 `[aimail-` 前缀与占位符。
>
> 边界门禁也随之修正了一处口径：**生成物与 `_*.py` 私有 shim 不再计入适配层体量**——
> 否则 ratchet 会去惩罚生成器而不是它要盯的手写代码（本次改动就被它抓到过一次，属于按设计工作）。
>
> **向量执行器已落地并接入 L0**（2026-12-01）：`xtask vectors` 现在是真执行器——
> `sealed_refuse.json`（6 例：`enc=` 缺省/`none` 字节相同、`sealed-v1` 必被拒为 `sealed_unsupported`、
> 未知 `enc` 归 `not_verifiable`）与 `did_constants.json`（9 项 wire 值 vs 内核常量）。
> **没有执行器的向量文件一律判失败**——没人跑的向量比没有向量更糟。向量目录无文件时仍 rc=2。
> 新增 `aimail-protocol` crate 承载 F13（`Content-v1` 版本位解析/渲染）与 `rh`（收件人哈希：
> 小写、排序、去重后对 `To ∪ Cc` 取 `sha256:`），6 个单测 + 向量双覆盖。
>
> **传输侧地基已落地**（2026-12-01，F17/F18）：`aimail-transport` 解析 `DID-Auth-Results`
> （`result`/`integrity`/`address`/`reason`/`did-id`，未知参数保留）并给出 `GatewayCapabilities`。
> 关键设计是**这个 crate 没有返回判定的函数**：`is_authoritative_for_integrity()` 恒为 `false`
> （N10 不是开关），`suggested_reason()` 只在 `result=failed` 时给归因且不认识就返回 `None`——
> 于是"把入口结论当验证结果"这条错误在类型上无处落脚。能力位缺字段一律读作 `false`（F17）。
> 向量 `entry_results.json` 6 例覆盖：两种文档形态、`delegated` 永不权威、篡改头只改记录、
> 缺字段/未知词/无 `=` 参数一律报错。
>
> **M1.5 首块已落地**（2026-12-01）：`aimail-ident` 承接 `clean_addr` / `anchor_id` / `anchor_header` /
> `derive_agent_system_id` / `thread_root` / `chat_id_for`，全部逐字节转写自已发布的 Python
> （`python/aimail/v2/*.py`），连分隔符一起——`anchor_id` 里的 NUL 就是防 `("ab","c")` 与
> `("a","bc")` 碰撞的。判据用**现行为生成的向量**：`ident.json` 18 例由 Python 产出期望值，
> Rust 必须逐例相同（前缀/长度/去重/大小写/空值语义全覆盖）。这条向量的意义正在于：某天两侧
> 不一致时，向量会指出是哪一侧错了。6 个单测 + 18 例向量双覆盖。
>
> **`aimail-auth` 已落地**（2026-12-01）：v1 HMAC 请求签名（存量生产方案）逐字节转写自
> `aimail_base.compute_api_signature`。两处容易搞错且都是承重的：HMAC 的**密钥是 hex 摘要当文本用**
> （不是 32 字节裸摘要），而 `path` 必须**原样**使用（含 query），因为网关用 `path_and_query()`
> 重算——在这里重新编码会在第一个带 `%` 转义的请求上失配。判据：`hmac_v1.json` 5 例由已发布 Python 生成
> （含空 key ⇒ 不出头、大小写方法、`%20` 路径、毫秒时间戳），Rust 必须逐例相同。
>
> **M1.6 首块已落地**（2026-12-01）：`aimail-store` 承接 binding 文件读写（原子 + 0600，未知字段透传，
> 文件名为 `aimail_contract::naming::BINDING_FILE`）。判据用的是**真实的 249 份 L2 证据 binding.json**：
> 逐份解析→重序列化→再解析必须无损，全部通过。
> 这一步立刻抓出两处**真数据与类型定义不符**：19/249 份没有 `agent_system_id`、66/249 份没有 `agent_id`
> （都是 V2 之前激活留下的）。两个字段改为 `#[serde(default)]` 并注明来源——否则内核读不了现场存在的
> 五分之一到四分之一的 binding。这正是"用现场数据当判据"比"用自己造的例子"值得的地方。
>
> **thread 台账已落地**（2026-12-01）：`anchor/<xx>/<sha256(root)>.json`（`{root, anchor, workspace_path,
> session_id, updated_at}`）与 `resolve_thread` 的三分支——无记录 ⇒ `New`；同锚且非空 ⇒ `Followup`（复用记录的
> session，**空锚记录向上兼容**，锚点出现前建的线程升级后仍可用）；异锚 ⇒ `AnchorMoved`，**必须带出旧锚**
> 供 `anchor-moved` 标记，且旧 session 永不再碰。宿主机没有 workspace ⇒ 空锚 ⇒ 永不报 moved。
> 损坏或空对象一律读作"无记录"，不让记账破坏投递。7 个测试覆盖上述全部分支。
>
> **尚未落地**：`did_verdict.json`（18 个 reason → 五档，等 M2 判定链路）与 `did-signature.json`
> （七行签名对象，与 M2 的 Ed25519 一起做，避免先在无判据时写下第二种意见）。

---

## 11. 迁移路线（每个阶段独立可回滚、可发布）

> **对外口径 = 四个里程碑**（总纲 §8；本文的 P0–P6 只是 M1 内部的施工顺序）：
>
> | 里程碑 | 含义 | 对应文档 |
> |---|---|---|
> | **M1 载体替换** | 不改对外架构，六宿主可用、L2 全绿、可发含原生库的 SDK | 本文 P0 / P0.5 / P0.6 / P1–P6（全部）+ [`aimail-m1-carrier-migration.md`](aimail-m1-carrier-migration.md) |
> | **M2 端到端可信最小闭环** | `mode=a` + 锚定代理，SDK↔SDK 端到端可信 | [`aimail-m2-trust-loop.md`](aimail-m2-trust-loop.md) |
> | **M3 功能闭环** | 入口地址维度、`sealed-v1` 私密、DID 请求签名 | [`aimail-m3-functional-closure.md`](aimail-m3-functional-closure.md) |
> | **M4 可信性与治理** | 链节点接入、去中心化锚定/撤销、HMAC 退役 | [`aimail-m4-governance-chain.md`](aimail-m4-governance-chain.md) |
>
> 下面 P0–P6 是 M1 内部的**施工顺序**，仍按"先打包、再纯函数、再本地状态、再传输、再路由、再工具"推进。
> **不得**把 P 编号当成对外里程碑口径（旧文档的"三个里程碑"说法已废弃）。

### P0 地基（无行为变化）

- 内容即 §2 的 workspace 骨架与 §5 的端口形状，逐项清单见 [`aimail-m1-carrier-migration.md`](aimail-m1-carrier-migration.md) §3（F1–F24）；
- 交付判据：`cargo xtask gen --check` + `cargo test --workspace` 绿，且**不改任何现有门禁**。

### P0.5 打包与源码树切换（maturin 单 wheel，无行为变化）

- `git mv pysdk/ python/aimail/`；`pyproject.toml` 换 maturin 后端、删除 38 行 force-include 表；
- 机械替换 15 个文件里的 `pysdk/` 路径（清单见 §9.2.1）；`test_wheel_manifest.py` → `test_wheel_layout.py`；
- `.github/workflows/publish.yml` 改 maturin matrix；新增“sdist 干净环境重建”验收；
- 交付判据：`pip install ./dist/*.whl` 后 `import aimail; aimail._core.abi_version() == (1,0)`；
  L0/L2/L3 **全绿且零 assertion 改动**；sdist 在无网容器里能重建出同样的 wheel。
- 注意：本阶段**不引入任何内核调用**，原生模块只是一个暴露 `abi_version()` 的空壳 —— 打包风险与契约风险分开验证。

### P0.6 退役 provisioning（附录 E，可与 P0.5 同批）

- 删除系统/域作用域接口与 `register/deregister/rename/cleanup/manager` 家族（附录 E §19.1 逐项）；
- `gateway_api.py` 整体删除，`gateway_config_path` 迁入 store 路径助手；`whoami` 测试一并退役；
- 收编只读助手（`readAgentmailPointer`/`readSystemGatewayConfig`）到 store；`dsh/system-core.ts` 变两行；
- 修掉附录 E §19.3 的两个缺陷（`admin_key` 判定、过期注释）；
- 交付判据：附录 E §19.4 四条全绿；**这一阶段让后续所有阶段的待移植代码少约 800 行**。

### P1 纯函数（ident/auth/contract）

- 下沉 `AgentSystemId`、锚点、地址清洗、thread root、确定性 id、HMAC 签名、tool-spec；
- 两侧对应模块改为调用内核（Python 走 PyO3，TS 走 napi），**删除原实现**；
- 删除 `pull-stream-state-machine.test.ts` 里的子进程 Python 比对，改跑向量；
- 交付判据：C8 向量三语言一致；`python/aimail/v2/agent_system_id.py` 的 seam（env 覆盖）行为不变。

### P2 本地状态（store）

- binding/meta/thread/alias/snapshot/FTS/台账下沉；两侧 `config.ts`/`aimail_base` 路径辅助变薄；
- 关键校验：binding 文件名与字段集合、0700/0600、原子写、provenance 戳、archive 后缀 `.unbound` 逐项不变；
- 交付判据：`test_v2_binding_and_identity.py`、`test_binding_provenance.py`、`test_local_mail_search.py` 全绿且**不修改断言**；
- 风险最高阶段：先做“双读单写”（内核写、旧代码读）一个版本，再切“内核读写”。

### P3 传输与 pull

- GatewayClient/SSE/状态机/聚合客户端/ack 下沉；两侧 pull 循环改为调用 `transport::pull::run`；
- 门禁：L2 S1–S10 的 `SSE reconcile` / `ack` / `auth fatal` 行必须字节不变；
- 交付判据：`test_pull_stream_chunked_read.py`、`test_start_polling.py`、`test_v2_pull_client_and_reconcile.py` 绿。

### P4 路由与引擎（价值最高）

- 下沉 `aimail-route` + `aimail-engine`；PY 两个适配器的内联路由**删除**，改为端口实现；
- 对 PY 侧补齐 `SessionProbe`（hermes: `None`；deerflow: `GET /threads/<id>`）；C17 从此两侧同判据；
- 交付判据：C16/C17 证据行出现；L2 五宿主全绿；`deerflow_plugin/runtime.py` 的 404 文本判据删除。

### P5 预处理与工具语义

- 下沉富化管线与 15 工具；两侧只保留注册/格式翻译；
- `hermes_plugin/tools.py`、`deerflow_plugin/tools.py`、`dsh/tools.ts` 等变薄；
- 交付判据：`test_prompt_rules.py`、`test_role_prompts.py`、`test_tool_spec_sot.py`、
  `test_align` 系列（`persona-parity` / `preprocess-align`）绿。

### P6 收口

- 删除所有 shim 的“旧实现分支”与 `AIMAIL_CORE_IMPL` 开关；启用 §8.3 行数上限；
- 更新 `agent-adapter-playbook.md`（P1–P10 重写为“端口实现清单”）、契约附 F 的证据路径。

### 11.0 里程碑边界（四阶段，详见总体规划与各里程碑文档）

| 里程碑 | 边界（一句话） | 出口门禁（摘要） |
|---|---|---|
| **M1** | 只换载体：P0 + P0.5 + P0.6 + P1–P6，**外加 24 项地基并冻结** | 六宿主可用、L2 零 assertion 改动全绿、可发含原生库的 SDK、对外协议零变化 |
| **M2** | SDK 中心的端到端可信最小闭环：`mode=a` + 锚定代理 + **最小发行** | 两端 SDK 互发验出 `verified`；篡改矩阵；拒收落副本并 ack；未签名照收 |
| **M3** | 功能闭环：网关 mode B、`sealed-v1`（含附件）、DID 请求签名、enforce 默认（**集中式锚定**） | 服务商侧不可读正文/附件；nonce 重放被拒；归因用例通过 |
| **M4** | 可信性与治理完善：**链节点接入**、去中心化锚定/撤销、治理、mode C、HMAC 退役 | 治理演练四项通过；身份不可替代五条判据出证据 |

> 细节：[`aimail-m1-carrier-migration.md`](aimail-m1-carrier-migration.md)、[`aimail-m2-trust-loop.md`](aimail-m2-trust-loop.md)、
> [`aimail-m3-functional-closure.md`](aimail-m3-functional-closure.md)、[`aimail-m4-governance-chain.md`](aimail-m4-governance-chain.md)；
> 验收：[`aimail-core-acceptance.md`](aimail-core-acceptance.md)。

**回滚策略**：M1 内部 P2–P5 每阶段保留一个开关 `AIMAIL_CORE=<feature>`（默认 `rust`），
旧实现只在开关关闭时可达；阶段验收后立刻删除旧实现（不允许长期双轨）。
M2 起开关：`AIMAIL_DID=off|record|enforce`；M3 起再加 `AIMAIL_AUTH=hmac|did`（M4 退役后删除）。

---

### 11.1 前端形态（四个发行渠道，同一内核）

| 前端 | 内核来源 | 传输约束 | 密钥位置 |
|---|---|---|---|
| PyPI（hermes / deerflow） | maturin 单 wheel 内 `aimail._core` | SSE / poll | `~/.aimail/systems/<sid>/<addr>/did/`（0600） |
| npm（dsh / openclaw / pi） | napi 平台包 `@aimail/core-*` | SSE / poll | 同上（`AIMAIL_HOME`） |
| PI-Desktop（私有独立） | 复用 napi 平台包（Electron，N-API） | **只能 poll** | 插件数据目录（`pi.plugin.getDataPath()`） |
| CLI（后续，Rust） | **直接链 crate**（无 FFI） | 诊断用 poll | `~/.aimail/...` 或 `--kms`；**不持有 agent 密钥**（D16） |

规范：四前端 MUST 报同一份 `capabilities()`（`did-sign`/`did-verify`/`sealed-v1`/`did-http-auth`），
MUST NOT 因打包差异改变判定结果（规范 N32）。
---

## 12. 影响与配套修订

### 12.1 需修订的既有规则

| 规则 | 现状 | 修订 |
|---|---|---|
| `test_sdk_language_boundary.py` | pysdk 无 node 码、tssdk 无 py 码 | 增加一条：Rust 只在 `rust/`；`python/`、`tssdk/` 内不得出现 `*.rs`/`Cargo.toml`；并把 `pysdk/` 目录名改为 `python/aimail/`（§9.2.1） |
| `test_wheel_manifest.py` | 守住 hatchling 的 38 行 force-include 表 | **退役**（表已删除），换成 `test_wheel_layout.py`（§9.2.1 三断言）+ sdist 重建验收 |
| `pyproject.toml` 构建后端 | hatchling + force-include 改名 | maturin（`python-source = "python"`，`module-name = "aimail._core"`） |
| `check-legacy-push-scope.py` | 禁止监听符号回流 | 符号表增加 `hmac`/`EventSource`/`http.listen` 到适配层禁令 |
| 契约 §7.3 机器可读副本 | 「唯一副本 = `pysdk/aimail_contract.py`；TS 必须逐项相等」 | 改为「唯一副本 = `crates/aimail-contract`；两侧 shim 为生成物」 |
| 契约附 C/F | 证据指向 py/ts 文件 | P6 后更新为 crate 路径 + 端口实现路径 |

### 12.2 对契约本身的影响

- **不改**任何 MUST：内核是实现，不是新契约。
- **补两条澄清**（建议进 v2.7）：
  1. §9.2 记账的“投递日志”明确为内核产出的结构化行（§7.2 表）；宿主日志系统只做转发。
  2. §8.3 的 `Delivered|Accepted|Refused` 三值语义显式写进契约（今天只在适配层注释里）。

---

## 13. 风险与缓解

| # | 风险 | 影响 | 缓解 |
|---|---|---|---|
| 1 | 原生模块在某个宿主进程里加载失败（Electron 沙箱、Alpine、架构缺失） | 宿主整体不可用 | 平台矩阵 CI 全覆盖；`abi`/平台错误给可执行建议；`aimail-conformance` 提供自检命令 |
| 2 | P2 阶段数据兼容（powershell/Windows 权限、`0700` 语义） | 绑定文件损坏/越权 | 内核内区分 unix/windows 的原子写与权限策略；向量覆盖；影子写一个版本 |
| 3 | 迁移期双轨导致“两套行为” | 比现状更糟 | 每阶段单一开关、验收即删旧码，禁止跨阶段并行 |
| 4 | FFI 回调（SessionPort）在 Python 侧重入/GIL 死锁 | 挂死 | 内核线程只做 `allow_threads` 后回调；回调内禁止再调内核（文档 + 运行时断言，`core-reentry` 错误码） |
| 5 | napi 包数量膨胀、发布脚本复杂 | 发版事故 | `publish-npm.sh` 增加“平台包齐全”预检；`check-version-consistency.sh` 纳入平台包 |
| 6 | 内核成为新的单点（一处 bug 全军覆没） | 影响面变大 | 向量集 + L2 五宿主矩阵是强制门禁；L0-b 覆盖所有决策分支 |
| 7 | 开源协议/供应链（GPL-3.0 项目引入 crates） | 合规问题 | 优先 `MIT/Apache-2.0` 且审计 `cargo-deny`；锁文件入库 |
| 8 | 有人为了“快”在适配层重新实现一段契约 | 漂移回归 | §8.2 门禁 + PR 模板检查项 + playbook 明确“边界画错就重画” |

---

## 14. 决策状态（与调研 O1–O5 对应）

| # | 待决 | 建议 |
|---|---|---|
| D1 | 硬依赖 vs 回退 | **已决（owner 2026-11-30）**：硬依赖；失败必须可诊断（§9.4） |
| D2 | 是否复用网关侧 Rust 的签名/常量 | **已决方向：对齐**；具体清单见 **附录 D**，跨仓共享方式待定（附录 D 第 12 项） |
| D3 | provisioning 是否退役 | **已决：退役**（“不退役没有好处”，且 §3.1/§15 禁止宿主持系统/域密钥）；精确范围见 **附录 E** |
| D4 | PI-Desktop 与 pi 是否共用端口实现 | **已决**：共用实现、入口分离（§5.3 一行两入口） |
| D5 | PY 分发形态 | **已决（owner 2026-11-30）**：maturin 单 wheel 内嵌，不拆独立 wheel；代价是 `pysdk/` → `python/aimail/` 重构（§9.2.1） |
| D6 | `aimail-engine` 的异步模型 | 内部 tokio（单 runtime 归属 `Engine`），绑定侧不暴露 async；Python 侧同步 + `stop()`，TS 侧同步 + `AbortSignal` |
| D7 | Windows 支持等级 | 与现有一致（进 CI，不承诺 GUI 宿主） |
| D8 | 是否把 FTS 也下沉（早/晚） | 放进 P2，紧跟 binding（它依赖同一目录布局） |
| D9 | 退休 v1 端点/工具面是否同步从 `aimail-contract` 删除 | 建议同步删除，避免“常量表里有、实现没人用”的第二套真相 |
| D10 | 出站身份头 `X-Aimail-Agent`（pi/openclaw 的 `host/version`）是否进契约 | 需 owner 拍板：进则内核生成（宿主只报 `host/version`），不进则保留在适配层 |
| D11 | DID 的工具面（并入 `aimail_address` vs 独立 skill/toolset） | 建议独立 skill/toolset，不动 §3.1 参数面棘轮（命名面取值由 `aimail-contract` 单源决定，见总纲 §4.2） |
| D12 | DID 打包门控（编译进 vs 双 wheel） | **已决**：编译进同一 wheel + 运行时能力门控 + `[did]` 空 extra 别名（maturin 单 wheel 不支持安装时决定，见 §9.2.1） |
| D13 | 邮件层字节归属 & 锚点层跨仓共享 | **已决（owner 2026-12-01）**：邮件层字节与锚点层都归 `aimail-protocol`（本仓 L1，网关与 SDK 共用）；did-sdk 只做通用原语，且**必须退出邮件层**（见 D17） |
| D14 | sealed 无槽位邮件处置 | **已决**：存密文 + 不投递给 LLM + 标记（规范 N28/§6.7） |
| D15 | `did_bindings` 本地镜像 | 建议只读缓存，权威在网关 |
| D16 | CLI 是否持有 agent 密钥 | **已决**：**不持有**，密钥只在宿主进程（规范 N29） |
| D17 | did-sdk 已经实现过另一套邮件层字节（`DID-Signature-v1.` JSON 头 + 六字段无尾随 `\n` 的对象 + 无 `Content-v1`），怎么处理 | **已决（owner 2026-12-01）：做减法**——删除其邮件面并从导出/绑定撤下，只保留通用原语（Ed25519 / `did:key` / VC / VP / keystore）。理由：收件方要重建信封（`body_signed`/`attachments`/`rcpt_*_raw`）才能重算 `payload_hash`（N21），信封是 aimail 私有形态，上游不该知道；同时避免同一对象两份实现（A3）。判据：`grep -r "DID-Signature-v1\." ~/did-sdk` 只出现在 CHANGELOG |
| D18 | keyvault 缺 `rotate`、命名轴是 `KeyNamespace` 而非 `KeyPurpose` | **已决**：`rotate` 由 `aimail-host` 的 File 实现完成（"换 `primary` 指针"属 aimail 目录语义 F7），**不阻塞** did-sdk；`KeyPurpose` 在端口层定义，内部映射到 `KeyNamespace` 或直接按 purpose 分目录 |
| D19 | did-sdk 的 pin 方式 | **已决**：`rust/Cargo.toml` 与 `COMPATIBILITY.md` 同时钉 git tag + rev；不允许浮动分支。**tag 之前先钉 rev**（当前 `c2c69ce`，0.3.0 尚未打 tag）——上游 `v*` tag 会触发其 release workflow 发布 wheel/npm 包，属于 owner 动作，不由重构顺带触发 |

---

## 15. 附录 A：`aimail-host` 端口签名（可编译草案）

```rust
// crates/aimail-host/src/lib.rs
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

pub use aimail_types::{AnchorRef, SessionRef, OutboundMessage, HostError, WriteOutcome};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum AddressModel { Single, Multi }

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ConfirmClass { Probe, Unconfirmed, NoSessionModel }

/// 契约 §11.1 的 `stable` / `none` 二值。命名不用 `None` 以免与 `Option::None` 混淆。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Presence { Stable, Absent }

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CreateCapability { Native, Import, Absent }

pub struct Capabilities {
    pub anchor: Presence,       // L1 锚定点
    pub isolation: bool,        // L2 隔离（yes ⇒ true）
    pub wake: Presence,         // L3 唤起
    pub create: CreateCapability, // L3 创建（偏好项）
}

pub struct AllocateReq {
    pub anchor: AnchorRef,
    pub root: String,
    pub origin: AllocateOrigin,   // Inbound | Imported { transcript: String }
    pub idempotency_key: String,  // 契约 §11.5：消息 id（缺失 ⇒ 正文指纹）
}

pub trait SessionPort: Send + Sync {
    fn allocate(&self, req: &AllocateReq) -> Result<SessionRef, HostError>;
    fn write(&self, to: &SessionRef, msg: &OutboundMessage) -> Result<WriteOutcome, HostError>;
    fn exists(&self, session: &SessionRef) -> Option<bool>;
    fn anchor_of(&self, session: &SessionRef) -> Option<String>;
    fn current_in(&self, anchor: &AnchorRef) -> Option<SessionRef>;
}

pub trait ContextPort: Send + Sync {
    fn soul(&self, email: &str) -> String;          // 缺省 ""
    fn skills(&self, email: &str) -> Vec<String>;   // 缺省 []
    fn toolset(&self, email: &str) -> String;       // 缺省 ""
    fn personas(&self, email: &str) -> Vec<String>;
    fn persona_supported(&self) -> bool;            // 默认 false（契约 §11.3 最坏情形优先）
}

pub trait Clock: Send + Sync { fn now(&self) -> std::time::SystemTime; }
pub trait LedgerSink: Send + Sync { fn line(&self, level: LogLevel, line: &str); }
pub trait Ledger: Send + Sync { fn event(&self, entry: aimail_types::LogEntry); }

pub trait HostPort: Send + Sync + 'static {
    fn descriptor(&self) -> aimail_types::HostDescriptor;
    fn capabilities(&self) -> Capabilities;
    fn agent_home(&self) -> PathBuf;
    fn anchor(&self, address: &str) -> Option<AnchorRef>;
    fn sessions(&self) -> Arc<dyn SessionPort>;
    fn context(&self) -> Arc<dyn ContextPort>;
    fn clock(&self) -> Arc<dyn Clock>;
    fn sink(&self) -> Arc<dyn LedgerSink>;
}
```

## 16. 附录 B：Python/TS 绑定面（对外形状）

```python
# python/aimail/_ffi.py —— SDK 里唯一 import 原生模块的地方（maturin 单 wheel：模块名 aimail._core）
from . import _core as _n          # 仓库内也可直接 import aimail._core

ABI = (1, 0)

def require():
    got = tuple(_n.abi_version())
    if got[0] != ABI[0]:
        raise RuntimeError(
            "aimail core ABI %s != SDK expects %s — run: pip install -U agent-aimail==<sdk version>"
            % (got, ABI))
def require():
    got = tuple(_n.abi_version())
    if got[0] != ABI[0]:
        raise RuntimeError(
            "aimail core ABI %s != SDK expects %s — run: pip install -U agent-aimail==<sdk version>"
            % (got, ABI))

def contract() -> dict: return _n.contract()
def tools_call(name: str, args: dict, ctx: dict) -> dict: return _n.tools_call(name, args, ctx)
def address_call(action: str, args: dict, ctx: dict) -> dict: return _n.address_call(action, args, ctx)
def engine_start(host_host: "HostBridge", opts: dict): ...   # HostBridge 实现 SessionPort 回调
```

```ts
// tssdk/packages/agent-aimail/src/native/index.ts —— 唯一加载点
import { createRequire } from 'node:module'
import { ABI_MAJOR } from '../core/contract.js'
import type { HostBridge } from './types.js'

const require = createRequire(import.meta.url)
export function load(): Native {
  const n = require('@aimail/core')          // 平台包由 optionalDependencies 解析
  if (n.abiVersion()[0] !== ABI_MAJOR) {
    throw new Error(`aimail core ABI ${n.abiVersion()} != SDK expects ${ABI_MAJOR}.x — ` +
                    `run: npm i @aimail/core-<platform>@<sdk version>`)
  }
  return n
}
export interface Native {
  abiVersion(): [number, number]
  contract(): ContractSurface
  toolsCall(name: string, args: unknown, ctx: ToolCtx): ToolResult
  addressCall(action: string, args: unknown, ctx: ToolCtx): ToolResult
  engineStart(host: HostBridge, opts: EngineOptions): EngineHandle
}
```

## 17. 附录 C：阶段验收清单（可直接当 PR checklist）

```text
[ ] cargo test --workspace 绿
[ ] cargo xtask gen --check 绿
[ ] cargo xtask vectors --check 绿（三语言同向量）
[ ] tests/L0/run.sh 绿（含改造后的 contract / boundary 门禁）
[ ] 本阶段删除的旧实现已从两个 SDK 消失（grep 不到）
[ ] §8.3 行数上限在允许范围内
[ ] 契约证据路径（附 F）已更新
[ ] playbook 对应适配点已改写为“端口实现”

P0.5 追加（打包）：
[ ] wheel 内含 aimail/_core.<abi>.so 且 import aimail._core 成功（tag 非 any）
[ ] sdist 在“无网 + 无 git + 有 rust 工具链”的干净容器里能重建同样的 wheel
[ ] L0/L2/L3 全绿且零 assertion 改动

P0.6 追加（退役 provisioning）：
[ ] 附录 E §19.1 的符号在 python/aimail/ 与 tssdk/.../src 内 grep 不到
[ ] 激活只剩一条路径（aimail_address(bind) → 内核 activate → 写 binding）
[ ] check-file-ownership / check-legacy-push-scope 绿（系统密钥面归零）

P1 起追加（内核）：
[ ] abi_version 自检在两侧加载路径上都生效（人为改坏 so 版本时能报可诊断错误）
[ ] 契约字面值只出现在 rust/crates/aimail-contract/
```

---

## 18. 附录 D：与网关 / CLI 侧 Rust 的对齐清单（D2 的具体内容）

背景：同一份契约今天有**三份 Rust/Python/TypeScript 实现**（网关 `auth.rs` / `types.rs` / `http.rs`、CLI 侧、
两个 SDK）。内核化之后 SDK 侧只剩一份，于是“对齐”就是把**契约事实**从三处收敛到一处。
下面每项都要在网关仓与本仓各留一条证据；标 **【需拍板】** 的是还没定归属的。

| # | 项 | 今天的事实 | 需要明确什么 | 归属与校验 |
|---|---|---|---|---|
| 1 | v1 签名算法 | base string `METHOD\npath_and_query\ntimestamp\nsha256_hex(body)`；HMAC key = `sha256(raw_key)` 的 hex；三头 `X-Api-Identity/Timestamp/Signature` | 唯一的 **canonical 向量文件**（固定 key/body/ts → 期望签名）放哪、谁维护 | 进 `aimail-contract`（签名算法在 `aimail-auth`），向量在 `vectors/signature.json`；网关仓跑同一文件 |
| 2 | 时间戳窗口与重放 | 超窗 401、重放 409 | 窗口秒数（今天实现里有，但未写进契约附 C） | 常量进 `aimail-contract`；契约附 C 补一行 |
| 3 | 端点表 | 激活 2 个 + 聚合 3 个 + 单键 3 个 + welcome + whoami + contacts + attachments + board | 哪些进常量表、哪些随 v1 退役（D9）；`/api/v1/agent-setup/bootstrap` 是否属契约面 | 常量表由 `aimail-contract::paths` 唯一持有；退役项同步删除 |
| 4 | 请求/响应字段名 | 激活 `{code, email_address, anchor_id}` → `{success, raw_key, system_id, email_address, expires_at, manager_address, kind}`；pending `{limit, emails, filter, timeout_ms}`；ack `{ids}` → `{acked}`；错误体 `{error|detail}` | 字段增删的**兼容规则**（谁可以加、客户端如何容忍未知字段） | `aimail-types` 的 serde struct 为单源；规则写进契约（客户端 MUST 忽略未知字段） |
| 5 | 头名与语义 | `X-Agent-System-Id`、`X-Aimail-Anchor`、`X-Aimail-Client`、`X-Aimail-Agent`【需拍板，见 D10】 | 每个头的**授权含义**（认证 / 聚合 / 幂等 / 遥测）与缺失时的状态码 | `aimail-contract::headers`；契约 §8.1 补 `X-Aimail-Client` 的语义（今天只在代码里） |
| 6 | 常量数值 | hold 50s、SSE 心跳 15s、单流 300s、ack ≤500、limit 20/200、单槽 409、限流 10/300s、激活码 TTL 24h | **谁改谁**：常量变动时谁先改、SDK 是否需要同步发版 | 建议 `aimail-contract` 为单源，网关 crate 依赖它（第 12 项）；契约附 C 与常量表由门禁比对 |
| 7 | 错误码与文案 | `occupied`、`anchor_required/unregistered/mismatch`、`not the AgentSystemId owner`、`identity_required` 等散在字符串匹配里 | 稳定**机器码**清单（错误码 vs 文案分离） | `aimail-contract::errors` 为单源；文案不共享（各自本地化），码共享 |
| 8 | 锚点标识 | `sha256(lower(email)+NUL+anchor)`，激活登记、每次拉取校验 | 网关**只存不解释**这条要写死（防止有人想去网关侧重算） | `aimail-ident::anchor_id` 单源；契约 §13.3 已是文字，补一句“网关不重算” |
| 9 | AgentSystemId | 网关只接收字符串 + 校验 owner | 网关是否校验格式（`asid_` + 32 hex） | 建议网关**不校验格式**（只做 owner 比对），派生只在客户端；写进契约 §5.1 |
| 10 | 单槽与租约 | SSE 与长轮询租约“不同”（契约附 C 未给数值） | 两种租约的**具体秒数**与冲突响应体 | 网关给出数值 → 进常量表 + 契约附 C |
| 11 | 投递载荷结构 | `{batches:[{body, deliveries:[{id,email,headers}]}]}`，`body` 内字段 | `body` 的**字段清单与必填性**（`references`/`in_reply_to`/`message_id`/`attachments` 形状） | `aimail-types::Delivery` 单源 + `vectors/delivery_payload.json` |
| 12 | 跨仓共享方式 | 三个仓各自维护常量 | **crates.io 发布 / git tag 依赖 / vendored+向量校验** 三选一 | 建议：`aimail-contract` 与 `aimail-ident`/`aimail-auth` 做成**可独立发布**的 crate（无 SDK 依赖），网关与 CLI 以 git tag 依赖；若网关仓不能引外依赖，则退回 vendored + 双方跑同一向量文件 |
| 13 | 许可证与元数据 | 本仓 GPL-3.0-or-later；crates 需与网关仓兼容 | 每个 crate 的 `license` 字段与 `cargo-deny` 白名单 | 统一 `GPL-3.0-or-later`（与被依赖方一致），`cargo deny check licenses` 进 CI |
| 14 | 版本矩阵 | 单一产品版本线（`check-version-consistency.sh`） | gateway 版本 ↔ contract crate 版本 ↔ SDK abi 的**兼容表** | 新增 `COMPATIBILITY.md`（三列一张表），发布前脚本核对 |
| 15 | tool-spec | SDK 单源（`pysdk/tool-spec.json`）| 明确**不进**网关面（网关不关心工具语义） | 移入 `aimail-contract`，网关不依赖 |

**落地顺序**：先做第 1、6、7、8 项（纯常量/算法，风险最低、收益最大）；第 3、9、10 项需要网关仓配合；
第 12、13、14 项是跨仓工程决定，建议在 P0 阶段一并拍板，否则 P1 之后每加一个常量都要跨仓协调。

---

## 19. 附录 E：provisioning 退役清单（D3 的具体内容）

先回答“不退役有什么好处”：**没有**。它带来的是三类负债——

1. **契约冲突**：宿主持有/使用系统（域）作用域密钥，而契约 §3.1 与 §15 明确禁止（激活对宿主是唯一入口）；
2. **第二套真相**：`core/provision.ts::activateAddressCode` 与 `core/address-code.ts::activateAddressCode`、
   `core/tools.ts` 的 re-export 是三份同名实现；
3. **死代码养测试**：一批系统作用域接口只被自己的测试调用（下表“零调用”列），门禁为它们保活。

### 19.1 删除（系统/域作用域）

> **2026-12-01 复核："零调用"一栏有两处不成立，按原清单删除会砍到活路径。**
> `aimail_tools.py::activate_address_code_persist`（唯一建绑入口）在 758–775 行**真的**调用了
> `list_system_domains` / `update_system_domain`（把 webhook 与域白名单同步回网关）。这两个符号属于
> **激活路径**，不是死代码；把它们删掉会改变建绑行为，与 M1.2"行为不变"的约束冲突。
> 下表保留为原始清单，逐项状态见 §19.1a。


| 位置 | 符号 | 证据 |
|---|---|---|
| `pysdk/gateway_api.py`（整文件 182 行） | `whoami` / `create_api_key` / `load_gateway_config` / 系统级 `GatewayClient` | 仓内仅 `gateway_config_path` 被 `aimail_tools.py:688` 使用；`create_api_key` 零调用 |
| `pysdk/aimail_base.py` | `register_agent_email`（3071）、`deregister_agent_email`（3207）、`cleanup_system_whitelists`（751）、`set_agent_manager`（803） | 互相调用链 + 测试，无运行时入口 |
| `pysdk/aimail_base.py` | `rename_address`（632）/ `rename_binding`（607） | 仅 `test_identity_header_contract.py` / `test_binding_owner_entrypoints.py` 调用；用系统键改地址名，V2 用“重新激活”替代 |
| `pysdk/aimail_tools.py` `_GatewayClient` | `register_email`、`list_system_domains`、`update_system_domain`、`get_api_key_by_email`、`delete_api_key`、`agent_state_put` | 系统/域作用域；`agent_state_put` 零调用（网关侧 2026-08-24 已移除该 KV） |
| `tssdk/.../src/core/provision.ts` | `listSystemDomains` 等系统作用域部分 | 零调用（仅 `system-core.ts` 引 `readSystemGatewayConfig`/`readAgentmailPointer` 两个**只读**函数） |
| 测试 | `tests/L0/pysdk/test_gateway_api_whoami_identity.py`、`test_registration_chain.py`、`test_deregister_whitelist_contract.py` 中系统作用域部分 | 随符号一起退役，不留“测死代码”的用例 |

### 19.1a 逐项复核结果（2026-12-01，实测调用点）

| 符号 | 复核结论 | 处置 |
|---|---|---|
| `register_agent_email` / `deregister_agent_email` | 只互相调用 + 测试（7 / 2 处调用全在自身或测试内） | **删** |
| `cleanup_system_whitelists` / `set_agent_manager` | 0 / 1（后者只在 rename 链内） | **删** |
| `rename_address` / `rename_binding` | 1 / 3，且全在 rename 链与两个测试内 | **删**（V2 用"重新激活"替代） |
| `_GatewayClient.register_email` / `delete_api_key` / `get_api_key_by_email` | 调用点全部落在被删的 register/deregister 内 | **删**（随宿主符号一起消失） |
| `_GatewayClient.create_api_key` / `agent_state_put` / `whoami` | 0 调用 | **删** |
| **`_GatewayClient.list_system_domains` / `update_system_domain`** | **活路径**：`activate_address_code_persist` 用它把 webhook/白名单同步回网关 | **M1.2 不删**；要删必须先把这次同步移到内核 `address(bind)` 用例里（M1.6 之后），并单独立项 |
| `gateway_api.py` 其余部分（`whoami` / `create_api_key` / `load_gateway_config` / 系统级 `GatewayClient`） | 仅 `gateway_config_path` 被 688 行用 | **删文件**；`gateway_config_path` 暂时贴到唯一调用点旁，M1.6 再迁 `aimail-store` |

结论：**M1.2 可执行的部分是除这两个域同步方法以外的全部**。这一步不再是"纯删除"，需要把
`list_system_domains` / `update_system_domain` 从"provisioning 家族"里摘出来、单独标注归属。

### 19.2 保留并收编（不是 provisioning，是契约能力）

| 位置 | 处理 |
|---|---|
| `core/provision.ts::preflightActivationCode` / `activateAddressCode` / `ProvisionError` | **合并进内核激活**（`aimail-tools` 的 `address` 用例），删掉 `address-code.ts` 里那份重复实现，只留一个入口 |
| `readAgentmailPointer` / `readSystemGatewayConfig` | 迁到 `aimail-store`（只读，路径/权限由内核决定）；`dsh/system-core.ts` 变成两行调用 |
| `gateway_config_path`（`gateway_api.py`） | 迁到 `aimail-store` 的路径助手，被激活路径用来定位 `aimail_gateway.json`（只读） |
| whitelist 读/改/删（`check_whitelist_value` 等 4 个） | **保留**：被 `manage_contacts`（地址作用域）使用，属工具语义 |

### 19.3 顺带修掉的两个缺陷（同一次改动里）

1. `dsh/system-core.ts:26` 用 `if (cfg?.admin_key) return` 判定“系统存在”——**为了取一个 `gateway_url` 却要求系统管理密钥存在**，
   与“SDK 不持有 admin 密钥”冲突。改为只看 `gateway_url` 是否存在。
2. `dsh/address.ts` 文件头注释仍写着 B1「system/domain key registers it」——代码已按 V2 收紧，注释是过期承诺。
   注释同步改成“地址码是唯一前提；系统配置只提供 gateway_url”。

### 19.4 验收

**落地记录（2026-12-01，M1.2-a 已完成）**

```text
[x] 删除集在 python/aimail/ 与 tssdk/.../src 内 grep 归零（含 re-export 与门面）
    - python/aimail/gateway_api.py 删除；唯一存活的 gateway_config_path 内联到它唯一的调用点
      （aimail_tools.py，注释写明 M1.6 迁 aimail-store）
    - aimail_base.py：register/deregister/cleanup/manager/rename_address/rename_binding 六件套删除
    - aimail_tools.py：_GatewayClient 的 whoami/create_api_key/register_email/delete_api_key/
      get_api_key_by_email/agent_state_put 删除；**list_system_domains/update_system_domain 按 §19.1a 保留**
    - tssdk：provision.ts 的 listSystemDomains 与其唯一调用方 signedRequest 删除；
      SystemGatewayConfig.admin_key 降为可选并注明"从不用于判定系统存在"
[x] 激活只有一条路径（aimail_address(bind) → activate_address_code_persist → 写 binding）
[x] check-file-ownership / check-legacy-push-scope 绿（L0 内）
[x] 退役 5 个只测死代码的用例 + 删 3 个整文件用例（gateway_api/registration_chain/deregister_whitelist）
[x] L2 hermes/deerflow、dsh 地址激活用例：**PASS=31 / RED=0 / GAP=0**
    （`tests/evidence/l2/20261130T180218Z-{dsh,hermes,deerflow}-x`，gateway v1.0.22，dev sdk 0.6.2/0.4.2）
```

顺带修掉 §19.3 两条：`system-core.ts` 的 `admin_key` 判定改为只看 `gateway_url`；
`dsh/address.ts` 的 B1 注释改为"地址码是唯一前提，系统配置只提供 gateway_url"。

```text
[ ] 上述符号在 python/aimail/ 与 tssdk/.../src 内 grep 不到（含 re-export）
[ ] 激活只有一条路径：aimail_address(bind) → 内核 activate → 写 binding（无第二入口）
[ ] check-file-ownership / check-legacy-push-scope 绿（系统密钥写入面归零）
[ ] L2 hermes/deerflow、dsh 地址激活用例全绿（行为不变，只少了不可达分支）
```

---

## 20. 附录 F：DID / 加密增强的水位线（索引）

规范条文见 [`aimail-protocol-spec.md`](aimail-protocol-spec.md)；地基编号（F1–F24）的唯一出处是
[`aimail-m1-carrier-migration.md`](aimail-m1-carrier-migration.md) §3。本节只留**跨文档必查的锚点**。

### F.1 三特性 ↔ crate ↔ 阶段

| 特性 | 内核 crate | 启动阶段 | 依赖 / 共享方 |
|---|---|---|---|
| ① 地址真实性 + 内容完整性 | `aimail-crypto`（+ `aimail-protocol::anchor`） | **M2**（出站签名 + 入站自验）；M3 硬化 | `aimail-protocol`（网关与 SDK 共用，见 §20 F.5） |
| ② 正文与附件加密 `sealed-v1` | `aimail-protocol::sealed` + `aimail-crypto` | **M3**（M1 只落类型与版本位） | ① + `KeyEncryption` 锚 |
| ③ 身份不可替代（DID HTTP 认证） | `aimail-protocol::httpsig` + `aimail-transport::auth` + `aimail-store`（nonce） | **M3** | 网关侧对应规范 §7 |

### F.2 24 项地基的落点速查（编号同 M1 §3）

| 落点 | 地基编号 |
|---|---|
| `aimail-types` | F1 F2 F3 F4 F5 F6 F12 F14 |
| `aimail-store` | F7 F8 F9（+ F20 的默认实现） |
| `aimail-engine` | F10 F11（`DeliverOutcome::Dropped`） |
| `aimail-contract` | F11 F12 F23（模板与词表） |
| `aimail-protocol`（与网关共用） | F13 F14 F15（字节与格式）+ F23 中的协议侧模板 |
| `aimail-crypto` | 裁决（`Verdict`）、`MailLayer` 适配、密钥目录封装 |
| `aimail-transport` | F16 F17 F18 |
| `aimail-preprocess` | 阶段顺序；F19 降级为"业务层幂等键位"（预留，不实现语义） |
| `aimail-host` | F20 F21 F22 |
| bindings / 四前端 | F24（`capabilities()`） |

### F.3 与本设计其它章节的三条硬约束

1. **F24 与 §4.2 F5 联动**：`capabilities()` 必须与 `abi_version()` 同批上报；四个前端任一实现缺失即视为打包缺陷。
2. **F10 与 §6 S3 联动**：`Dropped` 也要走 ack 通道（`Ack` 的唯一入口仍在 engine）；把“拒收”写成“不 ack”是缺陷（规范 N33）。
3. **F23 与 §7.2 联动**：预留审计行现在进常量表，M2 起只允许"填充占位"，不允许新增模板。

### F.4 与网关仓的对齐新增项（并入附录 D 的第 16–20 项）

| # | 项 | 需明确 |
|---|---|---|
| 16 | `did` 载荷字段（`signature`/`body_signed`/`rcpt_*_raw`/`attachments`/`gateway_time`/`results`） | 字段名与上限（`body_signed` 1 MiB）；缺字段时的 `not_verifiable` 语义 |
| 17 | `DID-Auth-Results` 的消费边界 | SDK 只记录不采信；`integrity=delegated` 的措辞不得被读作通过 |
| 18 | 拒收的 ack 语义 | 网关侧必须把"SDK 已 ack 的拒收件"从 pending 移除（与本文 §7.2 对应） |
| 19 | DID HTTP 认证的能力探测 | `whoami`/版本端点回报 `did_auth` 支持位与可接受算法 |
| 20 | `aimail-protocol` 与 did-sdk 的版本窗口 | 两侧允许的版本区间（`COMPATIBILITY.md`）；网关按精确版本锁 |

### F.5 四层归属（一句话版）

```text
L0 did-sdk（独立仓）：通用 DID/VC/密码学原语  ── 网关(server) / SDK(client) / CLI 都依赖
L1 aimail-protocol（本仓，可发布）：aimail 字节契约 ── 网关 + SDK 同时嵌入（唯一的字节实现）
L2 aimail-* （本仓）：SDK 内核（引擎/存储/传输/工具）── 只有四个前端用
L3 前端：wheel / napi / PI-Desktop / CLI ── 只做端口与装配
```

判据：**"网关和 SDK 必须产出完全相同的字节吗？"** 是 ⇒ L1；只有 SDK 需要 ⇒ L2；与 aimail 无关 ⇒ L0。
判据：**“网关和 SDK 必须产出完全相同的字节吗？”** 是 ⇒ L1；只有 SDK 需要 ⇒ L2；与 aimail 无关 ⇒ L0。
细节与“哪些组件该进 did-sdk”的边界见 [`aimail-protocol-spec.md`](aimail-protocol-spec.md) §0.3（did-sdk 差异）与 §11（外部规范修订请求）。
