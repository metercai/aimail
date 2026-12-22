# 完全去除 API-key 管理鉴权规划（讨论稿）

日期：2026-12-17  
状态：规划讨论稿，不实施；供 Service DID 方案评审时同步考虑。  
前提：[Service Identity v0.2](aimail-service-identity-v0.2.md)、
[第三轮讨论记录](aimail-service-did-discussion-round3.md)。本方案保持 Service DID 与
chain-owner 链账户的两套身份分离；不把 chain-account 或 client key 当作管理服务身份。
人类管理员 Operator DID 化是独立项目；本计划可先覆盖机器/服务管理，最终“完全去除”必须在
Operator DID 项目落地后关闭。

## 0. 目标与边界

### 0.1 目标

将当前 Gateway/Advanced 管理面的：

```text
X-Api-Identity / X-Api-Timestamp / X-Api-Signature
```

HMAC 管理鉴权，替换为基于 Service DID（服务）和 Operator DID（人类管理员/运维人员）的
签名鉴权；最终删除 API-key 管理鉴权代码、API-key 管理 API 和管理密钥配置。

### 0.2 当前事实

- `aimail-gateway/src/core/api/auth.rs::auth_layer` 对非 DID 请求走
  `X-Api-*` HMAC：数据库里保存 key hash，请求方用 `sha256(raw_key)` 签名；原始 key 不上线。
- 当前 API key scopes：
  - `platform`（PlatformAdmin）；
  - `system`（SystemAdmin）；
  - `agent_admin`（AgentAdmin）；
  - `agent`（Agent）；
  - `bridge`（Bridge）。
- M3.5 已经让 agent-scope 的 HMAC 请求返回 `auth_scheme_retired`，agent 请求走地址 DID；
  但 platform/system/agent_admin 等管理 key 仍在使用。
- `/api/v1/admin/api-keys` 的 CRUD、`/api/v1/key/rotate`、多处管理操作仍以 API key 作为
  身份/授权来源。
- Client 拉取接口走 client-key 中间件；agent 请求走 `X-Aimail-Did` 地址 DID 认证。
- chain-owner 写入使用 chain-account 的 `x-chain-*` sr25519 签名；本方案不改这条链账户
  认证，也不把 Service DID 当作 chain-account。
- 多系统 Client Rebind、管理员 Rebind/移除等平台审批路径，当前也使用 platform-scope
  API key 的 HMAC 作为“平台批准”（`verify_platform_approval`）。

### 0.3 本方案必须先回答的问题

1. **人类管理员**是否也完全 DID 化？若是，需要引入 Operator DID/Admin DID；否则无法
   “完全”删除 API-key 管理鉴权。
2. 管理的角色/scope 如何映射到稳定 ServiceID/OperatorID：platform/system/agent_admin/
   bridge 等现有权限是否需要原样保留？
3. ServiceDelegation 的信任根由谁签发（chain-owner root、平台 authority、ServiceAuthority）。
4. 首次启动/灾难恢复时，没有 API key 的情况下如何建立第一个管理身份？
5. 管理 API 的迁移是双轨淘汰，还是一次性切换？是否需要短期 session/会话层？

## 1. 目标身份模型

### 1.1 主体类型

| 主体 | 身份 | 使用场景 | 说明 |
|---|---|---|---|
| 服务进程 | ServiceID + 当前 Service DID | 自动化管理、服务间调用、服务注册、锚签发 | 稳定 ServiceID + DID delegation；不是 chain account |
| 人类管理员/运维 | OperatorID + Operator DID（建议） | 后台管理、密钥/策略/配额操作 | 与 Service DID 分开；避免把服务 key 当人使用 |
| Agent/地址 | Address/DID 或 AimailClientId | 邮件发送、客户端拉取 | 已有模型；不获得管理权限 |
| 链上操作 | chain-account SS58 | chain-owner 治理/锚写 | 现有 `x-chain-*`；不在本方案替换范围内 |

`AimailClientId` 作为客户端宿主 Service DID，不直接成为 Gateway/chain-owner 管理主体；需要
管理权限的主体必须被注册为服务或 operator，并明确角色。

### 1.2 稳定的 ServiceID 与授权

- ServiceID 是稳定的授权主体（见 Service Identity v0.2）；
- Service DID 是当前活跃签名身份，通过 `ServiceDelegation` 代表 ServiceID；
- 授权（scope/role）绑定在 ServiceID（或 OperatorID）上，而不是绑定在某个 DID 上；
- DID 轮换或 HA 多实例时，ServiceID 和授权不变；
- 请求的 actor 记录：`service_id`、`service_did`、delegation epoch、role、request id。

### 1.3 Operator DID

为了真正删除 API-key 管理鉴权，建议明确引入 Operator DID，而不是让管理员继续使用 API key：

```text
OperatorID（稳定）
  └── Operator DID（did:key，可由 Operator 的 KeyVault/设备管理）
```

- OperatorID 对应实际管理员/运维身份；
- Operator DID 可以是自举的 did:key，通过治理/根身份登记；
- Operator 可持有多个设备 DID，或通过显式轮换更换；
- Operator 权限为明确角色（platform/system/agent_admin/bridge 等），与现有权限模型对齐；
- Operator DID 不用于服务进程自动任务；服务进程使用 Service DID；
- 如果当前阶段只替换机器管理凭据，人类管理仍保留 API key，则文档/评审必须明确这是
  **部分退役**，不能称为“完全去除 API-key 管理鉴权”。

## 2. 需要引入的契约

以下名称是建议名称，最终由协议/评审定稿；原则是**服务/Operator 请求签名、稳定 ID、
DID 委托、角色授权**四类契约分离。

### 2.1 服务/Operator 请求签名契约

建议引入：

```text
AIMail-ServiceRequest-v1
AIMail-ServiceSig-v1
```

请求头建议：

```text
X-Aimail-Service-Id: <稳定 ServiceID>
X-Aimail-Service-Did: <当前 Service DID，裸 did:key>
X-Aimail-Service-Timestamp: <unix milliseconds>
X-Aimail-Service-Nonce: <fresh nonce>
X-Aimail-Service-Delegation: <delegation id/epoch 或 credential>
X-Aimail-Service-Signature: <Ed25519 signature>
```

规范化签名输入至少覆盖：

```text
AIMail-ServiceSig-v1
{method}
{path_and_query}
{timestamp_ms}
{nonce}
{sha256(body)}
{service_id}
{service_did}
{delegation_epoch_or_hash}
```

要求：

- 覆盖 method/path/query/body 摘要/时间戳/nonce/ServiceID/ServiceDID/委托状态；
- 时间窗口和 nonce 重放保护；
- 使用 Ed25519 公钥验证，不走 HMAC、不传输共享 secret；
- 验证 delegation 是否 active、scope/role 是否匹配、epoch 是否有效；
- 与地址 `X-Aimail-Did`、client `X-Aimail-Client-Id` header 明确区分；
- 错误码至少区分：缺少 header、格式错误、未知 Service、DID 不属于该 Service、委托过期/
  撤销、角色不足、重放、时间窗、签名无效。

Operator 请求建议单独命名：

```text
AIMail-OperatorRequest-v1
AIMail-OperatorSig-v1
```

或使用同一签名基串并增加 `principal_kind=operator`，但必须在契约中明确，不能让服务身份与
人类管理员身份互相替代。Operator 请求至少覆盖 OperatorID、OperatorDID、角色、时间戳、
nonce、method/path/body hash。

### 2.2 Service Delegation 契约

```text
AIMail-ServiceDelegation-v1
  service_id
  service_did
  service_kind
  scope_kind / scope_id
  roles
  epoch
  valid_from / valid_until
  issued_by
  issued_at
  signature
```

- 由 ServiceAuthority/治理根签发；
- 一个 ServiceID 可有多条 active delegation（HA 多实例）；
- 轮换只增新 delegation、撤销旧 delegation；
- 委托可以按角色/范围细分，但至少明确 ServiceID → ServiceDID 的绑定和撤销状态；
- 是否作为 chain-owner 的独立 registry 记录，还是新 anchor 类型，需要评审；不要直接复用
  EmailBinding/KeyEncryption/DomainControl。

### 2.3 Operator 身份与权限契约

建议：

```text
AIMail-OperatorIdentity-v1
  operator_id
  display_name
  status
  created_at / updated_at
  authority / approval
```

```text
AIMail-OperatorGrant-v1
  operator_id
  roles
  scope_kind / scope_id
  valid_from / valid_until
  epoch
  issued_by
  signature
```

- 人类管理员的管理权限绑定到 OperatorID，而不是某个 DID 或某个 API key；
- Operator DID 轮换不改变 OperatorID/角色；
- Operator 权限撤销/过期应在一份审计记录中体现；
- 是否需要多角色、双人审批、紧急 break-glass 需在评审中定义。

### 2.4 服务/Operator 管理 API 契约

建议新增（替代 API-key 管理 API 的主体信息）：

```text
POST /api/v1/admin/service-identities              -- 注册/查询 ServiceID
POST /api/v1/admin/service-identities/:id/rotate    -- 新增/轮换 Service DID delegation
POST /api/v1/admin/service-identities/:id/revoke    -- 撤销 ServiceDID/Service
POST /api/v1/admin/service-grants                   -- 授予/撤销 Service role
POST /api/v1/admin/operator-identities              -- 注册 Operator
POST /api/v1/admin/operator-grants                  -- 授予/撤销 Operator role
GET  /api/v1/admin/identity-audit                   -- 身份/委托/授权审计
```

全部应由 ServiceAuthority/chain-owner root 或已授权的 Operator 管理；不能通过旧 API key
引导这些新接口（否则无法最终删除 API-key 管理鉴权）。首次 bootstrap 的信任来源必须另行
定义，见第 4 节。

### 2.5 审计和兼容契约

- 所有管理操作写入 actor：principal kind/id、DID、delegation epoch、role、请求方法/路径、
  结果、拒绝原因；
- 旧 `X-Api-*` 请求在过渡期返回明确的 `Deprecation`/`Sunset` 语义和稳定错误码，例如
  `api_key_auth_deprecated`；
- `X-Aimail-Service-*` 与 `X-Api-*` 在双轨期不能同时被接受为同一请求的两种授权来源；
  每个请求必须选定一种认证方式，并有审计；
- 权限不足与身份无效分开返回，避免把“ServiceID 不存在/委托撤销”变成模糊 401。

## 3. API-key 管理鉴权的退役范围

### 3.1 管理面

需要替换的 API-key 管理能力：

- platform scope 的管理操作；
- system scope 的管理操作；
- agent_admin scope 的管理操作（如果仍属于管理面）；
- bridge 等非 address/client 的服务/管理凭据；
- platform 审批：多系统 Client Rebind、管理员 Rebind/移除等；
- API-key CRUD 本身。

### 3.2 不在本方案中改为 Service DID 的路径

- **地址 DID 请求认证**：已有 `X-Aimail-Did`，继续使用地址/Agent 身份；
- **Client 拉取认证**：已有 client key 签名，继续使用 `AimailClientId`；
- **chain-owner 链上治理/锚写入**：继续使用 chain-account 的 `x-chain-*`；
- **chain-owner admin token**：如需保留，它是 chain-owner 自己的管理机制，另行说明；
- **客户端/MTA** 等不涉及管理鉴权的路径。

### 3.3 API-key 数据的处理

- 过渡期保留 `api_keys` 表用于兼容和审计，但管理鉴权逻辑必须逐步以 Service/Operator
  identity 为主；
- 为每个 active API key 建立迁移记录：旧 key 的 scope/system/address/category → 目标
  ServiceID/OperatorID 与角色；
- API key 退役后：
  - 管理 endpoint 不再接受 `X-Api-*`；
  - `/api/v1/admin/api-keys` 等 CRUD 路由删除或变成只读审计接口；
  - secret/key hash 相应删除或归档；不能让它们继续作为可验证凭证；
  - 配置/环境变量清理；
  - 任何遗留测试/CLI 必须迁移到 DID 签名。
- Agent API keys 在 M3.5 已 HMAC 退役；最终是否保留 api_keys 记录供历史审计，需要与
  “完全去除”的范围一起确定。

## 4. Bootstrap、恢复与 break-glass

没有 API key 后，必须有可验证的初始管理路径：

- **chain-owner root / governance**：通过链账户和治理流程签发第一个 Service/Operator
  身份与 grant；chain-owner 的 root_controller 是独立信任根；
- **部署期 signed bootstrap**：离线/配置中提供由根身份签名的 ServiceID/delegation 初始
  记录；不能提供明文共享 secret；
- **离线恢复身份**：单独的 Operator/Admin DID，保管在离线设备/硬件中；
- **紧急 break-glass**：通过治理链账户/多签/root 物理流程批准，不恢复长期 API key。

需要评审：

- 谁有权签发第一个 ServiceID/OperatorDID；
- 初始信任是否依赖 chain-owner，还是独立平台 root；
- 紧急恢复是否允许临时 bypass，以及如何审计/失效；
- 不允许把“重新生成一个新的 Service DID”当恢复，因为这会改变委托身份。

## 5. 分阶段退役计划

### 阶段 0：定契约和盘点

- 冻结 ServiceID/ServiceDID/Delegation/Operator 授权模型；
- 盘点所有 `X-Api-*` 调用方、管理路由、CLI、Advanced 管理 UI、SDK；
- 确定人类管理员是否全部 DID 化；
- 定义迁移错误码和兼容响应。

### 阶段 1：身份与鉴权能力（双轨）

- 引入 Service/Operator registry、delegation、grant；
- 实现 Service/Operator 请求签名 middleware；
- 管理 API 同时接受 DID 和旧 API key，只记录不强制切换；
- 旧请求加 deprecation 指标/头；
- chain-owner/网关的锚签发可先用 Service DID 注册，但按评审决定是否切换 issuer。

### 阶段 2：迁移调用方

- 平台/系统服务迁移到 ServiceID + ServiceDID；
- 管理员/运维迁移到 OperatorID + OperatorDID；
- 旧 API key 映射到目标身份，逐步禁用；
- 双轨期间审计谁仍在用 API key，提供迁移工具；
- API-key CRUD 标记只读/禁用创建，防止新增存量。

### 阶段 3：强制 DID-only 管理鉴权

- 按 scope 分批拒绝 `X-Api-*` 管理请求；
- 错误码稳定：`api_key_auth_retired`；
- 不再自动回退到共享 secret；
- 保留必要的只读观测/审计窗口；
- chain-owner 链账户认证不变。

### 阶段 4：删除 API-key 管理能力

- 删除/冻结 API-key CRUD、`key/rotate`、管理面 HMAC 分支和相关配置；
- 移除管理面 `ApiKeyRecord` 依赖，改为 Service/Operator Principal；
- 清理 key hash/API-key 表（仅保留必要历史归档）；
- 清理测试 fixture、文档、部署配置中的 `X-Api-*` 和 `AIMAIL_ADMIN_KEY` 等遗留；
- 将任何仍使用 API key 的内部组件迁到 Service DID 或明确排除并退役。

### 阶段 5：验证与收尾

- 负向测试（伪造 DID、委托撤销/过期、角色越权、重放、时间窗、method/path/body 篡改）；
- 跨 scope/跨 ServiceID 访问测试；
- 双轨期迁移覆盖率、未迁移调用方清单；
- 管理审计可验证；
- 文档中明确“API-key 管理鉴权已退役”，并保留历史说明。

## 6. 安全与可用性要求

- **不要用 API key 作为 Service DID 的 bootstrap 信任**；否则最终无法避免 API-key 管理
  凭据。
- **不要让 Service DID 自动拥有管理权限**：授权必须来自 ServiceID/OperatorID 的显式
  grant。
- **不要把服务 key 给人用、把人的 Operator DID 给自动化用**。
- **重放保护**：nonce 存储、时间窗、按 ServiceID/OperatorID 隔离；
- **撤销传播**：delegation/role 撤销的需求和缓存 TTL 要明确；
- **可用性**：registry/DID 解析不可用时 fail-closed 还是有限缓存，需要按管理/普通面分级；
- **审计**：记录 actor、DID、delegation epoch、role、请求摘要、拒绝原因；
- **密钥保护**：Service/Operator 私钥由 KeyVault/KeyVault-compatible 后端保护，不放配置、
  环境变量或日志；
- **恢复路径**：独立于 API key 的治理/离线 operator 恢复；
- **兼容窗口**：双轨期必须能识别并报告未迁移调用方，不能永久保留 fallback。

## 7. 待评审决策

1. 人类管理员是否也完全改为 Operator DID？若否，本方案最多是“部分去除”。
2. ServiceDelegation/ServiceAuthority 的信任根放在哪里？
3. OperatorID 与现有平台账号、邮箱、租户管理如何映射？
4. ServiceID/OperatorID 的稳定 ID 格式是否独立于现有 system_id/platform_id？还是继续
   复用？
5. 是否允许短期管理 session token 以减少请求签名开销？其撤销/过期策略是什么？
6. 旧 API-key 是只读归档还是彻底删除？需要哪些审计保留？
7. 审计/合规要求是否要求每次管理操作都签名，还是允许 session？
8. chain-owner admin token/root 与 API-key 退役的关系如何定义？

本方案当前只做规划；任何阶段实施前都需要独立评审和迁移验证。
