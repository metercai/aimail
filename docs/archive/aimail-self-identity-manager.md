# SelfIdentityManager：did-sdk 内的进程自我身份管理

日期：2026-12-17  
状态：设计讨论稿，未实施。当前建议方案 B+：did-sdk 负责 ID=DID 的 SelfIdentity 生命周期，
稳定 ID + DIDs 作为 chain-sdk 对 did-sdk 生命周期/扩展接口的扩展实现，不另起一套 key 生命周期。
实施决定见 [M3 补充实施方案](aimail-self-identity-implementation-plan.md)：D2 使用 KeyVault，
D9 client SelfIdentityManager 迁移本次交付。  
关联：

- [Service Identity 代码边界](aimail-service-identity-boundaries.md)
- [Service Identity 实施方案（B+）](aimail-self-identity-implementation-plan.md)
- [Service DID 第四轮讨论记录](aimail-service-did-discussion-round4.md)

> 阅读说明：本文中关于“did-sdk 内实现稳定 ID 绑定/authority verifier”的段落属于方案 A 的
> 讨论背景；当前实施方案已采用 B+：did-sdk core 只做 ID=DID，稳定 ID + DIDs 由 chain-sdk
> 通过扩展接口实现。具体以 [M3 补充实施方案](aimail-self-identity-implementation-plan.md) 为准。

## 0. 命名和定位

`ProcessIdentityManager` 这个名字过于宽泛，容易和“服务进程”绑定；改为
**`SelfIdentityManager`** 更准确：

- 它管理的是 **当前 did-sdk 所在进程的自我身份**；
- 不预设这个进程是客户端宿主、Gateway、chain-owner 还是其他服务；
- 概念上要支持两种身份模式：
  1. **ID = DID**：当前 `AimailClientId` 的模式，DID 本身就是身份 ID；
  2. **稳定 ID + 多个 DID**：例如 ServiceID ↔ ServiceDID/IssuerDID；稳定 ID 不变，
     当前/历史 DID 由绑定关系表示。
- 当前建议方案 B+：did-sdk 的 core `SelfIdentityManager` 只负责 ID=DID 的生命周期；
  稳定 ID + DIDs 由 chain-sdk 作为**扩展提供者**复用同一套 did-sdk key/DID 生命周期实现，
  不是在 chain-sdk 另写一套密钥管理。
- `SelfIdentityManager` 不解释 ServiceID、platform、system、AIMail membership、chain
  participant、anchor、G8 等业务，只提供本地自我身份生命周期和本地绑定状态；
- 服务侧业务由 chain-sdk 的 `ServiceIdentityManager`/`ServiceIdentity` 包装。

## 1. 本地生命周期

在 B+ 中，did-sdk core 的 `SelfIdentityManager` 负责 ID=DID 的可执行部分；下面列出的
stable ID 字段/能力由扩展提供者（chain-sdk）在复用 core 的基础上实现。

```text
SelfIdentity
  self_id             -- 稳定标识；模式 ID=DID 时也可以是 DID
  mode                -- IdIsDid / StableId
  active_did          -- 当前 active DID
  key_ref / key_id    -- KeyVault 句柄
  origin/authority    -- 生成来源、授权/委托引用（如有）
  binding_state       -- 本地/待验证/已验证/撤销/过期
  valid_from/until
  history[]
```

建议的 manager 能力：

```text
ensure(identity_spec)          -- 生成或加载本地身份
load(...) / list_self_identities()
activate(self_id, did)
rotate(self_id, role/key purpose) -- 生成新 DID，更新本地历史/active
revoke(self_id, did)
active_did(self_id)
history(self_id)
bind_id(self_id, stable_id, ...) -- 记录稳定 ID 与 DID 的本地绑定
verify_binding(...)               -- 如提供 authority/verifier
backup() / restore()
```

要求：

- 生成/轮换/撤销/激活/历史/备份由 did-sdk 统一实现；
- key 存储/签名由 keyvault-core 提供，did-sdk 不复制私钥；
- 支持多个本地 self identity（例如一个进程同时有 ServiceDID、IssuerDID、attestation
  role，具体由调用方/chain-sdk 定义）；
- `SelfIdentityManager` 默认不联网，不在本地生成“权威证明”；
- 本地记录可以区分“仅本地自签”与“有 authority 证明”，不能把本地绑定误当成全局授权。

## 2. 稳定 ID + DIDs 的权威问题

### 2.1 本地绑定不等于权威绑定

稳定 ID + DID 需要证明“这个 DID 被授权代表这个 ID”。这至少有三种绑定：

1. **自签名绑定**：DID 自己签“我声称我是 ID”；
   - 只能证明 DID 控制者做了声明；
   - 不能防止别的 DID 抢占同一个稳定 ID；
   - 只能作为本地记录/请求，不是权威。
2. **authority 签名的委托/credential**：
   - 由已知信任根的 authority 签发，例如 chain-owner root、platform authority；
   - 验证者可验证签名、scope、有效期、epoch、撤销；
   - 这是稳定 ID 绑定可被外部信任的基础。
3. **在线 registry 查询**：
   - 验证者向 registry（例如 chain-owner）查询当前 active binding；
   - 依赖网络/registry 可用性，可能需要缓存和撤销传播。

`SelfIdentityManager` 可以本地记录/生成 1，可以校验 2，也可以对接 3 的接口；但它不能
凭空产生“权威”，也不能本地独自注册 chain-owner 身份。

### 2.2 did-sdk 能做到什么

**可以实现的部分：**

- `SelfIdentityBinding`/`SelfIdentityBindingRequest` 的数据结构、签名和验证；
- 本地 `SelfId ↔ DID` 状态机、历史、轮换、撤销、备份；
- 在给定 trust root / 验证器的情况下验证 authority 的 Ed25519/did:key 签名；
- 支持预签名的 offline delegation credential；
- 支持 `IdIsDid` 和 `StableId` 两种模式；
- 对 `did:key` authority 做离线验证（如果 did-sdk 自带 did:key 公钥解析）；
- 通过注入的 resolver 验证 `did:web`/其他 DID 方法的 authority（did-sdk 自身不实现
  did:web，当前契约由 chain-sdk 提供 resolver）。

**不能在 did-sdk 内独立完成的部分：**

- 决定谁是权威（chain-owner root、platform authority 等）；
- 签发 root/governance 委托；
- 注册 chain-owner participant/controller、服务身份；
- chain-account SS58 治理签名和链访问；
- 在本地证明某稳定 ID 没有被其他 DID 抢注；
- 强制外部验证者接受某个绑定（需要 registry/credential 的信任根）。

### 2.3 需要的依赖/抽象

不能把 chain-sdk 作为 did-sdk 的依赖（chain-sdk 依赖 did-sdk，会形成环）。建议在 did-sdk
提供可注入的抽象：

```text
trait SelfIdentityBindingAuthority {
    fn verify_binding(&self, binding: &SelfIdentityBinding)
        -> Result<BindingVerification, ...>;
    fn register_binding(&self, request: ...) -> ...;   // 可选，通常由上层调用
    fn revoke_binding(&self, ...) -> ...;              // 可选
}
```

或拆成：

```text
trait SelfIdentityDelegationVerifier  // 离线/在线验证 authority credential
trait SelfIdentityRegistry            // 查询/注册/撤销（chain-owner/平台实现）
```

所需依赖/配置：

- `KeyVault`（密钥生成、签名、公钥）；
- did-sdk 自身的 did:key/DID 解析；
- 可选的 DID resolver（用于 did:web/其他 authority DID）；
- trust root / authority DID / trust policy；
- 本地 binding/credential 存储（KeyVault 或 did-sdk 的 identity store）；
- `SelfIdentityBindingAuthority` 的实现：
  - Base/Advanced：chain-sdk 的 ServiceIdentity/ ServiceDelegation 实现（使用
    chain-owner root/平台 authority）；
  - 测试/离线：静态 trust root + 预签名 credential verifier；
  - 无 authority 时：只能 `Pending/LocalOnly`，不能对外作为已授权绑定。

因此：

> **did-sdk 可以实现绑定关系的本地生命周期、签名/验签和（在给定信任根下）委托凭证
> 的验证；不能实现权威签发/注册/链上治理。稳定 ID 绑定的权威必须由注入的
> authority/registry 提供，或由 chain-sdk/chain-owner 实现并通过 did-sdk 的 trait 适配。**

## 3. 建议的信任/状态模型

```text
BindingStatus:
  LocalOnly   -- 只有本地自签/声明
  Pending     -- 已提交 authority，等待批准
  Verified    -- 有可验证的 authority credential 或在线查询成功
  Revoked     -- authority 撤销或本地撤销
  Expired     -- 超过 valid_until
```

- 本地 `SelfIdentityManager` 只能直接进入 `LocalOnly`；`Verified` 必须依赖 authority 验证
  或在线 registry 查询；
- 对外使用稳定 ID 绑定时，只接受 `Verified`；
- 客户端模式 `IdIsDid` 不需要 authority 绑定；其身份信任来自 DID 自证和 client protocol
  的 join/rebind proof；
- `SelfIdentityManager` 的备份必须包含 binding credential/history；恢复时要重新验证
  状态/撤销，不把旧 credential 无条件恢复成 active。

## 4. chain-sdk 如何包装

chain-sdk 的 `ServiceIdentityManager`：

- 创建/加载基于 did-sdk 的 `SelfIdentityManager`；
- 定义 ServiceID、ServiceDID、IssuerDID、角色、scope、leader/forwarding；
- 通过 chain-owner registry / platform authority 实现
  `SelfIdentityBindingAuthority`；
- 提供 `ServiceIdentity` 高层 API，Gateway/chain-owner 不直接操作 key 生命周期；
- G8 attestation signer 是独立 attestation identity，复用 KeyVault key 能力，但其 proof/
  trust-root 语义在 chain-sdk/chain-owner；
- chain-sdk 不重复实现 key 生成/轮换/备份。

## 5. 结论

`SelfIdentityManager` 放在 did-sdk 是对的，但它应被定义为**本地自我身份生命周期 +
本地绑定状态管理**，而不是权威服务注册器。

稳定的 ID + DIDs 绑定：

- **本地状态和密码学验证**可以在 did-sdk 内完成；
- **权威签发、注册、撤销、链上治理**不能用 did-sdk 独立完成，需要通过注入的
  authority/registry trait 由 chain-sdk/chain-owner 提供；
- 这样可以保持依赖方向（chain-sdk → did-sdk）并避免两套生命周期实现偏移。

## 6. 待评审

1. `SelfIdentityBinding` 是通用 credential，还是 `AIMail-ServiceDelegation-v1` 的底层格式；
2. trust root 的配置/发现方式；离线 credential 与在线 registry 的优先顺序；
3. 撤销/有效期/epoch 的缓存与传播策略；
4. `SelfIdentityManager` 是否允许多个 self identity/role，以及它们的 key purpose；
5. 客户端 `AimailClientId` 使用 `IdIsDid` 模式时，是否完全不创建 binding 记录；
6. chain-owner root SS58 的 delegation 验证由 chain-sdk 还是独立 verifier 完成；
7. G8 non-DID attestation key 与 SelfIdentityManager 的关系。

## 6.5 预留扩展接口（方案 B+）

为了让 chain-sdk 扩展稳定 ID + DIDs，同时不复制 key/DID 生命周期，did-sdk 应预留类似
`DidResolver` 的**自我身份绑定扩展点**，而不是自己在 core 中实现权威绑定。

建议预留（名称待定）：

```text
trait SelfIdentityBindingProvider {
    // stable ID → 当前 active DIDs
    fn active_dids(&self, self_id: &str) -> Result<Vec<SelfDid>>;
    fn history(&self, self_id: &str) -> Result<Vec<SelfIdentityBinding>>;
    fn verify_binding(&self, binding: &SelfIdentityBinding)
        -> Result<BindingVerification>;
    // 可选：注册/撤销由上层显式调用
    fn request_binding(&self, request: SelfIdentityBindingRequest) -> Result<...>;
    fn revoke_binding(&self, self_id: &str, did: &SelfDid) -> Result<...>;
}
```

约束：

- did-sdk core 只实现 ID=DID 的 `SelfIdentityManager`；stable ID 扩展提供者由调用方注入；
- 扩展提供者必须通过 did-sdk 的 `SelfIdentity`/key 生命周期生成、轮换、撤销 DID，不能自行
  生成 seed 或维护第二套 key 目录；
- did-sdk 不依赖 chain-sdk；chain-sdk 实现 provider（chain-owner registry/platform
  authority），依赖 did-sdk；
- provider 返回 `Verified` 前，调用方只把 binding 当作未验证；无 provider 时 stable ID
  只能停留在本地/待验证状态；
- 该扩展接口可以提前预留，初始 core 只需 ID=DID；chain-sdk 复用并扩展，不需要先实现
  通用 stable binding manager；
- 如果未来 client 出现 stable ID 需求，可实现另一个 provider 或把部分能力上移到 did-sdk，
  而不是复制生命周期。

## 7. 两种分工方案的性价比/可维护性评估

这里比较两种“SelfIdentityManager 放在哪一层”的方案。

### 方案 A：did-sdk 同时支持 ID=DID 和稳定 ID + DIDs

```text
did-sdk SelfIdentityManager:
  - IdentityMode::IdIsDid
  - IdentityMode::StableId + DIDs
  - 通用本地 binding/authority verifier
  - key/DID 生命周期、轮换、撤销、备份
chain-sdk ServiceIdentityManager:
  - 在 did-sdk 通用 binding 上增加 ServiceID/role/participant/issuer 语义
```

**优点**

- 一套通用本地身份生命周期和绑定状态机，理论上消除重复；
- 客户端将来如果也采用稳定 ID + DIDs，可直接复用；
- 通用 `SelfIdentityBinding` 语义可跨服务类型共享。

**代价/风险**

- did-sdk 必须引入稳定 ID binding、authority/verifier、trust root、credential 格式等
  服务侧语义；这与当前 did-sdk“客户端/用户侧、无 chain/service”的契约边界冲突；
- did-sdk 要维护大量客户端当前不用的 API 和测试；
- 稳定 ID 绑定的真正语义（ServiceID/平台/角色/委托/issuer）仍在 chain-sdk，did-sdk 的
  通用 binding 只能覆盖一部分，容易出现两个绑定层/两套格式；
- chain-owner root 是 SS58、平台 authority、chain 参与方都不是 did-sdk 能独立验证的，
  did-sdk 仍需注入 verifier，通用抽象可能成为不完整的中间层；
- 版本/兼容性影响面更大：客户端依赖 did-sdk，服务端也依赖 did-sdk，新增 authority 语义
  会影响客户端库的稳定面。

### 方案 B：did-sdk 只做 ID=DID；稳定 ID + DIDs 放到 chain-sdk

```text
did-sdk SelfIdentityManager:
  - IdentityMode::IdIsDid
  - key/DID 生命周期、轮换、撤销、历史、备份
  - 当前 AimailClientId 可复用
  - 不处理稳定 ID/authority/chain

chain-sdk ServiceIdentityManager:
  - ServiceID + ServiceDID/IssuerDID + DIDs
  - stable ID binding、authority/delegation、participant/issuer/leader
  - 复用 did-sdk 的单 DID 生命周期（每个 DID 用 ID=DID 的 SelfIdentity）
  - G8 等 chain-owner 语义
```

**优点**

- 边界与当前 did-sdk/chain-sdk 契约一致：did-sdk 负责客户端/通用单 DID；chain-sdk 负责
  服务侧/链绑定；
- did-sdk 不需要承载 authority、trust root、委托格式和 service-specific 状态；客户端库
  更小、更稳定；
- 稳定 ID + DIDs 是服务侧需求，放在 chain-sdk 便于与 chain-owner/root/platform authority/
  participant/leader/issuer 一起演进；
- chain-sdk 仍复用 did-sdk 的 key/DID 生命周期，避免另写密钥生成/轮换/备份逻辑；
- 测试面更清晰：客户端只测试 ID=DID 生命周期；服务端测试 ServiceID binding；
- G8 signer 不是 did-sdk 能力，chain-sdk/chain-owner 自然承载。

**代价/风险**

- 如果未来客户端也需要稳定 ID + DIDs，需要在 did-sdk 或 AIMail 侧再增加扩展；
- 必须约束 chain-sdk 不在 ServiceIdentityManager 中复制 did-sdk 的 key/DID 生命周期，
  只能组合/调用；
- chain-sdk 会承担更多服务身份/委托/registry 的代码和测试；
- 两套 manager（SelfIdentityManager、ServiceIdentityManager）名称和 API 需要清晰区分；
- 当前客户端没有拆分需求，方案 B 的扩展性损失在可见范围内较小。

### 建议

当前阶段建议 **方案 B+**：

- did-sdk:
  - `SelfIdentityManager` core 只做 **ID=DID** 的本地自我身份生命周期：
    生成/加载/轮换/撤销/历史/备份；
  - 预留 `SelfIdentityBindingProvider` 等扩展接口（类似 did-sdk 的 DID resolver 扩展点）；
  - 不在 core 中实现权威绑定、ServiceID 角色或 chain 逻辑；
- chain-sdk:
  - `ServiceIdentityManager` 以扩展方式负责 **稳定 ID + DIDs**：
    ServiceID、ServiceDID、IssuerDID、authority/delegation、participant/issuer、leader；
  - 其 stable binding provider 调用 did-sdk 的 key/DID 生命周期，不重复密钥管理；
- 应用层只使用这两个高层 manager，不自行拼装 KeyVault + DID + binding；
- 如果未来 client 稳定 ID 需求变强，可实现新的 binding provider 或将通用 binding 能力
  上移到 did-sdk；必须有真实用例和边界评审。

这比方案 A 更符合当前 did-sdk 的客户端/用户侧定位，也避免把尚未需要的 authority/
delegation 语义提前耦合进客户端库；同时通过扩展点保证 chain-sdk 的稳定 ID 实现仍复用
did-sdk 的生命周期，不产生两套 key 管理逻辑。
