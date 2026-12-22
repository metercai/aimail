# AIMail M3 补充：Self Identity / Service Identity 实施方案（方案 B+）

日期：2026-12-17  
状态：M3 里程碑补充实施规划稿；**阶段 0 已冻结**。实现进度：did-sdk SelfIdentityManager、
chain-sdk ServiceIdentityManager、chain-owner service registry/authority、AIMail client
SelfIdentityManager 迁移已完成并通过相应测试；Gateway/Advanced 已接入 service_id、
ServiceDID context、IssuerDid participant key 与本地依赖，并通过 Gateway anchor 集成测试。
测试和静态门禁证据见 [M3 验收证据](aimail-self-identity-m3-evidence.md)（见
[阶段 0 冻结记录](aimail-self-identity-phase0-freeze.md)）。  
定位：面向具体实施的方案文档；目标是把方案 B+ 落到现有 did-sdk、chain-sdk、chain-owner-sdk、
chain-owner、Gateway/Advanced 和 AIMail client，而不是只停留在抽象设计。所有尚不清、互相
冲突的事项在第 11 节集中列为决策点。

关联文档：

- [Service Identity v0.2](aimail-service-identity-v0.2.md)
- [SelfIdentityManager 设计](aimail-self-identity-manager.md)
- [Service Identity 代码边界](aimail-service-identity-boundaries.md)
- [Service DID 第四轮讨论记录](aimail-service-did-discussion-round4.md)
- [Client DID 变更场景评估](aimail-client-did-change-scenarios.md)
- [完全去除 API-key 管理鉴权规划](aimail-api-key-removal-plan.md)
- [M3 执行计划](aimail-m3-execution-plan.md)
- [阶段 0 冻结记录](aimail-self-identity-phase0-freeze.md)
- [M3 验收证据](aimail-self-identity-m3-evidence.md)

## 0. 目标、范围和不做的事

### 0.1 本次目标

把方案 B+ 作为 **M3 里程碑范围补充**，在现有 SDK/GW/chain-owner 上落地：

1. **did-sdk** 提供 `SelfIdentityManager`（当前进程自我身份）的 `ID = DID` 生命周期，
   并预留稳定 ID binding 的扩展点；`SelfIdentityManager` 迁移到 did-sdk 是本次交付物；
2. **chain-sdk** 提供 `ServiceIdentityManager` 扩展，管理
   **稳定 ServiceID + ServiceDID(s) + IssuerDID**、角色、authority/delegation、
   participant/controller、leader/issuer 等服务侧身份；
3. `SelfIdentityManager` 统一管理 key/DID 生成、加载、轮换、撤销、历史和备份；所有 key
   经 **KeyVault** 接口访问，chain-sdk 不得复制 key 生命周期；
4. `AimailClientId` 保持现状 `did:key`，不拆成 ClientID + ClientDID；AIMail client 通用
   生命周期迁移到 did-sdk 是内部重构，wire/ID/协议行为不变；
5. 每个 ServiceID 有独立 **IssuerDID**，不以 ServiceDID 作为 anchor issuer；IssuerDID
   独立轮换并保留历史；
6. leader/issuer 实例持有 IssuerDID key，其他实例转发；多 active ServiceDID 与 HA 的
   数据结构和接口本次预留，不实现、不交付；
7. G8 attestation signer 与 chain-owner 的链上 IssuerDID 分离；**D6 已决：G8 signer
   使用独立 did:key**（独立 attestation identity，不复用 IssuerDID）；
8. chain-owner root/governance 作为委托根，允许分层委托 platform authority；委托签名
   沿用 SS58 chain-account 签名，不新增 root DID；
9. 为后续 Service DID 管理认证、API-key 退役和客户端/服务绑定迁移提供基础。

### 0.2 本次不做

- 不拆分 `AimailClientId` / 不引入 ClientDID 独立模型；
- 不实施人类管理员 Operator DID 项目（另立项，API-key 完全退役依赖它）；
- 不实施 API-key 管理鉴权的最终删除（本次只提供 Service Identity 基础）；
- 不实施跨 ServiceID 的业务数据/邮箱迁移工具；
- 不将 G8 与链上 IssuerDID 复用同一个 key；
- 不把 ServiceID/role/delegation/chain 语义塞进 did-sdk core；
- 不实现、不交付 HA 多 active ServiceDID 的实际运行能力；只保留数据结构、接口和测试占位；
- 不迁移旧的 AIMail did:web participant/issuer（D10：无旧实现，不考虑过渡，直接使用新模型）；
- 不新增独立契约文档；只升级现有 did-sdk、chain-sdk、chain-owner-sdk 契约。

### 0.3 契约升级方式（不新增契约文档；已冻结）

本实施方案不创建新的契约文件，而是对现有契约做**增量升级**：

| 现有契约 | 本次升级内容 |
|---|---|
| `did-sdk/docs/DidSdk-Interface-Contract.md` | 增加 SelfIdentityManager / SelfIdentity / SelfIdentityBindingProvider 扩展接口、ID=DID 生命周期、KeyVault 适配、错误码和版本说明 |
| `did-sdk/docs/KeyVaultCore-Interface-Contract.md` | 增加 ServiceDid/IssuerDid/Attestation 等 namespace（如决策通过）、KeyVault 使用约束 |
| `chain-sdk/docs/ChainSdk-Interface-Contract.md` | 增加 ServiceIdentityManager、ServiceID/ServiceDID/IssuerDID binding、extension provider、leader/issuer、authority verifier |
| `chain-owner/docs/ChainOwnerSdk-Interface-Contract.md` | 增加 service registry/authority、service participant did:key、delegation 验证/历史 |
| `chain-owner/docs/CentralizedChain-Service-Contract.md` | 增加服务注册/委托 API、AnchorRecord 的 ServiceID（若 D11 通过）、G8 metadata、权限和审计 |

上述增量已在阶段 0 冻结，详见 [阶段 0 冻结记录](aimail-self-identity-phase0-freeze.md)。

升级规则：

- 保留现有接口和语义，新增方法/类型/可选字段；不得用新模块替换旧功能；
- 新增/变更以版本号、错误码、向量和迁移说明记录在既有契约文件中；
- did-sdk 不因本计划引入 chain/service 依赖；chain-sdk 使用 did-sdk 生命周期；
- chain-owner-sdk 负责治理/参与者/服务注册，服务实现不自行定义另一套契约；
- AIMail/DidSdk 现有 client wire/identity 语义保持，仅内部生命周期实现升级；
- 旧 AIMail did:web service identity 不提供兼容路径（D10），但 chain-owner 的通用 did:web
  能力是否保留由非 AIMail 需求决定，不在本补充中扩展。

## 1. 已确定的约束

| 项 | 结论 |
|---|---|
| 委托根 | chain-owner root/governance；允许分层委托 platform authority |
| ServiceID | 沿用现有 `system_id`/`platform_id`，不引入统一新格式；Base 的 system/platform 重叠，Advanced 的 system_id 仅作资源 ID |
| ServiceDID | 每个实例/副本一个，可多个 active；管理/会话/服务认证身份 |
| IssuerDID | 每个 ServiceID 专属，用于 anchor issuer；独立轮换；保留历史；不由 ServiceDID 兼任 |
| Issuer 运行 | 一个 leader/issuer 实例持 IssuerDID key；其他实例转发锚签发请求 |
| G8 signer | 与链上 IssuerDID 分离；独立 did:key attestation identity；不复用 IssuerDID/Gateway/chain account |
| Client ID | `AimailClientId` 继续等于裸 did:key，不做 ClientID/ClientDID 拆分 |
| Client DID 生命周期 | 复用 did-sdk ID=DID 生命周期；协议/成员/selector 留在 aimail |
| Service 绑定 | 稳定 ID + DIDs 作为 chain-sdk 对 did-sdk 扩展接口的实现，复用 did-sdk key/DID 生命周期 |
| 代码依赖 | `chain-owner -> chain-sdk -> did-sdk -> keyvault-core`；不得反向 |
| KeyVault | 统一 keyvault-core/KeyVault 抽象；不同 namespace/purpose 隔离 |

## 2. 当前实现状态与改造对象

### 2.1 did-sdk

- 已有 did:key/did:peer、KeyVault 集成、client-did namespace、DID 生成/加载/签名等；
- 接口契约目前明确不承担 service participant/controller、did:web、chain access、anchors、
  participants、governance；
- 尚未有 `SelfIdentityManager` 形式的“当前进程自我身份生命周期”层；
- 需要预留稳定 ID 绑定的扩展接口，但不实现权威。

### 2.2 chain-sdk

- 已有 participant/service-side signing、chain account/operator、did:web、anchors、G8
  attestation 读取等；
- 尚未有完整的 `ServiceIdentityManager`、ServiceID↔ServiceDID/IssuerDID binding、
  authority/delegation 层；
- 需要复用 did-sdk 生命周期，不新增第二套 key 管理。

### 2.3 chain-owner

- 有 participant/root/governance、anchor registry、G8 attestation signer；
- participant `controller_did` 当前要求 did:web；
- 没有 ServiceID/ServiceDID/IssuerDID 的服务身份 registry；
- root 是 SS58 chain account，不是 DID；G8 signer 当前独立于 root/issuer。

### 2.4 aimail client

- `AimailClientId` 当前由 client key 推导的裸 did:key；
- 本地 `clients/<did>/did/keys`、selector/current、join/rebind/leave/client pull 已实现；
- 客户端 key 生命周期目前主要在 `aimail-store`/`aimail-client` 的 FileKeystore 路径，
  尚未统一使用 did-sdk 的 SelfIdentityManager；
- 已决定不拆 ClientID/ClientDID，不改变客户端 wire/identity 语义。

### 2.5 aimail-gateway / aimail-advanced

- `chain_anchor` 配置当前包含单一 `participant_id`/`controller_did`/operator key；
- 锚签发通过 `AnchorSource::participant_did()` 取得单一 issuer；
- Base 使用 `system.id`；Advanced 使用 `system.id` bootstrap、多个 system 资源，但当前无
  platform_id/ServiceID 服务身份上下文；
- 需改造为使用 IssuerDID 和 ServiceIdentity context。

## 3. 目标架构

```text
keyvault-core
  KeyVault trait / FileKeystore / key namespace / crypto / signing_input
        ▲
did-sdk
  SelfIdentityManager（ID=DID）
    - self identity lifecycle: create/load/rotate/revoke/history/backup
    - local SelfIdentity storage adapter
    - SelfIdentityBindingProvider 扩展接口（无默认权威实现）
        ▲
chain-sdk
  ServiceIdentityManager
    - 扩展 did-sdk：ServiceID + ServiceDID(s) + IssuerDID
    - authority/delegation、participant/controller、role、leader/issuer
    - chain account/operator、anchors、G8
        ▲
aimail（client/gateway/protocol）
  - AimailClientId = did 的 client 协议、selector、membership、join/rebind/pull
  - AIMail anchor preimages/business
  - Gateway/Advanced 的 ServiceIdentity 装配与业务
        ▲
chain-owner
  - root/governance；service registry；participant；anchor 权威；G8 signer
```

一个服务进程持有多个 self identity role 时，它们仍是 did-sdk 管理的本地 SelfIdentity，
由 chain-sdk 按 ServiceID 和角色组合，不在应用层自行管理 key。

## 4. did-sdk 的 SelfIdentityManager

### 4.1 职责

- 管理当前进程的本地 `SelfIdentity`；
- 模式：`ID = DID`（核心唯一可执行模式）；
- 生命周期：生成、加载、激活、当前 active、轮换、撤销、历史、备份/恢复；
- 只做本地身份生命周期，不做 ServiceID/authority/delegation/chain；
- 提供扩展接口供 chain-sdk 解析/验证稳定 ID binding。

### 4.2 API（已按契约冻结）

```text
SelfIdentity
  self_id            -- ID=DID 模式下等于 active_did
  active_did
  key_id
  label
  state              -- Active/Revoked
  created_at / updated_at

SelfIdentityManager
  new(vault, namespace, provider?)
  generate(label)
  list()
  load(self_id)
  active_did(self_id)
  rotate(self_id)
  activate(self_id, did)
  revoke(self_id, did)
  history(self_id)
  backup() / restore()

SelfIdentityBindingProvider   -- 预留扩展
  bindings(self_id)
  verify_binding(self_id, did, credential)
```

**实现原则**

- key 生成/签名由 keyvault-core 提供，did-sdk 不暴露 seed；
- `SelfIdentityManager` 只通过 KeyVault 使用 key；本地生命周期记录可复用 did-sdk 的
  local DID index，不得另建 seed store；
- provider 为可选的读取/验证扩展；无 provider 时 ID=DID 生命周期仍可用，稳定绑定不可用；
- provider 的实现（chain-sdk）必须调用 did-sdk 的 DID lifecycle 生成/轮换/撤销；
- provider 只接收 chain-sdk 的统一 credential（opaque bytes），不在 did-sdk 定义第二套
  签名格式；
- 不把 ServiceID/role/scope/issuer/G8 放进 SelfIdentityManager。

### 4.3 KeyVault 存储（D2 已决）

D2 已修正为：**所有 key 的生成、加载、签名和备份必须经过 KeyVault 接口**，不再由
SelfIdentityManager 维护独立的明文/自定义密钥生命周期。

- `SelfIdentityManager` 只依赖 `KeyVault`/keyvault-core；内部不直接读写 seed；
- KeyVault backend 可以是 keyvault-core 的 FileKeystore，也可以是场景适配器；
- **D2-path 已决：由 KeyVault backend 保持现有 `clients/<did>/did/keys` 路径，不做路径
  迁移**；不能在 did-sdk 外再形成第二套 FileKeystore 生命周期；
- client/service/issuer/attestation 使用不同 namespace/purpose；
- 备份/恢复由 SelfIdentityManager + KeyVault 统一提供，保存 key 元数据/历史；任何 key
  恢复必须校验对应身份/绑定状态；
- D9 要求本次把 `SelfIdentityManager` 迁移到 did-sdk 并完成 client 生命周期收敛，因此
  client 的通用 key 生命周期不能继续在 aimail-store 独立演进。

## 5. chain-sdk 的 ServiceIdentityManager

### 5.1 模型

```text
ServiceID（稳定）
  ├── ServiceDID（实例/副本；管理、会话、服务认证）
  ├── IssuerDID（ServiceID 专属；anchor issuer；leader 持有）
  └── role/scope/delegation（authority 签发的绑定）
```

- ServiceID 沿用 `system_id`/`platform_id`；
- ServiceDID 可多个 active（HA）；每个实例通过 did-sdk 生成/轮换；
- IssuerDID 每个 ServiceID 一个，独立轮换；其 private key 只由 leader/issuer 使用；
- `issuer_did` 来自 IssuerDID，不是 ServiceDID；
- chain-sdk `ServiceIdentityManager` 是 did-sdk `SelfIdentityBindingProvider` 的服务侧
  扩展，负责运行时读取/验证 authority/delegation 与 ServiceID 映射；
- chain-owner-sdk 的 `ServiceRegistryAdmin` 负责治理写入；chain-sdk 不直接写权威 registry；
- 管理接口需要明确区分 ServiceDID 与 IssuerDID 的角色，不能混用 key。

### 5.2 API（已按契约冻结）

chain-sdk 运行时接口：

```text
ServiceIdentityManager
  service_identity(service_id)
  active_service_dids(service_id)
  issuer_did(service_id)
  verify_service_binding(service_id, did, credential)
  generate_local_service_did(label)
  generate_local_issuer_did(label)
```

chain-owner-sdk 治理接口（权威 registry）：

```text
ServiceRegistryAdmin
  approve_platform_authority(operator, service_kind, scope_id, signature)
  register_service(service_id, service_kind)
  register_service_did(service_id, did, role, credential)
  revoke_service_did(service_id, did)
  revoke_service(service_id)
  service_identity(service_id)
```

`ServiceIdentityManager` 只能通过注册表读取/验证，并调用 did-sdk 生成本地 DID；不能直接
写权威 registry。注册/撤销/审批是 chain-owner-sdk 治理操作。具体签名见
`chain-sdk` §15 和 `chain-owner-sdk` §11。

### 5.3 leader/issuer

- 服务层/集群负责 leader 选举、fencing、forwarding；
- 只有 leader 实例持有/使用 IssuerDID private key；其他实例通过受认证的 issuer signing
  service 请求签发；
- chain-sdk 可暴露 issuer role 接口/forwarding client，但 leader election 属于 Gateway/
  集群调度层；
- IssuerDID 轮换/new leader 需要 chain-owner authority 更新；不能让多实例无约束地换 key；
- 角色/leader 变更需要审计、epoch 和重放保护。

## 6. chain-owner 的权威与 registry

### 6.1 authority

```text
chain-owner root / governance
   └── platform authority（Advanced 可选）
         └── ServiceID/ServiceDID/IssuerDID delegation
```

- **D3 已决：delegation 继续由 SS58 chain account 签名，不新增 root/authority DID**；
- platform authority 的注册、scope、撤销由 root/governance 控制；其签名/认证沿用现有
  chain-owner chain-account 机制；
- 客户端/SDK 通过 chain-sdk/chain-owner registry 验证 chain-account 授权，不新增 did:web
  或 root DID 信任根；
- ServiceIdentityBindingProvider 在 chain-sdk 中读取/验证 authority credential；
- 建议 root/platform 的 delegation 记录保存历史（旧 IssuerDID 仍可解释旧锚）；
- **D7 已决：chain-owner 是 service registry 权威**；应用只能经 chain-sdk/chain-owner-sdk
  访问，不在 Gateway/客户端另建权威 registry；
- ServiceID 的 role/scope 与 ServiceDID/IssuerDID 分开，不要只用 DID 当 owner。

### 6.2 registry

冻结的 registry 记录见 `chain-sdk` §15.2/§15.3 和 `chain-owner-sdk` §11.2；逻辑对象为：

```text
service_identities / service_bindings
  service_id
  service_kind / scope (base/advanced/chain-owner)
  service_did
  issuer_did
  role
  state
  valid_from / valid_until / epoch
  authority / proof reference
  created_at
```

关系约束：

- 一个 ServiceID 只有一个当前 IssuerDID 角色（可以有历史/轮换记录）；
- 一个 ServiceID 可有多条 active ServiceDID 记录；
- ServiceDID 与 IssuerDID 不得复用同一 key；
- ServiceID 的 `platform_id`/`system_id` 语义：
  - Base：system_id = platform_id = ServiceID；
  - Advanced：platform_id = ServiceID；system_id 是资源；
  - chain-owner：service_id 是 ServiceID；
- AIMail 服务身份不保留旧 did:web issuer/participant 兼容路径（D10）；直接使用 new
  ServiceDID/IssuerDID/did:key 模型；chain-owner 通用 did:web 能力只作为非 AIMail 的
  独立能力保留，不在本计划的服务身份路径中使用。

### 6.3 participant / controller

- **D5 已决：允许 AIMail service participant 使用 did:key/IssuerDID**；chain-owner
  participant 不再要求 AIMail 服务侧 did:web；
- chain account/operator 认证与 ServiceDID/IssuerDID 绑定相互独立；
- G8 signer 是 chain-owner 自己的 attestation identity，不是 Gateway 的 issuer DID；
- **D6 已决：G8 signer 使用独立 did:key attestation identity**，与链上 IssuerDID/Gateway
  IssuerDID/chain account 分离；非 DID 方案不采用。

## 7. AIMail client

- 决定**不拆分** ClientID/ClientDID；
- `AimailClientId = bare did:key`，现有 wire/headers/proofs/membership 保持；
- 复用 did-sdk SelfIdentityManager 的 ID=DID 生命周期时，必须通过 adapter 保持当前
  `clients/<did>/did/keys`、selector/current 和备份语义；
- client join/rebind/leave、membership hash、client pull 签名、client selector 留在 aimail；
- **D9：client 生命周期迁移到 did-sdk SelfIdentityManager 是本次交付物**，不能只留 adapter
  占位；必须保持 `AimailClientId = did`、join/rebind/client pull wire/headers/proofs 和
  Host API 语义不变；
- 未来若发生 Client stable ID 需求，再另立项，不在本计划中。

## 8. Gateway / Advanced 集成

### 8.1 Base

- ServiceID = `system.id` = `platform_id`（隐式单平台）；
- 进程使用 ServiceDID（实例身份）和 IssuerDID（锚签发）；
- `chain_anchor`/anchor source 的 issuer 改为 IssuerDID；
- `[chain_anchor]` 单一 controller DID 配置需要迁移为 ServiceIdentity context；
- 不改变客户端身份/地址或邮箱业务。

### 8.2 Advanced

- ServiceID = `platform_id`；Advanced 配置通过共享 `[chain_anchor].service_id` 提供该 platform_id，`system_id` 仍是资源 ID，不额外生成统一格式的新 ID；
- 多个 system_id 是资源，不是 Service 身份；
- base 内嵌代码必须注入 `ServiceContext`：ServiceID、ServiceDID、IssuerDID、目标 system；
- 平台下多系统共享 ServiceID 和 IssuerDID；
- 多个实例有多个 ServiceDID；IssuerDID 由 leader 持有；
- base 代码不能自己由 system_id 推导进程身份。

### 8.3 Anchor 与 DomainControl

- EmailBinding/KeyEncryption/DomainControl 的 issuer 使用 IssuerDID；
- DomainControl 校验必须接受当前 ServiceID 的 active/valid IssuerDID（含历史/轮换策略），
  不能只比较当前实例 ServiceDID；
- 旧 did:web issuer 无 AIMail 兼容路径（D10）；直接使用 IssuerDID；
- **D11 待决定**：是否给 AnchorRecord 增加 ServiceID 字段；建议加（详见第 11 节），
  至少作为元数据由 chain-owner 校验并进入 G8 JSON，避免后续再次改锚 schema；是否纳入
  锚 payload preimage 另行评估。

## 9. G8 attestation

- **D6 已决：G8 signer 使用独立 did:key attestation identity**；
- 该 did:key 与 chain-owner 链上 IssuerDID、Gateway 的 ServiceDID/IssuerDID、chain account
  分开；不使用非 DID attestation key；
- 当前 `verify_attested_anchor` 的 did:key 路径继续使用，不引入新的 proof signer 语义；
- G8 signer key 生命周期可使用 KeyVault/did-sdk 基础能力；使用独立 `Attestation` namespace；
  attestation proof/trust policy 在 chain-owner/chain-sdk；
- HA 下 G8 signer 的轮换/trust root 集合及多实例需要后续统一，但不与 Gateway IssuerDID
  混用。

## 10. HA 与客户端绑定（范围/依赖）

- 同一 ServiceID 允许多个 active ServiceDID；
- IssuerDID 由 leader 持有/转发，其他实例不直接签锚；
- 数据面边界：
  - 共享 DB/对象存储：实例切换主要是 session/binding；同 ServiceID 不迁移资源；
  - 独立数据面：需复制/迁移或保持 session stick，不能透明 failover；
- `AimailClientId` ↔ ServiceID/实例 ServiceDID 的绑定是后续独立开关/接口；
  - 同 ServiceID 换实例 DID：只更新 session/binding/epoch；
  - 跨 ServiceID：业务迁移，不由 Service Identity 层自动执行；
- **D8/D16 已决：本次冻结 HA 多 active ServiceDID、leader/issuer、客户端绑定的数据结构与
  接口，但不实现、不交付**；本次交付不包含 HA 运行、客户端 ServiceBinding 迁移或数据面迁移。

## 11. 决策登记与剩余未决项

### 11.1 已决（D1–D16 除实现冻结细节外已关闭）

| # | 决策 | 结论 |
|---|---|---|
| D1 | SelfIdentityManager 范围 | **B+**：did-sdk core 只做 ID=DID + 预留 binding provider 扩展；chain-sdk 扩展稳定 ID + DIDs |
| D2 | 密钥存储 | **KeyVault**：SelfIdentityManager 只通过 KeyVault/keyvault-core 管理 key，不另起 FileKeystore 生命周期 |
| D2-path | client 密钥路径 | **用 KeyVault backend 保持现有 `clients/<did>/did/keys` 路径**，不做路径迁移 |
| D3 | 委托签名 | **SS58 chain-account** 签名，沿用当前 chain-owner 认证，不新增 root/authority DID |
| D4 | IssuerDID 私钥 | **leader/issuer 实例持有**；其他实例转发；不得复制 seed |
| D5 | chain-owner participant | **允许 did:key/IssuerDID**；AIMail 服务路径直接使用新模型 |
| D6 | G8 signer | **独立 did:key**（独立 attestation identity，不与链上 IssuerDID、Gateway IssuerDID、chain account 共用） |
| D7 | 服务身份 registry | **chain-owner 是权威 registry**；root/governance 授权 platform authority；应用只能经 chain-sdk/chain-owner-sdk 访问 |
| D8 | HA 多 active ServiceDID | **只冻结数据结构/接口，本次不实现、不交付** |
| D9 | client SelfIdentityManager 迁移 | **本次交付物**：client 通用 key/DID 生命周期迁移到 did-sdk；wire/ClientID 不变 |
| D10 | 旧 did:web 过渡 | **无旧 AIMail 实现、不考虑过渡，直接换新模型** |
| D11 | Anchor ServiceID | **AnchorRecord 现在就加 `service_id`**（元数据；不改 payload preimage，chain-owner 校验并进入 G8 JSON） |
| D12 | KeyVault namespace | **新增独立 namespace**：建议 `ServiceDid`、`IssuerDid`、`Attestation`；与 ClientDid/ParticipantDid/ChainAccount 隔离，不复用 key |
| D13 | ServiceID 映射 | 沿用现有 system_id/platform_id；Base/Advanced/chain-owner 按既有场景 |
| D14 | Operator DID / API-key 退役 | **单独立项，不是本次交付物** |
| D15 | 统一 credential | **只保留一份统一签名格式**（建议 `SelfIdentityBinding-v1`，ServiceDelegation 为其 service 语义）；不再有两套凭证 |
| D16 | HA/客户端绑定接口 | **本次冻结类型/接口，但不实现**；不得宣称 HA 已交付 |

### 11.2 阶段 0 已冻结的字段/命名细节

这些已不是方向性决策，也已写入现有契约：

- `ServiceDid`/`IssuerDid`/`Attestation` namespace：`service-did/`、`issuer-did/`、
  `attestation/`，均只允许 Ed25519；ClientDid/ParticipantDid/ChainAccount 不共用 key；
- 统一 credential：`SelfIdentityBinding-v1`，line preimage，SS58 `Sr25519` signature；
- service registry 字段/权限：见 `chain-owner-sdk` §11 的 `ServiceRegistryAdmin` 与
  `ServiceAuthorityRecord`/`ServiceRegistryRecord`；
- `AnchorRecord.service_id: Option<String>`，AIMail M3 三类锚必填，不改 payload preimage；
- D2-path：KeyVault backend 保持现有 `clients/<did>/did/keys` 路径；
- D8/D16：`ServiceInstanceBinding`、`ClientServiceBinding`、`ServiceBindingState` 已冻结，
  仅类型/接口，不实现。

#### 11.3 D6：G8 使用 DID attestation key 的优势/代价

DID attestation key（独立 did:key）的优势：

- 与当前 G8 `signer`/Ed25519 验证路径一致，可能不需要新 proof 版本；
- 可直接复用 did-sdk/KeyVault 的 key/DID 生命周期和 did:key 解析；
- 自证公钥，客户端可离线解析/验证，易于审计；
- 它可以是独立于 chain-owner IssuerDID 的另一个身份，避免角色合并。

非 DID attestation key 的优势：

- 不强行把单纯读取证明包装成 DID；
- 可以使用一个专用的 key id/公钥 pin，避免和任何 DID 身份/服务身份混淆；
- 如果未来需要 HSM/密钥集/多实例 signer，key-id/trust-root 模型可能更灵活。

代价/风险：

- did:key 不可原地轮换；attestation key 更换会导致 trust root/pin 变化；
- 当前 `verify_attested_anchor` 解析 did:key；非 DID 需要新增 proof version、signer/key-id
  字段和 trust-root 格式；
- 无论 DID 还是非 DID，G8 signer 都不得与链上 IssuerDID、Gateway IssuerDID 或
  chain-account 共用 key；
- 多实例/HA 的 G8 trust root 更新需要统一。

**D6 决策**：采用独立 did:key 作为 G8 attestation signer。它与现有 proof/KeyVault/did:key
路径兼容、改动低，同时与链上 IssuerDID 分离。非 DID attestation key 的方案不采用；未来若
需要 key-id/HSM 多租户 trust-root 模型再单独立项。

#### 11.4 D15：统一凭证格式（已冻结）

D15 已明确只保留**一份统一凭证**，不再分别定义 did-sdk 和 chain-sdk 的两套签名格式。
冻结后的名称/格式如下（定义见 chain-sdk §15.4）：

```text
SelfIdentityBinding-v1  （可同时以 ServiceDelegation 语义使用）
  version
  binding_id / 可选 nonce
  self_id                -- 稳定 ID；Service 场景为 ServiceID
  subject_did            -- ServiceDID 或 IssuerDID
  subject_kind           -- service / issuer（由 chain-sdk 解释）
  roles / scope          -- 由 chain-sdk 解释，did-sdk 只透明携带
  authority_kind         -- chain_account（当前 D3）
  authority               -- chain-owner root/platform authority 标识
  issued_at / valid_from / valid_until
  epoch
  signature              -- SS58 chain-account 签名（D3）
```

- 不再同时定义 did-sdk 的 `SelfIdentityBinding` 签名格式和 chain-sdk 的
  `ServiceDelegation` 签名格式；
- did-sdk 的 `SelfIdentityBindingProvider` 接收/返回 binding view/verification result，
  不自己签发该凭证；
- chain-sdk/chain-owner-sdk 负责 authority 签名验证、scope/role、历史/撤销；
- G8 attestation 凭证与本 binding 凭证分离，不混用；
- trust root 使用 chain-owner root/platform authority 的 chain account；D3 不新增 root DID。

#### 11.5 D11：AnchorRecord 增加 ServiceID（已决）

在本次没有旧 AIMail 实现（D10）且仍在 M3 内时，给 anchor schema 增加 `service_id` 的优势：

- **自描述归属**：anchor 直接记录 ServiceID，不必每次通过 issuer DID 再查 registry；
- **避免第二次 schema 改动**：以后做 HA、ServiceID 迁移、审计、按服务查询时不需要再改
  AnchorRecord/chain-sdk/chain-owner 契约；
- **保留 issuer 轮换历史**：issuer DID 可以轮换，ServiceID 保持稳定，历史锚仍能归属；
- **G8 自动覆盖**：service_id 进入 anchor JSON，G8 attestation 自然保护该元数据；
- **链上/链下审计分离**：issuer DID 证明签名者，service_id 证明稳定归属/授权范围。

需要权衡：

- 会改动 chain-sdk 的 AnchorRecord、chain-owner 的 create/anchor JSON、公共读/G8、
  chain-sdk/chain-owner-sdk 现有契约和测试；不能用新契约文档绕开，只能升级现有契约；
- 若 service_id 只在 AnchorRecord（不进 preimage），它不改变 payload_hash；但必须由
  chain-owner 校验 issuer→ServiceID 授权并进入 G8 JSON，否则只是声称；
- 若要求 service_id 被密码学绑定在锚 preimage 中，会改变所有锚 preimage/hash/向量，
  影响更大；建议先作为已授权、G8 保护的记录元数据，preimage 变更另行评估；
- 是否向后兼容 generic chain-owner 的非 AIMail 锚：可将字段设计为可选；AIMail M3 要求填写。

**D11 决策**：**现在就加入 `service_id`**。首期作为 AnchorRecord/创建/读取/G8 的已授权
元数据，由 chain-owner 校验 issuer→ServiceID 归属；不改变现有 anchor payload preimage 和
payload_hash。若以后要求 ServiceID 进入密码学 preimage，再按协议版本单独变更，不在本次
默认改 hash 语义。

#### 11.6 D7/D12 已冻结的实现内容

D7 已决并写入契约：chain-owner 是权威 registry；root/governance 授权 platform authority；
应用只能经 chain-sdk/chain-owner-sdk 访问。冻结后的实现为：

1. **service registry 的权威位置**：chain-owner 是 ServiceID↔ServiceDID/IssuerDID 的唯一
   权威（建议），还是由 Gateway/平台本地 registry 持有；
2. **谁可以写**：root/governance、platform authority、ServiceDID 自身在 registry 中的
   权限边界；
3. **一个 ServiceID 下的记录形式**：ServiceID、ServiceDID(s)、IssuerDID、roles、scope、
   authority、epoch/validity 是否在同一条/分表记录；
4. **撤销/历史/审批**：root 是否能 override；platform authority 是否可撤销本平台；历史
   issuer 如何保留；
5. **chain-sdk 与 chain-owner 的接口**：chain-sdk 是读写 facade，应用不能绕过；本地缓存
   失效/回退策略。

D12 已决并写入契约：新增独立 namespace，不复用 ClientDid/ParticipantDid/ChainAccount
的 key。冻结内容为：

1. `keyvault-core` 新增 `ServiceDid`（`service-did/`）、`IssuerDid`（`issuer-did/`）、
   `Attestation`（`attestation/`）三个 namespace；
2. 各 namespace 只允许 Ed25519；`ChainAccount` 继续 Sr25519；
3. key id 前缀、key purpose 与 `SelfIdentityManager` 的绑定已写入 KeyVaultCore §13；
4. 保留旧 `ParticipantDid` 给通用 chain participant；AIMail 服务身份使用新 namespace，
   不复用旧 key/seed；
5. KeyVault backend 保持现有 client 路径；不迁移、不复用 key（D2-path）。

### 11.7 阶段 0 冻结记录

1. D1–D16 及 D2-path 的方向和字段已冻结，并已写入现有契约；
2. did-sdk/KeyVault/chain-sdk/chain-owner-sdk/centralized service 契约均已增量升级；
3. D6 采用独立 did:key；G8 trust root 规则已写入契约；
4. D11 的 `service_id` 与 D15 的统一 credential 已写入 chain-sdk/chain-owner-sdk 契约；
5. D8/D16 只冻结类型/接口，不实现、不宣称 HA 已交付。

## 12. 实施阶段与任务

### 阶段 0：契约与决策冻结（已完成，冻结基线）

- 冻结清单/结果见 [阶段 0 冻结记录](aimail-self-identity-phase0-freeze.md)；
- 关闭第 11 节 D1–D16 中阻塞项；
- 冻结 `SelfIdentityManager`、`SelfIdentityBindingProvider`、`ServiceIdentityManager` API；
- 冻结 KeyVault namespace、credential/proof 格式和错误码；
- 冻结 D1–D16 及 D2-path 的实现口径；D6 采用独立 did:key，G8 trust root 文档同步升级。

**退出条件**：评审通过的 API/契约文档和 selected decisions。

### 阶段 1：did-sdk SelfIdentityManager（ID=DID）

- 实现 `SelfIdentity`/`SelfIdentityManager`：生成/加载/轮换/撤销/历史/备份；
- KeyVault/keyvault-core namespace 与 lifecycle；
- 预留 binding provider 扩展接口；
- 保持 did-sdk 不依赖 chain/aimail；
- 按 D2/D2-path 实现 KeyVault backend 并保持现有 client 路径；
- 单元测试、生命周期/备份/权限测试。

**退出条件**：did-sdk 测试通过；无 chain-sdk/aimail 依赖；客户端 wire 不变验证。

### 阶段 2：chain-sdk ServiceIdentityManager

- 实现 ServiceID→ServiceDID/IssuerDID 绑定管理；
- 实现 `SelfIdentityBindingProvider` 扩展；
- authority/delegation 接口（root/platform）；
- 角色、scope、leader/issuer 和 forwarding 接口；
- 复用 did-sdk key/DID 生命周期，不重写 key 管理；
- 单元/集成测试，失败/撤销/轮换测试。

**退出条件**：ServiceDID/IssuerDID/委托/leader 测试；无重复 key 生命周期。

### 阶段 3：chain-owner registry/authority

- ServiceID/ServiceDID/IssuerDID registry、authority 记录、历史/撤销；
- root/platform authority 的注册/审批/验证；
- participant 支持 did:key/IssuerDID；service registry/participant 关系；
- 直接按 D10 使用新模型，不实现 AIMail 旧 did:web 过渡；
- G8 独立 attestation identity 的配置/验证（按 D6 决定）。

**退出条件**：registry/authority/权限/撤销测试；D10 新模型测试；审计记录。

### 阶段 4：Gateway/Advanced 集成

- Base：ServiceID/ServiceDID/IssuerDID 注入；anchor source issuer=IssuerDID；
- Advanced：platform_id/ServiceContext；base 不再由 system_id 推导进程身份；
- 多 ServiceDID/leader 转发；DomainControl/issuer 校验；
- 功能开关/回退配置（不提供旧 AIMail did:web 兼容）；
- Gateway/v4/activation/bindings 测试。

**退出条件**：Base/Advanced 服务身份与锚签发测试；D10 新模型；HA 结构与接口占位测试。

### 阶段 5：AIMail client 生命周期收敛（D9 交付物）

- 本次必须把通用 client key/DID 生命周期接入 did-sdk SelfIdentityManager，不只是 adapter
  预留；
- 使用 KeyVault 接口（D2）；client 路径由 KeyVault backend 保持，不做路径迁移；
- 保持 `AimailClientId = did`、current/selector、join/rebind/client pull wire/headers/
  proofs、Host API 不变；
- Aimail 协议/成员逻辑不下移；
- 全量 L0/TS/Gateway client 回归。

**退出条件**：client identity/测试向量不变；生命周期只有整套 did-sdk 实现，aimail 不再
维护第二套 client key 生命周期。

### 阶段 6：HA 与客户端绑定（仅数据结构/接口预留，本次不交付）

- 设计/冻结多 active ServiceDID、leader/issuer、客户端 ServiceBinding 的数据结构和接口；
- 不在本次实现 HA 运行、leader 选举、客户端绑定迁移或数据面迁移；
- 验收只检查接口/类型/文档可编译、无实现冒名；不得把“预留”当作 HA 已交付。

### 阶段 7：收尾

- D10：无 AIMail 旧 did:web 过渡，直接新模型；chain-owner 通用非 AIMail did:web 支持单独
  保留，不作为兼容层；
- API-key/Operator DID 另行排期；
- 文档、测试、运维/恢复手册、回滚方案。

## 13. 测试与验收

### 13.1 did-sdk

- ID=DID 生成/加载/签名/轮换/撤销/历史/备份恢复；
- namespace/权限/seed 不暴露；
- no chain/aimail 依赖测试；
- binding provider 扩展接口契约测试；
- KeyVault backend 保持现有 client 路径的测试（D2-path）。

### 13.2 chain-sdk

- ServiceID 绑定 ServiceDID/IssuerDID/角色；
- 多 active ServiceDID；IssuerDID 单例/leader；
- authority 委托、撤销、过期、epoch；
- 不重复 key 生命周期（只调用 did-sdk）；
- chain-account/operator 与 service identity 分离；
- G8 signer 独立 did:key/trust root。

### 13.3 chain-owner

- service registry/authority 注册、审批、撤销、历史；
- participant did:key/IssuerDID；D10 新模型（无 AIMail 旧 did:web 路径）；
- 锚 issuer 为 IssuerDID；历史/轮换 issuer 记录验证；
- 权限/域/角色/审计；
- G8 attestation 证明/验证。

### 13.4 Gateway/Advanced

- Base/Advanced ServiceID 映射；
- 锚 issuer=IssuerDID；DomainControl/EmailBinding/KeyEncryption 校验；
- HA 多 ServiceDID/leader 的接口/类型占位（仅预留，不交付）；
- D10 新 issuer 路径，不做 AIMail 旧 did:web 兼容；
- 客户端 wire/关键行为不因重构变化。

### 13.5 负向测试

- 自签绑定被当作权威接受；
- 无 provider/无 trust root 时 stable ID 被当作已验证；
- 委托签名/非授权 authority/scope 越权；
- revoked/expired/epoch mismatch；
- issuer DID 与 ServiceDID 混用；
- 非 leader 使用 IssuerDID；
- G8 signer/issuer 混用或 forged proof；
- 跨 ServiceID 资源访问；
- 旧 client ID/wire 回归；
- KeyVault namespace 越权。

## 14. 发布、兼容与回滚

- D10：AIMail 服务身份直接采用新 did:key/ServiceDID/IssuerDID 模型，不实现旧 did:web
  issuer/participant 过渡；无旧数据兼容路径。
- 客户端身份不迁移；client wire/headers/proofs 不变；D9 内部生命周期迁移不改变协议。
- ServiceID 沿用现有 IDs，不做批量重命名。
- ServiceDID/IssuerDID 由新 registry/authority 管理；不在 AIMail 服务路径保留旧 did:web
  记录。
- G8 signer 使用独立 did:key；trust root/pin 变更需要显式配置；不得与 IssuerDID 合并。
- 每阶段可回退到旧实现（功能 flag），但历史 issuer/锚不回写；生产锚的操作需审计。
- 发布前完成备份/恢复和服务身份恢复演练；HA 功能不在本次交付。

## 15. 风险清单

| 风险 | 影响 | 缓解 |
|---|---|---|
| did-sdk/chain-sdk 边界漂移 | 两套 key 生命周期/行为不一致 | B+ 约束、依赖测试、代码评审 |
| chain-sdk 复制 key 管理 | 轮换/备份/恢复不一致 | 强制调用 did-sdk；禁止直接 seed/存储实现 |
| D3/D15 已冻结 SS58 delegation/credential 契约，但实现向量尚未执行 | 客户端/SDK 验证不一致 | Phase 1 执行 SS58 验证/负向向量 |
| IssuerDID key 共享/leader 故障 | 多实例不能签/重复签 | issuer service/HSM、leader fencing、epoch |
| chain-owner participant 迁移 | D10 直接新模型，过渡遗漏/配置不一致 | 直接切换验证、配置自检、明确不承诺 did:web 兼容 |
| G8 signer 轮换/trust root 未更新 | 客户端/网关验证失败 | 独立 did:key、trust root 配置/发布流程、pin 更新测试 |
| HA 数据面不一致 | 透明 failover 丢数据 | 限定同数据面/明确 session stick/业务迁移 |
| Client 生命周期重构 | wire/ID/测试回归 | adapter、wire 不变、全量回归 |
| API-key 目标被误解为本次完成 | 范围膨胀 | Operator DID/API-key 退役独立项目 |
| authority/registry 中心化 | root/平台 authority 泄漏 | HSM/分权/审计/撤销、最小权限 |

## 16. 交付物

- did-sdk：`SelfIdentityManager`、KeyVault-backed 生命周期、扩展接口、测试；
- chain-sdk：`ServiceIdentityManager`、authority/delegation、leader/issuer、测试；
- chain-owner：service registry/authority、participant did:key、G8 独立 did:key signer；
- aimail：client 生命周期迁移到 did-sdk、Gateway/Advanced ServiceContext、D10 新模型测试；
- 文档：本实施方案、现有 did-sdk/chain-sdk/chain-owner-sdk 契约的增量升级、决策记录、
  迁移/回滚/运维手册；不新增独立契约文档；
- 证据：单元/集成/负向/兼容/恢复演练报告。

## 17. 结论

方案 B+ 的核心是“**一个 did-sdk key/DID 生命周期，多个 layer 通过扩展复用**”：

```text
did-sdk SelfIdentityManager（ID=DID）
   ↑ 复用
chain-sdk ServiceIdentityManager（稳定 ID + DIDs + authority/delegation）
   ↑ 复用
chain-owner / Gateway / Advanced / AIMail
```

- did-sdk 不实现 ServiceID/authority/chain；
- chain-sdk 不复制 key 生命周期；
- client 不拆分；
- IssuerDID/G8/leader 各自按角色分离；HA 接口冻结但不交付；
- D1–D16 及字段/命名/接口签名细节已在阶段 0 冻结，可以进入实现。
