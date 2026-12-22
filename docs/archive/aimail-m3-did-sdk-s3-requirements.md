# AIMail M3 / did-sdk S3：D3 定位修正与 SDK-first 接口需求

状态：需求草案（2026-12-15）。
决策：**D3**：did-sdk 是面向 SDK/client 的**单一基础 SDK**，不区分 did-sdk-client / did-sdk-server；
`chain-sdk` 是面向服务侧的 SDK，也是 did-sdk 的超集，`did:web`/服务侧能力在 chain-sdk。
**D4 = S3**：AIMail 用户侧 DID/签名/代码归位到 did-sdk。
相关：[M3 执行计划](aimail-m3-execution-plan.md)、[SDK 分层审计](aimail-m3-sdk-layer-alignment.md)、
[规范验证门](aimail-m3-sdk-spec-validation.md)。did-sdk 目标契约在
`did-sdk/docs/DidSdk-Interface-Contract.md`。

## 1. 结论

- AIMail 当前**没有**按 did-sdk 契约使用 did-sdk，也没有使用 VC wallet / selective disclosure；
  用户侧身份路径直接依赖 did-sdk 仓库的 `keyvault-core`。
- 这不是误用，而是 M2 的显式简化裁决：**D-6** 只用上游原语、邮件/锚定字节留
  `aimail-protocol`，并用 AIMail 自己的地址 Keystore；**D-13/D-17** 让 did-sdk 退出邮件层。
- 但按 M3 的目标分层，这仍是**接口债务**：SDK 是 DID 的主要使用方，不能用“只拿原语”替代
  DID methods + VC wallet + selective-disclosure 的核心界面。
- **D3 的定位修正**：did-sdk 不应有 Client/Server 两种运行模式，也不应有 `did:web`；
  `did:web`、服务参与方、服务侧 VC 组装等属于 chain-sdk 的超集扩展。did-sdk 自身必须覆盖
  DID methods（did:key/did:peer）、VC wallet、selective disclosure，以及 **VC holding/verification**。
- **S3 范围**：把 AIMail 的 DID/密钥/签名/验证/VC/SD 用户侧代码迁入 did-sdk，并补齐 SDK-first
  的接口；邮件/锚定 **preimage、信封、协议字节**仍归 `aimail-protocol`。AIMail 的地址/用途/
  primary/历史策略仍由 AIMail 持有（did-sdk 只提供通用 DID/密钥原语与句柄）。
- AIMail 用户侧 crates 不再直接依赖 `keyvault-core`（包括 `aimail-protocol` 的纯哈希用法，
  统一经 did-sdk crypto facade）；`keyvault-core` 仍是 did-sdk 的内部依赖。
- 本稿确定：AIMail 的地址目录布局/`primary`/历史策略继续由 AIMail 的 `KeyVault` 实现持有；
  did-sdk 只定义注入接口和通用 DID/密钥操作。
- **M3 以全新安装为前提**：不保留 M1/M2 的密钥、签名、锚、客户端、HMAC 或数据库状态兼容；
  did-sdk-client/server 绑定、旧 API 名与模式直接删除/重写。

## 2. 为什么没有遵守 did-sdk 契约

证据：

| 事实 | 证据 |
|---|---|
| M2 显式选择只依赖 did-sdk 的 `keyvault-core` | `aimail-m2-execution-plan.md` §2.5 **D-6**、M2.2 实现条目（约 L191、L365-L368） |
| M1 裁决 did-sdk 必须退出邮件层，邮件/锚点字节归 AIMail | `aimail-core-rust-design.md` **D-13/D-17**（约 L1028-L1032） |
| AIMail 不用 did-sdk 的 `FileKeystore`：密码、async、`chain-account/participant-did/client-did` 命名空间和 `index.json` 与 AIMail 冻结布局/无密码 UX 不兼容 | M2.2 实现条目（约 L368） |
| `rotate` 由 AIMail 自己的 primary 指针完成，不靠 keyvault | `aimail-core-rust-design.md` **D-18** |
| 用户侧身份代码直接 import `keyvault_core` | `rust/crates/aimail-store/src/keystore.rs`、`aimail-engine/src/verify.rs`、`aimail-protocol/src/anchor.rs` |
| 没有 did-sdk crate / VC wallet / SD 调用 | `rust/Cargo.toml` 只有 `keyvault-core`；`Cargo.lock` 无 `name = "did-sdk"`；见 D4 审计 |
| did-sdk 的旧 Client 只有单个 active DID/key，`generate_did_key` 会切换 active；不能按 DID 选 signer | `did-sdk/src/lib.rs:350-354`（`active_key`）、`:391-395`（`generate_did_key`） |
| did-sdk 从 `KeyId` 派生 did:key，要求 `did_key_<multibase>` 形式 | `did-sdk/src/lib.rs:914-920`（`did_from_key_id`）；与 AIMail `did/keys/<keyid>` 的 keyid 不兼容 |
| did-sdk 的契约允许注入 `KeyVault`，但 AIMail 没有实现它 | `DidSdk-Interface-Contract.md` 旧版 §5.3 与 §7 |

根因归纳：

1. M2 把 did-sdk 当“密码学原语仓库”，而不是用户侧 DID 层；只引用 `keyvault-core` 可避免
   当时 0.2.1 的邮件层，也绕开了 FileKeystore 的 UX/布局不兼容。
2. AIMail 当时需要的是**一个地址多个 purpose/多个 DID、可显式选 signer、换 primary 留历史**；
   旧 did-sdk Client 只有单个 active DID/key，且 DID 由 key id 反推，嵌入 AIMail 的密钥目录
   需要额外适配。
3. M2/M3 的 AIMail 用户流程不需要 VC/VP，所以 VC wallet/SD 没有被使用或验收；这并不等于
   它们不属于核心契约。
4. did-sdk 自己的旧契约还保留了 Client/Server 两种模式、did:web 和 Centralized backend，
   与“服务侧由 chain-sdk 做超集”的定位冲突；这部分也必须在 D3 下收口。

## 3. 场景矩阵（SDK 优先，GW 部分）

优先级 P0 = did-sdk/chain-sdk 核心契约必须覆盖；P1 = AIMail M3 可不走其业务；
P2 = 后续。

### 3.1 did-sdk（基础 SDK；适用于 SDK/client）

| ID | 场景 | 优先级 | 当前 | did-sdk 目标 |
|---|---|---|---|---|
| SDK-1 | 为地址生成 did:key（mail-signing/api-access 等；一实例多 DID） | P0 | AIMail 自己用 keyvault 原语 | 一实例多 DID；AIMail 只保存地址与句柄映射 |
| SDK-2 | 显式选 DID 签名任意 preimage（邮件/HTTP），用户确认 | P0 | 直接 `sign_with_seed` | 按 DID 签名；保留 `SigningContext` + host confirmation |
| SDK-3 | 轮换 primary，轮换前的 key 保留验证历史 | P0 | AIMail primary/KeyMeta | did-sdk 提供 key/DID 列表与历史句柄；地址级政策仍在 AIMail |
| SDK-4 | 主机提供无密码/自定义布局的 `KeyVault` | P0 | AIMail 自定义 FileKeystore | 将 `KeyVault` 注入列为正式基础 SDK 路径；FileKeystore 只作 POC |
| SDK-5 | 导入/挂接已存在的 AIMail did:key/keyid | P0 | 无 | 支持“挂接已有 key id → did:key”，不能只从新生成的 KeyId 反推 |
| SDK-6 | Offline did:key/did:peer 解析、验签 | P0 | 自己调 keyvault 验签 | did-sdk 提供 DID 级验签；did:web 不在 did-sdk |
| SDK-7 | VC wallet：create/store/present、selective disclosure VP | P1（契约必须覆盖） | 未使用 | did-sdk 提供并回归；AIMail M3 不新增 VC 业务流 |
| SDK-8 | **VC holding/verification**（含 VP/SD 校验） | P0 契约（AIMail 可按需使用） | 当前只见于旧 Server，Client 没有 | did-sdk 基础 SDK 提供 `verify_vc`/`verify_vp`；覆盖其支持的 DID methods |
| SDK-9 | 用户侧发出 `IssueAuthorization` / `DelegationAuthorization` | P1 | did-sdk 有，AIMail 未用 | 保留为用户侧签名 helper；不提交锚、不访问链 |

### 3.2 chain-sdk（服务侧 SDK；did-sdk 的超集）

| ID | 场景 | 优先级 | 目标 |
|---|---|---|---|
| GW-1 | 解析 did:key/did:web、验证 DID 签名 | P0 | chain-sdk 在 did-sdk 基础上增加 did:web |
| GW-2 | VC/VP 与 selective disclosure 验证，含 did:web issuer | P0 | chain-sdk 服务侧扩展；did:key/peer 继承 did-sdk |
| GW-3 | service did:web 签名、参与方断言、did:web issuance | P0 | chain-sdk 服务侧（旧 did-sdk Server 能力迁入） |
| GW-4 | 服务侧 VC 组装 / 发行 | P0 | chain-sdk 服务侧（`assemble_vc_with_proof` 等） |
| GW-5 | 锚定/参与方/链上 DID/事件 | P0 | chain-sdk（已有） |
| GW-6 | 用户私钥不进入 GW、不进入 chain-sdk 服务签名字段 | P0 | 保持严格禁止 |

**SDK-first 结论**：D3 后，did-sdk 是唯一的用户侧 DID/VC/SD 基础 SDK；chain-sdk 是它的
服务侧超集。S3 的核心改动是 `DidSdk` 的“多 DID/显式 signer/已有密钥挂接/主机 KeyVault/VC
verification”，以及把 Client/Server 分裂、did:web/服务 profile 从 did-sdk 移除；不是把邮件字节
塞入 did-sdk。`aimail-protocol` 继续拥有邮件/锚定字节。

## 4. S3 目标接口（草案；实现前经 M3.0a 验证）

> 名称是接口契约草案；必须保持现有 VC/SD 线格式和 DelegationAuthorization 等线格式兼容。
> `did-sdk-client`/`did-sdk-server` 两个产物在目标中移除。

```rust
pub struct LocalDid {
    pub did: String,
    pub key_id: KeyId,             // KeyVault 的身份；不要求 = did:key 的 multibase
    pub label: Option<String>,     // 宿主语义；did-sdk 不解释 email/address
}

pub struct DidSdk { /* 单一基础 SDK；无 Client/Server 泛型 */ }

impl DidSdk {
    pub fn list_local_dids(&self) -> Vec<LocalDid>;
    pub fn attach_did_key(&self, did: &str, key_id: KeyId, label: Option<String>)
        -> Result<LocalDid, DidSdkError>;              // SDK-1/5
    pub fn set_active_did(&self, did: &str) -> Result<(), DidSdkError>;
    pub async fn sign_with_did(
        &self, did: &str, message: &[u8], ctx: SigningContext,
    ) -> Result<Signature, DidSdkError>;               // SDK-2
    pub async fn verify_with_did(
        &self, did: &str, message: &[u8], signature: &[u8],
    ) -> Result<bool, DidSdkError>;                    // SDK-6
    pub fn generate_did_key_with_label(&self, label: Option<&str>)
        -> Result<LocalDid, DidSdkError>;              // SDK-1
    pub async fn verify_vc(&self, vc: &VerifiableCredential)
        -> Result<VcVerificationResult, DidSdkError>;   // SDK-8
    pub async fn verify_vp(&self, vp: &VerifiablePresentation, expected_challenge: &str)
        -> Result<VpVerificationResult, DidSdkError>;   // SDK-8
}
```

补充点：

- `KeyVault` 注入是正式路径；`FileKeystore` 只是 POC。最终构造接口为 `build_did_sdk`、`build_did_sdk_with_vault`、`build_did_sdk_with_vault_and_resolver`（resolver 为 did:web/chain 扩展）。
- `KeyId` 与 did:key 的映射不能只靠 `did_from_key_id` 反推；必须支持**挂接已有 keyid**，
  否则主机持久化密钥无法在重启/切换后复用。
- `label`/`purpose` 是宿主的通用标签，did-sdk 不解释“邮件地址”。AIMail 的 `KeyPurpose`
  仍在 AIMail 层，映射到 label/索引。
- `sign_with_did` 保留 `SigningContext` 和用户确认；AIMail 的发送/HTTPSig 调用必须走这条路径。
- **VC holding/verification 是 did-sdk 基础能力**：did-sdk 基础 SDK 必须有 `verify_vc`/`verify_vp`；
  覆盖 did-sdk 内建 resolver 的方法（did:key/did:peer），并可通过 host/chain-sdk 注入的
  DID resolver 扩展到 did:web/chain；did-sdk 本身不实现 did:web。
- AIMail M3 不把 EmailBinding/锚记录改成 VC；did-sdk 的 VC wallet/SD 保持现有能力。
- did-sdk 提供最小的 crypto facade（Ed25519 sign/verify、did:key encode/decode、BLAKE2b256）；
  AIMail 用户侧 crates（含 `aimail-protocol`）统一经它使用原语，原始规范字节仍归 `aimail-protocol`。

## 5. 版本、交付与验收

- 目标版本：did-sdk **0.3.0（尚未打 tag）**；统一基础 SDK，服务侧 did:web/服务能力由
  chain-sdk **v0.2.0** 提供；chain-owner **v0.2.0** 不变。
- M3.0a 增加 D3/S3 场景向量/编译验证；M3.0c 实现 did-sdk 统一基础 SDK + AIMail 切换；
  M3.0d 实现 chain-sdk 服务侧超集（did:web、participant/service signing、服务 VC 组装）。
- 验收负例：错误 DID/key、未确认签名、无权限 KeyVault、轮换历史、无法挂载主机已有 key、
  GW 端持有/尝试使用用户私钥、跨仓库多版本 keyvault 重复、did-sdk 中残留 did:web/Server。

## 6. 已关闭项（本轮定稿）

1. **绑定不做迁移**：M1/M2 尚未对外正式生产，没有外部安装用户。`did-sdk-client`/
   `did-sdk-server` 的 Python/Node 绑定直接按新边界重写覆盖：基础绑定归 did-sdk，服务绑定归
   chain-sdk；不保留旧模式兼容别名，不需要迁移脚本。
2. **工厂命名定稿**：`build_did_sdk`、`build_did_sdk_with_vault`、
   `build_did_sdk_with_vault_and_resolver`。这是 Rust 构造 API 命名，不影响线格式、存储或密钥
   格式；影响仅限 Rust API 和绑定生成代码。
3. `did-sdk-client`/`did-sdk-server` 产物、`DidSdk<Client>/<Server>`、did:web、`Centralized`
   后端在 M3.0c 中直接删除，不保留过渡别名。
