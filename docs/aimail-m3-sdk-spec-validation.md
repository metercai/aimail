# AIMail M3：did-sdk / chain-sdk / chain-owner 规范冻结验证门（Spec Freeze Gate）

> 目的：按 owner 要求，**先验证、再冻结**三 SDK 规范，尽量保证冻结后不再因接口/语义变化返工。
> 本文是 M3.0a 的执行清单；`did-sdk`、`chain-sdk`、`chain-owner` 的实现/发布以通过本门为前提。
> 版本目标：did-sdk 0.3.0（单一基础 SDK）→ chain-sdk v0.2.0（服务侧超集）→ chain-owner v0.2.0。
> 本门允许用一次性探针/原型和 golden fixtures 验证契约；探针不是 target 实现，实现仍由
> M3.0b/0c/0d 完成。

## 1. 已完成的基线（2026-12-15，仅证明当前 release 可用）

| 仓 | checkout | 基线命令 | 结果 |
|---|---|---|---|
| did-sdk | `c2c69ce`（v0.3.0 tag 待打） | `cargo test --locked --all-features` | PASS |
| chain-sdk | `d459f90`（HEAD；tag v0.1.1） | `cargo test --locked --all-features` | PASS |
| chain-owner | `7977e9b`（v0.1.0） | `cargo test --locked --all-features` | PASS |

> 基线 PASS 不代表 M3 target 已实现；当前代码还没有 `KeyEncryption`、`public_payload`、
> anchor attestation、typed subject、S3 多 DID/显式 signer/主机已有密钥挂载
> 等 target 功能。

## 2. 冻结前必须验证的项

### V1 依赖与版本线（Nesting）

- 用临时 workspace 精确 pin did-sdk 0.3.0 / chain-sdk v0.2.0 / chain-owner v0.2.0；跨仓
  `cargo check --locked --all-targets`、`cargo test --locked --all-features` 全绿。
- `cargo tree -d` 不得出现两份 `did-sdk` 或两份 `keyvault-core`。
- 清理后 `chain-owner-sdk` / central service **不得直接依赖** did-sdk 或 keyvault-core；只能经
  `chain-sdk` re-export 使用。
- 检查 chain-sdk 的 re-export 覆盖所有 public API 泄漏的 did-sdk 类型（`DelegationAuthorization`、
  `SdPresentation`、`SdDisclosure` 等）。
- 不允许 M3 交付 chain-sdk Chain 后端；M3 只用 centralized。

### V2 契约/线协议（schema）

必须为以下对象建立可复现的 golden fixtures，且 did-sdk/chain-sdk/chain-owner 消费同一文件：

- `AnchorType::KeyEncryption` 的 JSON（`{"kind":"KeyEncryption"}` 或最终冻结形状）。
- `AnchorRecord`（含 `public_payload`、可选 `subject`、`issuer_did`、`valid_until`）。
- `AnchorSubject { Email, Domain }` 的线值与校验错误码。
- `AttestedAnchor { anchor_json, proof }` 的 canonical 签名输入
  `AnchorAttestation-v1\n{nonce}\n{attested_at}\n{anchor_json}`。
- chain-sdk `get_anchor_attested`、scoped create 的 API compile tests。

### V3 安全负例（G8/G9 的核心）

- **G8 篡改/重放**：改 `anchor_json` 任意字节、改 proof、改 nonce、错 attestation key、缺 proof、
  用旧 proof/nonce 重放、返回非请求 anchor_id ⇒ 全部拒绝。
- **G9 domain**：超出 issuer `authorized_domains`、`authorized_domains=[]`、Email/Domain subject
  类型错配、未带 subject 的 scoped anchor ⇒ 403 `DOMAIN_NOT_AUTHORIZED`（或最终冻结错误码）。
- **权限**：非 Issuer 写、错误签名、ChainOwner 越权、非 ChainOwner root 调治理 ⇒ 拒绝。
- **载荷**：`public_payload` 被改/缺失/与 payload_hash 不匹配 ⇒ 拒绝；可见性按设计。

### V4 跨仓链路

- SDK（did-sdk user-side）→ gateway（chain-sdk）→ chain-owner → 返回 attested anchor；
  全链路可复跑。
- SDK 侧检查：无 `chain_owner_url`、无直接 chain-owner/链访问、无未签名 fallback；gateway 只做
  代理/缓存且透传 proof。
- chain-owner 不可用 ⇒ `chain_unavailable`（读），写/轮换失败；不落本地假锚。
- 跨网关：SDK 的 `anchor_sources` 仅允许网关源；gateway 自行访问 chain-owner/clients。

### V5 全新安装

- M3 从空数据库/空锚/空认证状态启动；不读取或兼容 M1/M2 的 `did_anchors`、旧 `vc`、旧 key、旧 HMAC。
- 版本矩阵：did-sdk 0.3.0 × chain-sdk v0.2.0 × chain-owner v0.2.0；不允许 0.2.1/0.3.0 混用。
- M3 不运行 chain-sdk Chain 后端；M4 才做链迁移。

### V6 did-sdk D3/S3 定位与 SDK-first 场景（需求见 [S3 需求](aimail-m3-did-sdk-s3-requirements.md)）

- **单一基础 SDK**：`DidSdk` 非泛型；没有 `DidSdk<Client>`/`DidSdk<Server>`、`did-sdk-client`/
  `did-sdk-server` 产物、`Mock`/`Centralized` 模式切换和 did:web；链下身份、VC wallet、SD 和
  VC/VP verification 都在同一基础 SDK。
- **多 DID / 显式 signer**：同一 `DidSdk` 内创建/挂接多个 did:key（一地址 mail-signing/
  api-access 等多个），按 DID 选择签名；不能只靠单个 `active_key`。
- **主机已有密钥挂载**：主机持久化的 `did:key/keyid` 能 attach 到 did-sdk 并签名/验签；
  重启后可复用；不要求 M2 密钥格式/旧签名兼容。
- **主机 KeyVault**：不注入密码的宿主 Keystore 实现 `KeyVault`，通过正式基础 SDK 注入；
  `FileKeystore` 只作 POC；AIMail 地址目录布局与 primary/历史策略不变。
- **用户确认**：`SigningContext` / handler 在按 DID 签名路径中保留；拒绝返回 `UserRejected`。
- **DID 级验签**：离线 did:key 验证、错误 DID/key/签名拒绝；不触网。
- **VC holding/verification**：`verify_vc`/`verify_vp` 是 did-sdk 基础能力，覆盖 did:key/did:peer；
  并可通过 DID resolver 扩展点接入 chain-sdk 的 did:web/chain；did-sdk 不内建 did:web；
  VC wallet/SD 现有线格式不回归；AIMail M3 不新增 VC 业务流程。
- **did:web / 服务侧超集**：did-sdk 不含 did:web/participant/service signing；chain-sdk 包含基础 SDK
  并增加 did:web、服务侧 VC 组装与校验；无 did-sdk<Server> 依赖。
- **依赖收口**：AIMail 用户侧 crates（含 `aimail-protocol`）无 direct keyvault-core；
  统一经 did-sdk crypto facade，协议字节仍由 `aimail-protocol` 拥有。
- **GW 回归**：chain-sdk 作为服务侧超集包含 did-sdk；did:web/VC/VP/SD 场景与基础 SDK 继承检查
  通过；GW 仍不持有用户私钥。

## 3. 冻结判据（全部满足才可签“规范冻结”）

1. G8/G9 owner 已选 A；**D3**：did-sdk 单一基础 SDK、chain-sdk 服务侧超集、did:web/服务侧
   能力在 chain-sdk、VC holding/verification 在 did-sdk；**D4=S3**，did-sdk §1.4/§1.5 已定稿；
   无其他未决设计问题。
2. V1–V6 全部有可复跑证据（命令、日志、fixture、失败负例）。
3. 三份契约的版本、API、线协议、错误码、兼容矩阵在 M3.0 文档中一致；未实现的部分明确标记 target。
4. did-sdk v0.3.0 tag、chain-sdk v0.2.0、chain-owner v0.2.0 的 release candidate 可构建；
   `cargo tree` 无重复依赖。
5. M3.0a 评审签字；M3.0b 只按已冻结契约实现，不再加接口语义。

## 4. 冻结后的变更控制

- 冻结后**不接受**新功能/新字段/新错误码进入 M3；需要走下一版本 + 兼容层 + 重新验证。
- 仅安全漏洞/严重正确性问题可在 owner 批准后修订，且必须补 regressions 与跨仓复验；
  M3.0b 实现中发现契约错误必须回到本门重新验证，不能“边写边改”。
- 每项修订写进 ADR 与三仓契约的 change log；发布 tag 前重跑 V1–V6。

## 5. 证据落点（建议）

```text
tests/evidence/l3/m3-sdk-spec-<date>/
  baseline/           # 当前 release 测试输出
  dependency/         # cargo tree -d、version matrix、re-export compile
  wire/               # golden fixtures 与 cross-language decode
  security/           # G8/G9 篡改/重放/越域/权限负例
  sdk-first/          # S3 统一基础 SDK、多 DID/已有密钥/主机 KeyVault/VC 校验；chain-sdk 服务超集
  release/            # tag、semver、release notes、签字
```

当前基线已跑通（V0），但 V1–V6 需在实现后、冻结前补齐；本门未通过前不能宣称三 SDK 规范冻结。

## 6. 实现进度（不定为冻结）

- **2026-12-15（S3 首片）**：did-sdk 在旧的 Client 实现路径上新增 `LocalDid`、
  `list_local_dids`、`generate_did_key_with_label`、`attach_did_key`、`set_active_did`、
  `sign_with_did`、`verify_with_did`；测试 `did-sdk/tests/local_dids.rs` 4 项通过。
- **2026-12-15（基础 verification/resolver）**：`verify_vc`/`verify_vp` 移到共享实现路径，
  Client 也能使用；新增 `DidResolver::resolve_did` 扩展点，base 仍只内建 did:key/did:peer；
  测试 `did-sdk/tests/base_verification.rs` 2 项通过。Server 路径暂时注入私有 HTTP did:web
  resolver，待 M3.0c/M3.0d 移除。
- **2026-12-15（去别名）**：删除 did-sdk 旧 `build_did_sdk` 兼容别名、chain-sdk
  `role="app"` 旧别名；两者都按 M3 全新安装处理。
- **2026-12-15（chain-sdk target types）**：新增 `AnchorSubject`（`Email`/`Domain`）、
  `AnchorRecord.subject`/`public_payload`、`AnchorType::KeyEncryption`、`AnchorProof` 与
  `AttestedAnchor` 线类型；测试 `chain-sdk/tests/m3_anchor_types.rs` 5 项通过。chain-owner 仍
  固定 chain-sdk v0.1.1，尚未接入这些字段/域校验。
- **2026-12-15（scoped create）**：chain-sdk 增加 `AnchorCreateOptions` 与
  `create_anchor_with_options`；Mock 持久化 subject/public_payload，Centralized 发送可选字段，
  旧 `create_anchor` 以默认值委托；测试 `chain-sdk/tests/m3_anchor_create.rs` 2 项通过。
- **2026-12-15（chain-owner 依赖收口 + G9）**：chain-owner 移除直接 did-sdk/keyvault 依赖，
  改为消费 chain-sdk re-exports；chain-sdk 增加 `pub use did_sdk`/`keyvault_core`。开发期
  chain-owner 以 path 指向 sibling chain-sdk（待 v0.2.0 tag）。centralized 服务已接收并持久化
  `subject`/`public_payload`，对 EmailBinding/KeyEncryption 要求 Email subject、DomainControl
  要求 Domain subject，并校验 `authorized_domains`（403 `DOMAIN_NOT_AUTHORIZED`）；
  `api_permissions` 新增 3 项 G9 测试通过。
- **2026-12-15（target DidSdk face）**：did-sdk 增加目标名 `DidSdk`（当前为 legacy client 的
  类型别名）、目标 `DidSdkConfig` 与最终工厂 `build_did_sdk`/`build_did_sdk_with_vault`/
  `build_did_sdk_with_vault_and_resolver`；目标工厂支持 host vault 与 resolver 注入，
  `tests/base_factories.rs` 3 项通过。旧 `DidSdk` 更名为 `LegacyDidSdk`（测试/绑定同步），
  `DidSdkConfig` 旧别名删除。**单一结构体合并、Client/Server/did:web 移除仍未完成。**
- **2026-12-15（G8 attestation）**：chain-owner 新增 `/anchors/{id}/attested?nonce=...`，
  用 `AnchorAttestation-v1` 输入签名并返回 `AttestedAnchor`；chain-sdk 新增
  `get_anchor_attested(anchor_id, nonce)`，Centralized 路径已通过 e2e 验证。当前签名密钥为
  `[attestation]` seed 配置（`seed_env` 可取环境变量），KeyVault-backed 签名的收口仍待做；
  chain-sdk 已新增 `verify_attested_anchor`（校验 version/nonce/signer pin/anchor_id/signature）与
  `attestation_trust_root` 配置，`tests/attestation_verify.rs` 3 项通过；consuming AIMail/gateway
  路径的 pinning 接入仍待做。
- **2026-12-15（AIMail crypto facade）**：did-sdk 新增 `did_sdk::crypto` 最小 facade
  （Ed25519 sign/verify/public、did:key、BLAKE2b-256）；AIMail 的 `aimail-protocol`、
  `aimail-store`、`aimail-engine` 已移除直接 keyvault-core 依赖，改为经 did-sdk 使用原语。
  目标测试通过（protocol/store/engine）。AIMail 的身份/keystore 仍需在 M3.0c 继续切到
  did-sdk 的 DID/KeyVault 路径。
- **2026-12-15（single DidSdk）**：did-sdk 已将 `DidSdk` 落成单一非泛型结构体，移除
  `Client`/`Server`、`SdkMode`、`did:web`/HTTP resolver、`ServerConfig`/server 工厂，以及
  `did-sdk-client`/`did-sdk-server` 产物目录与 Python/Node server 绑定类；Server 专属测试
  已删除/改用 Client verification。did-sdk 全量测试与 workspace check 通过。开发过渡期仍保留
  `ClientConfig`/`DidSdkMode`/Centralized parsing 路径、Mock/Centralized backend 与 base 绑定
  的旧构造方式，待下一步收口。
- **2026-12-15（chain-sdk 切到单一 DidSdk）**：chain-sdk 改为消费本地单一 `DidSdk` base，
  通过 `DidResolver` 注入自己的 did:web resolver；其 did:web URL helper 归 chain-sdk，
  did-sdk 侧移除 `did_web_url`/`DidMethod::Web`。chain-sdk、chain-owner 全量测试通过；
  chain-owner 继续通过 chain-sdk re-export 使用 did-sdk/keyvault。
- **2026-12-15（did-sdk final cleanup）**：did-sdk 移除 `ClientConfig`/`DidSdkMode`/
  `ConfigOverrides`/`resolve_config`/`build_client_sdk*`、Mock/Centralized/Backend 模块；
  base Python/Node 绑定改用 `DidSdkConfig`/`build_did_sdk*`，并删除 server 构造参数；
  did-sdk package 测试与 workspace check 通过。
- **2026-12-15（base bindings）**：Python/Node 的 `DidSdk` 已暴露 `list_local_dids`、
  `generate_did_key_with_label`、`attach_did_key`、`set_active_did`、`sign_with_did`、
  `verify_with_did`，配置改为 `DidSdkConfig`；`LocalDid` 增加 wire 序列化。确认回调 trait
  改为 `RequestHandler` 并从 crate root 导出。did-sdk package/workspace 检查通过。
- **2026-12-15（G8 KeyVault signer）**：chain-owner 服务端 `[attestation]` 支持
  `key_vault_path` + password env/file；配置后从 FileKeystore 加载/生成 Ed25519
  ParticipantDid key，并通过 `KeyVault::sign_checked` 签 `AnchorAttestation-v1`。
  新增 KeyVault signer 复用与验签测试。
- **2026-12-15（AIMail host KeyVault）**：`AimailKeyVault` 将 AIMail 地址内 `FileKeystore`
  的 MailSigning key 以 `client-did/<keyref>` 暴露给 did-sdk；支持 list/load/public/sign，
  保留 rotation 历史且拒绝 delete；测试经 `build_did_sdk_with_vault` 注入、attach、轮换、
  切换 active DID 并完成 did-sdk 签名/验签。AIMail 地址布局与 purpose/primary 规则未改。
- **2026-12-15（AIMail send via did-sdk）**：新增 `AimailDid`，以地址 FileKeystore 作为
  主机 KeyVault 构建 did-sdk，挂接 mail-signing key 并设为 active DID；`aimail-tools::send`
  的邮件签名改为 `AimailDid::sign` → did-sdk `sign_with_did`，不再直接调用
  `FileKeystore.sign`；pending activation bind proof 也改走同一路径。AIMail 地址布局/
  purpose/rotation 策略保持不变，did-sdk VC wallet 使用地址下 `did/vc`。aimail-tools 101
  项测试、aimail-store 74 项测试与 workspace check 通过。
- **2026-12-15（M3.0a 部分证据）**：chain-sdk、chain-owner 版本升至 v0.2.0（did-sdk 0.3.0）；
  `cargo tree -d` 未见重复 did-sdk/keyvault-core，chain-owner 无 direct did-sdk/keyvault；
  chain-sdk 新增 `tests/fixtures/m3/` golden fixtures（KeyEncryption、AnchorSubject、
  AnchorRecord、AttestedAnchor canonical input）及 `tests/m3_wire_fixtures.rs`；
  chain-owner-sdk 读取同一组 fixture。证据 README 位于
  `aimail/tests/evidence/l3/m3-sdk-spec-2026-12-15/README.md`。V4 gateway 链路与 V5 全新安装
  仍未满足，因此本门仍未通过。
- **2026-12-15（M3 Chain backend 移除）**：chain-sdk 删除 Chain backend、subxt provider、
  ChainModeSdk 与 subxt 依赖；chain-owner SDK 删除 Chain POC backend/build 路径与相应测试。
  M3 只保留 Mock/Centralized（Chain 为 M4）。chain-sdk/chain-owner 全量测试通过。
- **2026-12-15（M3.2 SDK 侧切片）**：`aimail-engine` 读取网关 `did.results`，解析后只记录
  gateway address/integrity claim；本地 selfcheck 永远裁决。结果冲突产生 `address_conflict`
  事实和 `address-conflict` 台账行；`integrity-claim` 记录但 `authoritative=false`。损坏 results
  按缺失处理。`VerdictPolicy` 默认改为 `Enforce`，ServiceConfig 增加 `verdict_policy` 并接入
  HttpDidVerifier；Record 只审计不 drop，Off 跳过 DID 校验。策略优先级为地址级
  `Binding.trust.policy` > 域级 `trust.domains` > 全局配置；地址/域覆盖测试通过。
- **2026-12-15（V4 probe）**：`aimail-gateway` 新增 `tests/v4_gateway_anchor.rs`，使用
  did-sdk 用户密钥、gateway 真实 `[chain_anchor]` 配置/chain-sdk client、真实
  centralized chain-owner 服务，完成 EmailBinding 创建、读取、attested proof 验签。
  gateway 依赖已切到 did-sdk 0.3.0 / chain-sdk 0.2.0 / 本地 aimail-protocol；V4 probe 通过。
- **2026-12-15（V5 部分）**：gateway 新增 `[m3] fresh_install = true`，配置校验强制
  `[chain_anchor] enabled`；fresh-install 模式下 anchor read/activation 不再回退到本地
  `did_anchors`。gateway 旧 API-key/HMAC 认证与 AIMail M2 状态路径尚未拆除（依赖 M3.5）。
- **2026-12-15（V4/V5 HTTP probe）**：`tests/v4_gateway_anchor.rs` 同时启动 gateway HTTP
  router（空 M3 DB + `m3.fresh_install=true`），通过 `/api/v1/did/anchor/:id?nonce=...`
  返回真实 chain-owner 的 `AttestedAnchor`，并断言本地 `did_anchors` 为空；同一探针用
  did-sdk 签名 bind proof 调用 `/api/v1/activate-address-code`，确认新地址锚写入 chain-owner，
  本地 `did_anchors` 仍为空；base gateway 已挂载该 SDK-facing 路由（旧 `/activate-address` 保留别名）。
- **2026-12-15（AIMail G8 验 proof）**：`aimail-types` 新增 `AttestedAnchor`/`AnchorProof`；
  `aimail-protocol::anchor::verify_attested_anchor` 校验 version/nonce/signer/Ed25519 与
  `AnchorAttestation-v1` 签名，并把 chain-owner 锚 JSON 映射为 AIMail `AnchorRecord`。
  `HttpDidVerifier` 在配置 `attestation_trust_root` 时以 fresh nonce 读取网关 attestation 并验 proof；
  固定 trust root 由 `ServiceConfig.attestation_trust_root` 提供。单元测试覆盖篡改、nonce、signer、
  anchor id 负例。
- **2026-12-15（release candidate 准备）**：gateway Cargo candidate 版本升为 1.2.0；
  新增 [release candidate 文档](aimail-m3-release-candidates.md)，记录
  did-sdk 0.3.0 / chain-sdk 0.2.0 / chain-owner 0.2.0 / gateway 1.2.0 候选矩阵、
  V4/V5 探针、未完成阻塞项和发版步骤。发布 tag 仍未创建，`pins.env` 未改动。
- **2026-12-15（per-source G8 trust roots）**：`ServiceConfig` 增加
  `anchor_source_trust_roots`（base URL → did:key），从 JSON 配置解析；primary gateway 使用
  `attestation_trust_root`，跨网关 `anchor_sources` 使用对应 source 的 pinned trust root，
  未配置时不做 attestation 校验（保持 M2 读路径兼容）。
- **2026-12-15（M3.5 httpsig 原语）**：`aimail-protocol::httpsig` 实现
  `AIMail-HttpSig-v1` 规范形、16B nonce、Ed25519 sign/verify；测试覆盖 method/path 大小写、
  address 行、body 篡改、address 篡改与 nonce 编码。尚未接入 gateway API auth 与 AIMail
  transport 请求签名。
- **2026-12-15（V4 AIMail proof 验证）**：gateway V4 探针对同一真实 chain-owner
  `AttestedAnchor` 同时使用 `aimail_protocol::anchor::verify_attested_anchor` 进行 SDK 侧
  验 proof，验证 anchor id/type 映射；不仅由 chain-sdk 侧验签。A9 的 SDK 验证入口已有真实
  chain-owner 证据。
- **2026-12-15（HttpDidVerifier G8 读路径测试）**：新增 HTTP 级单测：配置
  `attestation_trust_root` 后，`HttpDidVerifier` 发送 fresh nonce 到
  `/api/v1/did/anchor/:id?nonce=...`，对返回的 `AttestedAnchor` 验 proof，并映射为 AIMail
  `AnchorRecord`；mock 网关确认请求携带 nonce。
- **2026-12-15（gateway DID request 验证原语）**：gateway 新增
  `core/api/did_request.rs`，解析/验证 `X-Aimail-Did/Address/Timestamp/Nonce/Signature`、
  300s 时间窗与 `AIMail-HttpSig-v1` 签名；测试覆盖成功、body 篡改、缺头、过期时间窗。
  尚未接入 auth layer 的 binding/scope/nonce 表。
- **2026-12-15（DID nonce / binding 存储）**：gateway SQLite 新增 `did_nonces` 表及
  `consume_did_nonce`（TTL 原子消费、过期回收）；新增 `get_did_binding_purpose` 读取
  did/address 的 purpose 与 anchor id。测试覆盖 nonce 单次使用/TTL/不同 DID 隔离与 binding purpose。
  auth layer 尚未切换到 DID 鉴权。
- **2026-12-15（AIMail transport DID 请求签名）**：`aimail-transport` 新增
  `RequestSigner`/`SharedRequestSigner`；`ServiceConfig.request_signer` 配置后
  `signed_headers` 发送 `X-Aimail-Did/Address/Timestamp/Nonce/Signature`，不再发送旧
  HMAC 头。测试用真实 did:key 签名并验证 `AIMail-HttpSig-v1` 头。host 侧 signer 注入与
  gateway auth layer 切换仍未完成。
- **2026-12-15（gateway DID auth fresh path）**：`auth_layer` 新增 DID 分支：验证
  X-Aimail-* 五头、300s 时间窗、Ed25519 签名、nonce 原子消费、did binding purpose（当前兼容
  mail-signing/api-access）、system 绑定与 synthetic agent principal；`m3.fresh_install`
  下无 DID 头的请求返回 401，旧 API-key/HMAC 请求不再被接受。测试覆盖 DID 请求 200、HMAC
  请求 401、同一 nonce 重放 409。
- **2026-12-15（AIMail api-access signer）**：`AimailKeyVault` 现在可暴露并签署
  `MailSigning` 与 `ApiAccess` 两类 key；`aimail-transport` 为 `AimailDid` 实现
  `RequestSigner`，可将实际 did-sdk 签名用于 `AIMail-HttpSig-v1` 请求头。host binding 尚未
  注入 `ServiceConfig.request_signer`。`aimail-store` 74 项、`aimail-transport` 102 项测试通过。
- **2026-12-15（M3.5 API-access DID 端到端）**：AIMail activation 现在同时生成
  `mail-signing` 与 `api-access` 两个 pending DID（独立 proof），gateway activation 验证并分别写入
  purpose 绑定；gateway auth layer 只接受 `api-access` binding。`AimailKeyVault` 支持 ApiAccess，
  `aimail-transport` 为 `AimailDid` 实现 `RequestSigner`，`ServiceConfig` 的 `home`+`identity`
  会自动从地址 binding 注入 signer，Python/Node 的现有 config 文档无需新增字段。
  V4 探针验证 activation 返回的 `did_api_anchor_id`，并用 api-access DID 通过 fresh-install
  鉴权访问 `/api/v1/whoami`。
- **仍未通过本门**：V5 旧 API-key/HMAC 代码及 AIMail M2 状态尚未全部移除、M3.1b trusted、
  release tag/owner 签字尚未完成；不得宣称规范冻结。
