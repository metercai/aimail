# AimailClientId 拆分为稳定 ClientID + ClientDID 的影响评估

日期：2026-12-17  
状态：影响评估；后续已决定**不拆分**，保持现有 `AimailClientId = did`；本轮没有修改客户端实现。  

假设：讨论的是新增一个**稳定、非 DID 的 `AimailClientId`**，并增加独立的
`AimailClientDID`（did:key）；不是简单把现有 DID 字段改名。若只是改名，影响面会小很多，
也不涉及下面的身份模型变化。

## 0. 结论

这是一次**客户端身份模型变更**，不是常规重构。需要同时改动：

- 本地 key 目录、selector/current 指针和备份格式；
- client ID/DID 的注册和客户端认证；
- 激活、join、Client Rebind、leave 和成员关系；
- Gateway 数据模型、API 头、签名 preimage；
- SDK/FFI、宿主集成、测试向量和验收证据。

当前 `AimailClientId = 裸 did:key` 的自证模型会被改变：如果 ClientID 不再由私钥推导，
Gateway 和 SDK 需要额外的 ClientID ↔ ClientDID 绑定/委托关系。这样可以获得稳定 ClientID
和更简单的密钥轮换，但引入注册表、撤销、首次绑定和恢复问题。

建议把它作为**独立协议版本/项目**评估，不与 ServiceID/ServiceDID 的基础实现捆绑实施。
Client DID 变更场景清单见 [Client DID 变更场景评估](aimail-client-did-change-scenarios.md)；
已决定不拆分，保持当前实现。

## 1. 当前模型（用于对照）

当前实现中：

```text
AimailClientId = 裸 did:key（默认方法 did:key，线上省略前缀）

AIMAIL_HOME/clients/<AimailClientId>/did/keys/
  primary.json
  <key-ref>/seed
  <key-ref>/meta.json

AIMAIL_HOME/clients/current
AIMAIL_HOME/clients/.hosts/<selector-hash>
```

- Client key 由本地生成；
- `ensure_client_identity` 从 client key 推导 did:key，该 DID 就是 Client ID；
- `X-Aimail-Client-Id` 直接携带该 did:key；
- Gateway 由 header 中的 DID 验证 client key 签名，不需要单独的 ClientID→DID registry；
- `AIMail-ClientJoin-v1` 的 preimage 包含 Client ID；
- `AIMail-ClientSig-v1` 的 preimage 包含 Client ID；
- `Aimail-ClientRebind-v1` 将旧 ClientID 的成员关系迁移到新 ClientID；
- 成员表 `aimail_client_addresses` 以 ClientID 为主键字段；
- SDK/FFI 和宿主调用方都把这个值叫 AgentSystemId/AimailClientId。

## 2. 目标模型

```text
稳定 AimailClientId（非 DID，例如 client-...，具体格式待定）
  │
  ├── ClientDID A（did:key，当前客户端 key）
  └── ClientDID B（轮换后的客户端 key，或另一个设备/实例）
```

- ClientID 不随客户端私钥变化；
- ClientDID 由客户端 key 派生；ClientID 到 ClientDID 有注册/委托关系；
- 客户端签名用 ClientDID，授权和成员关系归属用 ClientID；
- 客户端 key 轮换可以保留 ClientID；成员关系是否仍要迁移取决于产品语义；
- Gateway 与 SDK 都需要解析“当前 ClientID 的 active ClientDID”。

这和 ServiceID + ServiceDID 同构，但客户端多出“本地宿主实例”和“每 host 唯一”的要求，需要
明确定义 ClientID 的生成/持久化方式，以及它是否存在全局 registry。

## 3. 具体影响面

### 3.1 本地身份和密钥存储

| 项目 | 当前 | 拆分后 |
|---|---|---|
| 顶层目录 | `clients/<did>/did/keys` | 建议 `clients/<client-id>/did/keys` |
| 身份元数据 | 目录名即 DID，client key 推导 | 需要 `client.json`/registry 保存 ClientID 和当前 ClientDID |
| `current` | 存当前 Client DID | 可能存 ClientID 或同时保存 ID/DID，需要定契约 |
| selector 指针 | 指向 Client DID | 指向 ClientID 的 current ClientDID/记录 |
| key 目录验证 | 从 key 推导 DID 并与目录名比较 | 校验 key 的 DID 是否是该 ClientID 的 active ClientDID |
| 备份 | 以 Client DID 命名/校验 | 同时备份/校验 ClientID、ClientDID、active 关系和 key |
| 选择器缓存 | 缓存 Client DID | 缓存 ClientID/ClientDID 对，或 ClientIdentity |

涉及代码：

- `rust/crates/aimail-store/src/client.rs`：`ensure_client_identity`、目录/current/selector、
  `client_join_proof`、`client_rebind_proof`、`client_sign`；
- `rust/crates/aimail-store/src/client_backup.rs`：bundle 的 client ID/path 校验；
- `rust/crates/aimail-client/src/bind.rs`、`client_rebind.rs`、`client_leave.rs`、
  `mail_rotation.rs`、`key_encryption.rs`、`status.rs`；
- Rust FFI bindings、Python/TS 的 host identity/control wrappers。

### 3.2 协议头与签名

当前：

```text
X-Aimail-Client-Id: <did:key>
```

拆分后，header 中的 DID 不再能唯一确定稳定 ClientID，且 ClientID 不再能直接提供公钥。
需要定义例如：

```text
X-Aimail-Client-Id:  <稳定 ClientID>
X-Aimail-Client-Did: <当前 ClientDID，did:key>
```

或使用一个 Service/Client Delegation/registry URL。无论选择哪种，都需要同步改：

- `AIMail-ClientSig-v1` 的签名输入：至少包含 ClientID、ClientDID、method、path、
  timestamp、nonce、body hash、membership hash、anchor hash；
- `AIMail-ClientJoin-v1`：ClientID 与 ClientDID 都要进入 proof，激活时绑定；
- `AIMail-ClientRebind-v1`：需要决定“key rotation”与“ClientID membership transfer”是否
  仍是同一操作；
- Gateway `client_auth_layer`：不能用 ClientID 直接派生公钥；必须查 active ClientDID。
- `client_auth_layer` 的 `ClientPrincipal`：需要同时携带稳定 ClientID 和验证通过的
  ClientDID（以及 delegate/epoch）。
- 客户端拉取的 `X-Aimail-Client-Id`、client signature、leave/rebind 请求都要更新。

**协议版本/向量**：现有 join/rebind/client-signature 测试向量都绑定 ClientID=DID，需要
新版本；旧客户端/新 Gateway 或新客户端/旧 Gateway 的兼容策略必须单独设计。

### 3.3 激活和成员关系

- `POST /api/v1/activate-address-code` / 兼容路径当前以 header 的 ClientID（DID）作为
  地址成员 owner；拆分后应绑定稳定 ClientID，并把 ClientDID 作为 proof/active key。
- `aimail_client_addresses.aimail_client_id` 应继续存稳定 ClientID，不应改存 ClientDID；
  这样服务归属不随 key 轮换变化。
- 可能需要新增：

```text
aimail_clients
  aimail_client_id (stable)
  current_client_did / status / created_at / ...
```

以及 ClientDID 注册/轮换/撤销历史。若每个 Gateway 独立维护，还要考虑多个 Gateway 之间
ClientID→DID 的一致性。

- Client Rebind 的现有语义是把旧 ClientID 的成员关系迁移到新 ClientID；
  拆分后：
  - **同一 ClientID 换 key**：可变成 ClientDID 轮换，不一定需要迁移成员行；
  - **把成员关系交给另一个 ClientID**：仍是业务/所有权迁移，需要单独接口；
  - 两个操作不应继续混在同一个 `Aimail-ClientRebind-v1` 语义里。
- `client_leave`、`admin remove`、`aimail_client_leaves`/`rebinds` 审计表中的 ClientID
  语义需要明确：稳定 ID 还是当前 DID。

### 3.4 Gateway/Advanced 端

需要改动：

- `aimail-gateway/src/core/client.rs`：client join/rebind/signature preimages；
- `aimail-gateway/src/core/api/auth.rs`：Client auth principal、DID 解析和验证；
- `aimail-gateway/src/core/api/activation.rs`：激活和 owner guard；
- `aimail-gateway/src/core/api/http.rs`：client rebind/leave/admin remove；
- `aimail-gateway/src/core/storage.rs`：`aimail_client_addresses`、`aimail_client_*` 审计、
  client registry/table；
- `aimail-advanced/src/advanced/api/address.rs`：advanced 激活绑定；
- 相关测试：`tests/v4_gateway_anchor.rs`、client auth/rebind/activation/leave 测试。

当前 `canonical_client_id` 只做 did:key 归一化；拆分后必须增加对稳定 ClientID 的解析、
ClientID→DID 查找和 key rotation/delegation 逻辑。

### 3.5 SDK/FFI/宿主

当前 `getAgentSystemId` / `ensure_client_identity` 返回的是一个 Client DID；拆分后需要明确
返回类型：

```text
ClientIdentity { client_id, client_did, key_ref? }
```

影响：

- Rust `ensure_client_identity` / `client_rebind` / `client_leave` 返回值和参数；
- FFI Python/Node 函数签名/JSON 字段；
- Python `agent_system_id.py` / `client_control.py`；
- TS `agent-system-id.ts` / `client-control.ts`；
- pull service 使用的 ClientID/ClientDID header 和签名；
- `client_proof_*`、client signature、Client Rebind/leave 包装；
- 宿主 `agent_system_id` / `X-Aimail-Client-Id` 调用方；
- Python/TS L0 测试、宿主集成、文档和证据。

还有 host 语义问题：当前 selector 用来选择 Client key；拆分后 selector 应选择稳定
ClientID，还是选择 ClientDID？ClientID 的生成/持久化必须明确（随机 UUID、host ID、
还是现有 selector 记录），否则不同进程/重启可能生成不同 ClientID。

### 3.6 安全与信任变化

- 当前 ClientID 是自证明的 did:key；拆分后 Gateway 必须信任一个 ClientID→ClientDID
  的映射，不能仅凭 ClientID 验证公钥；
- 需要定义 ClientDID 注册/首次绑定、轮换、撤销、恢复；
- 要防止新的 ClientDID 抢占已有 ClientID，以及 ClientID 在未授权情况下被迁移；
- 客户端 key 丢失/恢复、ClientID 继承、多设备同 ClientID 的策略都需要评审；
- 需要明确 ClientID 是否全局唯一、是否跨 Gateway 共享；否则同一 ClientID 在不同 Gateway
  上可能对应不同 key/所有者；
- 这会增加类似服务身份注册的复杂性；如果 ClientID 只是本地 host 标识，其价值与成本需要
  单独评估。

### 3.7 Client Rebind 与迁移语义

当前 `Aimail-ClientRebind-v1`：

- 旧 ClientID/新 ClientID；
- old/new client key proof；
- membership hash/system IDs；
- platform approval for multi-system；
- 事务移动成员关系。

拆分后必须决定：

- 是否保留现有 Client Rebind 作为“成员关系转移/所有权转移”；
- 新增 ClientDID rotation 作为“同一 ClientID 更换 key”；
- 还是把现有 Rebind 拆成两个 API；
- HA/服务绑定迁移与 Client Rebind 的关系；
- 旧现有调用方/FFI/API 兼容。

这不是局部代码修改，而是客户端身份生命周期设计变更。

### 3.8 迁移与兼容

如果当前已有历史客户端数据：

- 旧 ClientID 是 did:key；新稳定 ClientID 需要映射/生成；
- 需要从旧 DID 推导/创建稳定 ClientID，迁移 `clients` 目录、current/selector、成员表、
  备份和 SDK binding；
- 旧客户端 DID 仍可作为 ClientDID 保存/验证；
- 新旧协议头和 proof 版本需要双轨或一次性切换；
- 无正式生产部署时可以 clean cut，但仍需更新全部测试/证据/宿主集成。

当前没有正式生产部署，这降低了生产数据迁移风险，但不降低协议/SDK/测试改动量。

## 4. 与 ServiceID/ServiceDID 的关系

如果 Service 模型采用稳定 ServiceID + ServiceDID，而客户端也拆成稳定 ClientID + ClientDID，
两者在概念上同构：

```text
ServiceID  ── ServiceDID（实例/委托）
ClientID   ── ClientDID（客户端 host）
```

好处：

- 服务与客户端都有稳定授权主体和可轮换签名身份；
- HA/ServiceBinding 可以引用稳定 ClientID，不依赖具体 ClientDID；
- 客户端 key 轮换不影响成员所有者/API 资源归属。

代价：

- 客户端当前自举 DID 的简单性被替换成 ClientID registry/映射；
- 需要新的客户端身份注册/委托和恢复策略；
- 协议、SDK、Gateway 改动大；
- 需要决定 ClientID 的生成/全局唯一性/跨 Gateway 同步。

## 5. 建议

1. **先不把 ClientID/DID 拆分与 ServiceID/ServiceDID 实施捆绑**。Service 端可以先独立
   落地稳定 ServiceID + delegation；客户端保持当前 `AimailClientId = did`，除非有明确的
   稳定 ClientID 产品需求。
2. 如果要对齐 HA/服务绑定，先引入独立的 **ClientServiceBinding**（客户端与服务/实例的
   绑定）即可，不必先改 ClientID 的 DID 语义。
3. 如果决定拆分成 ClientID + ClientDID，则作为独立协议版本（建议 v2/新 ADR），先定义：
   - ClientID 生成和持久化；
   - ClientID↔ClientDID 注册/委托/索引；
   - Key rotation 与 membership transfer 分开；
   - header/proof 版本和旧数据/兼容；
   - Gateway、SDK、FFI、测试、备份迁移。
4. 验收时至少覆盖：首次绑定、key rotation、ClientID 抢占防护、删除/撤销、跨 Gateway
   一致性、HA bindings、备份恢复和旧/新协议负例。

## 6. 需要评估的代码文件

- `rust/crates/aimail-store/src/client.rs`
- `rust/crates/aimail-store/src/client_backup.rs`
- `rust/crates/aimail-client/src/{bind.rs, client_rebind.rs, client_leave.rs, mail_rotation.rs, key_encryption.rs, status.rs}`
- `rust/crates/aimail-transport/src/service.rs`
- `aimail-gateway/src/core/{client.rs, storage.rs, api/auth.rs, api/activation.rs, api/http.rs}`
- `aimail-advanced/src/advanced/api/address.rs`
- Rust FFI bindings（Python/Node）
- `pysdk/aimail/com/{agent_system_id.py, client_control.py, pull_client.py, ...}`
- `tssdk/packages/agent-aimail/src/com/{agent-system-id.ts, client-control.ts, ...}`
- `tests/L0`、Gateway v4/auth/client 测试、All evidence/vectors

本轮没有改动这些文件；本评估只描述影响和改动范围。
