# Client DID / Service DID 代码边界与第五轮决策

日期：2026-12-17  
状态：讨论/边界建议稿，未实施。  
关联：

- [Service DID 第四轮讨论记录](aimail-service-did-discussion-round4.md)
- [Service Identity v0.2](aimail-service-identity-v0.2.md)
- [SelfIdentityManager 设计](aimail-self-identity-manager.md)
- [Service Identity 实施方案（B+）](aimail-self-identity-implementation-plan.md)

> 关于 SelfIdentityManager 只做 ID=DID（方案 B）与同时支持稳定 ID + DIDs（方案 A）的
> 评估，见 SelfIdentityManager 文档第 7 节。当前评估倾向方案 B。
- [Client DID 变更场景评估](aimail-client-did-change-scenarios.md)

## 0. 第五轮确认

1. **HA 的 IssuerDID**：同一 ServiceID 只由 leader/issuer 实例持有 IssuerDID 私钥，其他实例
   转发锚签发请求；不再讨论多个实例各自持有同一把 IssuerDID 的默认方案。
2. **G8 signer**：G8 signer 是 chain-owner 的独立 attestation identity，不与 chain-owner
   的链上 IssuerDID 共用 key。它可以是一个独立的 did:key，也可以是非 DID 的专用公钥；
   后者需要新的 proof/trust-root 格式。核心是**角色和 key 分离**，避免 G8 与链上 issuer
   耦合。
3. **Client ID**：决定**不拆分** `AimailClientId` 和 `AimailClientDID`，保持当前
   `AimailClientId = 裸 did:key`；Client Rebind、backup/restore、selector 机制保留。
4. **代码边界**：采用“钥匙原语 / 进程身份生命周期 / 服务端身份与链绑定 / AIMail 业务”
   分层，不把 Client DID 和 ServiceDID 的实现全塞进同一个 crate。当前建议方案 B+：
   - did-sdk 的 `SelfIdentityManager` core 负责 **ID=DID** 生命周期（生成、加载、轮换、
     撤销、历史、备份），并预留 binding/provider 扩展接口；
   - chain-sdk 的 `ServiceIdentityManager` 作为扩展，复用 did-sdk 同一套 key/DID 生命周期，
     实现 **稳定 ID + DIDs**、ServiceID/IssuerDID、authority/delegation、participant/issuer、
     leader/forwarding；
   - AIMail 协议和客户端成员逻辑留在 aimail；
   - 应用层只调用这些 SDK 能力，不复制生命周期/绑定状态机。
   扩展点设计及 A/B+ 对比见 [SelfIdentityManager 设计](aimail-self-identity-manager.md)。

## 1. 当前 SDK 契约事实

did-sdk 现有接口契约明确：

- did-sdk 是 client/user 侧基础：DID methods（did:key/did:peer）、VC/SD、KeyVault 集成；
- did-sdk **不负责** service participant DIDs、service-side signing、did:web、chain access、
  anchor records、participants、governance；
- chain-sdk 是 service-side SDK，包含 did:web、participant/service signing、service VC
  assembly、chain access、anchors；
- keyvault-core 是两者共享的私有密钥存储/签名接口和 namespace/crypto 原语；
- 现有 `keyvault-core` namespace 已有 `ChainAccount`、`ParticipantDid`、`ClientDid`。

本建议沿用这个方向，不把 chain-owner/服务注册逻辑塞进 did-sdk。

## 2. 分层边界

### 2.1 keyvault-core（did-sdk 仓内）

负责：

- `KeyVault` trait、`FileKeystore`/`MemoryKeystore` 等存储适配；
- namespace/algorithm 隔离（client-did、participant-did、chain-account、service/issuer/
  attestation 等未来 namespace）；
- 签名、公钥、密钥生成/加载/删除；
- Ed25519/sr25519/SS58/multibase/BLAKE2 等基础原语；
- 统一签名输入接口。

**不负责**：ServiceID、平台/系统归属、委托业务、client membership、anchor/chain 语义。

### 2.2 did-sdk

负责：

- did:key / did:peer 的 DID 生成、解析、文档/公钥处理；
- 客户端/用户侧的 DID、VC、选择性披露；
- 通用、无链语义的 **ID=DID** 自我身份生命周期（`SelfIdentityManager` / `SelfIdentity`）：
  - key/DID 的生成、加载、激活、轮换、撤销、历史；
  - 本地 active/history 状态机、备份/恢复接口；
  - 预留 `SelfIdentityBindingProvider`/类似 DID resolver 的扩展点，供上层注入稳定 ID +
    DIDs 的解析/验证实现；core 自身不实现权威绑定；
  - 这些只处理本地身份，不包含 ServiceID/role/delegation/chain 语义；
- KeyVault 集成（底层 key 生成/签名由 keyvault-core 提供）；
- 客户端/用户侧 SDK API 和绑定。

**不负责**：

- Service participant/controller、ServiceDID/IssuerDID 注册；
- 服务身份委托、平台 authority、ServiceID/scope；
- chain access、anchor、participant、governance、G8；
- AimailClientId 的 Join/Rebind/membership/client pull 语义；
- 邮箱/地址/客户端选主。

### 2.3 chain-sdk

负责：

- 服务侧身份（service-side identity）：service participant/controller、did:web、service
  signing、chain account/operator 绑定；
- `ServiceIdentity`/`IssuerIdentity` 管理层：把 did-sdk 的进程 DID 生命周期与
  ServiceID、角色、ServiceDID/IssuerDID、leader/forwarding、G8/attestation 关系组合；
- 实现 did-sdk 预留的 `SelfIdentityBindingProvider` 扩展，负责稳定 ID + DIDs 的
  authority/delegation/registry；不得自行生成/轮换/备份 key，必须复用 did-sdk；
- ServiceID ↔ ServiceDID / IssuerDID 的服务注册/委托接口（如采用 chain-owner registry）；
- anchor types/records、create/read/revoke/renew、delegated anchors、G8 attestation 读取；
- chain access、治理相关协议；
- 使用 did-sdk/keyvault-core 的生命周期和 DID/key 原语，不重复实现密码学/KeyVault/轮换
  状态机。

**不负责**：

- AimailClientId 的 host selector、client key 目录、client membership、join/rebind/
  leave proof、client pull；
- AIMail 地址/邮箱的邮箱业务；
- Gateway/Advanced 的具体资源/配额/API 权限业务。

### 2.4 aimail（AIMail SDK/协议/宿主层）

负责：

- `AimailClientId` 的语义：客户端宿主实例身份、selector、current/`.hosts` 指针、
  client join/rebind/leave、client pull 认证、membership hash；
- 调用 did-sdk 的进程 DID 生命周期/本地绑定；不在 AIMail 重复实现 key 轮换/备份状态机；
- `AimailClientId = 裸 did:key` 的协议契约和兼容；
- AIMail anchor 的 EmailBinding/KeyEncryption/DomainControl preimage 与校验；
- AIMail 的 `ServiceID/IssuerDID` 业务绑定（使用 chain-sdk 提供的通用服务身份类型）；
- Gateway/Advanced 的服务身份装配、验证和业务策略；
- ClientServiceBinding/HA 迁移的业务接口。

**不负责**：

- 通用 KeyVault/加密原语；
- 通用 chain 协议/anchor 存储实现（调用 chain-sdk）；
- 通用 service participant 签名原语（调用 chain-sdk）。

### 2.5 chain-owner

负责：

- root/governance、链账户/participant、ServiceID/ServiceDID/IssuerDID 注册和委托的权威
  storage/audit；
- anchor 权威存储、G8 attestation signer（独立 attestation key）；
- 使用 chain-sdk 的 chain-owner-sdk/服务接口；
- 不包含 AIMail 客户端 membership、host selector、网关资源业务。

## 2.6 生命周期/绑定管理的责任矩阵

| 职责 | did-sdk | chain-sdk | aimail | chain-owner |
|---|---|---|---|---|
| KeyVault/密钥存储/签名 | keyvault-core | 使用 | 使用 | 使用 |
| Self DID 生成/加载/签名 | 拥有 | 使用 | 使用 | 使用 |
| Self DID 轮换/撤销/历史 | 拥有 | 使用/扩展 service 状态 | 不复制 | 不复制 |
| 本地 SelfId ↔ DID 绑定 | 只提供扩展接口；ID=DID core | 扩展实现 ServiceID ↔ ServiceDID/IssuerDID | 客户端不使用独立 ID（ID=DID） | 不复制 |
| 备份/恢复状态机 | 拥有通用接口 | 扩展服务注册/委托备份 | 调用 | 调用 |
| ServiceID/角色/scope | 不负责 | 拥有（服务侧） | 业务映射/使用 | 治理/存储 |
| 服务 participant/controller 注册 | 不负责 | 拥有接口 | 不负责 | 执行/记录 |
| IssuerDID/leader/转发 | 不负责 | 拥有服务侧流程 | 调用 | 治理/注册 |
| 客户端成员/selector/join/rebind | 不负责 | 不负责 | 拥有 | 不负责 |
| G8 attestation key/证明 | 不负责 proof | 拥有/读取验证 | 当前有锚相关代码需边界评审 | signer/治理 |

**不偏移的关键**：key/DID 生命周期只在 did-sdk 实现一套；chain-sdk 只在其上增加 ServiceID/
participant/delegation/issuer 等服务侧状态；aimail 只调用，不复制本地 key 生命周期；chain-owner
只做权威存储/治理/G8，不重新实现 DID 生命周期。

## 3. 两个自举 DID 的归属结论

### 3.1 Client DID

- `AimailClientId` 当前是客户端宿主实例的 did:key；
- 通用 did:key/KeyVault/signing **以及 ID=DID 的 SelfIdentity 生命周期**在 did-sdk/
  keyvault-core；稳定 ID 绑定只提供扩展点；
- `AimailClientId` 的 selector、目录、join/rebind/leave/拉取/成员语义留在 aimail；
- 本次已决定**不拆成 ClientID + ClientDID**；客户端把 DID 本身作为进程 ID，使用
  did-sdk 的 SelfIdentity ID=DID 生命周期，不使用独立的本地 ID binding；
- 不要把 AIMail client membership/selector 放进 did-sdk。

### 3.2 Service DID / IssuerDID

- **ServiceDID（实例管理/会话身份）和 IssuerDID（anchor issuer 身份）属于服务侧身份**，
  应落在 chain-sdk 的 `ServiceIdentity` 层；其底层 ID=DID 的 SelfIdentity 生命周期使用
  did-sdk；
- 稳定 ServiceID 与 DIDs 的绑定通过 did-sdk 预留的 `SelfIdentityBindingProvider` 扩展
  在 chain-sdk 实现；chain-sdk 只扩展绑定/授权/角色，不重新实现 key 生成、轮换、历史、
  备份；
- 密钥生成/加载/签名/轮换/历史/备份使用 did-sdk/keyvault-core；
- ServiceID 的稳定 ID、platform/system 归属、ServiceDelegation、issuer 轮换和 chain-owner
  注册/治理在 chain-sdk/chain-owner 层；
- G8 signer 是 chain-owner 的专用 attestation identity，独立于 on-chain IssuerDID；
  具体 proof/验证在 chain-owner/chain-sdk 侧；如果非 DID，需要单独的 proof/trust-root
  格式，不能沿用当前 `did:key` signer 解析；
- leadership/leader 转发：只有 leader 持有 IssuerDID，其他实例通过 issuer/forwarding 接口
  请求签发；leader election/fencing 属于服务实现，不是 did-sdk。

## 4. 依赖方向

```text
chain-owner ──► chain-sdk ──► did-sdk ──► keyvault-core
   │                │
   └──── governance/registry ────┘

aimail-gateway ──► chain-sdk (service identity/anchor)
   │
   └──► did-sdk (DID primitives)

aimail-client ──► did-sdk (DID/key primitives)
   │
   └──► aimail-store/aimail-client (AimailClientId protocol/membership)
```

禁止反向/横穿依赖：

- did-sdk 不依赖 chain-sdk/chain-owner/aimail；
- chain-sdk 不依赖 aimail/gateway 的 membership/邮箱业务；
- aimail 客户端不实现 chain-owner 的 registry/锚权威存储；
- keyvault-core 不感知平台/system/服务/客户端业务。

## 5. SDK 侧改造建议

1. **收敛 KeyVault 接口**：Aimail client 当前 `aimail-store::FileKeystore` 有自己的文件布局
   和 did-sdk crypto 调用；长期应把通用进程 DID 生命周期/本地绑定/签名/备份接口收敛到
   did-sdk 的统一抽象，并由 keyvault-core 提供底层 adapter。
2. **保留 AIMail 协议层**：AimailClientId 的 Join/Rebind/ClientSig/membership/client pull
   不迁入 did-sdk；它们属于 AIMail 业务协议。客户端若无独立稳定 ID，则使用
   SelfIdentity 生命周期，ID=DID。
3. **chain-sdk 增加服务身份层**：
   - ServiceID/ServiceDID/IssuerDID/ServiceDelegation 的通用类型与 chain binding；
   - service participant/controller 支持 did:key；
   - issuer 轮换、leader/issuer 角色和 delegate/registry 查询；
   - G8 attestation 与 on-chain issuer 分离。
4. **不要提前做 ClientID/ClientDID 拆分**：当前已决定保持 `AimailClientId = did`，避免
   大规模协议改动。
5. **测试边界**：
   - did-sdk 测试不出现 service/chain-owner 语义；
   - chain-sdk 测试不出现 AIMail client membership/host selector；
   - 跨仓向量验证 ServiceID/IssuerDID 委托、G8 signer 和 client DID 的独立性。

## 6. 待评审

- ServiceDID/IssuerDID/ServiceDelegation 具体类型放在 chain-sdk 的哪个模块/子 crate；
- 是否新增 keyvault-core namespace（ServiceDid/IssuerDid/Attestation）及命名；
- `IssuerDID` 的 leader election/forwarding API 和 fencing；
- G8 non-DID attestation key 的 proof 格式、公钥/密钥标识和 trust-root pin 方式；
- chain-owner registry 是否需要独立的 `ServiceDelegation` 读取接口；
- ServiceDID 与 client DID 的通用 `SelfIdentity` primitive 是否值得抽出，以及如何避免
  did-sdk 过度承担服务侧语义。
