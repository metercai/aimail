# Agent 适配层清单（SDK Adapter Layer）

状态：现行（2026-12-23）。本文替换 2026-10-23 的十点版；旧版描述的是已退役的 CLI、push/入站和
旧 `src/core` 布局。当前契约以以下文档为准：

- [Client Host Identity & AddressWorkspaceBinding](./aimail-host-identity-address-binding-client.md)
  —— HostID/HostDID、Host 显式初始化、激活/owner release 与 binding 字段。
- [Host Delivery Contract（SSE v3.0）](./aimail-host-sse-contract-v2.md)
  —— pull、投递、ack、Session 映射与 welcome 门槛。
- [Host integration playbook](./agent-host-integration-playbook.md)
  —— 写适配器前先判断新宿主是 M 还是 S（能力判定，不属于 SDK 内部结构）。

本文说明两个 SDK 包如何实现宿主适配。路径相对仓根。树里**没有 CLI 组件**（`cli/` 已于
2026-11-25 退役）；两个 SDK 都没有本地入站监听器、端口、webhook 或宿主源码 patch。

## 0. 当前边界规则

1. **只 pull。** 邮件通过 Gateway pull 表面到达（SSE，长轮询回退）。适配器注册工具并启动/对账
   pull runtime；它不暴露 HTTP 路由，也不接收 push。
2. **Host 身份由 did-sdk HostRuntime 提供。** Host 有稳定 HostID 和当前 HostDID。`host_id` 是稳定主体
   字段；`host_did` 是当前客户端 key，写在 binding 和协议头中。Host home 决定 HostID，
   cwd/workspace 永远不是 Host home。host adapter 的长生命周期进程是 Host main；Host 在
   provisioning 步骤显式初始化，普通启动/业务调用只 open，state 缺失 fail-closed。退役的旧身份
   字段不读取、不接受。
3. **pull 分组用当前 HostDID。** 每个 `(当前 HostDID, Gateway)` 只有一条聚合组，覆盖该客户端
   key 绑定的全部地址。HostDID 轮换在本阶段冻结（R1），旧 Client Rebind 已移除；当前 HostDID
   是唯一客户端 key。HostID 与 AddressWorkspaceBinding 摘要不含 HostDID。
4. **binding 是激活产物。** binding 由内核写入；适配器只提供宿主的 profile/gateway home、
   当前 workspace 和地址模型。主机本地 H-09 规则（一个 workspace 至多一个 active 地址）在消耗
   code 或绑定第二地址之前执行。手写或旧版 binding 不能 arm。
5. **只有宿主接受后才 ack。** 拉到的投递先按当前 binding 重新判定，再路由到宿主 Session；宿主
   接受后才 ack。paused/未知目标报 `skip`，不 ack，也不静默丢弃。
6. **自动 welcome 由 pull 门槛控制。** Gateway 只有在首次成功的 claim-bearing pull 之后才排队
   welcome。因此驻留宿主必须有能发现另一进程写入的 binding 的 re-arm/reconcile 节奏。Pi 是
   session-scoped（单地址），见 §3。
7. **一个工具面。** 共享 registry 定义 14 个工具，包含 `aimail_address`；`role_calibrator` 不再
   是工具。适配器把 registry 翻译成宿主工具格式，不另存一份工具表。
8. **契约名有单一来源。** Python 常量模块与 TS 镜像由 L0 校验；命名值见 §4。

## 1. 包结构

| 面 | TypeScript 包 | Python 包 |
|---|---|---|
| 宿主无关核心（身份、配置、pull、投递、预处理） | `tssdk/packages/agent-aimail/src/com/` | `pysdk/aimail/com/` |
| 宿主 registry 与适配器 | `tssdk/packages/agent-aimail/src/hosts/` | `pysdk/aimail/hosts/` |
| 工具 registry / 实现 | `tssdk/packages/agent-aimail/src/tools/` | `pysdk/aimail/tools/` |
| 契约常量 | `tssdk/packages/agent-aimail/src/com/contract.ts` | `pysdk/aimail/com/aimail_contract.py` |
| 共享原生内核 | Rust FFI（`rust/bindings/aimail-node`） | Rust FFI（`rust/bindings/aimail-py`） |
| 打包资源 | `resources/` 暂存进包 | `resources/` 暂存进 wheel |

TS 包发布名是 `agent-aimail`；当前宿主子路径由 `package.json` 导出（`./openclaw`、`./dsh`、
`./pi`、`./desktop`，以及 core/tools 入口）。Python 包同样发布为 `agent-aimail`，两个宿主入口
写在 `pyproject.toml`。

Core 不得 import 宿主适配器。宿主事实通过 provider seam（TS core setter 与 Python 模块级
provider）注入，使同一 core 服务全部宿主。

## 2. 适配层职责

### 2.1 入口与宿主自检

- **TS：** 宿主 loader import 导出的宿主子路径；入口调用 `activateHost('<host>')` 并设置自己的
  Host home resolver。registry 在 `tssdk/packages/agent-aimail/src/hosts/registry.ts`，检测在
  `src/hosts/detect.ts`。
- **Python：** Hermes 通过 `hermes_agent.plugins` 发现
  `aimail.hosts.hermes_plugin:register`；DeerFlow 通过 `deerflow.extensions` 发现
  `aimail.hosts.deerflow_plugin:install`。Hermes 还需要宿主自己的 platform 开启
  （`platforms.aimail.enabled: true`）并重启/启动 gateway，platform adapter（以及 pull）才会存在。
- 加载不得改宿主配置、不得 patch 宿主源码。宿主配置缺失时必须带诊断降级，不得静默声明绑定或
  以错误身份启动 pull。
- 显式 provisioning（安装、首次启用或 operator 命令）是唯一调用初始化的地方；正常启动和普通
  FFI 只 open 已初始化的 Host。

### 2.2 Host home、HostID 与 HostDID

- 从宿主的 profile/gateway 实例解析 **Host home**：
  - OpenClaw：`~/.openclaw`；Pi：`~/.pi`；DSH：`$DSH_HOME/profiles/${DSH_PROFILE:-web}`。
  - Hermes 和 DeerFlow：一个 gateway 实例一个 Host；Host home 是 gateway 根/home，不是 OS 用户
    的 home。profile/thread 目录是映射空间，不是身份。
- HostRuntime state 位于该 home 的 `.aimail-host`；did-sdk 持有 HostID、当前 HostDID 与
  HostKeyBinding 链。使用 `host-identity.ts` / `host_identity.py`，不得生成本地 selector 或
  读取旧 `AIMAIL_HOME/hosts`。
- 任何激活或 pull 路径运行前必须安装宿主身份 resolver。DSH 为了这一点在模块 load 时设置 home
  seam；其他适配器在入口设置。
- SDK 写出的 binding 同时带 `host_id` 和 `host_did`。使用时取当前 HostDID；HostDID 轮换在本
  阶段冻结，稳定 HostID 不轮换。

### 2.3 Workspace 与 binding context

- 适配器提供当前 canonical workspace，不能用 cwd 猜。DSH、OpenClaw、Pi、Hermes、DeerFlow
  各自为正在绑定的地址解析其活动 workspace。
- Python 宿主安装 `set_binding_context_provider`，提供 `host_id`、`host_did`、`workspace_path`
  和 `address_model`；TS 激活从 host identity helper 派生 HostID/HostDID，并由宿主入口传入
  workspace。
- 声明 `address_model`：
  - Pi 是 `single`：其会话文件没有安全的跨会话唤醒/锁，因此在花掉 code 之前拒绝第二地址。
  - DSH、OpenClaw、DeerFlow 是 `multi`；Hermes 在 multiplex 时是 `multi`，否则 `single`。
- 一个 workspace 至多一个 active 地址是宿主本地不变量。Gateway 只强制一个地址至多一个 active
  workspace；宿主必须在调用激活前拒绝同一 workspace 的第二地址。原始 workspace 路径不出宿主，
  只发送 AddressWorkspaceBinding-v1 摘要。

### 2.4 激活与生命周期

- 只有 `activate-address-code`（工具动作 `aimail_address(action="bind", code=...)`）能创建
  binding。没有旧激活路径、没有无 code 恢复，也没有旧 client 目录可导入。
- pause、resume、rebind、owner unbind 走支持的 kernel/tool 流程。unbind 必须先调用 Gateway
  owner-release，再本地归档；网络/4xx 失败时保留 binding。
- 不得伪造 HostDID，也不得从别的 profile 复制 Host 身份。同一 HostID 下的 key 恢复使用
  did-sdk rekey，但地址成员关系仍需安全员流程。

### 2.5 Pull 生命周期

- 使用共享 pull 入口（TS `startAgentPull` / Python aggregate system pull），不要在适配器里写
  第二套 HTTP/auth 循环。
- 驻留宿主必须按节奏 reconcile（DSH、OpenClaw、Hermes、DeerFlow 为 5 秒），因为 binding-created
  hook 只会触达写 binding 的那个进程。reconcile 必须是差分：未变化的活跃组保持打开。
- HostDID 轮换会改变 pull 组键；客户端 key 是当前 HostDID，不是 HostID。
- Pi 是 session-scoped，没有驻留 reconcile 循环；pull 受其 release/进程生命周期约束。如果激活在
  另一个进程发生而没有 Pi session 活跃，首次 claim-bearing pull（进而自动 welcome）要等到宿主
  启动 pull。这是 S 宿主的已知边界，不是 Gateway 重试失败。
- PI-Desktop 插件是独立包（`tssdk/packages/aimail-desktop-plugin`）；它使用
  `agent-aimail/desktop`，通过 `pi.net.fetch` 运行 kernel broker pull（只支持 poll）。它不属于
  上文五个 SDK 宿主适配器。

### 2.6 投递、ack 与 welcome

- 投递时重新读取 binding（pause/archive/rebind 优先于在途扫描）。
- 通过现有宿主 Session/thread 映射路由；保持 E1/E2/E3 映射和直回复规则；未映射或宿主拒绝的邮件
  不得静默丢弃。
- 只有宿主接受后才 ack。pause 或未知目标是 `skip`（不是 ack，也不是错误）；宿主拒绝导致的失败
  保持 pending 等下一轮。
- 不要调用 `role_calibrator` 或单独的 welcome API。welcome 邮件在 Gateway 首次 pull 门槛打开后
  通过普通 pull 到达。

### 2.7 工具与宿主上下文

- 注册共享 registry 的工具面；工具名和参数 schema 不得由适配器改写。当前工具面是 14 个。
- 通过 core provider 提供宿主可见的 SOUL、skills 和工具集名称。provider 缺席时 core 必须降级为
  `""` 或 `[]`，不能捏造默认列表。
- 宿主检测和 outbound agent identity（`X-AIMail-Agent`）必须来自宿主实际安装版本；不得猜版本。
- board/skill 资源由共享 release helper 从包的 `resources/` 释放。释放幂等，且不得覆盖用户已改
  文件。

## 3. 当前宿主实现

| 宿主 | 侧 / 入口 | Host home | 地址模型 | 驻留 pull |
|---|---|---|---|---|
| OpenClaw | TS `./openclaw` | `~/.openclaw` | multi | 5 秒 reconcile |
| DSH | TS `./dsh`（`hosts/dsh`） | `$DSH_HOME/profiles/<profile>` | multi | `mailHub` + 5 秒 reconcile |
| Pi | TS `./pi` | `~/.pi` | single | session-scoped，无驻留循环 |
| Hermes | Python `hermes_agent.plugins` | gateway 根 | 依 multiplex 为 single/multi | 5 秒 reconcile |
| DeerFlow | Python `deerflow.extensions` | gateway home | multi | 5 秒 reconcile |

宿主入口在 `src/hosts/openclaw/`、`src/hosts/dsh/`、`src/hosts/pi/`、
`pysdk/aimail/hosts/hermes_plugin/`、`pysdk/aimail/hosts/deerflow_plugin/`。

## 4. 契约命名面

以下字面量属于包契约；适配器和测试必须使用共享常量，不得改写：

| 含义 | 值 |
|---|---|
| Agent skill / 工具集注册名 | `agentmail` |
| Board skill 名 | `agentmail-board` |
| system/地址目录下的 binding 文件名 | `agentmail.json` |
| pointer 文件名 | `.agentmail` |

binding 布局是 `AIMAIL_HOME/systems/{system_id}/{cleaned_addr}/agentmail.json`；pointer 文件名和
binding 文件名都来自上面的常量。

## 5. 适配器改动的验证清单

- 共享 Rust kernel 的 `cargo test`/`cargo clippy`，以及 `tests/L0` 下的 Python 测试。
- `tssdk/` 下 `pnpm build`，以及受影响宿主和共享 core 的 TS（Vitest）测试。
- 完整 `tests/L0/run.sh` 通过（contract、freeze、vectors、隔离、no-legacy 检查）。
- 用宿主的真实 home/profile 布局确认身份；不得用 cwd 或 OS home 替代 profile/gateway Host home。
- 确认同一 workspace 的第二地址在 Gateway 调用前被拒；驻留宿主能通过 reconcile 发现另一进程写入
  的 binding。
- 确认 pull 组是每个 `(当前 HostDID, Gateway)` 一条，投递只在宿主接受后 ack，welcome 仍经 pull
  到达。
- 适配器改动不隐含 SDK 发布、tag 或版本号变更。
