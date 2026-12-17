# AIMail Service Identity 方案（v0.2 共识稿）

日期：2026-12-17  
状态：讨论稿；部分结论已形成共识，剩余问题继续评审。  
前序材料：

- [Service DID 讨论稿](aimail-service-did-proposal.md)
- [Service DID 第二轮讨论记录](aimail-service-did-discussion-round2.md)
- [Service DID 第三轮讨论记录](aimail-service-did-discussion-round3.md)
- [M3 锚定物清单](aimail-m3-anchor-inventory.md)

第三/四/五轮补充：ServiceID 沿用现有 `system_id`/`platform_id`，不做统一格式；委托权威
以 chain-owner root/governance 为根，允许分层委托 platform authority；每个 ServiceID 另有
专属 IssuerDID 用于 anchor issuer，独立轮换、保留历史，ServiceDID 不作为 anchor issuer；
IssuerDID 由 leader/issuer 实例持有并统一转发；G8 signer 使用 chain-owner 独立
attestation identity，不复用链上 IssuerDID；人类管理员 Operator DID 单独立项；
ClientID/ClientDID 已决定不拆分，保持 `AimailClientId = did`；代码边界见
[Service Identity 代码边界](aimail-service-identity-boundaries.md)。

## 0. 本轮已形成的共识

1. **AimailClientId 是宿主 Agent 服务的 Service DID**。两者在“进程实例自举 DID”的概念上统一；
   `AimailClientId` 是客户端宿主服务身份，不等同于后端 Gateway/chain-owner 的服务身份。
2. **后端服务不采用 `Service DID = Service ID` 的强绑定**。使用独立的稳定 `ServiceID`，
   Service DID 通过身份委托/注册绑定到 Service ID。这样更换服务私钥或实例 DID 不需要迁移
   资源归属。
3. **Base / Advanced 的归属模型兼容**：
   - Base：稳定 Service ID 与 `platform_id`、`system_id` 重叠（隐式单平台）；
   - Advanced：稳定 Service ID = `platform_id`，`system_id` 是平台下的资源区分标识，当前无
     独立身份属性。
4. **Service DID 与链上账户分离**：Service DID 是服务身份/签发身份，链账户（SS58）是治理和
   锚写入认证；两者通过注册/治理建立绑定。
5. **所有 DID 的密钥抽象复用 did-sdk 内的 KeyVault 能力**；统一接口，底层存储和加密按场景
   适配。
6. **API-key 管理鉴权退役**进入后续规划；Service DID/委托体系是其基础。完全去除 API-key
   需要同步引入 Service DID 请求签名、服务身份注册、角色授权和迁移方案。
7. **HA/多副本下 Service DID 是具体实例身份**；需要一个稳定的服务抽象层/ServiceHandle 以及
   实例 DID 的委托和迁移模型。

本稿把第 1–5 点作为模型基础；第 6、7 点分别见：

- [完全去除 API-key 管理鉴权规划](aimail-api-key-removal-plan.md)
- [HA/多副本 Service DID 与客户端迁移方案](aimail-service-did-ha-migration.md)

## 1. 术语和身份层次

### 1.1 三类标识

需要区分：

| 名称 | 性质 | 稳定性 | 用途 |
|---|---|---|---|
| `ServiceID` | 逻辑服务标识 | 稳定；不因私钥变化 | 资源归属、授权、注册、客户端绑定、API-key 退役后的授权主体 |
| `Service DID` | 进程实例的 did:key | 可轮换/可多实例 | 签名、服务认证、anchor issuer、G8 等 |
| `AimailClientId` | 宿主 Agent 服务实例 DID | did:key；换 key 走 Client Rebind | 客户端成员、拉取、Client Rebind/leave |

`AimailClientId` 是“客户端宿主服务”的 Service DID；它本身同时承担该校验实例的 ID，不需要
再另外加一个稳定的服务 ID。后端基础服务/集群则使用稳定 ServiceID + 委托的 Service DID 模型。

### 1.2 身份委托模型

```text
稳定 ServiceID
   │  （身份委托/注册记录：service_id → service_did、角色、范围、有效期、状态）
   ├── Service DID A（实例 A）
   ├── Service DID B（实例 B）
   └── ...
```

- ServiceID 本身不持有私钥，不直接做签名；
- Service DID 是实际签名者；
- 验证者通过注册表/委托记录确认“该 DID 当前被授权代表这个 ServiceID”；
- Service DID 轮换时，注册表新增/撤销 DID；ServiceID 和以 ServiceID 归属的资源不变；
- 这与 `AimailClientId` 的“由 client key 派生 did:key”不同，是后端服务的稳定 ID + 可换
  身份委托模型。

**委托签发者/信任根**是一个尚未最终确定的问题：可以由 chain-owner root/governance、平台
authority DID 或专用 ServiceAuthority 签发。无论选择哪种，委托记录必须可验证、可撤销、
带范围/角色/有效期/epoch，并进入审计。

### 1.3 身份委托契约（建议）

建议引入一个独立、可版本化的委托记录，例如：

```text
AIMail-ServiceDelegation-v1
  service_id
  service_did
  service_kind
  scope_kind / scope_id
  roles
  epoch
  valid_from, valid_until
  issued_by
  issued_at
  signature
```

签名者由 ServiceAuthority/链治理身份持有。该记录可以放在 chain-owner 的 service registry，
也可以通过受信任的 registry API 读取；是否作为新的 chain-owner anchor 类型另行评审，不直接
复用 AIMail 的 EmailBinding/KeyEncryption/DomainControl 语义。

## 2. ServiceID 的取值与归属

### 2.1 Base Gateway

```text
ServiceID = system_id = platform_id   （稳定）
Service DID = 每个实例/副本的 did:key（委托给同一 ServiceID）
```

Base 可视为只有一个隐式 system 的 platform；platform/service/system 的资源 ID 重叠，不再
额外建立一层映射。Service DID 不再等于 ServiceID，避免把服务私钥生命周期绑定到资源归属。

### 2.2 Advanced Gateway

```text
ServiceID = platform_id              （稳定）
system_id = 平台下的资源区分标识      （当前无身份属性）
Service DID = 每个实例/副本的 did:key（委托给 platform 的 ServiceID）
```

- Advanced 的 platform 是服务身份所有者；
- 多个 system 归属同一 platform，但 system 当前不各自拥有 Service DID；
- 以后如果 system 需要对外独立身份，可以新增 system-level service identity/delegation；
  不改变当前模型。

### 2.3 chain-owner

```text
ServiceID = chain-owner 的稳定 service_id
Service DID = chain-owner 实例的 did:key（委托给该 ServiceID）
root_controller = 独立 SS58 治理身份
```

- `root_controller`/operator 仍然负责链账户治理与写操作认证；
- Service DID 负责服务身份、G8 attestation 或服务级签名；
- 两者分离，通过 registry/delegation 绑定；Service DID 不自动获得 chain-account 的治理权限。

### 2.4 AimailClientId

```text
Service DID = AimailClientId = 客户端宿主实例的 did:key
```

- 客户端实例没有额外的稳定 ServiceID；Client ID 就是它的身份；
- 更换 client key 仍然走 Client Rebind（client ID 变化 + 成员迁移）；
- 若客户端属于某个 HA/多副本 Gateway 的绑定关系，Gateway ServiceID/Service DID 与
  AimailClientId 是另一层关系（见 HA 文档），不把客户端改成“稳定 ID + 委托”模型。

## 3. 与链上账户、KeyVault 的关系

### 3.1 链上账户

- Service DID 和 chain account 是两套凭证；
- chain account 使用 sr25519/SS58，签名 `x-chain-*` 请求，执行链治理/锚写入；
- Service DID 使用 Ed25519 did:key，作为服务身份、anchor issuer、G8 signer 或管理认证身份；
- 绑定方式建议是注册记录（ServiceID ↔ Service DID ↔ chain account/participant），而不是密钥
  复用；
- chain-owner 的 `root_controller` 仍是链治理根；chain-owner 自身的 Service DID 不替代它。

### 3.2 共同 KeyVault

- 统一接口来自 did-sdk/keyvault-core：加载/生成、签名、公钥、did:key 编码、密钥元数据、
  备份/恢复入口；
- 底层 adapter 可以是文件 keystore、加密 KeyVault、未来 HSM/远程 signer；
- client、Gateway service、chain-owner service、attestation/operator 使用不同的
  namespace/purpose；共享 crate 不等于共享 seed；
- SDK 侧需要增加/收敛：
  - ServiceIdentity/ServiceDelegation 的加载和验证；
  - Service DID 请求签名；
  - ServiceID/DID 缓存与失效；
  - Client/Service 两种身份的清晰区分；
  - `AimailClientId` 与 Service DID 都复用同一 DID/KeyVault 原语，但使用不同 key purpose；
  - Service DID 和 delegation 的备份、恢复、轮换、审计。

当前 client 侧的 `FileKeystore` 有自己的文件布局，底层密码学来自 did-sdk；Service DID
模型需要把公共接口收敛到统一 KeyVault 抽象，避免再出现第三套 seed 存储约定。

## 4. Service DID 的启动与生命周期

1. 启动时加载稳定 ServiceID 和已有 Service DID；如果没有，则生成 did:key；
2. 读取/生成 ServiceDelegation；确认 scope、角色、有效期；
3. 未注册或委托无效时，服务可以启动，但需要签名/管理/锚写入的操作应拒绝；
4. Service DID 更换：
   - 生成新实例 DID；
   - 由 ServiceAuthority 签发新委托；
   - 旧 DID 标记 revoked/过期；
   - ServiceID 不变；
   - 旧 anchor/audit 保持可追溯，不因新 DID 变成无效；
5. 服务身份丢失：
   - 优先从备份恢复；
   - 无法恢复时用 ServiceAuthority 显式登记新 DID，不静默覆盖旧身份；
6. 多副本：
   - 同一 ServiceID 可以有多个 active Service DID（见 HA 文档）；
   - 每个实例自己产生 key，不强制共享 seed；委托记录和 session 绑定保证所有权一致。

## 5. 管理面与 API-key 退役

Service DID/ServiceID 是后续去除 API-key 管理鉴权的基础，但独立评审需要同时定义：

- Service DID 请求签名契约和重放保护；
- ServiceID → Service DID 委托验证；
- Service DID 的 role/scope 授权；
- 管理 API 的 actor 审计；
- 人类管理员/operator 是否使用单独的 Operator DID；
- 旧 API-key 的双轨、迁移、撤销和最终删除。

详见 [完全去除 API-key 管理鉴权规划](aimail-api-key-removal-plan.md)。

## 6. HA/多副本与客户端迁移

稳定 ServiceID 与可委托 Service DID 之后，可以支持：

```text
ServiceID（稳定，资源归属/授权）
  ├── ServiceHandle（外部稳定服务名/显示名）
  ├── Service DID A（实例 A，session 绑定）
  └── Service DID B（实例 B，session 绑定）
```

- 外部服务和客户端可以使用稳定的 ServiceHandle/ServiceID；
- 具体 session 可以 stick 到某个实例 Service DID；
- Service DID 轮换、实例故障切换只改变委托/会话绑定，不改变 ServiceID 和资源归属；
- `AimailClientId` 到 Gateway Service DID/实例的绑定与迁移需要独立的方法和工具。

详见 [HA/多副本 Service DID 与客户端迁移方案](aimail-service-did-ha-migration.md)。

## 7. 仍需评审的决策

1. ServiceDelegation 的**签发权威**是谁：
   - chain-owner root/governance；
   - Advanced platform authority；
   - 独立的 ServiceAuthority DID；
   - 还是不同服务类型分别使用不同 authority？
2. ServiceID 的命名/格式：
   - Base 继续用 `system_id`，Advanced 继续用 `platform_id`；
   - 还是引入统一前缀的 `service-...` ID（这可能又要迁移，需权衡）。
3. ServiceDID 是否直接作为 anchor `issuer_did`；若直接使用，chain-owner participant 的
   `controller_did` 是否要支持 did:key。
4. G8 attestation signer 是否与 Service DID 同 key；若独立，如何授权和 pin。
5. Service Delegation 是否作为 chain-owner anchor/record，还是独立 registry 表。
6. 每个 ServiceID 可以有多少 active Service DID；HA 的多副本注册、撤销和审计规则。
7. SDK 侧对 ServiceID/DID 缓存、离线校验、委托过期和版本兼容的处理。
8. API-key 退役的范围：仅服务/机器管理，还是包含人类管理员、bridge 和所有历史管理调用。
