# HA/多副本 Service DID 与客户端迁移方案（讨论稿）

日期：2026-12-17  
状态：讨论稿，供评审和储备，不实施。第三/四轮补充：同一 ServiceID 允许存在多个 active
ServiceDID；另设专属 IssuerDID 负责 anchor issuer，独立轮换、保留历史；同一 ServiceID 内
跨 ServiceDID 不迁移资源归属，跨 ServiceID 是业务迁移；ServiceDID 不作为 issuer 的职责
与数据面边界见第四轮记录；IssuerDID 由 leader/issuer 实例持有，其他实例转发。  
关联文档：

- [Service Identity v0.2 共识稿](aimail-service-identity-v0.2.md)
- [完全去除 API-key 管理鉴权规划](aimail-api-key-removal-plan.md)
- [Service DID 第三轮讨论记录](aimail-service-did-discussion-round3.md)
- [Service DID 第二轮讨论记录](aimail-service-did-discussion-round2.md)

## 0. 前提与结论

### 0.1 已采用的前提

- 后端服务使用**稳定 ServiceID**，Service DID 是实例身份，通过身份委托绑定到 ServiceID；
  Service DID 更换不改变资源归属；
- Base Gateway 的 ServiceID = `platform_id` = `system_id`（隐式单平台）；
- Advanced Gateway 的 ServiceID = `platform_id`；`system_id` 只是资源区分标识，目前没有独立
  身份属性；
- chain-owner 的 ServiceID 独立于 `root_controller`/chain account；
- Service DID 与 chain-account 分离；Service DID 不直接获得链治理权限；
- `AimailClientId` 是客户端宿主服务 DID；客户端身份不改为“稳定 ServiceID + 委托”模型；
- HA 集群可以有多个具体实例 Service DID，共享同一个稳定 ServiceID；
- 需要一个稳定的外部服务抽象层名称（ServiceHandle/ServiceName），它与具体实例 Service DID
  不同。

### 0.2 本方案要解决

1. 多副本场景下，如何让每个实例拥有独立 Service DID，但资源归属和授权保持稳定；
2. 如何在实例故障、扩缩容、Service DID 轮换时保持客户端服务；
3. `AimailClientId` 与 Gateway Service DID 的绑定、session stick 和迁移工具；
4. 在 stable ServiceID + DID delegation 下，chain-owner、锚 issuer、G8 attestation 和
   Gateway 管理鉴权如何协同；
5. 迁移期间如何保证单写者、不重复交付、可回滚、可审计。

## 1. 标识层次

```text
ServiceID（稳定；资源归属、授权、API 权限的 owner）
   │
   ├── ServiceHandle / ServiceName（外部稳定服务名称/显示名）
   │       │ 路由、发现、客户端面对的入口
   │       └── 指向 ServiceID 及其 active 实例集合
   │
   ├── Service DID A（实例 A，当前活动签名身份）
   ├── Service DID B（实例 B）
   └── Service DID C（实例 C）
```

- **ServiceID**：例如 Base 的 `system_id`/`platform_id`，Advanced 的 `platform_id`；
  资源表、客户端绑定和授权以它为 owner。
- **ServiceDID**：每个实例的 did:key，通过 `ServiceDelegation` 得到 ServiceID 的授权；
  可轮换、可增加、可撤销。
- **ServiceHandle**：稳定的逻辑服务名称/入口，例如 `gateway.platform.example` 或
  `platform:<id>`；它用于外部发现/路由，不持有私钥，也不等同于某个实例 Service DID。
- **AimailClientId**：客户端宿主服务 DID，是另一种进程实例身份；不属于后端 ServiceID
  模型，但可以有一个“客户端绑定到 Gateway ServiceID/实例”的关系。

## 2. 集群模型

### 2.1 一个 ServiceID、多个实例 DID

```text
platform_id / system_id = ServiceID
  ├── instance A: Service DID A + delegation record
  ├── instance B: Service DID B + delegation record
  └── instance C: Service DID C + delegation record
```

- 实例启动时各自生成/加载自己的 Service DID；
- 实例通过 `ServiceDelegation` 注册到同一个 ServiceID；
- delegation 至少包含：ServiceID、ServiceDID、实例/实例组标识、角色、epoch、
  valid_from/valid_until、签发 authority、撤销状态；
- 资源表、API 权限、域名、地址、客户端归属继续使用 ServiceID，**不因实例更换 DID 而迁移**；
- 同一 ServiceID 可以同时有多个 active 实例 DID（HA 必需）；委托撤销/轮换需要审计。

### 2.2 每个实例独立 KeyVault

- 每个实例使用自己的 KeyVault/keystore 保存自己的 Service DID seed；
- 不要求副本共享 Service DID 私钥；
- 实例身份的授权来自 ServiceID 的 delegation，而不是共享 seed；
- 如果某个实例 DID 被撤销，其他实例仍然有效；ServiceID 不变；
- 对于链上/锚 issuer 等场景，旧实例锚的 issuer DID 保留可验证；新实例使用新 DID。

### 2.3 ServiceHandle / ServiceName

- 对外暴露的稳定名称。客户端/SDK 不应把某个实例 ServiceDID 写死为唯一入口；
- ServiceHandle 的解析结果是 ServiceID + active ServiceDID 集合；
- 使用 DNS/load balancer 时，ServiceHandle 可以是 DNS 名称；使用内部注册表时，可以是
  registry alias；
- ServiceHandle 本身不是签名身份；请求仍由选中的 ServiceDID 签名；
- 如果外部需要验证服务端身份，应使用 ServiceDID 的签名/attestation 或 TLS，而不是把
  ServiceHandle 当作公钥身份。

## 3. 客户端与 Gateway 的绑定

当前代码没有“Client ID ↔ Gateway ServiceDID”的绑定；客户端通过 gateway URL、client key
签名和 membership 拉取。后续 HA/session stick 需要增加这一层。

建议数据模型：

```text
client_service_bindings
  aimail_client_id        -- AimailClientId（客户端宿主 Service DID）
  gateway_service_id      -- Gateway 的稳定 ServiceID（platform/system）
  gateway_service_handle  -- 外部服务名称（可选）
  instance_service_did    -- 当前 session stick 的具体实例 DID
  state                   -- active / draining / migrating / revoked
  session_epoch
  transition_id
  updated_at
  metadata / audit
```

约束建议：

- 一个 `(AimailClientId, gateway_service_id)` 同一时刻最多一个 active binding；
- `instance_service_did` 必须是该 gateway_service_id 下的 active delegated DID；
- `session_epoch` 单调递增，用于拒绝旧会话/旧实例；
- 跨网关/跨 platform 的客户端可能有多条 binding（按 gateway_service_id 区分），但每条都要
  单独审计；
- 客户端 key 不变，AimailClientId 不变；绑定变更不触发 Client Rebind；
- 当前客户端 membership/anchor 仍按现有模型保存；迁移是否需要数据面移动取决于实例是否
  共享存储。

## 4. 典型场景

### 4.1 同一 ServiceID 内实例故障切换

1. 实例 A 不可用；路由层/ServiceHandle 选择实例 B；
2. B 的 Service DID 已注册为同一 ServiceID 的 active delegation；
3. 更新 `client_service_bindings.instance_service_did = B`，`session_epoch += 1`；
4. 旧会话/A 绑定失效；
5. 客户端可以继续使用同一 ServiceID；`AimailClientId`、client key、membership 不变。

如果 A 仍存活，应先进入 draining；如果 HA 数据面共享，不需要移动邮件/成员数据。

### 4.2 Service DID 轮换（实例身份更换）

1. 实例 A 生成新的 Service DID A2；
2. ServiceAuthority 为同一 ServiceID 签发新 delegation；
3. 注册 A2 为 active，A1 标记 draining/revoked；
4. 新请求使用 A2 签名，客户端/网关更新实例 DID 绑定；
5. 资源归属 ServiceID 不变；
6. 旧 anchor/审计记录保留 issuer A1 的历史；后续验证可以按 registry 解释其所属 ServiceID。

Service DID 轮换不等于 ServiceID 迁移，不要求修改 API key scope、域名或客户端身份。

### 4.3 AimailClientId 迁移到另一个 Gateway Service DID

需要区分两种情况：

- **同一 ServiceID 下的另一个实例 DID**：属于 HA failover/session reassignment；不迁移
  邮箱成员关系，只更新 binding/epoch；
- **另一个 ServiceID（另一个 platform/base system）**：不仅换 Gateway ServiceDID，还可能
  换资源归属和数据面；需要显式 Client-Service 迁移，属于更重的操作。

建议迁移工具要求：

- 明确 old_service_id / old_instance_did / new_service_id / new_instance_did；
- 预检：ServiceID 归属、目标实例 DID 委托有效、客户端成员/锚可见性、目标数据面可用；
- 目标服务验证 `AimailClientId` client key 签名；
- 必要时的操作者/ServiceAuthority 授权（跨 ServiceID 迁移必须）；
- 单写者/drain：旧实例停止新 session，旧绑定 revoke；
- 成功后写 audit，更新 session_epoch；
- 失败可回滚/重试，不产生双 active；
- 如果跨数据面，迁移工具必须另外处理 membership、地址、anchor、pending mail 等数据，
  不能只改 ServiceDID 绑定。

## 5. 迁移协议建议

建议引入独立契约（名称待定）：

```text
AIMail-ClientServiceBinding-v1   -- 绑定/查询
AIMail-ClientServiceMigration-v1 -- 从一个 gateway binding 迁移到另一个
```

迁移请求/证明至少覆盖：

```text
client_id                 -- AimailClientId
old_service_id
old_service_did
new_service_id
new_service_did
scope/platform/system
client_key_signature      -- 客户端证明拥有 AimailClientId 私钥
old_session_epoch
new_session_epoch
membership_hash / anchor_hash（按场景）
nonce
timestamp
authority_signature        -- 跨 ServiceID 或管理迁移时需要
```

状态机建议：

```text
ACTIVE(old)
  → DRAINING(old)
  → MIGRATING(old → new)
  → ACTIVE(new)
  → FAILED / ROLLED_BACK
```

要求：

- 任一时刻最多一个 active binding；旧绑定在迁移中不可继续交付；
- 目标实例/ServiceID 校验 delegation、角色、客户端签名、membership/anchor 一致性；
- 旧实例 drain 后才能提交 new active（或至少停止新 session）；
- 每次迁移有 idempotency key、transition_id、审计记录；
- 重试不得产生两个 active；
- 客户端需要收到/拉取新的 binding 状态，并丢弃旧 session；
- 如果 HA 负载均衡透明切换同一 ServiceID，客户端可能不需要显式迁移，内部更新绑定即可；
- 跨 ServiceID 迁移需要治理/操作者批准，因为资源所有权和数据面改变。

## 6. HA 中的身份与路由

### 6.1 Session stick 键

建议以 `AimailClientId`（或由它派生的 session key）作为 session stick 键；实例选择由
ServiceHandle/负载均衡完成；实例 DID 是结果，不是路由键的替代品。

- 客户端改变实例 DID 不代表客户端身份改变；
- 同一客户端重连到其他实例时，session_epoch/绑定要更新；
- 旧实例需要拒绝过期 epoch 的请求，避免重复交付；
- 如果客户端同时连接多个 gateway_service_id，按 binding 分别计算 epoch。

### 6.2 管理鉴权与 HA

- 管理请求由 Service DID 签名（见 API-key 退役规划）；
- ServiceID 稳定，ServiceDID 是实例；授权绑定 ServiceID/角色；
- 多个实例 DID 都可在同一 ServiceID 下工作；撤销一个实例不影响其他实例；
- registry 的委托查询需要缓存和撤销传播策略；
- 当管理请求由 Operator DID 发起时，OperatorID 与 ServiceID 分离，不要求 HA 实例。

### 6.3 chain-owner/锚/G8

- chain-owner 可以为同一 ServiceID 注册多个实例 Service DID 的 delegation；
- G8 attestation 可以区分实例 Service DID，或由 ServiceID 的专用 attestation 身份签发；
- 锚的 `issuer_did` 仍是具体 DID；若需要确认“该 issuer 属于哪个 ServiceID”，通过服务
  registry/delegation 查询；
- 旧锚不会因实例 DID 轮换而失效，仍按历史 issuer DID 验证；
- 如果 anchor 验证要求当前 active issuer，需额外查询 delegation 状态，不能只看旧记录；
- chain-owner 的 root/chain account 认证继续独立，不受 HA 实例 DID 切换影响。

## 7. 数据面与存储

- 如果 HA 副本共享同一数据库/对象存储，客户端绑定迁移主要涉及会话/实例 DID；
- 如果副本各有独立数据库，客户端迁移必须视为数据面迁移：membership、地址、anchor、
  pending mail、可能的历史 mail/状态；
- 在共享数据面下，也要防止旧实例继续发送/接收导致重复交付，采用 session_epoch/drain；
- 在独立数据面下，建议禁止“自动透明迁移”，必须走显式迁移工具/审批；
- migration preflight 应明确告诉操作者：本次迁移是否改变数据面、是否需要停机/导出导入。

## 8. 审计与安全

- 记录 ServiceID、ServiceDID、实例 ID、delegation epoch、角色、请求摘要、结果；
- 记录客户端绑定迁移的 old/new ServiceID/DID、epoch、client key proof、authority 批准、
  transition_id；
- 对 ServiceDID/ServiceDelegation 的注册、轮换、撤销、恢复保留审计；
- ServiceDID 与 chain account 的绑定也应记录，不让一方冒充另一方；
- 不允许用共享 Service DID seed 作为 HA 的简单方案（除非明确采用共享密钥模型并保护
  密钥）；
- 重放/旧 epoch/双 active/实例撤权后仍可用的请求都必须拒绝；
- 迁移工具需要最小权限，不能把其他客户端绑定一起迁移；
- 需要定义 ServiceID 的“未授权转移”防护：只有 ServiceAuthority 可改 ServiceID 的 owner/
  scope。

## 9. 待评审问题

1. ServiceHandle 是否与 ServiceID 同值；若不同，ServiceID 是否仍用于外部展示？
2. HA 下 ServiceID 是否允许**多个 active ServiceDID**，还是选择“共享 ServiceDID”模型？
   本方案默认前者（每实例独立 DID）。
3. 实例 DID 的委托签发者是 chain-owner root、platform authority，还是独立 ServiceAuthority？
4. HA 数据面是共享库还是各自存储？这决定客户端迁移是否需要数据面工具。
5. 跨 ServiceID 的客户端迁移是否支持；由谁批准；是否需要完整数据面迁移？
6. session stick 的键和连接断开策略；客户端 binding 状态如何推到实例/SDK。
7. G8 attestation 的 signer 是否 per-instance Service DID；trust root 如何配置多个实例？
8. chain-owner 自身的 HA 副本如何注册同一 ServiceID 的多个 ServiceDID；root_controller/
   chain account 权限如何分离？
9. ServiceID 是否允许重命名/转移；如果允许，和 ServiceDID 轮换如何区分？
10. 客户端与 Gateway 的绑定是否需要双向服务身份验证（客户端验证 Gateway ServiceDID），
    还是只用于服务端路由/授权？

## 10. 结论

稳定的 ServiceID + 实例 ServiceDID 委托是解决 HA/轮换的关键：资源归属和 API scope 绑定
ServiceID，实例 ServiceDID 可以独立生成、轮换、撤销；同一 ServiceID 可有多个 active 实例
DID。外部用户/客户端面对的是 ServiceHandle/逻辑 ServiceID，而不是某个具体实例 DID。

`AimailClientId` 与 Gateway ServiceDID 的绑定需要独立于 Client Rebind 的迁移工具；同
ServiceID 内的实例切换应轻量（session/binding），跨 ServiceID 或跨数据面的迁移必须显式
审批并处理数据面。当前文档是讨论和储备方案，未实施。
