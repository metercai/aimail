# Service DID 讨论记录（第四轮）

日期：2026-12-17  
状态：讨论记录；记录方向性决定，不实施。第五轮补充：IssuerDID 由 leader/issuer 实例持有
并统一转发；G8 signer 使用 chain-owner 独立 attestation identity，不复用链上 IssuerDID；
Client ID 已决定不拆分；代码边界见
[Service Identity 代码边界](aimail-service-identity-boundaries.md)。  
关联文档：

- [Service Identity v0.2](aimail-service-identity-v0.2.md)
- [Service DID 第三轮讨论记录](aimail-service-did-discussion-round3.md)
- [HA/多副本 Service DID 与客户端迁移方案](aimail-service-did-ha-migration.md)
- [Client DID 变更场景评估](aimail-client-did-change-scenarios.md)
- [ClientID + ClientDID 拆分影响评估](aimail-client-id-split-impact.md)
- [Service Identity 代码边界与第五轮决策](aimail-service-identity-boundaries.md)

## 1. 委托权威

采用：

```text
chain-owner root / governance
   └── 可分层委托 platform authority
         └── 为 ServiceID 的 ServiceDID / IssuerDID 签发 delegation
```

- root/governance 是根信任；
- Platform authority 是可选的中间层，用于 Advanced 多系统平台的自治；
- 独立 ServiceAuthority 不作为默认组件，作为未来分离职责的备选；
- root 当前是 SS58 chain account，不是 DID；需要定义 root 授权平台 authority 的
  签名/记录形式，以及客户端是否能仅凭 chain-owner 读取/attestation 验证委托。

## 2. ServiceID 和 IssuerDID 的分层

### 2.1 新模型

在稳定 ServiceID 下再分出两个角色，而不是让 ServiceDID 直接作为 anchor issuer：

```text
ServiceID（稳定资源归属/授权主体）
  ├── ServiceDID（每个实例的进程身份；管理/会话/HA）
  └── IssuerDID（专属 anchor issuer；独立轮换；保留历史）
```

- **ServiceDID**：实例在管理、服务间认证、HA/session 绑定中使用；可以多实例 active。
- **IssuerDID**：每个 ServiceID 的专属签发身份，用于 EmailBinding/KeyEncryption/
  DomainControl 等锚的 `issuer_did`；独立于 ServiceDID，可独立轮换。
- **历史可追溯**：旧 IssuerDID 签发的锚继续以旧 `issuer_did` 验证；服务注册表保留
  IssuerDID→ServiceID 的历史委托/撤销记录，不重写历史锚。
- **不把 ServiceDID 当 issuer**：ServiceDID 轮换/HA 不应触发 anchor issuer 变更；IssuerDID
  轮换才影响新锚的 issuer。
- Contract 上，`AIMail-ServiceDelegation-v1` 仍需区分两类委托（或分别记录）：
  `service_did -> ServiceID` 和 `issuer_did -> ServiceID`；权限/用途不同。

### 2.2 chain-owner 侧影响

- chain-owner participant/issuer 注册应使用 IssuerDID；
- 当前 participant `controller_did` 要求 did:web，需要允许 service/issuer participant 的
  did:key，或新增 service registry 字段；
- `create_anchor` 的 `issuer_did` 应来自 IssuerDID；
- DomainControl/EmailBinding/KeyEncryption 的 issuer 校验应使用 ServiceID 的 active
  IssuerDID 集合，而不是当前实例 ServiceDID；
- 旧 did:web issuer 作为 legacy 保留读取/验证窗口；
- 同一 ServiceID 的多个实例不能各自用 ServiceDID 作为 issuer；它们共享 ServiceID 的
  IssuerDID 角色（见 2.3 的钥匙保管问题）。

### 2.3 HA 下的 IssuerDID 使用方式（需要继续讨论）

IssuerDID 每个 ServiceID 一个，但 HA 多个实例都可能需要写锚，这会产生 issuer 私钥的
可用性问题。可选方案：

1. **Issuer signing service / HSM**：IssuerDID key 只在一个受控 signer/HSM 中，Gateway
   实例通过受认证的请求让 issuer service 签 anchor；
2. **共享 KeyVault 密钥**：多实例可访问同一个 IssuerDID key（安全性取决于 KeyVault；
   不是首选）；
3. **每次只有 leader 实例用 IssuerDID**：其他实例把锚签发转给 leader/issuer service；
4. 扩展为每个 ServiceID 多个 IssuerDID（这会偏离当前“一个 ServiceID 一个 IssuerDID”，
   作为备选）。

这里需要区分“多个 active ServiceDID”（HA 进程身份）和“IssuerDID 是否共享 / 由谁签锚”。
建议优先考虑 issuer signing service/HSM 或 leader 模式，不把 IssuerDID seed 复制到多个
进程。

## 3. G8 attestation signer 与 chain-owner IssuerDID

G8 是 chain-owner 对锚读取结果的非锚定 proof：

```text
AnchorAttestation-v1 + nonce + attested_at + anchor_json
```

它用于让 Gateway/SDK 验证“这个 anchor 记录确实由 chain-owner 返回”，在配置 trust root 时
校验 signer/nonce/签名。它不是锚创建认证，也不替代 chain-account 的治理/写权限。

第五轮确认：G8 signer 与 chain-owner 的链上锚 IssuerDID **分离**，不复用同一 key。

- G8 signer 是 chain-owner 的独立 attestation identity；它可以是一个独立的 did:key
  （机制相同、协议无需改变），也可以是专用的非 DID Ed25519 公钥（需要新的 proof/
  trust-root 格式）；
- 不能使用 Gateway 的 ServiceDID/IssuerDID 生成 G8 attestation；Gateway 只能转发或验证；
- 不再采用“chain-owner IssuerDID 同时作为 G8 signer”的默认方案，避免链上身份与读取
  证明耦合；
- 非 DID 的 G8 signer 需要明确：
  - proof 中如何表达 signer/key id；
  - trust root 如何 pin/轮换；
  - 是否新增 proof version，而不能沿用当前 `verify_attested_anchor` 的 did:key 解析；
- 独立 attestation key 的轮换/信任根更新仍需统一设计；Gateways/SDK 不应逐个实例
  pin 不同 key，除非有明确的 HA trust-root 集合。

## 4. HA/多副本的责任和数据面边界

- 同一 ServiceID 可挂多个 active ServiceDID；
- 同一 ServiceID 只有一个专属 IssuerDID 角色（可以独立轮换）；anchor issuer 不随实例
  ServiceDID 变化；
- chain-owner registry 负责记录 ServiceDID/IssuerDID 与 ServiceID 的历史关系；
- G8 signer 是 chain-owner 的 IssuerDID，与 Gateway 的实例/issuer 区分；
- 数据面：
  - 共享数据库/对象存储：实例故障切换主要影响 session/binding，不迁移资源；
  - 独立数据面：不能透明 failover；需要复制/迁移数据或强制 session stick；
  - 跨数据面/跨 ServiceID 迁移属于业务迁移，Service DID 层只提供身份/委托/授权/撤销
    接口；
- 客户端绑定：AimailClientId ↔ Gateway ServiceID + 实例 ServiceDID；同 ServiceID 内
  实例切换只更新 session/binding，不迁移资源；IssuerDID 轮换不改变客户端绑定。

## 5. 同一 ServiceID 与跨 ServiceID

- 同一 ServiceID 下 ServiceDID 轮换、实例切换：**不迁移资源归属**，只更新委托/会话；
- IssuerDID 轮换：新锚使用新 IssuerDID，旧锚保留旧 issuer 历史；不迁移 ServiceID/
  资源；
- 跨 ServiceID：属于业务所有权/数据面迁移；ServiceDID 层提供通用接口，具体迁移由业务
  工具完成；
- AimailClientId 跨 Gateway ServiceID 的绑定迁移也是业务迁移。

## 6. AimailClientId 拆分

本轮不决定拆成稳定 ClientID + ClientDID。先列出在当前实现中导致 Client DID 变化的所有
场景，并评估收益/成本，再决策。场景清单见：

[Client DID 变更场景评估](aimail-client-did-change-scenarios.md)

目前倾向：拆分影响大、收益有限，先以 Client Rebind + backup/restore + ClientServiceBinding
维持现状；只有在明确需要“ClientID 跨多项 key 轮换/设备迁移稳定”时才引入拆分。

## 7. 仍待评审

1. chain-owner root 的签名形式：chain-account SS58、root 授权的 authority DID，还是
   两者并存？客户端如何离线验证 delegation？
2. platform authority 需要哪些 scope/role，root 如何撤销它？
3. IssuerDID 的私钥保管：issuer signing service、HSM、共享 KeyVault、leader 实例；
4. G8 signer 是否长期与 chain-owner IssuerDID 同 key；如果同 key，rotation/pin 流程；
5. ServiceDID/IssuerDID 的注册、撤销、轮换对旧锚/客户端/HA 的完整兼容窗口；
6. Client DID 变更场景是否足以证明拆分必要；如果拆分，协议/迁移方案另行评审。
