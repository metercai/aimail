# AIMail 服务进程自举 DID 与归属模型（讨论稿）

日期：2026-12-17  
状态：历史讨论稿，未批准、未实施。当前共识模型见
[Service Identity v0.2](aimail-service-identity-v0.2.md)；第二轮讨论见
[Service DID 讨论记录（第二轮）](aimail-service-did-discussion-round2.md)。  
相关文档：
- [AIMail M3 锚定物清单](aimail-m3-anchor-inventory.md)
- [AIMail Client 身份与凭据修订方案](aimail-client-identity-revision-plan.md)

## 0. 结论摘要

`AimailClientId` 证明的是“一个宿主/客户端实例”的自举身份。服务进程也需要一个同类的
**服务身份根 DID**；但它不应直接复用 `AimailClientId`，也不应继续把 `system_id`、平台
admin key 或 chain-account 地址当作身份根。

建议的目标模型是：

- 每个服务进程有一个启动时自举的 **Service DID**，默认仍为 Ed25519 `did:key`，规范值省略
  `did:key:` 前缀。
- 服务 DID 通过 `ServiceScope` 绑定到一个**归属对象**：
  - 基础版 Gateway：绑定一个 `system_id`；
  - Advanced Gateway：绑定一个 `platform_id`，`system_id` 是该平台下的资源子域；
  - chain-owner：绑定一个 `service_id`（服务实例范围）。
- 一个进程只有一个服务身份根；不能让 Advanced 内嵌的 base 层再从 `system_id` 生成第二个
  进程身份。Advanced 应把平台级 `ServiceContext` 注入 base 层，base 只把 `system_id` 当成
  资源授权范围。
- `ServiceScope`、服务密钥、服务注册和启动校验应抽成共享抽象，使 base Gateway、Advanced
  Gateway 和 chain-owner 使用同一套生命周期；`ServiceDid` 的密钥/存储可以复用 KeyVault 或
  文件 keystore，但必须有独立 key purpose，不能复用 client key 或 chain-operator key。
- 服务 DID 的“自举”只表示**本地生成身份根**，不表示自动获得权限；它必须通过 chain-owner/
  管理员的注册和归属绑定才会生效。服务 DID 丢失时不能静默生成新 DID 顶替旧身份。

下面先列出当前实现事实，再给出建议模型和分阶段路径。

## 1. 当前实现事实

### 1.1 基础版 Gateway

- 基础版从 `<storage>/system.id` 取得/生成一个持久的 `system_id`，例如 `system-1a2b`；
  当前代码在 `aimail-gateway/src/core/server.rs` 的 `setup_admin_key` 中完成。
- 该 `system_id` 同时用于：
  - Gateway API key 的 `system_id`；
  - 基础版 `platform`/`system` 两种启动管理 key 的 bootstrap；
  - 域名、地址和配额等资源归属。
- Gateway 的链侧身份由 `[chain_anchor]` 配置：
  - `participant_id`；
  - `controller_did`（当前示例为 `did:web:gw.example.com`）；
  - `operator_key`（chain-account 的 sr25519 key）；
  - `participant_did_key`（Ed25519 participant key）；
  - `attestation_trust_root`（可选）。
- `chain-sdk` 的 `participant_did()` 返回 `controller_did`，anchor 的 `issuer_did` 由此产生。
  当前 base Gateway 没有一个等同于 `AimailClientId` 的“本地自举服务 DID”。

### 1.2 Advanced Gateway

- Advanced 是嵌入 base 服务的多系统实例。它当前也没有一个持久化的 `platform_id` 实体：
  - `system.id` 仍作为 bootstrap id 使用，并被用于 platform/admin key 的 `system_id`；
  - `platform` 目前主要是 API key scope（`scopes=[platform,...]`）和授权判断，不是独立表/
    独立 ID；
  - 真实业务系统在 `systems` 表中；`systems.id` 是资源归属键。
- 因此，“Advanced 一个实例是一个 platform id，下面有多个 system_id”目前是**产品目标模型**，
  还不是完整的持久化身份模型。要实现它，需要新增 platform 记录/ID，并定义 system 到
  platform 的归属；不能简单把当前 bootstrap `system.id` 当成平台身份而不讨论迁移。
- Advanced 同样只配置一个 `[chain_anchor]` 参与者；所有系统的锚 issuer 目前共用这个
  participant 的 `controller_did`。

### 1.3 chain-owner

- `[service]` 当前有：
  - `root_controller`：chain-owner 的链账户（SS58，sr25519），用于治理/root；
  - `admin_token_env`；
  - 没有独立的 service DID 字段。
- `[genesis]` 有 root controller 和若干 participant；participant 的 `controller_did` 当前
  被限定为 `did:web`（`chain-owner/crates/chain-owner-sdk/src/governance.rs`）。
- `[attestation]` 有一个独立的 G8 signer，其身份是 `did:key`；它可以由 seed env 或
  KeyVault 驱动（`chain-owner/services/centralized-chain/src/attestation.rs`）。
- chain-owner 的请求认证目前用 chain-account 的 sr25519 签名（`x-chain-signer: chain-account/SS58`）；
  participant 的 `controller_did` 和 chain-account 的 operator 是分开的。
- chain-owner 的 `create_anchor` 要求 `issuer_did` 等于提交参与者的 `controller_did`，
  并检查参与者角色、subject 类型、`authorized_domains` 和锚类型注册。
- 所以 chain-owner 当前已有“自举 did:key”的局部对象（G8 attestation signer），但它还没有被
  统一建模为 Service DID；root/participant 仍走 SS58 + `did:web` 的旧模型。

### 1.4 chain-sdk 的约束

- `chain-sdk` 的 participant identity 以 `controller_did`（文档中称为 `did:web`）为根；
  `participant_did_key` 是参与方 Ed25519 key，用于对 chain-owner 断言签名。
- `chain-owner-sdk` 的 participant 注册、controller DID 轮换和 `validate_controller_did` 当前
  要求 `did:web`。
- 因此，如果要把服务 DID 直接作为 chain-owner 的 `controller_did`/issuer，**必须同步修改
  chain-owner-sdk/chain-sdk/chain-owner 的身份模型**；这不是仅改 Gateway 能达到的。

## 2. 问题定义

需要同时解决的是四个不同概念，不能混在一个 ID 里：

1. **进程身份根**：这个服务进程是谁，拿什么私钥签名/证明自己。
2. **归属范围**：这个身份属于哪个系统、平台或服务。
3. **链账户/治理身份**：谁有权在 chain-owner 执行哪些治理/锚操作（当前为 SS58 operator、
   root、Issuer）。
4. **资源标识**：`system_id`、`platform_id` 等用于数据隔离和配额的对象 ID。

`AimailClientId` 是客户端宿主实例的进程身份；在广义“进程实例 DID”定义下，它属于
`ServiceKind::ClientHost`。但它不应被直接当作后端 Gateway/chain-owner 的服务身份使用，因为
两者的授权能力、注册方式、轮换语义不同。本稿后续使用狭义“Service DID”指后端服务身份；
同一个 client key 也不能同时充当后端服务 key。Service DID 通过第 2 层绑定到
`system_id`/`platform_id`/service；第 3 层需要保留链账户治理模型，至少在 M3 不强行合并。

## 3. 建议的概念模型

### 3.1 类型

建议新增共享概念（名称可以再讨论）：

```rust
pub enum ServiceKind {
    Gateway,                 // 基础版 Gateway
    GatewayAdvancedPlatform, // Advanced 实例的平台身份
    ChainOwner,
    // 未来其他系统服务进程
}

pub enum ServiceScope {
    System { system_id: String },
    Platform { platform_id: String },
    Service { service_id: String },
}

pub struct ServiceIdentity {
    pub service_did: String,      // 默认 did:key；规范 wire 值为裸 multibase
    pub kind: ServiceKind,
    pub scope: ServiceScope,
    pub key_ref: KeyRef,
    pub status: ServiceStatus,
}
```

- `ServiceDid` 是服务进程身份根，默认 Ed25519 `did:key`；是否在内部保存完整
  `did:key:`、对外使用裸值，建议与 `AimailClientId` 的最新约定一致：生成/保存/签名身份
  以裸 multibase 为规范值，需要做 did:key 公钥解析时再加默认前缀。
- 不要把 `service_did` 理解为 `system_id` 的哈希；它是独立密钥的公钥身份。`scope` 是把二者
  绑定起来的关系。
- `ServiceScope` 是**授权归属**：一个 Service DID 在一个时刻只拥有一个 active 主 scope：
  - 基础版：`System(system_id)`；
  - Advanced：`Platform(platform_id)`；
  - chain-owner：`Service(service_id)`。

### 3.2 与既有对象的关系

| 对象 | 作用 | 与服务 DID 的关系 |
|---|---|---|
| `AimailClientId` | 客户端宿主实例 DID | 与本稿狭义的后端 Service DID 角色不同；共享 DID/KeyVault 原语。按第二轮讨论的广义口径，可作为 `ServiceKind::ClientHost` |
| `system_id` | 资源隔离/配额/域名归属 | Base 的 ServiceScope；Advanced 的子资源 |
| `platform_id` | Advanced 部署/归属根 | Advanced 的 ServiceScope；系统归属它 |
| chain-account/operator | chain-owner 写入认证与治理 | 独立；不是 Service DID，也不应合并 |
| `controller_did` | 当前 chain-owner participant 的 DID 身份根 | 目标模型中应由 Service DID 承担，或做显式映射 |
| G8 attestation signer | chain-owner 读取证明的签名身份 | 建议由 chain-owner 的 Service DID 承担，或由 Service DID 明确授权 |
| `address_anchor` / `X-Aimail-Anchor` | 客户端本地拉取 witness | 与 Service DID 无关，不是链上锚 |

## 4. 归属模型建议

### 4.1 基础版 Gateway

```text
Gateway process
  service_did       = 启动时自举/加载的 did:key
  scope             = System(system_id)
  system_id         = 现有 <storage>/system.id
```

- 一个基础版实例只有一个 system 身份；
- 该系统的 Service DID 就是该实例的进程身份根；
- 不再用 `controller_did` 的 did:web 配置来决定它的“自举身份”；`controller_did` 可以保留为
  外部可解析的别名/兼容字段，但新身份以 Service DID 为主；
- 现有 `system.id` 继续作为 system_id 和资源归属；是否把它重命名为 `service.id` 由迁移方案决定。

### 4.2 Advanced Gateway

```text
Advanced process
  service_did       = 启动时自举/加载的 did:key
  scope             = Platform(platform_id)
  platform_id       = 新增、持久化的平台归属 ID
  systems           = 多个 system，每个通过 platform_id 归属本平台
  per-request system= 目标系统（资源授权作用域）
```

- Advanced 进程只有一个 Service DID，绑定 platform ID；不能为平台下的每个 system 各生成一个
  进程身份，否则会重新回到“多进程身份/多把根钥匙”的复杂状态。
- `system_id` 继续承担资源归属、配额、域名、地址、API key 的 `system_id` 等职责；它不等于
  平台进程身份。
- 如果未来需要“每个 system 对外是独立 trust principal”，再引入从平台 Service DID
  派生的 `SystemServiceDid` 或 delegation 凭证；这应作为显式扩展，不是 M3 的默认模型。
- Advanced 内嵌 base 的正确形态是：
  - base 不再自己读取 `system.id` 或 `[chain_anchor]` 来推导服务身份；
  - Advanced 在启动时构造平台级 `ServiceContext`，把 `ServiceIdentity` 注入 base 状态；
  - base 的某个 system 请求使用 `Platform(platform_id)` 下的目标 `system_id` 做资源授权；
  - base 当前直接使用 `participant_did()` 构造 anchor issuer 的地方，改为使用 ServiceContext
    的 `service_did`；
  - 这也意味着 `SystemStore`/`HttpState` 需要能提供 `PlatformId` 与目标 `SystemId`，而不是只提供
    一个“自有 system id”。

### 4.3 chain-owner

```text
chain-owner process
  service_did       = 启动时自举/加载的 did:key
  scope             = Service(chain-owner service_id)
  root_controller   = 现有 SS58 chain account，保留为治理 root
  attestation signer= 建议绑定/使用 service_did，或由 service_did 授权独立 attestation key
```

- chain-owner 的 `root_controller` 是链账户治理身份，不应强行变成 Service DID；
- chain-owner 的 Service DID 是进程身份/G8 服务证明身份，对应 `Service(service_id)`；
- 如果 chain-owner 自己的 Service DID 作为 G8 attestation signer，则 SDK 的
  `attestation_trust_root` 就是该 Service DID；如果保留独立 attestation key，则必须由 Service
  DID/治理明确授权并绑定。
- chain-owner 当前已有 `did:key` attestation signer，建议将其现有能力抽象进 ServiceIdentity，
  而不是再造一套密钥生命周期。

## 5. Base 与 Advanced 的统一实现方式

### 5.1 服务身份上下文

建议在 base Gateway 的核心状态增加一个抽象：

```rust
pub struct ServiceContext {
    pub identity: Arc<ServiceIdentity>, // service_did, kind, scope
    pub platform_id: Option<PlatformId>, // Advanced 有，Base 无
    pub target_system_id: Option<SystemId>, // 每次请求/操作的目标资源
}
```

Base 代码需要遵守：

- `service_did` 来自 `ServiceContext`，而不是从 `system_id` 或 `chain_anchor.controller_did`
  推导；
- `anchor issuer` 使用 `service_did`；
- `system_id` 只用于资源、配额、域名、地址和成员关系；
- Advanced 的 `ServiceContext` 中，`scope = Platform(platform_id)`，目标 system 来自 API key /
  路由/存储，必须校验它属于该平台；
- Base 的 `ServiceContext` 中，`scope = System(system_id)`，`target_system_id = Some(system_id)`。

### 5.2 平台数据模型

建议增加：

```text
platforms
  id                 TEXT PRIMARY KEY
  service_did        TEXT NOT NULL UNIQUE   -- 或由 service registry 映射
  status             TEXT
  created_at
  ...

systems
  id                 TEXT
  platform_id        TEXT NOT NULL          -- Advanced；基础版可为 NULL 或独立表
  ...
```

- Advanced：启动时加载/生成 `platform_id`；Service DID 绑定 `platform_id`；
- 基础版：不需要 `platform` 实体；Service DID 绑定 `system_id`；可把 base 看成 scope=System
  的退化模型；
- 系统创建、删除、迁移必须校验 `platform_id`，禁止普通 system key 把 system 移到别的平台；
- platform admin key 与 Service DID 的关系：
  - 现有 `platform` scope API key 是**管理/运营凭据**；
  - Service DID 是**进程身份/锚签发身份**；
  - 两者可以同时存在，但不要把 admin key 当成 Service DID，也不要让 Service DID 自动获得
    admin API 权限。

### 5.3 当前 `system.id` 的处理

两个可选路径：

1. **推荐（可讨论）**：Advanced 新增 `platform.id`（或 `service.id`），当前 `system.id` 作为
   legacy/bootstrap id 保留一段时间；启动时建立 `platform_id` → Service DID 的映射；资源表
   增加 `platform_id`。这样语义清楚，但需要迁移。
2. **最小改动**：把 Advanced 现有 `system.id` 解释为 platform_id，base 内嵌时不再创建第二个
   身份；语义上仍叫 `system.id` 会造成长期混淆，不建议作为最终模型。

因为当前没有正式生产部署，可以认真评估第 1 条；若选择第 2 条，至少应在 schema/文档中明确
“Advanced 的 bootstrap `system.id` 实际是 platform scope 的根 ID”。

## 6. chain-owner 接入问题

### 6.1 当前限制

- chain-owner participant 的 `controller_did` 当前只接受 `did:web`；
- chain-sdk 的 `participant_did()` 返回这个 `controller_did`；
- anchor 的 `issuer_did` 必须等于该 `controller_did`；
- 因此 Service DID 若为 `did:key`，**不能只是本地生成后写配置**，必须扩展 chain-owner/
  chain-owner-sdk 的 participant 身份模型。

### 6.2 两个可选方案

**方案 A：Service DID 直接作为 participant controller DID（目标方案）**

- 允许服务 participant 的 `controller_did` 为 `did:key`（或新增 `service_did` 并让它成为
  issuer）；
- 基础版：系统 Service DID 注册为 participant；Advanced：platform Service DID 注册为
  participant；chain-owner 自身 service DID 注册为服务身份；
- `create_anchor` 的 `issuer_did` 取 Service DID；
- 现有 `did:web` participant 可以作为 legacy participant 保留，但不能与新 Service DID
  混为同一 scope；
- 需要修改：
  - `chain-owner-sdk` 的 controller DID 校验/注册/轮换；
  - `chain-sdk` 的 participant config/resolution 文档与代码；
  - chain-owner participant/service registry；
  - anchor 读取/SDK 对 issuer 的预期。

**方案 B：保留 did:web controller，增加 Service DID 映射（过渡方案）**

- participant 仍使用 `did:web` controller；
- 新增 `service_did` 作为进程身份，用于 G8/服务注册/未来服务签名；
- anchor issuer 暂时仍为 controller DID；
- 优点：不改 chain-owner 参与方校验；缺点：存在两个身份根，且 anchor issuer 仍不是
  自举 Service DID，不满足“一个进程一个自举身份”的最终目标。

建议采用 **方案 A 作为目标**，把方案 B 作为过渡/兼容路径。无论选哪条，都需要明确
`service_did` 与旧 `controller_did`/`issuer_did` 的关系，不能靠隐式约定。

### 6.3 chain-owner 自身 service DID

- 增加 chain-owner 的 `service_id`（例如持久化的实例 ID）；
- 启动时加载/生成 Service DID，保存到 KeyVault/服务 keystore；
- 用该 Service DID 作为 G8 signer 或为其授权独立 attestation key；
- `root_controller` SS58 仍是 chain-owner 治理 root；Service DID 不替代它，也不替代
  `x-chain-signer` 的链账户认证；
- `[attestation]` 的 seed/KeyVault 配置与新 service DID 的关系需要定稿：
  - 推荐：G8 attestation 使用 Service DID（或由 Service DID 注册的专用 key），并由
    `attestation_trust_root` pin 住；
  - 密码学密钥可以使用现有 KeyVault 命名空间，不应与 operator key 或 participant-did key
    复用同一 seed，除非明确角色合并策略。

## 7. 自举、注册、备份与轮换

### 7.1 首次启动

1. 读取服务作用域 ID（Base: `system.id`；Advanced: `platform.id`；chain-owner: `service.id`）；
2. 读取服务 Service DID/key；不存在则生成 Ed25519 service key，保存 seed 和 key 元数据；
3. 记录 `service_did`、`service_kind`、`service_scope`；
4. 向 chain-owner（或治理方）注册 `service_did ↔ scope`：
   - 需要管理员/root/chain-owner 授权；
   - **自举不等于自动注册**，未注册的进程应拒绝签发/服务操作；
5. 后续启动校验本地 service DID 与注册记录一致；不一致 fail-closed，不自动生成新 DID。

### 7.2 密钥存储

- 服务 key 必须独立于：
  - `AimailClientId` 的 client key；
  - chain-operator key；
  - 参与方 `participant_did` key（除非明确设计为同 key）；
  - G8 attestation key（如选择独立）。
- 存储适配可以是：
  - Gateway 已有 `chain_anchor.key_vault_path` 的 KeyVault；
  - 通用文件 keystore：`AIMAIL_HOME/services/<service-id>/did/keys/`；
  - chain-owner 现有 KeyVault。
- 不论存储位置，ServiceIdentity 的抽象只暴露 load/generate/sign/public/DID；不要让业务代码
  直接读 seed。
- 服务身份 backup/restore 应与 client key backup 区分，恢复时校验 `service_did` 和 scope；
  丢失时通过治理重新注册，不得静默替换旧服务身份。

### 7.3 轮换与撤销

- Service DID 轮换必须通过显式治理/注册更新：
  - 迁移 anchor issuer/participant 映射；
  - 旧锚保留历史可验证；
  - 新锚使用新 Service DID；
  - 旧服务 DID 标记 revoked/inactive；
- 不允许进程重启自动生成新 DID；不允许同一 scope 同时拥有未声明的两个 active Service DID
  （除非在 HA 模型中显式允许）。

### 7.4 HA/多副本

- “每个服务进程一个 DID”在单实例下清晰；在 HA 下有两种模型：
  1. **一个 scope 共享一个 Service DID/key**：所有副本通过安全密钥存储使用同一身份，最简单，
     但需要共享密钥管理；
  2. **每个副本一个 Service DID**：registry 允许一个 scope 多个 service DID，签发/审计需区分
     实例。
- 需要先确定目标。建议 M3/初始实现按“一个归属范围一个 Service DID”设计，HA 后续通过共享
  key 或显式多实例注册扩展；不要让每次重启随机换 DID。

## 8. 抽象边界建议

建议拆成两层：

1. **通用 Service DID 原语**（可被多个服务复用）：
   - Ed25519 生成/加载；did:key 编码；签名；公钥；
   - 密钥存储适配（文件/KeyVault）；
   - 备份/恢复和错误类型；
   - 不包含 AIMail 的 system/platform 业务概念。
   - 放置位置需跨仓评估：可以进入共享 DID/keyvault crate，或新建一个很小的共享 crate；
     如果放在 aimail 仓，chain-owner 会产生反向依赖，不推荐。
2. **AIMail/服务归属层**：
   - `ServiceKind`、`ServiceScope`、`platform_id`/`system_id` 映射；
   - 服务注册、anchor issuer、G8 signer、admin/治理关系；
   - 放在 aimail/chain-owner 各自的域内，或由 chain-owner 提供 registry API。

这样 base Gateway、Advanced Gateway、chain-owner 使用相同密钥/DID原语，但不把 AIMail 的
system/platform 语义硬塞进通用 DID 层。

## 9. 建议的决策顺序

1. Service DID 是否采用 `did:key`（建议是）以及是否继续允许 `did:web` controller；
2. Service DID 是否成为 chain-owner participant controller/issuer（建议目标方案 A）；
3. Advanced 的 `platform_id` 是新 ID 还是复用 bootstrap `system.id`（建议新增/明确迁移）；
4. 一个进程/scope 一个 Service DID，还是系统级子 DID（建议先一个）；
5. G8 attestation signer 与 Service DID 是否同 key（建议同 key；若需独立轮换再拆分）；
6. HA 的 Service DID 共享模型；
7. base/advanced/chain-owner 的迁移窗口和旧 `did:web` 兼容策略。

建议按以下阶段推进：

- **阶段 0**：确认以上 1–6 的决策，尤其是 chain-owner participant 是否接受 `did:key`。
- **阶段 1**：实现通用 Service DID 原语/keystore 与 `ServiceIdentity` 抽象；不改变现有
  anchor/issuer 行为。
- **阶段 2**：base Gateway 接入 system scope Service DID；增加启动校验、注册、备份/恢复。
- **阶段 3**：Advanced 增加 platform ID/service scope；重构 base 注入 `ServiceContext`，不
  再按 system_id 推导进程身份；用 platform Service DID 作为 issuer。
- **阶段 4**：chain-owner 接入自身 Service DID（G8 signer/registry），并允许/迁移 service
  participant 的 `did:key` controller。
- **阶段 5**：锚 issuer 切换与旧 `did:web` issuer 的兼容窗口；HA/多副本注册模型。

## 10. 风险与需要避免的误区

- **不要把 `AimailClientId` 或 client key 拿来当服务 DID**：两者归属、审计、备份和轮换语义
  不同。
- **不要把 `platform` API key 当 Service DID**：admin key 是运营凭据，Service DID 是进程身份/
  锚签发身份；两者不能互相替代。
- **不要在 Advanced 每个 system 再生成一个进程身份**：这会重复 base 的身份模型，并破坏
  “一个 Advanced 实例是平台身份”的目标；除非明确引入 system-level 子身份。
- **不要在启动时丢失 key 后静默生成新 DID**：这相当于静默换 issuer，必须走恢复/治理轮换。
- **不要靠 Service DID 自动获得 scope 权限**：必须先验证 scope 归属和注册记录；自举只产生
  身份，不产生授权。
- **不要直接废弃 did:web 而破坏存量锚**：旧 anchor 的 `issuer_did` 仍指向旧
  `controller_did`；需要兼容读取窗口或迁移策略。
- **不要把 chain-account/operator key 与 Service DID 混用**：chain-owner 的 operator/root 是
  治理和链写入认证，Service DID 是服务身份；建议至少区分用途和存储。
- **考虑 chain-owner 自身的治理角色**：chain-owner 的 Service DID 不是 root_controller 的
  替代品；它需要单独注册/授权，且 G8 trust root 的变更需要客户/其他服务更新 pin。

## 11. 待讨论问题

1. `platform_id` 的来源和迁移：新增持久化 ID，还是把当前 `system.id` 解释为 platform ID？
2. chain-owner 是否允许 participant `controller_did` 为 `did:key`，还是新增 `service_did`
   并通过映射保留 did:web controller？
3. 基础版和 Advanced 的 Service DID 是否作为 anchor `issuer_did`（目标方案 A），还是先在
   过渡期只用于 G8/服务注册？
4. G8 attestation signer 是否就是 Service DID，还是独立 attestation key 由 Service DID
   授权？
5. 是否需要 per-system 的子 DID；如果需要，采用派生 key 还是 delegation？
6. 一个 scope 是否允许多个 active Service DID（HA/多副本）；密钥如何共享和轮换？
7. 旧 did:web issuer/participant 和旧锚在切换后的验证窗口、撤销和审计策略。
8. 通用 Service DID 原语放在哪里：共享 crate、did-sdk，还是各自实现同协议？

## 12. 结论

建议把服务进程身份统一为“一个进程/归属范围的 Service DID”，并以 `ServiceScope` 显式绑定：

```text
Base Gateway       → System(system_id)
Advanced Gateway   → Platform(platform_id)，systems 为子资源
Chain-owner        → Service(service_id)
```

base 与 Advanced 共用的 base 代码必须通过 `ServiceContext` 使用 service DID 和 scope，不能再
从 `system_id` 推导进程身份。chain-owner 的 Service DID 应与当前 G8 attestation/身份能力
整合，但保留 SS58 root/operator 治理边界。

目标实现需要 chain-owner participant 接受服务 DID（推荐从 did:key 开始），并新增 platform/
service 归属记录；在正式决策前，应先确认第 11 节的问题，尤其是 chain-owner 的 did:key
controller 支持和 Advanced platform ID 的迁移方式。
