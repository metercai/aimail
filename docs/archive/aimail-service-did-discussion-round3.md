# Service DID 讨论记录（第三轮）

日期：2026-12-17  
状态：讨论记录，未定案。  
关联文档：

- [Service Identity v0.2](aimail-service-identity-v0.2.md)
- [HA/多副本 Service DID 与客户端迁移方案](aimail-service-did-ha-migration.md)
- [完全去除 API-key 管理鉴权规划](aimail-api-key-removal-plan.md)
- [AimailClientId 拆分影响评估](aimail-client-id-split-impact.md)
- [第四轮讨论记录](aimail-service-did-discussion-round4.md)
- [第五轮代码边界与决策](aimail-service-identity-boundaries.md)

## 1. ServiceDelegation 的签发权威

可讨论的三种权威，操作方式不同。

### 1.1 chain-owner root / governance

**操作方式**

1. 服务部署创建自身 ServiceID 和 ServiceDID（或先启动再注册）；
2. 部署方向 chain-owner 提交：ServiceID、ServiceDID、service kind、scope
   （system/platform/service）、角色、chain account/participant、authorized domains；
3. chain-owner root/ChainOwner 通过 chain-account 签名或 governance 流程批准；
4. chain-owner 存储 ServiceDelegation；对外提供 registry/attested 读取；
5. 服务/客户端读取 delegation 或通过 chain-owner 证明确认当前 DID 被授权代表 ServiceID；
6. 轮换/撤销通过 root/governance 更新。

chain-owner 的 root 目前是 SS58 chain account，不是 DID；`ServiceDelegation` 可以由
chain-account 签名，也可以通过 root 授权的 ServiceAuthority DID 签名。若客户端需要脱离
chain-owner 离线验证，需要把 root/authority 的公钥或 attestation 作为信任根固定下来。

**优势**

- 复用已有 anchor 权威、治理、审计和 root 角色，不需要新增信任根；
- 与 anchor issuer 的信任根在同一系统内，便于 `issuer_did ↔ ServiceID` 绑定；
- SDK 已经在读 chain-owner/G8，集成路径现成；
- root 可以统一撤销服务身份和委托。

**劣势**

- 所有服务身份变更都依赖 chain-owner/root，治理延迟和可用性成为控制面依赖；
- root/chain account 是高价值单一信任点，泄漏影响大；
- 对多租户/多平台来说，平台管理员不能完全自治，需要 root 参与；
- root 是 SS58，不是 did:key；委托的离线验证与 DID 体系需要额外桥接；
- chain-owner 自身的服务身份会出现“自己给自己签发”的信任自引用问题，需要明确 root
  授权/自举策略。

### 1.2 Advanced platform authority

**操作方式**

chain-owner root 先授权一个 platform-level authority（一个 DID、权限和范围）；平台
authority 再为自己的 platform 下多个 ServiceDID/实例签发 delegation；SDK 验证
`root → platform authority → service DID` 链。

**优势**

- 平台可自治管理本平台的 ServiceDID、HA 实例和系统；
- root 只需要管理平台 authority，避免每次实例注册都走 root；
- 与 Advanced 的 platform 资源归属模型匹配；
- 平台 authority 可以使用平台自己的 HSM/KeyVault 和轮换策略。

**劣势**

- 新增一层信任根/授权凭证，需要平台 authority 的注册、撤销、轮换；
- 平台 authority 泄漏会使该平台全部服务身份受影响；
- Base（单 system）没有天然 platform authority，需要 fallback；
- SDK/chain-owner 需要支持委托链验证和缓存；
- 谁来撤销平台 authority、如何跨平台隔离需要治理定义。

### 1.3 独立 ServiceAuthority

**操作方式**

部署一个独立 authority 服务/身份（有自己的 did:key/HSM），客户端/网关/SDK pin 它的
信任根；它签发 ServiceID→ServiceDID 委托。chain-owner 可以作为锚/审计源，但不一定
承担服务身份注册。

**优势**

- 与 chain-owner 治理职责分离，适合同时服务多个平台/部署；
- 可独立用 HSM、不同运维域、轮换和审计；
- chain-owner 不可用时仍可验证已签发委托（如果客户端有缓存/公钥）。

**劣势**

- 引入新的服务和信任根，bootstrap、可用性、运维成本最高；
- 客户端/SDK 需要新增 pinning 和委托链验证；
- authority 本身成为集中目标；
- 与 chain-owner 的 anchor/issuer 关系需要额外对接。

### 1.4 建议

建议采用**分层授权**，而不是全局只选一种：

```text
chain-owner root/governance
   └── 签发/授权 platform-level ServiceAuthority（或 root 直接签 Base 服务）
         └── 为 platform 下实例的 ServiceDID 签发 delegation
               └── AimailClientId/Service 等使用
```

- 若采用 chain-owner root 作为唯一权威，可以先实现 root 直接签发；等平台规模扩大再把
  平台级 authority 委托出去；
- 若用户倾向 root/governance，建议至少把“服务身份注册/审批”纳入 chain-owner 的治理
  审计，而不是仅依赖本地配置；
- 需要定稿 root 的签名形式：chain-account SS58 还是受 root 授权的 DID/attestation；
  这会直接影响客户端能否独立验证 delegation。

## 2. ServiceID 取值

同意沿用现有 ID，不引入统一格式：

- Base：ServiceID = `system_id` = `platform_id`；
- Advanced：ServiceID = `platform_id`；`system_id` 是资源 ID，不是身份；
- chain-owner：ServiceID = 稳定的 service/instance ID；
- 继续用现有字符串/数据表，避免为 ServiceID 再建一套前缀和迁移。

ServiceDID 独立生成/注册；ServiceID 不随 ServiceDID 变化。

## 3. ServiceDID 直接作为 anchor `issuer_did`

技术上可以，但要同时改 chain-owner 的参与方/发行方模型，不能只改 Gateway。

### 3.1 需要解决的问题

1. **chain-owner 当前要求 participant `controller_did` 为 `did:web`**  
   `create_anchor` 要求 `issuer_did == actor.did()`；如果 ServiceDID 是 did:key，需要：
   - 扩展 participant 管理，允许 did:key controller；或
   - 增加 service participant registry，允许 ServiceID 对应多个 ServiceDID/issuer。
2. **HA 多实例**  
   同一 ServiceID 可有多条 active ServiceDID。若每个实例都签发锚：
   - chain-owner 需要允许同一 ServiceID 的多个 issuer；
   - `authorized_domains`、角色、撤销、审计要能按实例/ServiceID 管理；
   - 旧实例的锚保持历史可验证，新实例使用新 issuer。
3. **DomainControl 与当前 issuer 校验**  
   `require_domain_control` 现在比较 `anchor.issuer_did == source.participant_did()`；HA 下
   需要改成“issuer 是当前 ServiceID 的 active/valid ServiceDID”或等价的委托验证；
   EmailBinding/KeyEncryption 的 issuer 校验也要检查同样的委托关系。
4. **anchor 与 ServiceID 的关联**  
   当前 AnchorRecord 只有 `issuer_did`，没有 ServiceID。初始可以不改 anchor schema，
   通过 service registry/委托查询 `issuer_did → ServiceID`；但需要保留历史委托，否则
   轮换后旧锚无法解释归属。若希望锚本身自描述，可考虑新增字段，但会影响
   chain-sdk/协议/公开读取，优先使用 registry 映射。
5. **旧 did:web issuer 兼容**  
   已有锚的 `issuer_did` 是 did:web；新锚使用 ServiceDID 后，读取/验证需要同时支持旧
   issuer 的 legacy 映射。不要批量重写历史锚。
6. **G8 attestation 与发行身份分离**  
   G8 signer 是 chain-owner 的 attestation identity，不需要等于 ServiceDID；如果合并，
   见下一节的风险。
7. **Gateway 配置**  
   当前 `[chain_anchor]` 有单一 `controller_did`/`participant_id`；HA/多实例需要
   ServiceIdentity/registry 的 issuer 集合，而不是一个全局固定 controller DID。

### 3.2 结论

问题不大到不可行，但不是一个“配置改一下”的小改动。建议：

- 目标上允许 ServiceDID 作为 anchor issuer；
- 先在 chain-owner/chain-sdk 增加 ServiceID ↔ ServiceDID delegation/registry，并允许
  Service participant 使用 did:key；
- 再把 Gateway 的 `participant_did()` 改为 ServiceIdentity/ServiceDID；
- 保留旧 did:web issuer 的读取/验证兼容窗口；
- DomainControl/KeyEncryption/EmailBinding 的 issuer 校验改成按 ServiceID 委托验证。

## 4. G8 attestation signer

### 4.1 G8 是干什么的

G8 是 **chain-owner 对某条锚记录的带 nonce 证明**：

```text
AnchorAttestation-v1
{nonce}
{attested_at}
{anchor_json}
```

chain-owner 用 attestation signer（当前是 did:key）签名；Gateway 的
`/api/v1/did/anchor/:id?nonce=...` 转发这个 proof；SDK/网关在配置了 trust root 时验证：

- proof version；
- nonce 与请求一致；
- signer 等于 pinned trust root；
- Ed25519 签名；
- anchor JSON 中的 anchor id 一致。

它解决的是“Gateway/代理/传输链返回的锚记录是否确实来自 chain-owner”的问题，是 anchor
读取的完整性证明，不是 anchor 本身的签名，也不替代 chain-owner 创建锚时的 chain-account
授权。当前 trust root 是可选的；未配置时 Gateway/SDK 接受普通 anchor 记录，G8 不生效。

### 4.2 与 Service DID 使用同一个 key 的问题

这里要先区分：

- **Gateway 的 ServiceDID**不能签 chain-owner 的 G8 attestation；G8 必须由 chain-owner 的
  attestation identity 产生。
- 可能是把 **chain-owner 自己的 ServiceDID**与 G8 signer 合并。

合并的收益：

- 一个链下身份根，减少 key 数量；
- 客户端可以把 chain-owner ServiceDID 同时作为 G8 trust root；
- 服务身份/审计语义统一。

合并的风险：

- G8 signer 是读证明的高频信任根；ServiceDID 可能还用于服务管理、注册等，作用域混用会
  扩大泄漏影响面；
- ServiceDID 轮换会同时要求所有客户端更新 G8 trust root，轮换耦合；
- 如果 G8 key 只用于证明读取、ServiceDID 还用于其他服务签名，可以用不同 key purpose/
  HSM 分权；同 key 会增加权限集中；
- HA/多副本下，每个 chain-owner 实例的 ServiceDID 都要被 pin，或由稳定的 ServiceID
  委托出多个 G8 signer；客户端信任根配置更复杂；
- chain-owner root/chain-account 与 ServiceDID 的信任关系仍需独立绑定。

建议：可以同属 chain-owner 的服务身份体系，但**默认保留独立 attestation key purpose**；
如果为了简化必须使用同一 key，应至少把它列为可接受风险、定义轮换和 pin 更新流程，并
避免同一 key 再承担 chain-owner root/operator 角色。

## 5. 人类管理员改为 Operator DID

同意单独立项。把人类管理员也改为 Operator DID 是“完全去除 API-key 管理鉴权”的必要
条件；它涉及：

- OperatorID/OperatorDID 注册、角色、恢复、离职/撤销；
- 登录/CLI/管理 UI 的 DID 签名会话；
- 双人审批/审计/合规；
- 与 ServiceDID 的职责分离。

API-key 退役可以先做“机器/服务管理”阶段；但最终“完全去除”需要 Operator DID 项目
同步/先后完成。该范围应作为独立项目跟踪，不与 ServiceDID/HA 实施混为一个小任务。

## 6. HA：多 active Service DID 与数据面边界

同意 HA 与集群是一套逻辑，允许同一 ServiceID 有多个 active ServiceDID。

- **职责**：
  - ServiceID 负责稳定所有权/授权/资源归属；
  - ServiceDID 负责实例签名和 session；
  - ServiceHandle 负责对外发现/路由；
  - 每个实例可以签发锚（如果最终采用 ServiceDID 作为 issuer）；链上记录保留 issuer DID，
    通过委托 registry 解释所属 ServiceID。
- **数据面边界**：
  - 共享数据库/对象存储：实例故障切换主要是 session/binding 变更；客户端绑定可轻量
    failover；
  - 独立数据库：实例之间不能透明 failover；必须复制/迁移数据或保持 session stick，
    不能把 ServiceDID 切换当作数据迁移；
  - 迁移工具必须明确是否改变数据面；跨数据面迁移属于业务迁移。
- **客户端绑定**：AimailClientId 与 Gateway ServiceID/实例 ServiceDID 绑定；同 ServiceID
  内更换实例 DID 只更新 session/binding/epoch，不迁移资源；跨 ServiceID 需要业务迁移。
- **in-flight 状态**：无论共享或独立数据面，都需要 session_epoch、drain、旧实例失效，
  防止重复交付。
- **G8/链账户**：G8 signer 与 ServiceDID 的 key 是否合并见第 4 节；chain account 独立。

## 7. 同一 ServiceID 内不迁移，跨 ServiceID 是业务迁移

同意：

- 同一 ServiceID 下 ServiceDID 轮换/实例切换：**不迁移资源归属**，只更新 delegation、
  实例绑定、session_epoch、路由；
- 跨 ServiceID：属于业务/所有权迁移，需要业务接口和审批；ServiceDID 层只提供身份、
  委托、注册、撤销、迁移必要的证明/接口，不定义 mailbox/domain/data 迁移语义；
- `AimailClientId` 跨 ServiceID 的客户端绑定迁移同样是业务迁移；客户端 ID 本身不变，
  数据面是否需要移动由业务决定；
- ServiceDID 层可以实现“迁移前检查/迁移授权/迁移后撤销”的通用接口，但具体资源迁移
  工具由业务实现。

## 8. AimailClientId 与独立 ClientID + ClientDID 同构的影响

按“保留稳定 ClientID（非 DID）+ 独立 AimailClientDID”理解，改动不是一个改名，而是客户端
身份模型变更；详细影响见：

[aimail-client-id-split-impact.md](aimail-client-id-split-impact.md)

要点：会改变客户端键目录/selector/current、header、join/rebind/client-sig 契约、成员表和
客户端认证、SDK/FFI、备份/恢复、Client Rebind 语义，以及全部相关测试/向量/证据。它是
独立协议版本级改动，不建议与 ServiceDID 的基础实现捆绑实施。
