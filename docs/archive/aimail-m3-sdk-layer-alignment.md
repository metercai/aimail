# AIMail M3：did-sdk / chain-sdk / chain-owner 分层核对与规范前置【V9】

> 目的：按 owner 的三层嵌套目标核对三仓**实际代码与现有契约**，在 AIMail M3 实施前先把
> 规范定义、版本线与依赖方向定清楚。本文是 M3 plan §3.4/§3.5 的审计底稿；M3 plan 以本文的
> 结论为准。

## 1. 目标层级（owner 口径）

```text
did-sdk（用户端最小集，不访问链）
   └── 被 chain-sdk 内含
chain-sdk（功能服务侧；链接入层）
   └── 被 chain-owner 内含
chain-owner（链锚侧；链主及参与链共识的节点；链治理；全集）
```

- `did-sdk`：用户侧最小集；自身不访问链/节点/锚/治理；链能力由服务侧 `chain-sdk` 代理。
- `chain-sdk`：功能服务侧的链接入层；内含 did-sdk；锚读写、参与方查询、DID 解析、断言、
  链抽象；不做治理/VC 存储。
- `chain-owner`：链锚侧全集；内含 chain-sdk；链主/共识节点、参与方/锚类型/委托/链治理；
  锚权威。
- **AIMail 锚读取路径（当前，取代 v5 的“SDK 直读独立锚服务”）**：
  `用户侧 SDK（did-sdk） → 网关（服务侧，内含 chain-sdk） → chain-owner`。
  网关是访问代理；**网关不是锚权威**。SDK 不直接访问链节点，也不直接访问 chain-owner。
  这与“独立锚服务（GW 不能干涉）”的关系见 §4 G8：网关不能改锚，代理读的完整性需可验证
  证明；owner 已选 A，规范目标加 chain-owner attestation（当前代码尚未实现）。

### 1.1 通用访问规则（对所有同类场景）

本规则不只用于 email Binding 查锚，**所有用户侧 SDK 的链派生数据访问**都走同一路径：

- 查锚/撤销/续期/锚证明（EmailBinding、DomainControl、KeyEncryption）；
- 收件人 KeyEncryption 公钥解析与校验；
- 跨网关/跨域锚来源（`anchor_sources` 是**网关**列表，不是 chain-owner 地址）；
- chain 记录中的 DID/参与方/能力/权限、链事件/撤销传播；
- `did status`/诊断中任何 anchor、proof、participant、chain 状态字段；
- 任何未来新增锚类型、事件或链接入。

**不得**：在用户侧 SDK/配置里出现 `chain_owner_url`，不得直连 chain-owner、链节点或
`chain-owner-sdk` 治理接口；网关可以在 `chain-sdk` 之上做代理/缓存，但必须返回可验证 proof
（G8）。服务侧 gateway、ops、测试 fixture 可使用 chain-sdk/chain-owner-sdk 直连（setup/证据），
但这不构成产品 SDK 路径。DNS TXT 查询与 did:key 离线解析不属于链访问，仍按各自协议执行。

## 2. 核对基线（2026-12-15）

| 仓 | 当前 checkout | 事实 |
|---|---|---|
| did-sdk | `c2c69ce`（v0.3.0，已从 origin/main 同步；v0.3.0 **无 tag**） | 已删除邮件层；当前代码仍是 legacy `DidSdk<Client>` / `DidSdk<Server>` + Mock/Centralized DID 后端；无 chain/subxt/get_anchor；D3 目标是单一基础 SDK、无 Client/Server、无 did:web。 |
| chain-sdk | `d459f90`（HEAD，package 0.1.1；tag v0.1.1 = `b8e9bc5`） | HEAD 已用 did-sdk 0.3.0；tag v0.1.1 用 did-sdk 0.2.1；contract 仍写 v0.1.1/did-sdk v0.2；`AnchorType` 无 KeyEncryption，`AnchorRecord` 无 public_payload；无 anchor proof；未 re-export did-sdk。 |
| chain-owner | `7977e9b`（v0.1.0） | chain-owner-sdk + centralized service；直接依赖 did-sdk 0.2.1/keyvault-core；chain-sdk v0.1.1；`create_anchor` 只做 role/type 校验，没有用 `authorized_domains`；无 public_payload；GET 锚是未签名 JSON。 |
| aimail | `dda1a7e9` | 用户侧只依赖 keyvault-core 0.3.0（c2c69ce），**没有 did-sdk 依赖**；gateway 依赖 chain-sdk d459f90 但只用于 did_key/verify，不读锚；gateway 仍读本地 did_anchors。 |

规范文件位置：

- did-sdk：`did-sdk/docs/DidSdk-Interface-Contract.md` §1.4（本次已补层契约）。
- chain-sdk：`chain-sdk/docs/ChainSdk-Interface-Contract.md` §1.4 + §14（本次已补目标草案）。
- chain-owner：`chain-owner/docs/ChainOwnerSdk-Interface-Contract.md` §1.1 + §10；
  `chain-owner/docs/CentralizedChain-Service-Contract.md` §7（本次已补目标草案）。

## 3. 已发现的差距（按优先级）

| # | 差距 | 证据 | 影响 |
|---|---|---|---|
| **G1** | **did-sdk/chain-sdk/chain-owner 版本线断裂** | did-sdk 0.3.0（tag 未打）；chain-sdk HEAD 0.3.0、tag 0.1.1 仍 0.2.1；chain-owner 0.1.0 锁 0.2.1；aimail 锁 0.3.0 | 同一 dependency graph 存在两套 did-sdk 语义；契约/实现漂移；M3 无法保证锚记录/签名/哈希一致。 |
| **G2** | **规范文件版本滞后** | did-sdk contract 原写 v0.2.1；chain-sdk contract 写 v0.1.1/did-sdk v0.2；chain-owner README/contract 写 0.1.1/0.2.1 | 误读为“已对齐”。本次先修了层契约/目标说明；release evidence 仍需补。 |
| **G3** | **chain-sdk 未成为 did-sdk 的唯一再导出 Facade** | ChainSdk 公开 API 泄漏 `SdPresentation/SdDisclosure` 等 did-sdk 类型但未 `pub use did-sdk`；chain-owner-sdk 直接依赖 did-sdk/keyvault 并 `pub use did-sdk`；service 直接依赖 keyvault-core | “chain-owner 内含 chain-sdk、chain-sdk 内含 did-sdk”在依赖图上不成立；容易产生第二份 did-sdk/keyvault 版本。 |
| **G4** | **did-sdk 的用户端最小边界（D3 后已定义）** | 旧代码含 Client/Server + Centralized DID 后端；契约曾把两者并列为 shared | D3：did-sdk 是单一用户侧基础 SDK；chain-sdk 是服务侧超集；did:web/服务 profile 归 chain-sdk。旧模式/did:web 清理列入 M3.0c，服务侧 did:web/profile 迁移列入 M3.0d。 |
| **G5** | **AIMail 用户 SDK 未含 did-sdk** | aimail `rust/Cargo.toml` 只钉 `keyvault-core`；代码 `use keyvault_core::crypto` | 与 owner“SDK 含 did-sdk”目标不符；需要决定 aimail SDK 是直接依赖 did-sdk 0.3.0（至少 user-side DID/key API）还是把 keyvault 视为 did-sdk 的最小基座。 |
| **G6** | **chain-sdk/chain-owner 缺 KeyEncryption 与 public_payload** | chain-sdk `src/types.rs` AnchorType 不含 KeyEncryption、AnchorRecord 只有 payload_hash；chain-owner create API 无 payload 字段 | M3 加密锚/收件人公钥无法落地；即使走 Custom 也无处存 enc_pub。 |
| **G8** | **网关在读取路径上，但读响应无证明** | chain-sdk `get_anchor`/Centralized GET 返回普通 `AnchorRecord`；chain-owner GET 无签名；service 无 attestation key；`GET /health` 有 state_hash 但未签名 | “GW 不能干涉”只对写/权限成立；读可被网关篡改/重放。**owner 已选 A**：增加 chain-owner 锚读证明（见 G8）。 |
| **G9** | **chain-owner 的 `authorized_domains` 不参与锚写入鉴权** | chain-owner `services/centralized-chain/src/api.rs` create_anchor 只 `ensure_issuer` + 注册类型；全仓没有用 authorized_domains 限制 create | 一个 Issuer 参与者可以给任意地址/域提交锚。**owner 已选 A**：typed subject + authorized_domains 校验（见 G9）；subject 是 issuer 声明，非 preimage 解析。 |
| **G10** | **chain-owner 无 onboarding 自动化** | 只有 `configs/*.toml.example` 与 runtime scripts；无注册 gateway 参与者/锚类型的 bootstrap | M3.0b 可复跑 onboarding 缺口。 |
| **G11** | **gateway 仍读本地 did_anchors；没有 chain-sdk 锚读写客户端** | gateway `src/core/did.rs` 只用 chain-sdk 的解码/验签函数；`Cargo.toml` 已依赖 chain-sdk | 当前路径要求 gateway 的 anchor API 改为 chain-sdk 代理，工作量在 M3.0b。 |
| **G12** | **chain-sdk Chain 后端仍是 POC** | contract §5.3 写 storage/extrinsic `Unsupported`；M4 才要求真实链 | M3 不得把 Chain 后端作为交付；只走 centralized-chain-service。 |

## 4. 需要在规范里先定下来的开放决策

### G8（已选 A）网关读路径的完整性

owner 决策：**gateway 只是代理，可以拒绝服务，但不能篡改和重放**。

- chain-owner 增加专用 **anchor attestation key**（Ed25519，keyvault 管理；SDK 预置其
  `did:key`/公钥作为信任根）。
- 读接口返回 `AttestedAnchor { anchor_json, proof }`；`proof` 用
  `AnchorAttestation-v1\n{nonce}\n{attested_at}\n{anchor_json}` 签名。`nonce` 由 SDK 生成、
  经 gateway 传到 chain-owner；SDK 校验 nonce、attestation key、anchor_id 与 JSON 内容。
- chain-sdk 增 `get_anchor_attested(anchor_id, nonce)`；gateway 用该接口并把 proof 透传；
  未签名 `get_anchor` 只留内部/管理使用，不作为 SDK 校验依据。
- chain-owner 无法伪造自己的签名之外的记录；gateway 可以拒绝或延迟服务（可用性），但不能改
  或重放（完整性）；M4 用链证明替换/扩展该 proof。
- **验证优先**：nonce/重放/篡改/错误签名/缺 proof 的负例必须在冻结前通过。

### G9（已选 A）domain 范围

- chain-sdk 增 `AnchorSubject { Email(address), Domain(domain) }` 与 scoped create 路径；
  `AnchorRecord` 持久化 subject。
- EmailBinding / KeyEncryption 要求 email subject；DomainControl 要求 domain subject；
  chain-owner 校验 subject 的 domain 属于 issuer 的 `authorized_domains`（空=无 scoped 权限），
  违者 403 `DOMAIN_NOT_AUTHORIZED`。
- **限制（必须写进 threat model）**：chain-owner 只看到 payload_hash 与 subject，不解析 mail
  preimage；subject 是 issuer 声明，因此这是“域命名空间范围”校验，不是对 payload 内容的
  密码学验证。payload 的真实性仍依赖 gateway 产品面验证的用户 proof；若要 chain-owner 验证
  用户 proof，是后续版本（M4+）的增强，不在 M3。
- 验证优先：越域、空 authorized_domains、Email/Domain 类型错配的负例必须在冻结前通过。

### D3（已修订）did-sdk / chain-sdk 功能边界

- **owner 决策**：did-sdk 是面向 SDK/client 的**单一基础 SDK**，不再区分 `DidSdk<Client>` /
  `DidSdk<Server>`；`did-sdk-client` / `did-sdk-server` 产物移除。
- did-sdk 覆盖 DID methods（`did:key`/`did:peer`）、VC wallet、selective disclosure，以及
  **VC holding/verification**；`did:web`、服务参与方、服务侧 VC 组装/验证属于 chain-sdk 的
  服务侧超集。
- did-sdk 提供 DID resolver 扩展点（不内建 did:web）；chain-sdk 提供 did:web/chain resolver。
- chain-sdk 包含 did-sdk 并 re-export；不得再有 `did-sdk<Server>`；用户侧 SDK 使用单一 did-sdk。
- 这是对当前 legacy did-sdk 的 **breaking restructuring**；M3.0a 验证契约，M3.0c 实现基础 SDK，
  M3.0d 实现 chain-sdk 服务侧超集。

### D4（已选 S3）AIMail SDK 是否直接依赖 did-sdk

- 目标字面是“SDK 含 did-sdk”。**核对代码后：当前 aimail SDK 不依赖 did-sdk crate，只依赖
  同一 did-sdk 仓库的 keyvault-core**：
  - `rust/Cargo.toml:34` 的 git 依赖只有 `keyvault-core`（rev `c2c69ce`）；
  - `rust/Cargo.lock` 中**没有** `name = "did-sdk"` 包，只有 `keyvault-core`（0.3.0）；
  - `rust/crates/{aimail-store,aimail-engine,aimail-protocol}/Cargo.toml` 均依赖 keyvault-core；
  - `tssdk/packages/agent-aimail/package.json` 的 dependencies 为空，只有 native addon；
  - `pyproject.toml:36` 的 Python `dependencies = []`；`pysdk` 为 FFI 包装，无 did-sdk 依赖；
  - 整个 `pysdk`/`tssdk`/`rust` 找不到 `name = "did-sdk"` 包引用（只有仓库注释/URL）。
- 结论：aimail 当前包含的是 `did-sdk` 仓库的**最小密码基座 keyvault-core**，不是 `did-sdk` crate。
- 根因（不是误用，是 M2 的显式简化）：
  - M2 **D-6** 选择“原语用上游、邮件/锚定字节不交出去”，并用自定义地址 Keystore；M2.2 明确
    不用 did-sdk 的 `FileKeystore`（密码、async、命名空间/`index.json` 与 AIMail 冻结布局/无密码
    UX 不兼容）；
  - M1 **D-13/D-17** 让 did-sdk 退出邮件层，邮件/锚点字节归 `aimail-protocol`；这条边界仍然有效；
  - 旧 did-sdk Client 只有单个 active DID/key，DID 从 `KeyId` 反推，而 AIMail 需要一地址多
    DID、显式 signer、primary/历史；keyvault 无 `rotate`（D-18）。
  - 详细证据与 SDK-first 场景矩阵见 [`aimail-m3-did-sdk-s3-requirements.md`](aimail-m3-did-sdk-s3-requirements.md)。
- **D4 = S3（owner 选定）**：把 AIMail 的 DID/签名/密钥接口代码归位到 did-sdk，并综合 SDK+GW
  场景完善 did-sdk 核心契约（DID methods + VC wallet + selective disclosure + VC/VP
  verification）；did-sdk 为单一基础 SDK，did:web/服务 profile 归 chain-sdk。AIMail 邮件/锚定
  字节仍归 `aimail-protocol`；SDK 不再直接面对 keyvault-core。
- 其他方案：
  - **S1** 在 aimail 用户 SDK 增加 `did-sdk` 0.3.0 依赖，DID 解析/签名/验证改用统一的 `DidSdk`
    或 did-sdk 公开 API（保留现有自定义 keystore 需要适配）；这符合字面目标，改动较大。
  - **S2** 明确把 `keyvault-core` 定为 `did-sdk` 在 AIMail 的“最小基座 profile”；规范中写清
    “SDK 包含 did-sdk 的最小基座”，不改依赖，接受与字面 crate 包含的差异。
- S3/D3 需要 did-sdk 单一基础 SDK 支持多 DID/显式 signer/已有密钥挂接/主机 KeyVault/VC
  verification；chain-sdk 承接 did:web/服务侧超集。以 SDK 场景为优先。

## 5. 规范修改（本次已落地的草案）

> 冻结前的可执行验证清单见 [`aimail-m3-sdk-spec-validation.md`](aimail-m3-sdk-spec-validation.md)（M3.0a）；
> 三仓规范必须通过 V1–V6 后才算冻结。

- **did-sdk** `docs/DidSdk-Interface-Contract.md`：版本头改 0.3.0、§1.4 层契约（单一基础 SDK；chain-sdk 为服务侧超集；无链访问；不依赖 chain-sdk/chain-owner；
  chain-sdk 必须 re-export did-sdk 类型）；§1.5 为 D3/D4 的 SDK-first target（移除 Client/Server、
  多 DID/显式 signer/已有密钥挂接/主机 KeyVault/VC holding+verification/crypto facade）；
  v0.3.0 release evidence 待 tag。
- **chain-sdk** `docs/ChainSdk-Interface-Contract.md`：§1.4 层契约（服务侧超集；包含 did-sdk；
  拥有 did:web/participant/service VC/链访问；网关是服务侧访问代理；chain-owner 是权威；
  re-export did-sdk/keyvault；M3 读证明=owner 选 A）；§14 M3 target（T1–T10：re-export、
  KeyEncryption、public_payload、attestation、版本线、网关代理、typed subject、验证门、
  服务侧超集、服务 VC 校验/组装）。
- **chain-owner**：`ChainOwnerSdk` §1.1 层契约 + §10 target（O-G1…O-G7）；
  `CentralizedChain-Service` §7 target（依赖、payload、import、读证明、domain、onboarding、版本）。
- 这些是**前置规范草案**；G8/G9 已选 A，D3/D4 已定，did-sdk 目标见新需求文档与契约 §1.4/§1.5；
  不把相关代码实现写成已完成。

## 6. 执行顺序（M3 的“规范先行”）

1. **S0（本次/评审前）**：G8/G9 已选 A；D4=S3；确认版本线
   `did-sdk 0.3.0 → chain-sdk v0.2.0 → chain-owner v0.2.0`；冻结三方署名/证明/域校验语义。
2. **S1（跨仓实现前置）**：
   - did-sdk：补单一基础 SDK 接口（多 DID/显式 signer/已有密钥挂接/主机 KeyVault/VC verification/crypto facade），
     通过 M3.0a V6 场景；再补 v0.3.0 tag；契约/release evidence 对齐；不再加链能力。
   - chain-sdk：T1 re-export；T2 KeyEncryption；T3 public_payload；T4 读证明 A；
     T5 版本；T7 domain A；T8 验证门；发 v0.2.0。
   - chain-owner：O-G1 依赖清理；O-G2 payload/type；O-G3 读证明 A；
     O-G4 domain A；O-G5 onboarding；O-G6 版本；O-G7 验证门；发 v0.2.0。
3. **S2（AIMail 实施）**：gateway 的 anchor API 改为 chain-sdk 代理；SDK 经 gateway 读锚；
   **M3.0c：AIMail 用户侧身份/签名切换到 did-sdk 单一基础 SDK，去掉 direct keyvault**；
   M3.1/M3.3/M3.4/M3.6 消费；证据记录。
4. **S3（M4）**：chain-sdk Chain 后端/链证明/HA/去中心化治理，不改本 M3 的接口语义。

## 7. 命名决定（AIMail 侧）

- 网关入口模式（语义值，不再使用 a/b/c）：
  `transparent`（透明转发）/ `verified`（可信路由·地址可信）/ `trusted`（可信网关·地址+内容完整）。
- SDK 密级（语义值，不再使用 C0–C3）：
  `plain`（原 C0）/ `restricted`（原 C1）/ `confidential`（原 C2）/ `secret`（原 C3）。
- 旧代号只作为历史对照保留在文档的命名表中，不作为配置/API/协议值。
