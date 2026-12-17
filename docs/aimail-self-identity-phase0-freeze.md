# Self Identity / Service Identity 阶段 0 冻结记录

日期：2026-12-17  
状态：**已冻结（契约与决策基线）**。  
范围：M3 里程碑补充方案 B+ 的决策与现有 SDK/chain-owner 契约增量。

相关文档：

- [M3 补充实施方案](aimail-self-identity-implementation-plan.md)
- [M3 执行计划](aimail-m3-execution-plan.md)
- [SelfIdentityManager 设计](aimail-self-identity-manager.md)
- [Service Identity 代码边界](aimail-service-identity-boundaries.md)
- [完全去除 API-key 管理鉴权规划](aimail-api-key-removal-plan.md)

## 0. 结论

**阶段 0 已完成并冻结。** 方案、决策和现有契约的增量定义已经对齐；实现代码尚未开始，属于
后续阶段，不影响本次契约冻结。

冻结内容：

- D1–D16 及 D2-path 的方向和实现字段已冻结；
- 现有 did-sdk、KeyVaultCore、chain-sdk、chain-owner-sdk、centralized-chain service
  契约已做增量升级；
- 不新增独立契约文档；
- HA/客户端绑定只冻结类型与接口，不实现、不交付；
- AIMail client 迁移到 did-sdk 是后续实现交付物，但契约边界已冻结。

## 1. 冻结决策

| # | 冻结结论 |
|---|---|
| D1 | B+：did-sdk core ID=DID + 扩展接口；chain-sdk 实现稳定 ID/DIDs |
| D2 | 所有 key 经 KeyVault/keyvault-core，不另建 seed store |
| D2-path | KeyVault backend 保持现有 `clients/<did>/did/keys` 路径，不做路径迁移 |
| D3 | 委托使用 SS58 chain-account 签名，不新增 root DID |
| D4 | leader/issuer 持有 IssuerDID；follower 不加载/不签名 IssuerDID key |
| D5 | 允许 did:key/IssuerDID participant；AIMail 服务路径无旧 did:web |
| D6 | G8 使用独立 did:key attestation signer |
| D7 | chain-owner 为权威 registry；root 授权 platform authority；应用只经 SDK 访问 |
| D8 | HA/多 active ServiceDID 只冻结数据和接口，本次不实现 |
| D9 | client SelfIdentityManager 迁移 did-sdk 是交付物，但本阶段不写代码 |
| D10 | 无 AIMail 旧 did:web 实现，不考虑过渡 |
| D11 | AnchorRecord 现在就加 `service_id`（元数据，不改 payload preimage） |
| D12 | 新增 `ServiceDid`/`IssuerDid`/`Attestation` 独立 namespace |
| D13 | ServiceID 沿用 system_id/platform_id/service_id |
| D14 | Operator DID/API-key 退役独立立项，不在本次交付 |
| D15 | 统一一份 `SelfIdentityBinding-v1` 凭证，不定义两套签名格式 |
| D16 | HA/客户端绑定预留接口冻结，不实现 |

## 2. 已升级的现有契约

不新增独立契约文档；以下文件已追加规范章节。

| 契约文件 | 冻结位置 | 本次增量 |
|---|---|---|
| `DidSdk-Interface-Contract.md` | §11 M3 Self Identity supplement | `SelfIdentityManager`、`SelfIdentity`、`SelfIdentityBindingProvider`、KeyVault 路径、错误码 |
| `KeyVaultCore-Interface-Contract.md` | §13 M3 Self Identity supplement | `ServiceDid`/`IssuerDid`/`Attestation` namespace、Ed25519 约束、client 路径、G8 signer |
| `ChainSdk-Interface-Contract.md` | §15 M3 Self Identity supplement | `ServiceIdentityManager`、ServiceID/ServiceDID/IssuerDID、统一凭证、`AnchorRecord.service_id`、leader/issuer、reserved HA/client binding |
| `ChainOwnerSdk-Interface-Contract.md` | §11 M3 Self Identity supplement | 权威 service registry、platform authority、`ServiceRegistryAdmin`、did:key participant、G8 signer、service_id 校验 |
| `CentralizedChain-Service-Contract.md` | §8 M3 Self Identity supplement | service registry/authority API、service_id anchors、did:key participant、G8 独立 signer |

契约目标版本保持不变：

- did-sdk / did-sdk contract：**v0.3.0**；
- chain-sdk：**v0.2.0**；
- chain-owner-sdk / chain-owner service：**v0.2.0**；
- centralized-chain-service：**v0.2.0**。

以上为 M3 目标版本；各补充章节是同一目标版本的规范组成部分。

## 3. 关键冻结字段

### 3.1 KeyVault namespaces（D12）

```text
ServiceDid    -> service-did/    Ed25519 only
IssuerDid     -> issuer-did/     Ed25519 only
Attestation   -> attestation/    Ed25519 only
ClientDid     -> client-did/     Ed25519 only (existing, path preserved)
ParticipantDid-> participant-did/ Ed25519 only (existing generic)
ChainAccount  -> chain-account/  Sr25519 only (existing)
```

- 不跨 namespace 复用 key；
- `Attestation` 属于独立 G8 did:key，不属于 IssuerDID；
- client 路径由 KeyVault backend 保持，不做迁移（D2-path）。

### 3.2 Unified credential（D15）

凭证名：`SelfIdentityBinding-v1`；ServiceDelegation 是同语义名称，不另建格式。

```text
SelfIdentityBinding-v1
{binding_id or nonce}
{service_id}
{subject_did}
{subject_kind}          -- service_did | issuer_did
{roles}                 -- sorted comma-separated, may be empty
{scope_kind}            -- system | platform | chain_owner
{scope_id}
{authority_kind}        -- chain_account (D3)
{authority}             -- SS58
{issued_at}
{valid_from}
{valid_until}           -- 0 = no expiry
{epoch}
```

- 签名：`Sr25519`，lowercase hex；authority 为 root 或 root 授权的 platform authority；
- did-sdk 的 provider 取 opaque credential，不解析服务语义；
- G8 的 `AnchorAttestation-v1` 是独立 proof，不与 binding credential 混用。

### 3.3 ServiceID anchor field（D11）

- `AnchorRecord.service_id: Option<String>`；
- `AnchorCreateOptions.service_id`；
- AIMail M3 的 `EmailBinding`/`KeyEncryption`/`DomainControl` 锚必须携带；
- chain-owner 校验 authority/service 归属与撤销状态；
- 进入 G8 `anchor_json`；不改变现有 payload preimage/hash。

### 3.4 G8 signer（D6）

- 独立 did:key，`Attestation` namespace；
- 不与 chain-owner root、chain-account、IssuerDID、ServiceDID、participant controller DID 共用；
- trust root 为 signer DID，轮换需要显式更新。

### 3.5 治理与运行时边界（D7）

- chain-owner-sdk：`ServiceRegistryAdmin` 注册/审批/撤销；
- chain-owner/service：权威 registry；
- chain-sdk：`ServiceIdentityManager` 运行时读取/验证、本地 did-sdk DID 生命周期；
- 应用通过 chain-sdk/chain-owner-sdk 访问，不另建权威 registry。

### 3.6 HA/客户端绑定（D8/D16）

冻结但不实现：

- `ServiceInstanceBinding`；
- `ClientServiceBinding`；
- `ServiceBindingState`；
- leader/issuer role forwarder 类型与接口。

不实现 leader election、HA、客户端 ServiceBinding 迁移或数据面迁移。

### 3.7 AIMail client（D9）

- `SelfIdentityManager` 的 ID=DID lifecycle 契约已冻结；
- client 迁移到 did-sdk 为后续实施交付物；
- `AimailClientId = did`、wire/headers/proofs 和 Host API 语义不变。

## 4. 阶段 0 退出检查

- [x] D1–D16 及 D2-path 已确认；
- [x] 现有 did-sdk/KeyVault/chain-sdk/chain-owner-sdk/centralized service 契约已增量升级；
- [x] service_id、统一凭证、namespace、G8 signer、leader/issuer、reserved 接口已写入契约；
- [x] 未新增独立契约文档；
- [x] 依赖边界和 D10 无 AIMail 旧 did:web 规则已写明；
- [x] contract acceptance criteria 已定义在各补充章节；可执行测试向量属于后续实现验收；
- [x] 阶段 0 决策和契约冻结记录已完成。

未冻结项：**无方向性未决项**。  
后续仅剩实现/验证工作，以及真实环境运行证据；实现阶段不得修改已冻结语义，若需修改必须
重新走版本/评审。

## 5. 冻结记录

```text
阶段：0
状态：frozen
日期：2026-12-17
范围：M3 Self Identity / Service Identity (B+)
契约：did-sdk 0.3.0 + supplement; chain-sdk 0.2.0 + supplement;
      chain-owner-sdk 0.2.0 + supplement; centralized-chain-service 0.2.0 + supplement
代码：未实现
后续：Phase 1 did-sdk SelfIdentityManager
```

本冻结是实施基线，不等同于 M3 发布验收。M3 发布前仍需完成实现、测试、跨仓联调、安全
审查和发布证据；这些属于后续阶段。
