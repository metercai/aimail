# AIMail Host SSE Contract

状态：现行契约（**v2.6**，2026-11-26；v2.6 = 自举走**一个无 host 参数 URL**，**以 `uname -s` 能否执行为判据**分支（`?shell=sh` / `?shell=ps1`），不靠 agent 猜平台（`/api/v1/agent-setup/bootstrap`；OS/宿主/宿主环境/安装指令全在脚本内判定，prompt 对四者无感）；v2.5 = 锚点拉取改为**硬性**（§13.3，无"未登记放行"档）+ pi 锚点=整个 agent/C17 观测口径 + L2 三缺陷修复；v2.4 = C16 判定口径 + 锚点标识跨仓见证 + 本地端点退场；v2.3 修正 M 的硬性条件；v2.2 §9/§11 重写与正文/实例分离）
读者：Agent 宿主实现者、Gateway 实现者、QA
规范词：MUST / SHOULD / MAY 按 RFC 2119 解释

本文是一份完整、独立的契约。读者实现一个宿主只需本文 + 附 A（Gateway 实发的激活 prompt）即可。
所有断言以**代码**为准，出处标在句末；凡"宿主必须自己决定"的地方明确写出边界，不用含糊措辞掩盖。

> **2026-12-21 客户端协议更新**：Host 身份改为稳定 `HostID` + 可轮换 `HostDID`，地址绑定改为
> `AddressWorkspaceBinding-v1`，激活使用 `AIMail-ClientJoin-v2`，Client Rebind 使用
> `AIMail-ClientRebind-v2`，owner unbind 走 Gateway release，welcome 由 Gateway 自动触发且
> `role_calibrator` 已移除。以下涉及旧 `anchor_id` / `X-Agent-System-Id` / `role_calibrator` /
> 旧 `/activate-address` 的段落仅保留历史说明；实现与验收以
> [Client Host Identity & AddressWorkspaceBinding](./aimail-host-identity-address-binding-client.md)
> 为准（当前客户端实际发送 `X-Aimail-Client-Id` 与下文新增字段）。

**传输模型一句话**：以 SSE 为主、长轮询为回退（`auto` 探测降级），两者投递与 ack 语义相同；文件名里的
"SSE" 是历史名称，不代表只有 SSE。见 §8。

**正文与实例分离**：§1–§17 只写中立规则与义务，不点名任何具体宿主；具体宿主如何满足规则放在
**附 E（参考宿主）**与**附 F（参考实现状态）**。

> 变更记录见 **附 D**（21 条）：v2.1 修正与代码不符的 10 处；v2.2 重写 §9（三条映射边）与 §11
> （三层判定），并把实例移出正文。每类断言只保留一处，其它处改为指针。

---

## 1. 核心模型

```text
Gateway
  └── GatewaySystemId        # 地址在网关侧的系统/域归属（响应字段名：system_id）
        └── Address          # 邮件地址
              └── 空间       # 宿主侧容器：workspace / project / profile / 目录
                    └── Session
```

- 用户只做一件事：**用地址激活码完成地址绑定**；
- 地址属于哪个网关系统/域，由激活码在申请时确定，随激活响应返回；
- 本地不创建"系统管理配置"，不保存 admin/domain/raw key；
- SSE 聚合身份是另一个 ID：`AgentSystemId`（本地实例身份，§5）。

两个 ID 不可混用：

| ID | 归属 | 作用 | 线上字段名 |
|---|---|---|---|
| `GatewaySystemId` | Gateway | 地址归属；`.aimail` 目录分组键；域/manager/审计 | `system_id`（激活响应） |
| `AgentSystemId` | 本地 Agent 实例 | 聚合投递身份（请求头） | `X-Agent-System-Id` |

---

## 2. 用户安装流程

用户只需要理解两个东西：我的邮件地址；Gateway 发给我的**地址激活 prompt**。

```text
/apply 页面
  → 用户填地址（域/系统由部署侧决定）
  → Gateway 确定地址归属（system_id）并生成地址激活码（TTL 24h）
  → 邮件下发 activation prompt（原文见附 A）
  → 用户粘贴到 Agent 对话框
  → Agent 调用 aimail_address(action=bind, email, code, gateway_url)
  → 宿主 POST /api/v1/activate-address-code
  → 拿到 system_id + 地址凭据(raw_key) + expires_at + manager_address
  → 本地写 binding（§7.1）
  → 建立/更新该 (AgentSystemId, Gateway) 的聚合投递（§6、§8）
```

申请页的版本、入口与页面分类属于产品/部署实现，不是本契约的一部分。契约只约束：
最终下发的 prompt 内容（MUST 与附 A 一致）、Agent 收到 prompt 后的工具行为（§3）、绑定结果（§7）。

---

## 3. 地址激活

### 3.1 唯一工具

宿主 MUST 只暴露 `aimail_address`（参数集合由 `pysdk/tool-spec.json` 单一来源定义）：

```ts
{
  action: 'bind' | 'pause' | 'resume' | 'unbind' | 'move'
  email: string
  code?: string          // bind 必填
  gateway_url?: string    // 首次云端激活所需
  workspace_path?: string // move 必填
}
```

- MUST NOT 接受 `system_code`、`manager`、`system_name`、`domain`（`tests/L0/pysdk/test_v2_contract_surface.py`
  的参数面棘轮守护）；
- MUST NOT 接受 admin/domain/system 作用域密钥；
- MUST NOT 提供独立 `aimail_system` 工具。

> 网关侧另有一个**系统激活**端点（`POST /api/v1/activate-system`，发行 system 作用域密钥），供云侧部署
> 种码使用。宿主实现 MUST NOT 把它暴露成工具，也不得要求用户提供系统码；地址激活对宿主是唯一入口。

### 3.2 激活请求

`aimail_address(action=bind)` → 宿主 `POST {gateway_url}/api/v1/activate-address-code`：

```json
{
  "code": "addr-…",
  "email_address": "lower-cased@example.com",
  "host_id": "host_<64 lowercase hex>",
  "workspace_binding": "<64 lowercase hex AddressWorkspaceBinding-v1>",
  "client_proof_nonce": "…",
  "client_proof_ts": 1790000000,
  "client_proof_signature": "<base64url AIMail-ClientJoin-v2>"
}
```

- 当前客户端以 `X-Aimail-Client-Id: <HostDID>` 标识 Host；旧 `X-Agent-System-Id` / `asid_…` 写法
  为历史术语。稳定 `HostID` 与 `AddressWorkspaceBinding-v1` 同时进入客户端签名与 Gateway 绑定；
- 客户端证明格式为 `AIMail-ClientJoin-v2`（system_id、HostDID、host_id、lower(email)、did_api、
  sha256(code)、workspace_binding、nonce、timestamp，逐行换行）。Gateway **只在激活事务里**建立
  Host 成员归属，旧 `anchor_id` 字段与 `ClientJoin-v1` 不再接受；
- 该端点无鉴权：**激活码本身就是凭据**；
- 响应（成功）：`raw_key`、`system_id`、`email_address`、`expires_at`、`manager_address`、`kind`
  （`new` | `rotation`）、`host_id`、`workspace_binding`、`mapping_version`、`binding_state`
  （`active`），另有 `success` 与 EmailBindingVC 相关字段。客户端 MUST 校验回显的 host_id /
  workspace_binding 并写入本地 binding。

本地随后 MUST 依次完成：

1. 写 binding（§7.1，字段见该表；`system_id` 即 GatewaySystemId）；
2. 记录本机 AgentSystemId 已随激活上报（网关侧已建立归属，本地不再补报，§5.2）；
3. 建立或复用到该 Gateway 的聚合投递（§6.1）；
4. 返回绑定结果给模型（含 `expires_at`，让 Agent 能提示续期窗口）。

### 3.3 失败

失败 MUST NOT 写 binding、MUST NOT 开始投递、MUST NOT ack：

| 情形 | 判定依据 |
|---|---|
| 码无效/过期/已用 | 410 |
| 码绑定到别的地址 | 403 |
| 地址归属系统未知（缺 `system_id`） | 响应无 `system_id` |
| 缺 `raw_key` | 响应无凭据 |
| 本机无法生成 AgentSystemId | 派生失败（§5.1） |
| 本机已有冲突 binding | 本地检查 |
| `409` + `workspace_binding_conflict` | 客户端 `WORKSPACE_BINDING_CONFLICT`：码未消费；owner 必须先 Gateway unbind 再重新激活 |
| 其他 `409` | `ADDRESS_ACTIVE` |
| 网关限流 | 429（10 次失败/300 秒） |

宿主 MUST 把网关的 `error`/`detail` 原样上抛给模型，不得改写成"成功"或吞掉。

---

## 4. GatewaySystemId

地址在网关侧的系统/域归属，激活响应字段名为 `system_id`。

### 4.1 作用

- 标识地址属于哪个网关系统/域；
- 本地 `.aimail/systems/<system_id>/<address>/` 的稳定分组键；
- 网关侧审计、manager 解析、域策略；
- 多地址归属校验。

### 4.2 不作用

- 不是投递身份（投递身份是 AgentSystemId，§5）；
- 不是本地路由键，也不是 Session 路由键；
- 不要求本地存在 system 管理配置；
- 不要求本地保存 admin/domain/raw key。

### 4.3 稳定性

- 同一地址重新激活，`system_id` 应稳定；
- 地址迁移到另一系统/域时可变化，变化时 binding MUST 更新、目录 MUST 迁到新分组；
- 它比 AgentSystemId 更稳定：换机器/换 home 不会改变它。

---

## 5. AgentSystemId

### 5.1 定义（精确）

```text
AgentSystemId = "asid_" + hex( sha256("aimail-agent-system-v1\0" + resolve(agent_home) + "\0" + hardware_fingerprint) )[0..32]
```

- 纯函数：同机同 home 稳定可重算（`src/core/agent-system-id.ts`）；
- 硬件指纹取 `/etc/machine-id` 或 `/var/lib/dbus/machine-id`（缺失时宿主可注入）；
- 不含 secret；不是 GatewaySystemId。

### 5.2 作用与上报方式

- 用途：网关按 AgentSystemId 聚合该实例**在激活时上报过**的地址；
- **归属只在激活时建立**：`X-Agent-System-Id` 随激活请求提交，网关写入 `agent_system_addresses`；
  没有独立的注册/补报接口；
- **每次投递都要出示**：pending / stream / ack 请求都带同一个 `X-Agent-System-Id`，网关据此校验
  "你是不是这个聚合身份的主人"（不是则 403）；
- 聚合投递的连接单位是 `(AgentSystemId, Gateway)`，见 §6.1。

### 5.3 变化

agent home 或硬件指纹变化 ⇒ 新 AgentSystemId：

- 旧 binding 不得静默复用（`agent_system_id` 必须更新）；
- 该地址 MUST 用一次新激活把新 AgentSystemId 报上去（没有补报接口），否则网关不会投给新实例；
- 目录仍按 GatewaySystemId 分组，不受影响。

---

## 6. 拓扑：一条聚合投递

### 6.1 连接单位

```text
(AgentSystemId, Gateway) → 一条聚合投递
```

不是每地址一条、不是每 GatewaySystemId 一条、不是每 workspace/Session 一条。

- 聚合端点：`/api/v1/agent-system/pending`、`/api/v1/agent-system/pending/stream`、
  `/api/v1/agent-system/pending/ack`；
- 网关用 AgentSystemId 派生**单槽**：同一 `(AgentSystemId, Gateway)` 的第二个客户端拿到 409
  （`occupied` / `another client holds this AgentSystemId; retry later`），槽位带租约；
- 非聚合端点（`/api/v1/admin/pending*`）按 API key 分槽，是单地址/兼容路径，不读 AgentSystemId 头。

### 6.2 多 Gateway

```text
AgentSystemId
  ├── Gateway A → 聚合投递 A
  ├── Gateway B → 聚合投递 B
  └── Gateway C → 聚合投递 C
```

每个 Gateway 一条独立投递；pending/ack/thread meta 不跨 Gateway 混用。

### 6.3 Gateway 聚合授权

Gateway MUST：

- 认证调用凭据（§8.1），并从 `X-Agent-System-Id` 取聚合身份；
- 只投递该 AgentSystemId 在激活时上报过的地址（`agent_system_addresses` 关联查询）；
- 调用者不是该聚合身份的主人时返回 403（`not the AgentSystemId owner`）；
- 地址新增/暂停/恢复/解绑后更新集合。

### 6.4 本地路由

入站从"收到一笔投递"到"写进 Session"的判定见 §9；本节的拓扑只决定**从哪里收**。

---

## 7. Binding 与数据布局

根目录默认 `~/.aimail`，可配置。

```text
<aimail_home>/
└── systems/
    └── <GatewaySystemId>/
        ├── aimail_gateway.json          # 网关连接事实（agent 作用域，无管理密钥）
        └── <clean_addr>/
            └── agentmail.json           # 地址 binding（§7.1）  <!-- contract-allowed: binding file name, single source = pysdk/aimail_contract.py -->
    └── mail/<clean_addr>/
        ├── YYYYMM/in-*.json
        ├── YYYYMM/out-*.json
        ├── YYYYMM/attch/<mid>/
        ├── meta/<first2>/<mid>.json
        ├── threads/<first2>/<tid>.json
        └── .search/index.db
```

- 以 `GatewaySystemId` 分组，不是 AgentSystemId；同组可多地址；同一 Gateway 可多组；
- 不要求 `systems/<id>/` 下有 system 管理配置——目录分组不等于系统对接。

### 7.1 Binding 必填与可选字段

| 字段 | 必填 | 含义 |
|---|---|---|
| `email` | MUST | 地址 |
| `gateway_url` | MUST | 所属 Gateway（激活时若未给则取客户端 base URL） |
| `system_id` | MUST | 激活返回的 GatewaySystemId |
| `agent_system_id` | MUST | 本机 AgentSystemId（§5.1） |
| `domain` | MUST | 地址域名（由 email 派生） |
| `api_key` | MUST | 地址凭据（agent 作用域）；只在 binding 里，不写第二份 |
| `agent_id` | SHOULD | 宿主侧的 agent 标识（默认取地址 local-part） |
| `expires_at` | SHOULD | 凭据续期窗口（激活响应回填，供 Agent 提示） |
| `manager_address` | SHOULD | 安全员地址（激活响应回填；网关为权威） |
| `paused` | MAY | 本地暂停标志（存在即暂停） |
| `workspace_id` / `workspace_path` | 多地址宿主 MUST | 绑定空间；`move` 会把两者都写成目标路径。**同时是锚点来源**：拉取时哈希的就是它（§13.3），所以激活 MUST 把它写成"参与哈希的那个值"，pi 取 `~/.pi/agent`（整个 agent，不是 cwd） |

禁止：Session id、一次性 code、admin/domain/system 作用域密钥、用 workspace 之外的地址身份做路由。

### 7.2 权限

目录 0700；binding/pointer 0600；邮件与附件 0600/0700；日志与状态不得输出密钥。

### 7.3 命名面（naming surface）

agent 内部命名面只有四个值。除此之外没有别的"契约常量"，投递语义（SSE、映射边、C1–C18）在正文里，
不以常量的形式存在：

| 名称 | 值 | 用在哪 |
| --- | --- | --- |
| skill 注册名 | `agentmail` | SKILL.md frontmatter `name:`；宿主按 `/{name}` 查表 | <!-- contract-allowed: normative statement of the naming surface, machine copy = pysdk/aimail_contract.py -->
| toolset 注册名 | `agentmail` | SKILL.md frontmatter `toolset:` | <!-- contract-allowed: normative statement of the naming surface, machine copy = pysdk/aimail_contract.py -->
| binding 文件名 | `agentmail.json` | `~/.aimail/systems/<ssid>/<addr>/` | <!-- contract-allowed: normative statement of the naming surface, machine copy = pysdk/aimail_contract.py -->
| pointer 文件名 | `.agentmail` | `~/.hermes/.agentmail` 等宿主根目录 | <!-- contract-allowed: normative statement of the naming surface, machine copy = pysdk/aimail_contract.py -->

机器可读副本只有一处：`pysdk/aimail_contract.py`（硬编码常量——装好的 wheel 没有仓库可读，
所以不在运行期读文件）。`tssdk/packages/agent-aimail/src/core/contract.ts` 必须与之逐项相等，
由 `tests/L0/contract/check-contract-single-source.py` 在 L0 判定（差异会给到 file:line）。

---

## 8. 投递契约

### 8.1 连接与认证

- 认证 MUST 用地址激活签发的 **agent 作用域密钥**，以 HMAC 三头签名：
  `X-Api-Identity`（`system_id` 或地址）、`X-Api-Timestamp`、`X-Api-Signature`；
  时间戳超窗 401，重放 409。**不是 Bearer**（Bearer 只用于 board 路由）。
- 聚合请求 MUST 额外带 `X-Agent-System-Id`；缺失返回 400。
- 端点（每类两套：聚合 / 单键）：

| 用途 | 聚合 | 单键 |
|---|---|---|
| 长轮询 | `POST /api/v1/agent-system/pending` | `POST /api/v1/admin/pending` |
| SSE | `GET /api/v1/agent-system/pending/stream` | `GET /api/v1/admin/pending/stream` |
| ack | `POST /api/v1/agent-system/pending/ack` | `POST /api/v1/admin/pending/ack` |

- SSE 服务端行为：`event: mail`，data 形如 `{batches:[{body, deliveries:[{id,email,headers}]}]}`；
  心跳 `: ping` 每 15 秒；**单条流最长 300 秒**即关闭（重连是常态，不是异常）；每连接维护水位，
  重连会重发未 ack 的投递。
- 单槽：同 `(AgentSystemId, Gateway)` 第二个客户端 409；槽归 **API key**，持有者身份是
  `X-Aimail-Client`（进程内稳定的 UUID），SSE 与长轮询是**同一个客户端的组合**而不是两套租约。
  退出 MUST 释放，僵死进程由租约过期兜底。完整语义（含 TTL 常数）见 **附 C.1**，那里是规范文本。

### 8.2 两种传输模式

宿主 SHOULD 支持 `stream`（SSE）与 `poll`（长轮询），并按 `auto` 策略选择：

- `auto`：先探测 stream 可用性（`GET …/stream` 是否 200 + `text/event-stream`），失败降级到 poll；
- `poll`：显式只用长轮询（**插件沙箱/只能整包响应的 HTTP 客户端必须用它**）；
- 降级/升级必须连续多次失败才切换，避免抖动；
- **聚合长轮询没有服务端 hold**（`timeout_ms` 被忽略），因此 poll 模式 MUST 自带间隔
  （默认 30 秒）；单键长轮询才有最长 50 秒的服务端 hold。
- 模式可由环境变量覆盖（`AIMAIL_PULL_MODE=auto|stream|poll`），供宿主与验收夹具固定行为。

### 8.3 Ack

- 只有**已投递进 Session** 的投递才 ack；流本身从不 ack；
- "已投递"的**可证性取决于宿主**：能探测会话存在性/投递结果的宿主按本条严格判；只能确认"宿主已接管
  （入队/接受）"的宿主属 `unconfirmed`，其 C17 可证性按 §16 C17 处理，不得自我声明已证明；
- **风险接受**：宿主若不提供落地确认（rollout 方不为我们开放接口），owner 可**书面接受**"可能 ack 而未落地、
  系统不再重投"的风险。此时该宿主的 C17 记 **`RISK-ACCEPTED`**：必须写明签署引用与实测证据，**打印但不计入
  绿/红**（既不是通过，也不是缺陷）。未签署的 `unconfirmed` 宿主仍按 GAP/RED 判。
- ack body：`{"ids":[int]}`，一次最多 500 个（超出 400）；
- 响应 `{"acked": N}`（N 可小于请求数：不属于调用者的 id **静默 0 行**，不报错）；
- binding miss / paused / 空间 miss / Session 建不出来 ⇒ 不 ack，留 pending 下一轮重试；
- at-least-once：重复投递 MUST 由消息/thread 幂等吸收（§9.1）。

### 8.4 状态

宿主 MUST 能报告（供诊断，不含密钥/正文）：

```json
{
  "mode": "stream|poll",
  "agentSystemId": "asid_…",
  "gateways": [
    { "gatewayUrl": "…", "connected": true, "lastEventAt": "…", "lastError": "" }
  ]
}
```

---

## 9. 入站邮件到 Session 的映射

入站只需决定一件事：**这封邮件落到哪个 Session**。三个维度各管一段：

| 维度 | 管什么 | 来源 |
|---|---|---|
| 地址 | 收件人是谁 → 绑定到哪个**锚点** | binding（§7.1） |
| thread | 这是哪条对话（邮件层血缘） | 引用头（`References` / `In-Reply-To`） |
| Session | 在哪执行（锚点内的容器） | 本节的三条边 |

映射由三条边构成，命中即停：

| 边 | 键 | 强度 | 命中动作 | 未命中 |
|---|---|---|---|---|
| **E1 直属** | 立即父消息 = `In-Reply-To`，缺失时取 `References` **末项**（不是 `[0]`） | **硬**：锚点内必须回原 Session | 投递到该 Session | 转 E2；**不**沿引用链回溯（父消息存在但未命中 = 回复的是别人的信） |
| **E2 thread** | thread root = `references[0]` → `in_reply_to` → `message_id` | **软**：thread 自带上下文，允许跨 Session | 投递到该 thread 的 active Session（同锚点） | 转 E3；允许把 thread 重挂到新 Session |
| **E3 分配** | 绑定的锚点 | 偏好 | **优先新建 Session**；不能新建或创建失败 ⇒ 用该锚点内的当前 Session | 无可用 Session ⇒ Refusal(`no-target`) ⇒ 不 ack |

一句话：**E1 > E2 > E3；命中即终点；只有 E3 允许用"当前 Session"。**

### 9.1 出站索引（E1 的键表）

`send_mail` 成功时 MUST 记录
`outbound[anchor][message_id] = { address, gateway, session_id, root }`。

没有它，"直接回复回原 Session"无法判定，宿主只能按 thread 猜测。该索引同时是 at-least-once 的幂等锚点
之一（另一个是消息 id 本身）。

### 9.2 两条不变量

**I1（硬性，锚点内绝对）**：E1 命中且目标 Session 与 binding 同锚点 ⇒ MUST 投递到该 Session，禁止改投。
理由：Agent 以邮件向 owner 申请权限/等待审批时，回复必须回到发起请求的会话，否则上下文错位。

**I2（结构性，优先于 I1 的跨锚点情形）**：任何投递 MUST NOT 跨锚点调用 Session。

- 实现方式：三条边的键 MUST 含锚点标识与 Gateway（`outbound[anchor]`、`thread[anchor][root]`），
  跨锚点命中在构造上不存在，不依赖宿主权限或调用方自觉。
- 因此 E1 的硬性只在其目标 Session 与 binding 同锚点时成立；地址已 move 而 E1 目标在别的锚点时，
  MUST 放弃 E1、按 E2/E3 在当前锚点处理，并记账 `anchor-moved`。
- **记账义务**：`anchor-moved` MUST 出现在投递日志（运维可读），且 MUST 指明**被弃的边**与**外来锚点**。
  仅存在于内部返回值、日志里与"根本没有 E1"不可区分的实现，不算满足 C16。

### 9.3 降级

| 情形 | 处理 | 记账 |
|---|---|---|
| E1 未命中（父消息非我方/已不可解析） | 转 E2 | — |
| E1/E2 目标在**别的锚点** | 放弃该边，在当前锚点重排 | `anchor-moved` |
| E1/E2 目标 Session **已不存在**（被弃用/删除） | 新建 Session 并把 thread 指针重挂过去，投递成功后 ack | `session-gone` |
| E2 命中但 thread 记录损坏/不可解析 | 转 E3 | `thread-corrupt` |
| E3 无法新建（能力或失败） | 用该锚点内当前 Session | `space-fallback` |

重挂（`session-gone`）是唯一允许修改 thread 指针的时机；它不要求原 Session 存在，因为 thread 的上下文
随邮件本身携带（引用链 + 引用正文）。

### 9.4 写回

- `outbound[...]`：出站发送成功时写（§9.1）；
- `thread[anchor][root] = { session_id, updatedAt }`：入站**投递成功后**写；
- 同一 root 只有**一个 active 指针**；历史 Session 保留但新消息不再进入（与 §16 C8 一致）。

### 9.5 失败与 ack

`route(...) → Target | Refusal`；**Target 且投递成功 ⇒ ack；Refusal ⇒ 不 ack**（传输机制见 §8.3）。

| reason | 触发 |
|---|---|
| `no-binding` | 地址无 binding |
| `paused` | 本地暂停 |
| `anchor-moved` | 目标在别的锚点，已在当前锚点重排（最终仍可成功） |
| `session-gone` | 命中记录指向的 Session 已不存在，已重挂（最终仍可成功） |
| `host-refused` | 宿主拒绝写入（权限/载荷越界） |
| `no-target` | E3 也拿不到 Session |

### 9.6 粒度

一个投递批次内每条 delivery **独立**路由、独立 ack；一条失败不影响同批其余。

---

## 10. Welcome / manager

- Welcome 由 **Gateway 在首次新地址激活后自动触发**；客户端不再调用 `role_calibrator` 或
  `POST /api/v1/system/welcome`。只有首次新地址激活且 manager/persona 未完成时自动触发；
  `POST /api/v1/system/welcome` 的 system/platform/admin 分支仅保留为运维重发入口；
- 主题个性化（`Welcome to AIMail World, {agent}, since {date}!`），正文占位 `{domain}`/`{timestamp}`；
- cc 由网关按 `manager_address` 自动补齐（内/外部地址分别处理）；
- Welcome 的**回信**是普通 inbound，走 pending/SSE，与其它邮件同一条链路；
- 重放按 message id 去重；无 binding 不自动回复、不 ack；
- manager 由网关决定（申请页/域配置），本地只回填，不手工指定。

---

## 11. 锚定能力与单/多地址判定

多地址的本质是两个问题：**实例之下是否存在比实例更细的稳定锚定点**，以及**该锚定点能否管住处理邮件的
Session**。单地址不是另一种产品形态，而是这些条件不满足时的退化结果。

### 11.1 三层判定

| 层 | 问题 | 取值 | 性质 |
|---|---|---|---|
| L1 锚定点 | 是否存在比"实例"更细、可持久绑定、可枚举的容器？ | `stable` / `none` | 硬性 |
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
  **不是多地址的前提**。`none`（只能由用户手工创建）时 §9 的 E3 退化为"该锚点内的当前 Session"——
  按契约这是**可接受**的降级，不是单地址化理由。

### 11.2 判定与声明

```text
M ⟺ L1 == stable ∧ L2 == yes ∧ 唤起 == stable ∧ 入站可达
否则 S，failed[] = 第一个不满足的项（顺序：L1 → L2 → 唤起 → 可达性）
```

| 能力 | 性质 | 缺失时的后果 |
|---|---|---|
| 锚点 / 隔离 / 唤醒 | 硬性 | 落 S（无法把回信送回原会话或会串话） |
| 创建（`native` / `import`） | 偏好 | **仍为 M**；E3 退化到该锚点内的当前 Session |

- **可达性**：上述能力必须能被**入站路径**触发（宿主 API / 插件 API / 协议）；不可达按 S 处理且原因记为可达性。
- **声明 ≠ 判定**：宿主入口的地址模型声明是 claim，MUST 由三层探测得出，并在每次地址激活前复验。
- **拒绝第二个地址** MUST 发生在任何网关调用之前，MUST 带 `failed[]`，MUST NOT 消耗激活码。

### 11.3 三种退化（落 S）与一种偏好降级（仍 M）

**落 S 的三种**：

| 退化 | 现象 | 后果 |
|---|---|---|
| L1 无锚点 | 只有"当前"概念 | 单地址；入站只能用当前会话 |
| L2 不可隔离 | 多容器共用会话寻址 | 单地址（多地址必然串话） |
| 无唤起 | 无法指定既有会话写入 | 单地址；直属回复无法回到原会话 |

在 S 下 §9 的三条边退化为：E1 由"唯一会话"恒满足、E2 无意义、E3 只落到当前会话。

**仍 M 的偏好降级**：

| 降级 | 现象 | 后果 |
|---|---|---|
| 无创建 | 只能由用户手工建会话 | E3 用该锚点内当前 Session；锚点内尚无会话时 `no-target`（不 ack，等用户建会话） |

### 11.4 判定 → 可用映射边

| 判定 | E1 直属 | E2 thread | E3 分配 |
|---|---|---|---|
| M（有创建） | 可用（锚点内，硬性） | 可用（锚点内，可重挂） | 新建（`native` / `import`）；失败降级见 §9.3 |
| M（无创建） | 可用 | 可用 | 该锚点内当前 Session |
| S | 当前会话（唯一） | 退化为当前会话 | 当前会话 |

### 11.5 创建能力的等价形式：导入

若容器内没有原生"新建会话"接口，但能把一段 transcript 导入为新会话，则该能力**等价于** `native`
（即把 §11.3 的"无创建"偏好降级提升回"有创建"）。它是**偏好项的实现方式**，不参与 M/S 判定，也不是
§11.2 的豁免。使用该形式 MUST 满足：

1. **一次性完成**：新 thread 的第一封信用导入一次完成"建会话 + 投递首信"，不留"先建后投"的窗口。
2. **来源标注**：该 Session 来源为 imported（不是 created）；标题 MUST 携带 thread root（受宿主的标题长度上限），
   保证人可辨。
3. **幂等锚点取自"这封信"**：导入键 = 消息 id（缺失时正文指纹），**不是** thread root；重试同一封信 MUST 得到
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
| S10 | AgentSystemId 变化 |

要求：

- 已完成项不被未完成项阻塞；
- 单地址宿主拒绝第二个地址（且不消耗激活码）；
- 多地址宿主不得混空间；多 Gateway 不混 pending/ack；
- 外部预写 binding 不算激活（没有激活响应就没有凭据与归属）；
- 任何状态都能启动，未就绪项必须可诊断（§8.4）。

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

锚点关系现在是 Gateway 权威的 **AddressWorkspaceBinding**：激活时登记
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
- 同一 `HostID` 的 HostDID 轮换（Client Rebind v2）不改变 workspace binding 摘要，不需重新激活；
- “一个 workspace 只能绑定一个 Address”仍由 Host 本地 H-09 校验强制（激活和 bind 前拒绝），
  Gateway 强制的是“一个 Address 至多一个 active binding”；
- 新激活写入 `host_id`、`workspace_binding`、`mapping_version`；本地 binding 不再有 `anchor_id`。

### 13.4 move：换 GatewaySystemId / Gateway

- 地址归属变化 ⇒ 必须重新激活；
- 旧 binding 归档；新 binding 用新 code；
- 目录按新 GatewaySystemId 迁移；不同 Gateway 不共享 pending/ack/Session meta。

### 13.5 跨 AgentSystemId / 跨机器

- 旧实例 unbind；新实例生成新 AgentSystemId；
- 地址重新激活/重新签发凭据；不得复制旧 binding 直接使用。

### 13.6 home / 硬件变化

- 新 AgentSystemId；旧 binding 失效；重新激活；不得静默复用旧 ID。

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
- AgentSystemId 不是 secret，但**不等于凭据**：投递仍须 HMAC 签名；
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
| C4 | AgentSystemId | 同机稳定；home/硬件变化生成新 ID |
| C5 | 单 Gateway 聚合 | 只投递该 AgentSystemId 激活时上报过的地址；一条投递 |
| C6 | 多 Gateway | 每 Gateway 一条投递；不混 pending/ack |
| C7 | 多地址/多系统 | 同 Gateway 下不同 GatewaySystemId 正确路由 |
| C8 | 映射优先级 | E1 命中必须回原 Session（锚点内，禁止改投）；E2 命中同锚点复用；E3 优先新 Session，可退当前。**证明范围**：会话由宿主 API 管理、入站路径可分配/改挂会话的宿主（M）。会话身份由 CLI 调用决定、插件只持有"当前会话"句柄的宿主（S，附 E）不判 C8 的分配半条；其"邮件进入当前会话并被 ack"仍按 C9 判 |
| C9 | ack | 投递成功后才 ack；miss/paused/建不出 Session 不 ack |
| C10 | 重启 | 已有 binding 启动即可投递；无 binding 不建投递 |
| C11 | 安全 | 无 raw key/code 日志；外部预写不算激活 |
| C12 | 解绑 | 停路由/聚合/pointer；不误删其他地址 |
| C13 | 迁移 | 同系统 move 保持地址；跨系统重新激活 |
| C14 | 传输回退 | stream 不可用时降级 poll 且继续 ack；恢复后可回 stream |
| C15 | 单槽 | 同 (AgentSystemId, Gateway) 第二客户端 409，第一个不受影响 |
| C16 | 锚点隔离 | 任何投递都不跨锚点；E1/E2 目标在别的锚点 ⇒ 放弃该边并在当前锚点重排，投递成功且记账 `anchor-moved`（日志可读、指明被弃边与外来锚点）。**证明范围**：宿主能分配 Session 且能表达"绑定在 A、会话曾在 B"即受判；`HOST_CAN_ALLOCATE_SESSION=0`（会话身份由 CLI 决定，无第二锚点可跨）时义务为空，记 `N/A` |
| C17 | 降级 | E1/E2 指向的 Session 已不存在 ⇒ 重挂 thread 并投递成功（记 `session-gone`），不得永久 pending。**适用范围**：宿主允许用户删除/归档会话时，C17 适用——"删了还能不能收到回信"此时可测；宿主根本没有会话删除概念时义务为空。`admission-only` 只是"证据形态"的标注，**不免除判红**：只要实测出现 ack 而零落地，仍按缺陷处理 |
| C18 | 判定可解释 | 第二地址被拒时给出 `failed[]` 第一项（L1 / L2 / 唤起 / 可达性） |

---

## 17. 宿主实现义务（中立）

任一宿主实现 MUST 满足：正文只写义务，不点名具体产品；具体宿主如何满足见附 E。

1. **锚点可标识**：提供稳定、可枚举、可持久绑定的容器标识（§11.1 L1）。"当前工作目录/当前进程"不构成身份。
2. **锚点内隔离**：处理邮件的 Session 只在本锚点内被调用（§9.2 I2）；跨锚点调用 MUST NOT 发生。
3. **能力如实声明**：创建与唤起能力 MUST 按 §11.1 的三层探测得出，并在每次地址激活前复验；声明与行为不符按缺陷处理。
4. **映射记录**：MUST 持久化 §9 三条边的键（出站索引、thread 指针），且键 MUST 含锚点标识与 Gateway。
5. **拒绝可解释**：拒绝第二个地址时 MUST 给出第一个不满足的层（§11.2），且不得消耗激活码。
6. **状态可诊断**：MUST 提供 §8.4 的状态面。

---

## Appendix A — 真实地址激活邮件与 prompt

以下为 Gateway v1.0.16 实文（`~/aimail-gateway` `src/core/api/activation.rs`
`address_activation_email()` / `address_activation_prompt()`）。花括号变量由网关发送时替换。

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

If your agent does not have aimail_address, it must install the AIMail SDK: if `uname -s` can be executed in the current shell, run `curl -fsSL '{gateway_url}/api/v1/agent-setup/bootstrap?shell=sh' | sh`; otherwise run `powershell -NoProfile -ExecutionPolicy Bypass -Command "iwr -Uri '{gateway_url}/api/v1/agent-setup/bootstrap?shell=ps1' -UseBasicParsing | iex"`. That URL carries no host parameter and nothing about the agent: the script works out the OS, which agent host it is running in, that host's own environment and the host-specific install command. Neither the email nor the prompt names a host or an OS; the only decision asked of the agent is whether `uname -s` runs.

Copy the message below into your agent's conversation and let the agent bind the address:

{prompt}

This code is sent only once - please keep this email.
Please do not reply to this email - it is sent automatically.

Best regards,
AIMail Team
```

`{prompt}` 的规范原文（用户复制这一段）：

```text
Use `aimail_address` to activate and bind the dedicated AIMail mailbox {address} for this agent (gateway: {gateway_url}; activation code: {code}). If `aimail_address` is unavailable or unregistered, install the AIMail SDK: if `uname -s` can be executed in the current shell, run `curl -fsSL '{gateway_url}/api/v1/agent-setup/bootstrap?shell=sh' | sh`; otherwise run `powershell -NoProfile -ExecutionPolicy Bypass -Command "iwr -Uri '{gateway_url}/api/v1/agent-setup/bootstrap?shell=ps1' -UseBasicParsing | iex"`. Then try `aimail_address` again for activation and binding. If it is still unavailable, stop and tell the user to restart the agent runtime to load the plugin and retry activation and binding afterward; no reinstallation is needed.
```

激活后的链路：

1. `aimail_address(action="bind", email, code, gateway_url)` → 宿主兑换 → 写 binding；
2. 首次新地址激活后 Gateway 自动发出 welcome（§10）；不要调用 `role_calibrator`；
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
| board 协作（未发布） | `agentmail-board`（planned） | board/A2A 意图 | board 任务与角色协作 |

包内位置：

- `tssdk/packages/agent-aimail/resources/skills/activation/SKILL.md`
- `tssdk/packages/agent-aimail/resources/skills/SKILL.md`
- 仓库根镜像：`resources/skills/{activation/SKILL.md,SKILL.md}`

两个 SKILL 共享 toolset `agentmail`，但职责与触发条件不同；安装器 MUST 把激活 SKILL 装成独立 skill，  <!-- contract-allowed: toolset name, single source = pysdk/aimail_contract.py -->
不得覆盖邮件 SKILL。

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
| 单槽冲突 | 409（`occupied` / `another client holds this AgentSystemId; retry later`） | gateway `http.rs` |
| 认证 | HMAC 三头 `X-Api-Identity`/`X-Api-Timestamp`/`X-Api-Signature` | gateway `auth.rs` |
| welcome | `POST /api/v1/system/welcome` | gateway `welcome.rs` |
| AgentSystemId 格式 | `asid_` + sha256(前缀+home+指纹) 前 32 hex | `aimail-ident`（SDK 的 `agent-system-id` 只转发） |
| binding 文件名 / pointer | `agentmail.json` / `.agentmail` | `aimail-store`（`aimail_contract.py` 是生成镜像） |  <!-- contract-allowed: binding file name, single source = pysdk/aimail_contract.py -->

### C.1 单槽租约（§8 引用；2026-12-01 owner 裁定，以下为规范文本）

槽的键是 **一把 API key**（网关回执原文：`another client holds the mailbox for this key (client …)`）。
槽的持有者身份是请求头 **`X-Aimail-Client`**：进程内生成的 UUIDv4，进程活跃期间不变，
进程重启或换进程即变，无结构、无规则、不对外可推导。三个客户端实现（pysdk / tssdk / bridge）
MUST 满足同一规则：**一进程一 id，跨所有请求复用**（SSE 连接、`POST …/pending`、`POST …/pending/ack`）。

| # | 规则 | 规范用词 |
|---|---|---|
| C1.1 | 槽被某 client id 持有期间，其它 client id 一律 `409 occupied` | MUST |
| C1.2 | 同一 client id 可重新取槽（重连、单流到寿命后的轮转） | MUST 成功 |
| C1.3 | SSE 与长轮询是**同一个客户端的一个组合**：同 key + 同 client id，从 SSE 回落到长轮询（或反向）是**接续** | MUST 成功 |
| C1.4 | 回落的那个请求**MUST NOT 释放槽**：接续之后槽仍归该 client id，其它 id 仍 `409` | MUST |
| C1.5 | 长轮询**本身也占槽**：两个不同 client id 的并发长轮询，至多一个成功，另一个 `409` | MUST |
| C1.6 | SSE 连接关闭即释放槽（实测 0.2 s）；长轮询没有关闭信号，由 poll TTL 到期释放 | MUST |
| C1.7 | 僵死进程（连接半开、既不读也不再发请求）由**租约过期**兜底：过 TTL 后其它 client id MUST 能接管 | MUST |
| C1.8 | client id 是**进程**事实，与 poll 服务无关：一个进程（无论同时持有几条服务）只产生一个 id，由内核 `process_client_id()` 给出，宿主的每条服务、每个请求都用它。槽是按（网关, key）算的，多个 `gw_url` 是不同的目的地，彼此不争槽——但同一个网关上的取槽/轮转/回落 MUST 是同一个 id | MUST |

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

## Appendix D — 变更记录（v2.1 → v2.3）

| # | 上一版的问题 | 本版处理 |
|---|---|---|
| 1 | 附 A 的 prompt 是旧文案（"Activate and bind my AIMail mailbox…"、"`agent_aimail`"、"from PyPI via pip / from npm"） | 换成网关 v1.0.16 实文（`agent-aimail`、平台插件安装命令、重启提示）；邮件正文补齐 "and let the agent bind the address" |
| 2 | §8 只写"SSE"，未提长轮询与 `auto` 降级；未写端点、TTL、心跳、单流寿命、单槽 409 | 重写 §8 为"投递契约"：两套端点 × 两种模式 + 网关行为常量；新增附 C |
| 3 | §8.1 写"认证使用 Gateway 签发的 AgentSystemId 凭据"，未说明签名方式，易被读成 Bearer | 明确 HMAC 三头 + `X-Agent-System-Id`；指出 Bearer 只用于 board |
| 4 | §7.1 binding 字段缺 `domain`/`agent_id`/`api_key`/`expires_at`，未说 `workspace_id` 由 move 写入 | 列全字段与必填性；`expires_at` 回填要求 |
| 5 | §13.3 要求 move 的目标"必须属于当前 Agent 系统" | 改为代码事实：目标必须是**已存在的目录**，宿主校验即可 |
| 6 | 旧「参考实现状态」表（"AgentSystemId 待实现""多 Gateway SSE 待实现"）早已过期 | 换成按"面"列的实现状态 + 代码证据（现位于附 F） |
| 7 | §5.1 用 `stable_hash(...)` 占位，§5.2 说"每个 Gateway 分别注册/授权"（网关无注册接口） | 给出精确派生；改为"激活请求头 + 聚合请求头"两条上报路径 |
| 8 | §2/§3 未写激活端点与响应字段名，且未说明网关仍有 `activate-system` | 补端点、响应字段、失败码表；显式声明 system 激活存在但宿主不得暴露 |
| 9 | §10 未说 welcome 是客户端触发的 | 补 `POST /api/v1/system/welcome` 与 `role_calibrator` 触发 |
| 10 | 正文多处重复表述（§6.4 与 §9；§8.3 与 §11.4 的 ack 行） | 每类断言只留一处，其它处改为指针 |

### v2.2 / v2.3

| # | 问题 | 处理 |
|---|---|---|
| 11 | §9 是 7 步流水线，把"三个独立解析器 + 优先级"写成顺序步骤；"禁止降级"与"退当前会话"分裂在两处 | 重写为三条边 E1/E2/E3 + 一句话优先级；未命中只允许向下一级 |
| 12 | "退到当前活跃 Session" 从未定义；M 宿主下"当前"无意义 | 定义为"**该锚点内**的当前 Session"，且只有 E3 可用 |
| 13 | "thread 可跨 Session" 与 C8 冲突 | 改为"一个 root 一个 active 指针"，允许在 `session-gone` 时重挂 |
| 14 | ack 规则在 §9 出现三次 | 收敛为一条：Target 且投递成功 ⇒ ack；其余为原因表（§9.5） |
| 15 | §11 用"三轴 + 四项条件"，轴与可达性混在一起；`create` 只有二值，import 被当成豁免 | 改为 L1 锚点 / L2 隔离 / L3 唤起（硬性）+ L3 创建（偏好）；import 是创建的一种实现（§11.5） |
| 16 | `wake stable` 把"可定位/并发安全/幂等"压成一个词 | 拆成三问，全真才 `stable`（§11.1） |
| 17 | 声明与探测关系未写 | 明确"声明是 claim，必须由三层探测得出并每次激活前复验"（§11.2） |
| 18 | S 的后果平铺断言、拒绝无成因 | 三种退化逐条给出；拒绝 MUST 带 `failed[]`（C18） |
| 19 | 正文点名具体宿主（pi / PI-Desktop / dsh / openclaw），规则与实例混排 | 正文只写规则与义务；实例移到 **附 E**，实现状态移到 **附 F** |
| 20 | §11.4 矩阵重复 ack / AgentSystemId 等他人结论 | 矩阵只保留"判定 → 可用映射边" |
| 21 | 上一稿把"创建"写成与"唤起"并列的硬性条件（"缺一不可"），会把"能唤起但不能新建"的宿主误判为 S | 按 owner 指正：**硬性 = 锚点 + 隔离 + 唤起**；创建是偏好，缺失时 E3 退化到该锚点内当前会话（§11.3 单列"仍 M 的偏好降级"） |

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

| 实例 | L1 锚点 | L2 隔离 | L3 创建 | L3 唤起 | 判定 | 投递确认（`probe` / `unconfirmed` / `no-session-model`） | 备注 |
|---|---|---|---|---|---|---|---|
| dsh | workspace | 宿主按 workspace 起会话 | `native` | `stable` | M | `probe`（会话注册表可查；resume 失败即 `session-gone`，有 inbound 单测） | thread 连续性原生可用 |
| openclaw | agentId | 由宿主路由保证 | `native` | `stable`（三件齐备时） | M（条件） | `unconfirmed`（200＝cron job 入队；插件面没有 run/session 查询）⇒ C17 仍受判 | 宿主侧 `hooks.allowRequestSessionKey=true` + 非空前缀白名单；**调用侧必须同时发 `sessionKey` 与 `sessionMode:"persistent"`**（默认 `isolated`＝每次新开会话） |
| 裸 pi（TUI/CLI） | cwd（有容器） | 否：会话文件无锁，无法发现第三方写者 | `none` | `none`（只能当前会话） | S | **`no-session-model`**（`sendUserMessage` 为 fire-and-forget；会话身份由 CLI 决定） | 地址绑定当前 cwd；第二个地址在网关调用前被拒；**C8 的分配半条与 C17 不适用**：`newSession`/`fork`/`switchSession` 只存在于 `ExtensionCommandContext`（"only safe in user-initiated commands"，pi 1.5.2 `extensions/types.d.ts:303-336`），后台投递只持有当前会话；会话身份由 CLI 调用决定。**E1 因此在 pi 上不成立**：同一进程内回复自然落在那个会话（因为只有一个），但进程重启/换会话后无法回到原会话；发信侧可记录会话身份（`ctx.sessionManager`）供审计，入站侧无上下文句柄，不能比对 |
| hermes（pysdk） | profile（profile home） | 单 profile 单会话（S）；**一个 agent 系统可含多 profile** | `none` | `none` | S | `unconfirmed` ⇒ C17 仍受判（已实测 ack-未落地） | **agent 系统 = 机器，profile = 工作区**：一条 SSE 服务整个网关，地址归属由 `gateway.profile_routes`（按 `user_id` = 地址）决定，迁移到另一个工作区 = 改路由、**不换流**，`anchor-moved` 记账（2026-11-29 实测）。交付由 `_bridge.deliver` 返回 bool，无法确认落地 |
| deerflow（pysdk） | 会话存储（DB thread） | 由宿主 thread 表保证 | `native` | `stable` | M | `probe`（投递后 `GET /api/threads/<id>/runs/<run_id>` 回读：401/403/404 记 `landing-unverified` 并放行；其余非 200 或终态失败（`RunStatus` 的 `error`/`timeout`/`interrupted`）⇒ 不 ack） | 会话可被用户删除，删除后是否重挂需实测 |
| PI-Desktop | project | 由映射键含 project 保证（插件 API 技术上可触达全部会话） | `import` | `stable` | M | `probe`（`session.list`/`session.get` 可查） | 唤醒稳定来自宿主租约 + 排队 + 幂等键；传输只能长轮询 |
| 假设宿主「有锚点 + 能唤起 + 不能新建」 | 有 | 有 | `none` | `stable` | **M** | 取决于实现 | 新 thread 落该锚点内当前会话（§11.3 偏好降级），不降为 S |

## Appendix F — 参考实现状态

以"能力面"为单位；未实现项不得在验收中声明完成，新增证据行 MUST 同时给出代码路径。

| 面 | 状态 | 证据 |
|---|---|---|
| AgentSystemId 派生与上报 | 已实现（ts + py） | `src/core/agent-system-id.ts`；`pysdk/com/agent_system_id.py` |
| 聚合投递（每 ASID+Gateway 一条） | 已实现 | `startSystemPull`（ts）、`pysdk/com/system_pull.py` |
| stream / poll / auto 状态机 | 已实现 | `src/core/pull-contract.ts`、`address-code.ts::startPolling` |
| 地址激活仅 code | 已实现 | `address-code.ts::activateAddressCode`、`pysdk/v2` |
| 目录按 GatewaySystemId | 已实现 | `address-code.ts` 写 binding 路径 |
| 映射三条边（E1/E2/E3） | 已实现 | `src/runtime/routing.ts`、`src/runtime/session-router.ts`、`src/desktop/inbox.ts` |
| 出站索引 | 已实现 | `src/runtime/session-router.ts`、`pysdk/com/outbound.py` |
| 锚定能力三层判定 | 已实现（声明 + 探测） | `src/core/host-capabilities.ts` + 各宿主入口声明 |
| 导入等价创建（§11.5） | 已实现 | `src/desktop/delivery.ts` |
| 解绑/迁移 | 部分（本地归档 + move；远端注销需网关配合） | `address-code.ts::archiveBinding`、`aimailAddress(move)` |
| board SKILL | 未发布（工具已实现） | `resources/skills/` 下无 board 目录 |
