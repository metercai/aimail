# AIMail Host Delivery Contract (SSE v2)

状态：现行契约 **v3.0**（2026-12-22）。文件名保留历史上的 "SSE v2"；实际传输是 SSE 与长轮询回退（§8）。本文规定 Host pull/投递与入站到 Session 的映射。
v3.0 按 owner 2026-12-22 决定拆清字段：稳定主体用 `host_id`，当前客户端 key 用 `host_did`；旧 `agent_system_id` 字段退役，不读、不派生、不做别名兼容。

> 2026-12-23 HostRuntime 迁移（R1）：Host 身份由 did-sdk HostRuntime 持有；Host home 下的
> `.aimail-host` 保存 state/Seed/KeyBinding 链。Host 必须在 host adapter 的显式 provisioning
> 步骤初始化，普通启动只 open；HostID 来自 canonical Host home 与硬件/系统 provider。旧
> `$AIMAIL_HOME/hosts/<HostID>/` SelfIdentity 存储、Client Rebind/rollback 和旧硬件指纹环境
> 入口已移除；HostDID 轮换后续子阶段再实现。下文如仍出现 SelfIdentity/Client Rebind，
> 以[客户端协议 §1/§5](./aimail-host-identity-address-binding-client.md) 的当前定义为准。

Host 身份、激活请求/响应字段、AddressWorkspaceBinding 与本地 binding 布局的规范定义在
[Client Host Identity & AddressWorkspaceBinding](./aimail-host-identity-address-binding-client.md)；
跨仓 Principal/Key/Role/Credential/Anchor 语义在
[Trusted-Service-Environment.md](https://github.com/metercai/chain-owner/blob/main/docs/guides/Trusted-Service-Environment.md)；
邮件协议字节/判据在 [AIMail protocol spec](./aimail-protocol-spec.md)。本文与它们冲突时，以上述上级规范为准。

> 旧 v2.6（基于派生 `HostDID` 和 HMAC 的版本）完整保存在
> [`docs/archive/aimail-host-sse-contract-v2-v2.6-2026-11-26.md`](archive/aimail-host-sse-contract-v2-v2.6-2026-11-26.md)，仅供历史参考。

读者：Agent 宿主实现者、Gateway 实现者、QA
规范词：MUST / SHOULD / MAY 按 RFC 2119 解释

---

## 1. 核心模型

```text
Gateway
  └── GatewaySystemId        # 地址在网关侧的系统/域归属（响应字段名：system_id）
        └── Address          # 邮件地址（稳定标识 = email）
              └── Host       # 稳定 HostID + 当前可轮换 HostDID
                    └── 空间（workspace，AddressWorkspaceBinding）
                          └── Session
```

- 用户只做一件事：**用地址激活码完成地址绑定**；地址属于哪个网关系统/域由激活码在申请时确定。
- 本地不创建“系统管理配置”，不保存 admin/domain/raw key。
- 链上 `EmailBinding` / `DomainControl` 是 Anchor Credential；它们不由本文的“空间”
  绑定替代。`AddressWorkspaceBinding` 是 Gateway 控制面的地址↔Host/workspace 映射，不写入链主。
- **协议字段名与主体**：`host_did`（以及请求头 `X-Aimail-Client-Id`）承载**当前 HostDID**；
  稳定 `HostID` 单独放在 `host_id`。不存在独立的派生 `HostDID`；旧 `asid_…` 和
  `X-Agent-System-Id` 不是当前身份。

两个身份不要混用：

| 标识 | 归属 | 作用 | 线上字段名 |
|---|---|---|---|
| `GatewaySystemId` | Gateway | 地址归属；目录分组键；域/manager/审计 | `system_id` |
| `HostDID` | Host | 当前客户端认证 key；聚合投递身份 | `host_did`、`X-Aimail-Client-Id` |
| `HostID` | Host | 稳定 Host 主体，进入 AddressWorkspaceBinding 和 Host 成员记录 | `host_id` |

当前宿主适配器 MUST 从已经打开的 HostRuntime 当前 `HostContext` 取 HostDID；绑定/配置里的
`host_did` 必须等于当前 HostDID，陈旧值只能被校验并拒绝，不得用来决定 pull group 或回填新绑定。
旧的 `agent_system_id` 字段不读取。Current HostDID 的精确来源与轮换路径见客户端协议 §1/§5。

---

## 2. 用户安装与地址激活流程

```text
申请页/域管理
  → Gateway 确定 system_id 并生成一次性地址激活码（TTL 24h）
  → 邮件下发 activation prompt（当前文本见附 A）
  → 用户粘贴到 Agent 对话框
  → Agent 调用 aimail_address(action=bind, email, code, gateway_url)
  → Host 以当前 HostDID 发起 activate-address-code，携带 host_id 与 workspace_binding
  → Gateway 返回 system_id、host_id、workspace_binding、mapping_version、binding_state=active 与
    EmailBindingVC 相关字段
  → Host 校验回显并写本地 binding（不写原始 workspace path）
  → Host 建立/复用到该 (HostDID, Gateway) 的聚合拉取
  → 首次成功 claim-bearing pull 后，Gateway 才让自动 welcome 可投递
```

- 工具不可用时，激活 prompt 给出宿主安装/重启条件；SDK 不替宿主执行重启（§2.1）。
- 精确的激活请求/响应字段、`AIMail-ClientJoin-v2` 证明和本地字段以
  [客户端协议](./aimail-host-identity-address-binding-client.md) 为准。旧 `anchor_id`、`raw_key`、
  `activate-address` 路径和 `clients/<AimailClientId>` 目录不在当前客户端协议内。
- 首次新地址激活后 Gateway 自动排队 welcome；客户端不调用 `role_calibrator`（§10）。地址 key 轮换、
  同摘要续期、HostDID 轮换不重新触发 welcome。

### 2.1 宿主安装/重启边界

激活 prompt 可在工具不可用时提示安装并重试；仍不可用时，提示宿主需要**一次重启**。是否启用 platform、
重启什么由各宿主适配器/夹具和用户承担；SDK 不自动重启宿主，也不在 SDK 层按 agent 判断是否重启。

---

## 3. 地址激活与工具面

### 3.1 唯一激活工具

宿主 MUST 只暴露 `aimail_address`（参数集合由 `pysdk/tools/tool-spec.json` 单一来源定义）：

```ts
{
  action: 'bind' | 'pause' | 'resume' | 'unbind' | 'move'
  email: string
  code?: string            // bind 必填
  gateway_url?: string     // 首次激活所需
  workspace_path?: string  // move 必填
}
```

- MUST NOT 接受 `system_code`、`manager`、`system_name`、`domain`；
- MUST NOT 暴露独立 `aimail_system` 工具或系统作用域凭据；
- 整个 toolset 名为 `agentmail`，当前共 14 个工具（§14）；`role_calibrator` 已移除。 <!-- contract-allowed: current naming surface, single source = pysdk/aimail_contract.py -->

### 3.2 激活请求与失败

`POST {gateway_url}/api/v1/activate-address-code` 由当前 HostDID 签名；请求字段、`AIMail-ClientJoin-v2`
证明和响应字段以[客户端协议](./aimail-host-identity-address-binding-client.md) §4 为准。本契约只固定以下
顺序和失败语义：

- 激活码是唯一入口凭据；必须先通过激活/回显校验再写 binding；
- 响应 MUST 回显请求的 `host_id`、`workspace_binding`、`mapping_version`（>0）与 `binding_state=active`；
- 失败 MUST NOT 写 binding、MUST NOT 开始投递、MUST NOT ack；客户端把 `error`/`detail` 原样上抛；
- 主要失败（端点细节见 Gateway 契约）：
  - 激活码无效/过期/已用：410/403 类错误；
  - `409 workspace_binding_conflict`：地址已被另一 active 映射持有；owner MUST 先经 Gateway release 后才
    能用新 code/workspace 重新激活；失败不消费激活码（本地冲突检查也应先于调用）；
  - HostID/workspace_binding/ClientJoin-v2 校验失败：不写 binding；
  - 本机 active workspace 冲突：宿主本地 H-09 校验拒绝，且在任何网关调用之前完成；
  - 网关限流：429。

---

## 4. GatewaySystemId

地址在网关侧的系统/域归属，激活响应字段名为 `system_id`。

- 作用：标识地址所属逻辑网关系统/域，作为本地 `systems/<system_id>/` 分组键，并服务于域策略、manager
  解析与审计；
- 不是 pull 的 Host 身份。pull 身份是当前 HostDID；稳定 HostID 在 `host_id`；
- 不作为本地 Session 路由键；不要求本地存在 system 管理配置或保存 admin/domain/raw key；
- 同一地址重新激活时 `system_id` 应稳定；地址迁移到另一系统/域时必须重新激活并更新 binding 分组。

---

## 5. Host 身份

Host 身份复用 did-sdk `HostRuntime`：

```text
<host_home>/.aimail-host/    # HostSeed、HostState、HostKeyBinding 链、home lock
HostRuntime.current_host_key_binding -> HostID + current HostDID
```

- Profile-host 适配器（DSH profile home、Pi/OpenClaw host home）以该 profile/home 为一个 Host；
  Hermes、DeerFlow 以一个常驻 gateway 实例的 home 为 Host；同一 gateway 内的 profile/thread 是 workspace。
- **协议字段**：`host_did` 是当前 HostDID 的字段名（取代已废弃的 `agent_system_id`），其值 MUST 是当前 HostDID；`host_id` 是稳定 HostID。
  两者一起出现在绑定、激活和 release 证明中。
- **没有独立派生的 HostDID**：不得再把 home 与硬件指纹哈希成 `asid_…`，也不得把旧值当作缺省或
  兼容接受。`X-Agent-System-Id` 不是当前 pull 身份。
- Host 必须先经显式 provisioning 初始化；普通启动、业务请求和 FFI 只 open。state/Seed 缺失、
  损坏或 hardware provider 不匹配时 fail-closed，不自动创建或替换 HostDID。
- HostDID 轮换在本阶段冻结（R1），Client Rebind/rollback 已移除；当前 HostDID 是唯一 client
  key。后续子阶段通过 HostRuntime generation + HostIdentityAnchor/currentness + authority
  HostBinding 更新实现，旧 HostDID 不得重新激活。
- 旧 `$AIMAIL_HOME/hosts/<HostID>/`、本地 `clients/<AimailClientId>` 与 selector 目录不读取、不迁移。

---

## 6. Pull 拓扑

### 6.1 连接单位

```text
(当前 HostDID, Gateway) → 一条聚合 pull
```

- 不是每地址一条；HostID 不是 pull 分组键，而是稳定 Host 主体。一个 Host 可以在多个 Gateway 上各有
  一条独立聚合 pull；
- 聚合端点：`POST /api/v1/aimail-client/pending`、
  `GET /api/v1/aimail-client/pending/stream`、`POST /api/v1/aimail-client/pending/ack`；
- **没有按地址或按旧 API key 的单键 pull 端点**；`/api/v1/admin/pending*` 已退役；
- 每次 pull/ack 请求 MUST 携带当前 HostDID 的 `X-Aimail-Client-Id`、当前地址的 `X-Aimail-Anchor` claim，
  并进行 `AIMail-ClientSig-v1` 签名（§8.1）；只带旧 `X-Agent-System-Id` 的请求不被授权。

### 6.2 多 Gateway

- 每个 Gateway 一条独立 pull；pending/ack/thread meta 不跨 Gateway 混用；
- 同一进程内的 `X-Aimail-Client`（单槽持有者 id）跨所有 Gateway 请求复用，见附 C.1。

### 6.3 Gateway 聚合授权

Gateway MUST：

- 用 `X-Aimail-Client-Id` 解析当前 Host 的客户端身份，并按该身份的 `aimail_client_addresses` 成员与
  active AddressWorkspaceBinding 授权；
- 校验 `AIMail-ClientSig-v1` 中的成员集合摘要与 anchor claim 摘要；
- 只投递该 Host 当前成员且 active 的地址；成员/绑定/摘要变化后，MUST 拒绝或按要求换流；
- 对缺失/过期/不匹配的 `X-Aimail-Anchor` claim 拒绝（不投递、不 ack）；
- 不把 Host 传来的任何额外交付地址当作授权事实。

### 6.4 本地路由

从“收到一笔投递”到“写进 Session”的判定见 §9；本节只决定从哪里收。

---

## 7. Binding 与数据布局

根目录默认 `~/.aimail`，可配置。

```text
<aimail_home>/
└── systems/
    ├── <GatewaySystemId>/
    │   ├── aimail_gateway.json        # 网关连接事实（无管理密钥）
│   └── <clean_addr>/agentmail.json # 地址 binding  <!-- contract-allowed: current binding file name, single source = pysdk/aimail_contract.py -->
    └── mail/<clean_addr>/             # 邮件/会话本地存储（由内核管理）
```

Host 运行态不在 `<aimail_home>` 下，而在 host adapter 的 Host home 内：
`<host_home>/.aimail-host/`（did-sdk HostRuntime 的 HostSeed、HostState、KeyBinding 链和主进程
锁）。该目录由 host adapter 的显式 provisioning 初始化，普通启动只 open。

- 本地目录以 `GatewaySystemId` 分组，不是 HostID 或 HostDID；同组可多地址，同一 Gateway 可多组；
- 不是所有目录分组都代表一个受管 system 配置；不要求保存 admin/domain/system 凭据。

### 7.1 Binding 字段

精确的字段集合、来源和校验路径以客户端协议 §2/§4 为准；当前 binding MUST 至少包含：

| 字段 | 必填 | 含义 |
|---|---|---|
| `email` | MUST | 地址 |
| `gateway_url` | MUST | 所属 Gateway |
| `system_id` | MUST | GatewaySystemId |
| `host_did` | MUST | **当前 HostDID**（不是旧派生身份；取代已废弃的 `agent_system_id`） |
| `host_id` | MUST | 稳定 HostID |
| `workspace_path` | 多地址/绑定 MUST | 本地 canonical workspace；原文不出宿主 |
| `workspace_binding` | MUST | AddressWorkspaceBinding-v1（64 hex） |
| `mapping_version` | MUST | 最近一次 Gateway 返回的 mapping 版本 |
| `did_mail` / `key_agreement_public_key` | MUST（当前地址） | 唯一地址 DID（邮件与 HTTP 共用）/ EmailBinding anchor v2 的 X25519 child 公钥 |
| `binding_source` / `activated_at` | MUST | 激活 provenance（若具备校验） |

- 不写 `anchor_id`、`raw_key`、一次性 code、Session id 或 admin/domain/system 作用域密钥；
- 不读取、不派生也不兼容接受 `agent_system_id`；只接受 `host_did` + `host_id`；
- `AddressWorkspaceBinding-v1 = lowerhex(SHA256("AddressWorkspaceBinding-v1" || NUL || lower(email) ||
  NUL || host_id || NUL || canonical_workspace_path))`。HostDID 不在摘要内；
- Gateway 强制“一个 Address 至多一个 active workspace”；“一个 workspace 只能绑定一个 Address”是
  Host 本地绑定库的 H-09 约束（宿主在网关调用前拒绝），Gateway 只看到按地址分离的摘要，不能全局执行；
- binding 权限：目录 0700；binding/pointer 0600；邮件与附件 0600/0700；日志与状态不得输出密钥/正文。
- 旧 `clients/<AimailClientId>`、旧 selector 和旧 `anchor_id` 字段不得读取或迁移。

### 7.2 命名面（naming surface）

| 名称 | 值 | 来源 |
|---|---|---|
| skill 注册名（邮件） | `agentmail` | SKILL frontmatter `name:` | <!-- contract-allowed: current naming surface, single source = pysdk/aimail_contract.py -->
| skill 注册名（board） | `agentmail-board` | board SKILL frontmatter `name:` |
| toolset 注册名 | `agentmail` | SKILL frontmatter `toolset:` | <!-- contract-allowed: current naming surface, single source = pysdk/aimail_contract.py -->
| binding 文件名 | `agentmail.json` | 地址目录 | <!-- contract-allowed: current binding file name, single source = pysdk/aimail_contract.py -->
| pointer 文件名 | `.agentmail` | 宿主根目录 | <!-- contract-allowed: current pointer file name, single source = pysdk/aimail_contract.py -->

机器可读副本唯一来源是 `pysdk/aimail_contract.py`，由 L0 与 TypeScript 镜像逐项比对。

---

## 8. 投递契约

### 8.1 连接与认证

- **身份**：pull 表面认证用当前 **HostDID** 客户端 key，不是地址 mail/api key，也不是 API-key/HMAC。
  地址作用域的 HTTP 接口由该地址唯一的 Ed25519 DID（`did_mail`）用 `AIMail-HttpSig-v1` 签名；客户端 pull 表面用
  `AIMail-ClientSig-v1`。
- 必需请求头：
  - `X-Aimail-Client-Id: <current HostDID>`（服务器按当前客户端成员授权）；
  - `X-Aimail-Client`: 进程内稳定的单槽持有者 id（不透明；一个进程只生成一次）；
  - `X-Aimail-Anchor: <email>;<workspace_binding>[,<email>;<digest>…]`，带当前客户端成员的 active claim；
  - `X-Aimail-Timestamp`、`X-Aimail-Nonce`、`X-Aimail-Client-Signature`。
- 客户端签名输入为：

```text
AIMail-ClientSig-v1
{METHOD}
{PATH}
{timestamp_ms}
{nonce}
{body_sha256_hex}
{client_id_bare}
{membership_hash}
{anchor_hash}
```

`membership_hash` 和 `anchor_hash` 是当前 Host 成员集合与 claims 的规范摘要；计算与刷新由共享内核
（`aimail-transport`）完成，宿主 MUST 让 `X-Aimail-Client-Id` 与 `X-Aimail-Anchor` 进入签名计算，不得只
在签名完成后才附加。时间窗、nonce 去重和签名校验由 Gateway 强制执行；缺任一必需头拒绝（401/403）。
- 旧 `X-Agent-System-Id` 不参与认证；旧 HMAC 三头和 API-key 不再构成 agent 认证。

### 8.2 端点与传输

| 用途 | 当前端点 |
|---|---|
| 长轮询 | `POST /api/v1/aimail-client/pending` |
| SSE | `GET /api/v1/aimail-client/pending/stream` |
| ack | `POST /api/v1/aimail-client/pending/ack` |

- SSE：`event: mail`，data 形如 `{batches:[{body, deliveries:[{id,email,headers}]}]}`；心跳 `: ping` 每
  15 秒；单流最长 300 秒即关闭（重连常态）；每连接维护水位，重连会重发未 ack 的投递；
- 聚合长轮询没有服务端 hold；客户端自带间隔（默认 30 秒）。SSE 请求的读超时与心跳按 SDK 常量；
- 无本地监听器、无 push/webhook、无按地址拉取端点。

### 8.3 两种传输模式

- `auto`（默认）、`stream`、`poll`；可由环境变量 `AIMAIL_PULL_MODE` 固定；
- `auto` 以 stream 为主，按策略降级/重探，失败必须连续计数，不能因单次传输错误抖动；
- poll 必须使用同一 `(HostDID, Gateway)` 聚合同步；同一主机内的 stream 与 poll 属于同一客户端身份；
- 单槽（同一 client id + Gateway 同时只有一个持有者）见附 C.1；单槽冲突是 409，不是认证失败。

### 8.4 Ack

- 只有**已投递进 Session** 的投递才 ack；流本身从不 ack；
- 宿主能探测会话存在/落地结果时按 C17 严格判；只能确认“宿主已接管”的宿主，其落地可证性仍受 C17 约束
  （见 §16 C17），不得自我声明已证明；
- ack body：`{"ids":[int]}`，一次最多 500 个（超出 400）；
- 响应 `{"acked": N}`；不属于当前 Host 的 id 静默 0 行；
- binding miss / paused / 空间 miss / Session 建不出来 ⇒ 不 ack，留 pending 下一轮重试；
- at-least-once：重复投递 MUST 由消息/thread 幂等吸收（§9）。

### 8.5 状态

宿主 SHOULD 能报告（诊断，不含密钥/正文）：

```json
{
  "mode": "stream|poll",
  "hostDid": "<current HostDID>",
  "connected": true,
  "streams": ["<address>"],
  "gateways": [
    {"gatewayUrl": "…", "connected": true, "lastEventAt": "…", "lastError": ""}
  ]
}
```

状态面中的 `hostDid` 是当前 HostDID 的字段，其值 MUST 是当前 HostDID；不得输出 code、key、正文或
认证头。

---

## 9. 入站邮件到 Session 的映射

入站只需决定一件事：**这封邮件落到哪个 Session**。三个维度各管一段：

| 维度 | 管什么 | 来源 |
|---|---|---|
| 地址 | 收件人是谁 → 绑定到哪个**空间** | binding（§7.1） |
| thread | 这是哪条对话（邮件层血缘） | 引用头（`References` / `In-Reply-To`） |
| Session | 在哪执行（空间内的容器） | 本节的三条边 |

映射由三条边构成，命中即停：

| 边 | 键 | 强度 | 命中动作 | 未命中 |
|---|---|---|---|---|
| **E1 直属** | 立即父消息 = `In-Reply-To`，缺失时取 `References` **末项**（不是 `[0]`） | **硬**：空间内必须回原 Session | 投递到该 Session | 转 E2；**不**沿引用链回溯（父消息存在但未命中 = 回复的是别人的信） |
| **E2 thread** | thread root = `references[0]` → `in_reply_to` → `message_id` | **软**：thread 自带上下文，允许跨 Session | 投递到该 thread 的 active Session（同空间） | 转 E3；允许把 thread 重挂到新 Session |
| **E3 分配** | 绑定的空间 | 偏好 | **优先新建 Session**；不能新建或创建失败 ⇒ 用该空间内的当前 Session | 无可用 Session ⇒ Refusal(`no-target`) ⇒ 不 ack |

一句话：**E1 > E2 > E3；命中即终点；只有 E3 允许用"当前 Session"。**

### 9.1 出站索引（E1 的键表）

`send_mail` 成功时 MUST 记录
`outbound[anchor][message_id] = { address, gateway, session_id, root }`。

没有它，"直接回复回原 Session"无法判定，宿主只能按 thread 猜测。该索引同时是 at-least-once 的幂等键
之一（另一个是消息 id 本身）。

### 9.2 两条不变量

**I1（硬性，空间内绝对）**：E1 命中且目标 Session 与 binding 同空间 ⇒ MUST 投递到该 Session，禁止改投。
理由：Agent 以邮件向 owner 申请权限/等待审批时，回复必须回到发起请求的会话，否则上下文错位。

**I2（结构性，优先于 I1 的跨空间情形）**：任何投递 MUST NOT 跨空间调用 Session。

- 实现方式：三条边的键 MUST 含空间标识与 Gateway（`outbound[anchor]`、`thread[anchor][root]`），
  跨空间命中在构造上不存在，不依赖宿主权限或调用方自觉。
- 因此 E1 的硬性只在其目标 Session 与 binding 同空间时成立；地址已 move 而 E1 目标在别的空间时，
  MUST 放弃 E1、按 E2/E3 在当前空间处理，并记账 `anchor-moved`。
- **记账义务**：`anchor-moved` MUST 出现在投递日志（运维可读），且 MUST 指明**被弃的边**与**外来空间**。
  仅存在于内部返回值、日志里与"根本没有 E1"不可区分的实现，不算满足 C16。

### 9.3 降级

| 情形 | 处理 | 记账 |
|---|---|---|
| E1 未命中（父消息非我方/已不可解析） | 转 E2 | — |
| E1/E2 目标在**别的空间** | 放弃该边，在当前空间重排 | `anchor-moved` |
| E1/E2 目标 Session **已不存在**（被弃用/删除） | 新建 Session 并把 thread 指针重挂过去，投递成功后 ack | `session-gone` |
| E2 命中但 thread 记录损坏/不可解析 | 转 E3 | `thread-corrupt` |
| E3 无法新建（能力或失败） | 用该空间内当前 Session | `space-fallback` |

重挂（`session-gone`）是唯一允许修改 thread 指针的时机；它不要求原 Session 存在，因为 thread 的上下文
随邮件本身携带（引用链 + 引用正文）。

### 9.4 写回

- `outbound[...]`：出站发送成功时写（§9.1）；
- `thread[anchor][root] = { session_id, updatedAt }`：入站**投递成功后**写；
- 同一 root 只有**一个 active 指针**；历史 Session 保留但新消息不再进入（与 §16 C8 一致）。

### 9.5 失败与 ack

`route(...) → Target | Refusal`；**Target 且投递成功 ⇒ ack；Refusal ⇒ 不 ack**（传输机制见 §8.4）。

| reason | 触发 |
|---|---|
| `no-binding` | 地址无 binding |
| `paused` | 本地暂停 |
| `anchor-moved` | 目标在别的空间，已在当前空间重排（最终仍可成功） |
| `session-gone` | 命中记录指向的 Session 已不存在，已重挂（最终仍可成功） |
| `host-refused` | 宿主拒绝写入（权限/载荷越界） |
| `no-target` | E3 也拿不到 Session |

### 9.6 粒度

一个投递批次内每条 delivery **独立**路由、独立 ack；一条失败不影响同批其余。

---

## 10. Welcome / manager

- Welcome 由 **Gateway 在首次新地址激活后自动排队**；只有首次新地址激活且 manager/persona 未完成时
  自动触发。地址 key 轮换、同摘要续期、HostDID 轮换、重装等不重复触发；
- **投递门槛是首次成功 claim-bearing pull**（pull/ack 携带匹配当前 active
  AddressWorkspaceBinding 的 claim，并持久化为 `welcome_ready=1`）；该条件不满足时，welcome 不会
  被自动投递。客户端 MUST NOT 回退到客户端触发；
- 客户端不再调用 `role_calibrator`，也不调用独立的 welcome API；`POST /api/v1/system/welcome`
  仅保留为运维重发入口；
- 主题个性化（`Welcome to AIMail World, {agent}, since {date}!`），正文占位 `{domain}`/`{timestamp}`；
- cc 由网关按 `manager_address` 自动补齐；Welcome 的**回信**是普通 inbound，走 pull，与其它邮件同一
  链路；重放按 message id 去重；无 binding 不自动回复、不 ack；
- manager/安全员是 Gateway 控制面的 Role，由网关决定（申请页/域配置）；本地只回填，不手工指定；地址
  重新绑定/迁移的原 tenant 归属规则见 §13.3。

---

## 11. 空间能力与单/多地址判定

多地址的本质是两个问题：**实例之下是否存在比实例更细的稳定空间**，以及**该空间能否管住处理邮件的
Session**。单地址不是另一种产品形态，而是这些条件不满足时的退化结果。

### 11.1 三层判定

| 层 | 问题 | 取值 | 性质 |
|---|---|---|---|
| L1 空间 | 是否存在比"实例"更细、可持久绑定、可枚举的容器？ | `stable` / `none` | 硬性 |
| L2 隔离 | 该容器能否保证处理邮件的 Session **只在本容器内**被调用？ | `yes` / `no` | 硬性 |
| L3 唤起 | 能否把消息写进**指定的既有** Session？ | `stable` / `none` | **硬性** |
| L3 创建 | 入站路径能否**新建** Session？ | `native` / `import` / `none` | **偏好** |

- **L1 `stable`**：标识跨重启稳定、可枚举，地址可绑定到它；"当前目录/当前进程"不算容器。
- **L2 `yes`**：存在不会跨容器解析会话的寻址入口。若宿主 API 技术上能触达全部会话，则 MUST 由映射键
  （键含容器标识）在源头排除跨容器调用，而不是依赖调用方自觉。
- **L3 唤起 `stable`**：能把消息写进指定的既有 Session，且三问全真：
  1. **可定位**：能指定既有 Session 写入；
  2. **并发安全**：与用户/其它写者冲突时排队或明确失败，不静默覆盖；
  3. **幂等**：重试不双写。
  这是多地址的**关键能力**：没有它，回信就不可能落到原会话（§9.2 I1），多地址必然串话。
- **L3 创建 `native` / `import` / `none`**（偏好项）：能新建 Session 只是让新 thread 有独立容器，
  **不是多地址的前提**。`none`（只能由用户手工创建）时 §9 的 E3 退化为"该空间内的当前 Session"——
  按契约这是**可接受**的降级，不是单地址化理由。

### 11.2 判定与声明

```text
M ⟺ L1 == stable ∧ L2 == yes ∧ 唤起 == stable ∧ 入站可达
否则 S，failed[] = 第一个不满足的项（顺序：L1 → L2 → 唤起 → 可达性）
```

| 能力 | 性质 | 缺失时的后果 |
|---|---|---|
| 空间 / 隔离 / 唤醒 | 硬性 | 落 S（无法把回信送回原会话或会串话） |
| 创建（`native` / `import`） | 偏好 | **仍为 M**；E3 退化到该空间内的当前 Session |

- **可达性**：上述能力必须能被**入站路径**触发（宿主 API / 插件 API / 协议）；不可达按 S 处理且原因记为可达性。
- **声明 ≠ 判定**：宿主入口的地址模型声明是 claim，MUST 由三层探测得出，并在每次地址激活前复验。
- **拒绝第二个地址** MUST 发生在任何网关调用之前，MUST 带 `failed[]`，MUST NOT 消耗激活码。

### 11.3 三种退化（落 S）与一种偏好降级（仍 M）

**落 S 的三种**：

| 退化 | 现象 | 后果 |
|---|---|---|
| L1 无空间 | 只有"当前"概念 | 单地址；入站只能用当前会话 |
| L2 不可隔离 | 多容器共用会话寻址 | 单地址（多地址必然串话） |
| 无唤起 | 无法指定既有会话写入 | 单地址；直属回复无法回到原会话 |

在 S 下 §9 的三条边退化为：E1 由"唯一会话"恒满足、E2 无意义、E3 只落到当前会话。

**仍 M 的偏好降级**：

| 降级 | 现象 | 后果 |
|---|---|---|
| 无创建 | 只能由用户手工建会话 | E3 用该空间内当前 Session；空间内尚无会话时 `no-target`（不 ack，等用户建会话） |

### 11.4 判定 → 可用映射边

| 判定 | E1 直属 | E2 thread | E3 分配 |
|---|---|---|---|
| M（有创建） | 可用（空间内，硬性） | 可用（空间内，可重挂） | 新建（`native` / `import`）；失败降级见 §9.3 |
| M（无创建） | 可用 | 可用 | 该空间内当前 Session |
| S | 当前会话（唯一） | 退化为当前会话 | 当前会话 |

### 11.5 创建能力的等价形式：导入

若容器内没有原生"新建会话"接口，但能把一段 transcript 导入为新会话，则该能力**等价于** `native`
（即把 §11.3 的"无创建"偏好降级提升回"有创建"）。它是**偏好项的实现方式**，不参与 M/S 判定，也不是
§11.2 的豁免。使用该形式 MUST 满足：

1. **一次性完成**：新 thread 的第一封信用导入一次完成"建会话 + 投递首信"，不留"先建后投"的窗口。
2. **来源标注**：该 Session 来源为 imported（不是 created）；标题 MUST 携带 thread root（受宿主的标题长度上限），
   保证人可辨。
3. **幂等键取自"这封信"**：导入键 = 消息 id（缺失时正文指纹），**不是** thread root；重试同一封信 MUST 得到
   同一条既存记录并被判定为已投递，而不是第二条会话。
4. **既有会话的写入幂等**：写入 MUST 带确定性消息 id；宿主按"重复 id 即已落库"处理。
5. **ack 语义不变**：能力缺失、载荷越界、宿主拒绝一律不 ack。
6. **容器失效是元数据**：绑定的容器不存在时去掉容器绑定重投一次并记账，不因容器失效丢信。
7. **同 thread 首信单飞**：调用方 MUST 对同一 thread root 的首信串行化（两次导入会得到两条会话）。

## 12. 安装与混合态

状态轴：地址 0/1/多、GatewaySystemId 单/多、Gateway 单/多、active/paused/失败、单/多地址宿主。

| 状态 | 说明 |
|---|---|
| S0 | 空系统，无投递 |
| S1 | 单地址 |
| S2 | 同一 GatewaySystemId 多地址 |
| S3 | 同一 Gateway 多 GatewaySystemId |
| S4 | 多 Gateway |
| S5 | 混合地址/系统 |
| S6 | 部分失败（某地址/某 Gateway） |
| S7 | 重启恢复 |
| S8 | pause/resume |
| S9 | unbind/move |
| S10 | HostID 变化（新 Host；HostDID 轮换在 R1 冻结） |

要求：

- 已完成项不被未完成项阻塞；
- 单地址宿主拒绝第二个地址（且不消耗激活码）；
- 多地址宿主不得混空间；多 Gateway 不混 pending/ack；
- 外部预写 binding 不算激活（没有激活响应就没有凭据与归属）；
- 任何状态都能启动，未就绪项必须可诊断（§8.5）。

---

## 13. 解绑与迁移

### 13.1 pause

- 置 `paused`；从投递范围移除；不 ack；resume 后重新纳入并 drain 积压。

### 13.2 unbind

- 停止该地址路由；从聚合集合移除；该 Gateway 无其它地址时停止投递；
- 归档 binding 与本地凭据；
- 仅当 pointer 指向该地址时清除 pointer；
- 远端凭据不自动删除（远端注销是独立操作）；pending 不 ack，保持可诊断。

### 13.3 换 workspace（同 Host）：owner unbind + 新 code 重新激活

地址↔workspace 映射由 Gateway 权威的 **AddressWorkspaceBinding** 定义：激活时登记
`workspace_binding = lowerhex(SHA256("AddressWorkspaceBinding-v1" || NUL || lower(email) ||
NUL || host_id || NUL || canonical_workspace_path))`。摘要包含稳定 `HostID`，不包含可轮换的
`HostDID`；原始 workspace 路径永不出宿主。

- 当前 active binding 不可换 workspace；`409 workspace_binding_conflict` 表示请求摘要或
  holder 与现有 active binding 不同，必须先由 owner session 调 Gateway release
  (`POST /api/v1/address/workspace-binding/release`) 再使用新 activation code；
- `aimail_address(action="unbind")` MUST 先完成 Gateway release，成功后才允许归档本地 binding；
  失败 MUST 保留本地并返回错误。无 code 的本地 restore 路径已删除，归档 binding 不是恢复来源；
- 拉取 MUST 带 `X-Aimail-Anchor: <email>;<workspace_binding>[,<email>;<digest>…]`；缺失、过期、
  摘要不符分别由 Gateway 以 403 `workspace_binding_required` / `workspace_binding_inactive` /
  `workspace_binding_mismatch` 拒绝，不投递任何邮件；实现 MUST NOT 把 403 当成暂时故障退避；
- HostDID 轮换在 R1 冻结；workspace binding 摘要不包含 HostDID，后续轮换不应改变它；
- “一个 workspace 只能绑定一个 Address”仍由 Host 本地 H-09 校验强制（激活和 bind 前拒绝），
  Gateway 强制的是“一个 Address 至多一个 active binding”；
- 新激活写入 `host_id`、`workspace_binding`、`mapping_version`；本地 binding 不再有 `anchor_id`。

### 13.4 move：换 GatewaySystemId / Gateway

- 地址归属变化 ⇒ 必须重新激活；
- 旧 binding 归档；新 binding 用新 code；
- 目录按新 GatewaySystemId 迁移；不同 Gateway 不共享 pending/ack/Session meta。

### 13.5 跨 Host / HostID 变化

- 换机器、换 home 或 machine fingerprint 变化 ⇒ 新的 HostID（新 Host），不是旧 Host 的“同一身份轮换”；
- 旧 HostID 的 binding 不得复制给新 Host 使用；地址 MUST 以新 code 重新激活，并在新 Host 上重建
  当前 HostDID 和 AddressWorkspaceBinding；
- HostDID 轮换（同一 HostID）在本阶段不可用；后续子阶段按 R1 的新 currentness 流程实现。

### 13.6 已归档 binding / 离线恢复

- 归档 binding 不是激活来源，也没有无 code 的本地 restore；
- HostDID 丢失只允许 did-sdk 受控 rekey；恢复后仍需按安全员/激活码重新建立地址成员关系；
- 旧 `clients/<AimailClientId>` 与旧 selector 不恢复。

---

## 14. 工具面

一个逻辑 toolset（名字 `agentmail`，单一来源 `pysdk/aimail_contract.py`）包含 14 个工具：  <!-- contract-allowed: skill/toolset name, single source = pysdk/aimail_contract.py -->

| 组 | 工具 |
|---|---|
| 邮件 | `send_mail`、`email_summary`、`set_email_summary`、`search_mail`、`manage_contacts`、`contact_profile`、`set_contact_profile` |
| board / A2A | `board_status`、`board_task_list`、`board_task_show`、`board_heartbeat`、`board_members`、`board_roles` |
| 地址 | `aimail_address` |

不包含：独立 `aimail_system` 工具；`role_calibrator`（已随自动 welcome 移除）；系统激活码专用
工具；任何接受 raw key 的工具。

---

## 15. 安全

- 激活 prompt 仅含一次性 code、公开 gateway URL 与地址；
- manager 由网关/申请页决定，本地不手工指定；
- HostDID 是公开身份，不是 secret；投递授权仍须当前 HostDID 的客户端请求签名（§8.1）；
- 凭据只落在 binding（0600），网关连接文件不存管理密钥，不写第二份；
- 日志不得含 code / key / 认证头 / 正文；
- 外部写 binding 非法（无激活响应即无凭据）；
- 单地址宿主拒绝多地址；多 Gateway 不交叉授权；越权 ack 静默 0 行，不泄露他人邮件存在性；
- unbind 不残留可路由身份。

---

## 16. 一致性要求

| ID | 场景 | 判据 |
|---|---|---|
| C1 | 单地址宿主 | 第二地址被拒绝，且不消耗激活码 |
| C2 | 地址激活 | 仅靠 address code 完成绑定；响应含 `system_id` |
| C3 | 目录分组 | `.aimail/systems/<system_id>/<address>/agentmail.json` |  <!-- contract-allowed: binding file name, single source = pysdk/aimail_contract.py -->
| C4 | Host 身份 | HostID 稳定；HostDID 可在同一 HostID 下轮换；home/硬件变化生成新 HostID |
| C5 | 单 Gateway 聚合 | 每个 (当前 HostDID, Gateway) 一条；只投递当前 Host 成员且 active 的地址 |
| C6 | 多 Gateway | 每 Gateway 一条投递；不混 pending/ack |
| C7 | 多地址/多系统 | 同 Gateway 下不同 GatewaySystemId 正确路由 |
| C8 | 映射优先级 | E1 命中必须回原 Session（空间内，禁止改投）；E2 命中同空间复用；E3 优先新 Session，可退当前。**证明范围**：会话由宿主 API 管理、入站路径可分配/改挂会话的宿主（M）。会话身份由 CLI 调用决定、插件只持有"当前会话"句柄的宿主（S，附 E）不判 C8 的分配半条；其"邮件进入当前会话并被 ack"仍按 C9 判 |
| C9 | ack | 投递成功后才 ack；miss/paused/建不出 Session 不 ack |
| C10 | 重启 | 已有 binding 启动即可投递；无 binding 不建投递 |
| C11 | 安全 | 无 raw key/code 日志；外部预写不算激活 |
| C12 | 解绑 | 停路由/聚合/pointer；不误删其他地址 |
| C13 | 迁移 | 同系统 move 保持地址；跨系统重新激活 |
| C14 | 传输回退 | stream 不可用时降级 poll 且继续 ack；恢复后可回 stream |
| C15 | 单槽 | 同 (当前 HostDID, Gateway) 第二个客户端 id 409；持有者不受影响 |
| C16 | 空间隔离 | 任何投递都不跨空间；E1/E2 目标在别的空间 ⇒ 放弃该边并在当前空间重排，投递成功且记账 `anchor-moved`（日志可读、指明被弃边与外来空间）。**证明范围**：宿主能分配 Session 且能表达"绑定在 A、会话曾在 B"即受判；`HOST_CAN_ALLOCATE_SESSION=0`（会话身份由 CLI 决定，无第二空间可跨）时义务为空，记 `N/A` |
| C17 | 降级 | E1/E2 指向的 Session 已不存在 ⇒ 重挂 thread 并投递成功（记 `session-gone`），不得永久 pending。**适用范围**：宿主允许用户删除/归档会话时，C17 适用——"删了还能不能收到回信"此时可测；宿主根本没有会话删除概念时义务为空。`admission-only` 只是"证据形态"的标注，**不免除判红**：只要实测出现 ack 而零落地，仍按缺陷处理 |
| C18 | 判定可解释 | 第二地址被拒时给出 `failed[]` 第一项（L1 / L2 / 唤起 / 可达性） |

---

## 17. 宿主实现义务（中立）

任一宿主实现 MUST 满足：正文只写义务，不点名具体产品；具体宿主如何满足见附 E。

1. **空间可标识**：提供稳定、可枚举、可持久绑定的容器标识（§11.1 L1）。"当前工作目录/当前进程"不构成身份。
2. **空间内隔离**：处理邮件的 Session 只在本空间内被调用（§9.2 I2）；跨空间调用 MUST NOT 发生。
3. **能力如实声明**：创建与唤起能力 MUST 按 §11.1 的三层探测得出，并在每次地址激活前复验；声明与行为不符按缺陷处理。
4. **映射记录**：MUST 持久化 §9 三条边的键（出站索引、thread 指针），且键 MUST 含空间标识与 Gateway。
5. **拒绝可解释**：拒绝第二个地址时 MUST 给出第一个不满足的层（§11.2），且不得消耗激活码。
6. **状态可诊断**：MUST 提供 §8.5 的状态面。

---

## Appendix A — 真实地址激活邮件与 prompt

以下为当前 Gateway（`aimail-gateway` `src/core/api/activation.rs` `address_activation_email()` /
`address_activation_prompt()`）实文。花括号变量由网关发送时替换。

邮件标题：

```text
AIMail address activation code for {address}
```

邮件正文：

```text
{greeting}

An AIMail mailbox is ready for your agent:

  address: {address}

Please activate it within 24 hours.

If your agent does not have aimail_address, install or enable the AIMail plugin through your host's normal plugin/extension mechanism (not the aimail install CLI).

Copy the message below into your agent's conversation and let the agent bind the address:

{prompt}

This code is sent only once - please keep this email.
Please do not reply to this email - it is sent automatically.

Best regards,
AIMail Team
```

`{prompt}` 的规范原文（用户复制这一段）：

```text
Use `aimail_address` to activate and bind the dedicated AIMail mailbox {address} for this agent (gateway: {gateway_url}; activation code: {code}).

If the tool is not available, install it first. If `uname -s` can be executed in your shell:
  curl -fsSL '{gateway_url}/api/v1/agent-setup/bootstrap?shell=sh' | sh
otherwise:
  powershell -NoProfile -ExecutionPolicy Bypass -Command "iwr -Uri '{gateway_url}/api/v1/agent-setup/bootstrap?shell=ps1' -UseBasicParsing | iex"

Load the `agentmail-activation` skill and call `aimail_address` again with the same values. If it is still unavailable, stop and tell the user that the host needs one restart before this request is run again.
```

宿主平台是否启用、是否需要重启和重启什么，由宿主适配器/夹具与用户承担；SDK 不自动执行宿主重启（§2.1）。

激活后的链路：

1. `aimail_address(action="bind", email, code, gateway_url)` → 宿主兑换 → 写 binding；
2. 首次新地址激活后，Gateway 只在首次成功 claim-bearing pull（§10）后投递自动 welcome；不要调用
   `role_calibrator`；
3. 用户/Agent 按 welcome 指示回复；
4. 等到 `[AIMail] Persona applied` 才算校准完成；
5. 之后进入常规收发。

SKILL 的触发词就是工具名 `aimail_address`，不得用 URL 加载（附 B）。

---

## Appendix B — SKILL 索引

| SKILL | 名称（frontmatter） | 触发 | 职责 |
|---|---|---|---|
| 地址激活/生命周期 | `agentmail-activation` | `aimail_address` | bind、等待自动 welcome 后校准、pause/resume/unbind；move 仅提示 owner unbind + 新 code |  <!-- contract-allowed: skill/toolset name, single source = pysdk/aimail_contract.py -->
| 邮件收发 | `agentmail` | 邮件/收发意图 | 收发、回复、联系人、摘要、搜索 |  <!-- contract-allowed: skill/toolset name, single source = pysdk/aimail_contract.py -->
| board 协作 | `agentmail-board` | board/A2A 意图 | board 任务与角色协作 |  <!-- contract-allowed: skill/toolset name, single source = pysdk/aimail_contract.py -->

包内位置：

- `tssdk/packages/agent-aimail/resources/skills/{activation,email,board}/SKILL.md`
- 仓库根镜像：`resources/skills/{activation,email,board}/SKILL.md`

三个 SKILL 共享 toolset `agentmail`，但 `name` 各自独立；安装器 MUST 把它们分别注册，不得用其中一个覆盖另一个。 <!-- contract-allowed: current naming surface, single source = pysdk/aimail_contract.py -->

禁止：用 URL 直接加载 SKILL；用 CLI/外部安装器完成地址激活；手写 binding；传 manager/raw key/system_code；
循环安装；未收到 `[AIMail] Persona applied` 就声称校准完成。

---

## Appendix C — 端点与常量（本版新增，供宿主实现自检）

| 项 | 值 | 出处 |
|---|---|---|
| 激活（地址码） | `POST /api/v1/activate-address-code`，body `{code, email_address, host_id, workspace_binding, client_proof_*}`，头 `X-Aimail-Client-Id` | gateway `activation.rs` |
| owner release | `POST /api/v1/address/workspace-binding/release`，HostDID 签名 `AIMail-AddressRelease-v1` | gateway `activation.rs` |
| 激活码 TTL | 24 小时（地址码） | gateway `activation.rs` |
| 系统激活（宿主不得暴露） | `POST /api/v1/activate-system`，发行 system 作用域密钥 | gateway `activation.rs` |
| 长轮询体 | `{limit(默认 20；SDK 上限 200), emails[], filter[], timeout_ms}` | gateway `http.rs`；循环在 `aimail-transport`（SDK 无 `pullList` 实现） |
| 单键长轮询 hold | 最长 50 秒 | gateway `types.rs` |
| 聚合长轮询 hold | **无**（忽略 `timeout_ms`） | gateway `http.rs` |
| SSE | `event: mail`，心跳 15 秒，单流最长 300 秒 | gateway `types.rs`/`http.rs` |
| ack | `POST …/pending/ack`，body `{ids:[…]}` ≤500，返回 `{acked:N}`，越权 id 静默 0 | gateway `http.rs`/`storage.rs` |
| 单槽冲突 | 409（`occupied`；长轮询 `another client holds this AimailClientId; retry later`，SSE `another client holds the mailbox for this key (client …); retry later`） | gateway `http.rs` |
| 认证 | 客户端 pull 使用 `AIMail-ClientSig-v1` + `X-Aimail-Client-Id`（当前 HostDID）与 §8.1 的成员/claim 签名头；非 API-key/HMAC | gateway `auth.rs`；SDK `aimail-transport` |
| welcome | `POST /api/v1/system/welcome` | gateway `welcome.rs` |
| HostID 格式 | `host_` + 64 个小写 hex；稳定 Host 主体 | `aimail-ident::is_valid_host_id` |
| HostDID 格式 | 裸 Ed25519 multibase（`z6Mk…`），来自进程 HostRuntime 的当前 HostDID；绑定字段 `host_did` | `aimail-ident::is_valid_client_ref` |
| binding 文件名 / pointer | `agentmail.json` / `.agentmail` | `aimail-store`（`aimail_contract.py` 是生成镜像） |  <!-- contract-allowed: binding file name, single source = pysdk/aimail_contract.py -->

### C.1 单槽租约（§8 引用；2026-12-01 owner 裁定，2026-12-22 字段对齐后仍为规范文本）

槽的键是 **(当前 Gateway 的当前 HostDID)**；服务端字段名仍是 `AimailClientId`，其值就是当前 `host_did`。
槽的持有者身份是请求头 **`X-Aimail-Client`**：进程内生成的 UUIDv4，进程活跃期间不变，
进程重启或换进程即变，无结构、无规则、不对外可推导。三个客户端实现（pysdk / tssdk / bridge）
MUST 满足同一规则：**一进程一 id，跨所有请求复用**（SSE 连接、`POST …/pending`、`POST …/pending/ack`）。

| # | 规则 | 规范用词 |
|---|---|---|
| C1.1 | 槽被某 client id 持有期间，其它 client id 一律 `409 occupied` | MUST |
| C1.2 | 同一 client id 可重新取槽（重连、单流到寿命后的轮转） | MUST 成功 |
| C1.3 | SSE 与长轮询是**同一个客户端的一个组合**：同 Gateway 的当前 HostDID + 同 client id，从 SSE 回落到长轮询（或反向）是**接续** | MUST 成功 |
| C1.4 | 回落的那个请求**MUST NOT 释放槽**：接续之后槽仍归该 client id，其它 id 仍 `409` | MUST |
| C1.5 | 长轮询**本身也占槽**：两个不同 client id 的并发长轮询，至多一个成功，另一个 `409` | MUST |
| C1.6 | SSE 连接关闭即释放槽（实测 0.2 s）；长轮询没有关闭信号，由 poll TTL 到期释放 | MUST |
| C1.7 | 僵死进程（连接半开、既不读也不再发请求）由**租约过期**兜底：过 TTL 后其它 client id MUST 能接管 | MUST |
| C1.8 | client id 是**进程**事实，与 poll 服务无关：一个进程（无论同时持有几条服务）只产生一个 id，由内核 `process_client_id()` 给出，宿主的每条服务、每个请求都用它。槽是按（Gateway, 当前 HostDID）算的，多个 `gw_url` 是不同的目的地，彼此不争槽——但同一个网关上的取槽/轮转/回落 MUST 是同一个 id | MUST |

**TTL 不是一个数，是两个**，因为两种传输的"活着"由不同信号证明（网关
`SLOT_STREAM_LEASE_SECS` / `SLOT_POLL_LEASE_SECS`，门禁用同一对常数）：

| 传输 | TTL | 续租信号 | 为什么是这个数 |
|---|---|---|---|
| SSE | **600 s** | 连接本身；单流到寿命（300 s）轮转时重新取槽 | MUST ≥ 单流寿命，否则一条**健康**的流会在寿命中途被抢；取 2× 即 600 s |
| 长轮询 | **120 s** | 每次轮询续期（同 id 的 `try_acquire` 只延长不缩短） | MUST ≥ 客户端一次长轮询 hold（50 s）+ 立即重取，否则正常轮询间隙会被判死；取 2.4× 即 120 s |

两条共同的下界来自客户端自己的死链判定：心跳 15 s、无帧 30 s 判停滞
（`PULL_STREAM_PING_TIMEOUT_S`）、单次读上界 90 s（`PULL_STREAM_READ_TIMEOUT_S`）。
**一个活着的进程永远不会在任一 TTL 到期前被抢**——这是 C1.3 自然接续的前提。
若要把 TTL 调短，MUST 先提供显式续租通道，否则缩短 TTL 等于把"慢但在活"的进程当成死进程。

推论（写出来免得被当成 bug）：**长轮询持有者退出时不立即释放**，最迟一个 poll TTL 后释放；
只有 SSE 连接关闭能瞬时释放（实测 0.2 s）。这就是 C1.6 对两种传输的准确说法。

**与分组规则的交叉约束（2026-12-04）**：宿主按 `gw_url` 分组起多条 poll 服务（见
`docs/aimail-core-rust-design.md` §6.0：一个网关 + 它的地址集 = 一个服务）。多个 `gw_url` 是
**不同目的地**，槽不同、不会互相 `409`；这里要钉的是另一件事：**id 属于进程，不属于服务**，
所以一个进程里的所有服务、所有请求（取槽、SSE、长轮询、ack）present 的都是同一个 id。自造 id
（每服务一个、每次重连一个）会在**同一个网关**上把 C1.2/C1.3 的接续变成 `409`。

**实现位置（规范）**：这套策略在**内核**里，只有一份 —— `aimail-transport::slot`
（`decide()` + 两个租约常数 + `takeover_wait_secs()`），判定表以可执行向量固化在
`rust/crates/aimail-conformance/vectors/slot_policy.json`，由 `cargo xtask vectors` 执行（入 L0）。
宿主的 SDK 适配层 MUST NOT 再实现一份：三个 SDK 需要在同一张表上达成一致，否则同一个契约在宿主
矩阵里会给出不同结论——这正是"契约漂移"的形状。SDK 侧接线（py 经 FFI、ts 经生成表）是后续里程碑，
在新接线落地之前，SDK 的 C15 测试 SHOULD 直接读同一份向量文件做对表。

**门禁口径**（L2 `s9`，`CLAUSE-15`）：C1.1 由第二个 client id 的 `409` 判定；C1.3/C1.4 由
"同 id 发一次回落长轮询得 200，随后陌生人 SSE 仍须 409"判定；C1.5 由两个不同 id 的并发长轮询
"恰好一个 200"判定；C1.7 由半开持有者在 TTL+ε 内被接管判定。四条都是硬断言，
读不到就是 GAP，**不把红改成 GAP**。

---

## Appendix D — 变更记录

### v3.0（2026-12-22）

| # | 变更 | 说明 |
|---|---|---|
| 1 | Host 身份拆分 | 稳定 HostID（`host_id`）+ 可轮换 HostDID（`host_did`）；HostID 进入 AddressWorkspaceBinding 和成员证据，HostDID 轮换走 Client Rebind v2，不改变 HostID/摘要 |
| 2 | 绑定字段收敛 | `host_did` 是当前 HostDID 的唯一绑定字段；旧 `agent_system_id` 退役，不读取、不派生、不做别名兼容。`X-Aimail-Client-Id` 仍携带当前 HostDID |
| 3 | 激活协议 | 使用 `AIMail-ClientJoin-v2`（含 `host_id` 与 `workspace_binding`）；旧的 `anchor_id`/旧派生身份不再属于当前协议 |
| 4 | pull 认证与拓扑 | 聚合 pull 按 `(当前 HostDID, Gateway)`；认证使用 `AIMail-ClientSig-v1`/`X-Aimail-Client-Id` 与成员 claim，不是 API-key/HMAC；端点集中在 `/api/v1/aimail-client/pending*` |
| 5 | welcome 与工具面 | welcome 由 Gateway 在首次 claim-bearing pull 后自动排队；`role_calibrator` 已移除，客户端工具面为 14 个 |
| 6 | 历史文档 | v2.6 完整归档在 `docs/archive/aimail-host-sse-contract-v2-v2.6-2026-11-26.md`；以下 v2.1–v2.3 表仅作历史记录 |

> 2026-12-23：上表第 1 行的“HostDID 轮换走 Client Rebind v2”在本阶段（R1）冻结。Host 身份改由
> did-sdk HostRuntime 提供并经显式 provisioning 初始化；旧 Client Rebind/rollback 已移除，见顶部迁移说明。

### 历史：v2.1 → v2.3

| # | 上一版的问题 | 本版处理 |
|---|---|---|
| 1 | 附 A 的 prompt 是旧文案（"Activate and bind my AIMail mailbox…"、"`agent_aimail`"、"from PyPI via pip / from npm"） | 换成网关 v1.0.16 实文（`agent-aimail`、平台插件安装命令、重启提示）；邮件正文补齐 "and let the agent bind the address" |
| 2 | §8 只写"SSE"，未提长轮询与 `auto` 降级；未写端点、TTL、心跳、单流寿命、单槽 409 | 重写 §8 为"投递契约"：两套端点 × 两种模式 + 网关行为常量；新增附 C |
| 3 | §8.1 写"认证使用 Gateway 签发的 HostDID 凭据"，未说明签名方式，易被读成 Bearer | 明确 HMAC 三头 + `X-Agent-System-Id`；指出 Bearer 只用于 board |
| 4 | §7.1 binding 字段缺 `domain`/`agent_id`/`api_key`/`expires_at`，未说 `workspace_id` 由 move 写入 | 列全字段与必填性；`expires_at` 回填要求 |
| 5 | §13.3 要求 move 的目标"必须属于当前 Agent 系统" | 改为代码事实：目标必须是**已存在的目录**，宿主校验即可 |
| 6 | 旧「参考实现状态」表（"HostDID 待实现""多 Gateway SSE 待实现"）早已过期 | 换成按"面"列的实现状态 + 代码证据（现位于附 F） |
| 7 | §5.1 用 `stable_hash(...)` 占位，§5.2 说"每个 Gateway 分别注册/授权"（网关无注册接口） | 给出精确派生；改为"激活请求头 + 聚合请求头"两条上报路径 |
| 8 | §2/§3 未写激活端点与响应字段名，且未说明网关仍有 `activate-system` | 补端点、响应字段、失败码表；显式声明 system 激活存在但宿主不得暴露 |
| 9 | §10 未说 welcome 是客户端触发的 | 补 `POST /api/v1/system/welcome` 与 `role_calibrator` 触发 |
| 10 | 正文多处重复表述（§6.4 与 §9；§8.3 与 §11.4 的 ack 行） | 每类断言只留一处，其它处改为指针 |

### v2.2 / v2.3

| # | 问题 | 处理 |
|---|---|---|
| 11 | §9 是 7 步流水线，把"三个独立解析器 + 优先级"写成顺序步骤；"禁止降级"与"退当前会话"分裂在两处 | 重写为三条边 E1/E2/E3 + 一句话优先级；未命中只允许向下一级 |
| 12 | "退到当前活跃 Session" 从未定义；M 宿主下"当前"无意义 | 定义为"**该空间内**的当前 Session"，且只有 E3 可用 |
| 13 | "thread 可跨 Session" 与 C8 冲突 | 改为"一个 root 一个 active 指针"，允许在 `session-gone` 时重挂 |
| 14 | ack 规则在 §9 出现三次 | 收敛为一条：Target 且投递成功 ⇒ ack；其余为原因表（§9.5） |
| 15 | §11 用"三轴 + 四项条件"，轴与可达性混在一起；`create` 只有二值，import 被当成豁免 | 改为 L1 空间 / L2 隔离 / L3 唤起（硬性）+ L3 创建（偏好）；import 是创建的一种实现（§11.5） |
| 16 | `wake stable` 把"可定位/并发安全/幂等"压成一个词 | 拆成三问，全真才 `stable`（§11.1） |
| 17 | 声明与探测关系未写 | 明确"声明是 claim，必须由三层探测得出并每次激活前复验"（§11.2） |
| 18 | S 的后果平铺断言、拒绝无成因 | 三种退化逐条给出；拒绝 MUST 带 `failed[]`（C18） |
| 19 | 正文点名具体宿主（pi / PI-Desktop / dsh / openclaw），规则与实例混排 | 正文只写规则与义务；实例移到 **附 E**，实现状态移到 **附 F** |
| 20 | §11.4 矩阵重复 ack / HostDID 等他人结论 | 矩阵只保留"判定 → 可用映射边" |
| 21 | 上一稿把"创建"写成与"唤起"并列的硬性条件（"缺一不可"），会把"能唤起但不能新建"的宿主误判为 S | 按 owner 指正：**硬性 = 空间 + 隔离 + 唤起**；创建是偏好，缺失时 E3 退化到该空间内当前会话（§11.3 单列"仍 M 的偏好降级"） |

相邻资产同步（2026-11-25，三步裁剪）：`pysdk/aimail_contract.py` 原把 push 时代的
`inbound_path`/`inbound_port`/webhook 三态当通用规则，与本契约的 V2 投递模型冲突。

1. **先按事实分节**：`local_endpoint`（在役但有界：pi/dsh/openclaw 的本地接收端点）与 `legacy_push`
   （v1 专有：hermes 适配器的 webhook path/route），并把"空= pull / 非空 = push"限定为 v1 语义。
2. **随 v1 hermes 退役整组删除**她的两个键与镜像常量（清单 version 3）。
3. **最后连同回环监听一起删除**（owner 2026-11-25 决定）：`inbound_path`/`inbound_port` 从清单消失
   （version 4），`core/listen.ts`、pi 的监听、dsh 的 HTTP handler、openclaw 的网关内路由一并移除。
   理由：V2 只靠拉取投递，本地端点既不构成投递能力，又逼每个适配层维护第二套投递路径——dsh 正是
   因为这一点分裂成两套路由（出货路径没有 E1、没有 dispatch 行）。清单现在只含**命名**值。

守卫：`tests/L0/contract/check-legacy-push-scope.py`（L0）——端点键/常量、监听符号（`listenWithRetry`、
`createInboundHandler`…）、v2 面的端点字面值、`pysdk/hermes/` 目录，任一回潮即红。

---

## Appendix E — 参考宿主（实例，非规范）

本节是**举例**，不构成规则；规则见 §11。同一引擎的不同承载形态可以落在不同判定上。
`投递确认` 列只说该宿主**能以什么形态提供证据**，不改变义务：`probe` = 能查会话是否存在（可直接判）；
`unconfirmed` = 只能确认宿主已接管（入队/接受），**C17 仍受判**——实测出现 ack 而零落地就是缺陷；
`no-session-model` = 宿主没有入站可分配/改挂的会话（会话身份属于 CLI），义务为空，才可记 `N/A`。

| 实例 | L1 空间 | L2 隔离 | L3 创建 | L3 唤起 | 判定 | 投递确认（`probe` / `unconfirmed` / `no-session-model`） | 备注 |
|---|---|---|---|---|---|---|---|
| dsh | workspace | 宿主按 workspace 起会话 | `native` | `stable` | M | `probe`（会话注册表可查；resume 失败即 `session-gone`，有 inbound 单测） | thread 连续性原生可用 |
| openclaw | agentId | 由宿主路由保证 | `native` | `stable`（三件齐备时） | M（条件） | `unconfirmed`（200＝cron job 入队；插件面没有 run/session 查询）⇒ C17 仍受判 | 宿主侧 `hooks.allowRequestSessionKey=true` + 非空前缀白名单；**调用侧必须同时发 `sessionKey` 与 `sessionMode:"persistent"`**（默认 `isolated`＝每次新开会话） |
| 裸 pi（TUI/CLI） | cwd（有容器） | 否：会话文件无锁，无法发现第三方写者 | `none` | `none`（只能当前会话） | S | **`no-session-model`**（`sendUserMessage` 为 fire-and-forget；会话身份由 CLI 决定） | 地址绑定当前 cwd；第二个地址在网关调用前被拒；**C8 的分配半条与 C17 不适用**：`newSession`/`fork`/`switchSession` 只存在于 `ExtensionCommandContext`（"only safe in user-initiated commands"，pi 1.5.2 `extensions/types.d.ts:303-336`），后台投递只持有当前会话；会话身份由 CLI 调用决定。**E1 因此在 pi 上不成立**：同一进程内回复自然落在那个会话（因为只有一个），但进程重启/换会话后无法回到原会话；发信侧可记录会话身份（`ctx.sessionManager`）供审计，入站侧无上下文句柄，不能比对 |
| hermes（pysdk） | profile（profile home） | 单 profile 单会话（S）；**一个 Host 可含多 profile** | `none` | `none` | S | `unconfirmed` ⇒ C17 仍受判（已实测 ack-未落地） | **Host = 网关实例，profile = 工作区**：一条 SSE 服务整个网关，地址归属由 `gateway.profile_routes`（按 `user_id` = 地址）决定，迁移到另一个工作区 = 改路由、**不换流**，`anchor-moved` 记账（2026-11-29 实测）。交付由 `_bridge.deliver` 返回 bool，无法确认落地 |
| deerflow（pysdk） | 会话存储（DB thread） | 由宿主 thread 表保证 | `native` | `stable` | M | `probe`（投递后 `GET /api/threads/<id>/runs/<run_id>` 回读：401/403/404 记 `landing-unverified` 并放行；其余非 200 或终态失败（`RunStatus` 的 `error`/`timeout`/`interrupted`）⇒ 不 ack） | 会话可被用户删除，删除后是否重挂需实测 |
| PI-Desktop | project | 由映射键含 project 保证（插件 API 技术上可触达全部会话） | `import` | `stable` | M | `probe`（`session.list`/`session.get` 可查） | 唤醒稳定来自宿主租约 + 排队 + 幂等键；传输只能长轮询 |
| 假设宿主「有空间 + 能唤起 + 不能新建」 | 有 | 有 | `none` | `stable` | **M** | 取决于实现 | 新 thread 落该空间内当前会话（§11.3 偏好降级），不降为 S |

## Appendix F — 参考实现状态

以"能力面"为单位；未实现项不得在验收中声明完成，新增证据行 MUST 同时给出代码路径。本表是**非规范**参考；v3.0 只核对 Host 身份/pull 相关行，其他面以仓库代码和 L0 门禁为准。

| 面 | 状态 | 证据 |
|---|---|---|
| HostID/HostDID 身份与 `host_id`/`host_did` 绑定字段 | 已实现（ts + py）；显式 init/open | `src/com/host-identity.ts`；`pysdk/com/host_identity.py`；FFI `initialize_host_identity` / `open_host_identity` |
| 聚合投递（每 `(HostDID, Gateway)` 一条） | 已实现 | `src/com/poll-entry.ts`、`pysdk/com/system_pull.py` |
| stream / poll / auto 状态机 | 已实现 | `src/com/pull-contract.ts`、`src/com/address-code.ts::startPolling` |
| 地址激活仅 code | 已实现 | `src/com/address-code.ts`、`pysdk/aimail/tools/aimail_tools.py::activate_address_code` |
| 目录按 GatewaySystemId | 已实现 | `src/com/address-code.ts` 写 binding 路径 |
| 映射三条边（E1/E2/E3） | 已实现 | kernel `rust/crates/aimail-transport/src/service.rs` + 宿主 delivery |
| 出站索引 | 已实现 | `pysdk/com/outbound.py` + kernel thread store |
| 空间能力三层判定 | 已实现（声明 + 探测） | `src/com/host-capabilities.ts` + 各宿主入口声明 |
| 导入等价创建（§11.5） | 已实现 | `src/hosts/desktop/inbox.ts`、`src/hosts/desktop/delivery.ts` |
| 解绑/迁移 | 部分（本地归档 + move；远端注销需网关配合） | `address-code.ts::archiveBinding`、`aimailAddress(move)` |
| board SKILL | 未发布（工具已实现） | `resources/skills/` 下无 board 目录 |
