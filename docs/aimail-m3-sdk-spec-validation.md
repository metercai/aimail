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
- **2026-12-15（Goal B 起步：直接请求头也走 DID）**：`signed_headers_for`/
  `signed_headers_json` 在 `AIMAIL_HOME` 下发现地址 binding 的 `did_api` 时自动注入
  `RequestSigner`，Python/Node 的普通 SDK HTTP 调用因此不再发送 `X-Api-Signature`；
  `signed_headers_for_home` 测试覆盖该路径。旧 HMAC/API-key 代码仍在，后续需删除。
- **2026-12-15（Goal B 轮 2：M3.3 KeyEncryption 发布）**：`aimail-protocol` 新增
  `KeyEncryptionPublish-v1` owner-proof preimage；gateway 新增
  `POST /api/v1/did/key-encryption`，校验地址作用域、primary mail-signing binding、proof/时间窗、
  X25519 公钥长度，用 issuer=controller DID 在 chain-owner 创建 `KeyEncryption` 锚并保存
  `public_payload.enc_pub_b64`。V4 探针覆盖真实 chain-owner 发布、读取与本地无锚。
  尚未实现客户端 X25519 生成、`RecipientKeyResolver`、轮换/撤销。
- **2026-12-15（Goal B 轮 3：X25519 KeyEncryption）**：`aimail-protocol` 增加 X25519
  public derivation；`FileKeystore` 为 `KeyPurpose::KeyEncryption` 生成 x25519 key（禁止作为
  signing key 使用），`aimail-client` 在激活时生成 pending KeyEncryption key、adopt 后把
  key ref 写入 `Binding.key_encryption_ref`。尚未把 enc_pub 发布到 chain-owner 或接入
  RecipientKeyResolver/轮换。
- **2026-12-15（Goal B 轮 4：激活发布 KeyEncryption）**：AIMail activation 现在携带
  `enc_pub_b64` + `enc_pub_proof`（`KeyEncryptionPublish-v1`，由 primary mail-signing DID
  签名）+ `enc_pub_ts`；gateway activation 校验后在同一激活流程中向 chain-owner 创建
  `KeyEncryption` 锚并返回 `key_encryption_anchor_id`，`public_payload` 存 `enc_pub_b64`。
  V4 探针覆盖激活路径；AIMail Python activation-persist 测试 14 项通过。
- **2026-12-15（Goal B 轮 5：KeyEncryption 查询/公钥载荷）**：X25519 私钥按规范
  `HKDF-SHA256(ikm=seed, salt=0^32, info="aimail-enc-v1")` 派生；KeyEncryption 锚的
  `public_payload` 记录 `enc_pub_b64` 和签名 mail DID，SDK 可重建 preimage 核对
  `payload_hash`。gateway 新增 `GET /api/v1/did/keys/:address?purpose=key-encryption`
  经 chain-sdk list_anchors 返回该地址 KeyEncryption 锚；V4 探针覆盖 list 返回。尚未实现
  `RecipientKeyResolver`、发送预检和轮换/撤销。
- **2026-12-15（Goal B 轮 6：RecipientKeyResolver）**：`aimail-transport` 新增
  `GatewayRecipientKeyResolver`，经 gateway
  `GET /api/v1/did/keys/:address?purpose=key-encryption` 读取 KeyEncryption 锚，重建
  `KeyEncryption-v1` preimage、核对 `payload_hash`、过滤 revoked/expired/subject 不匹配后返回
  X25519 公钥；无有效钥返回 `kem_no_key`。纯选择器测试覆盖篡改/撤销。尚未接入发送预检
  （M3.4 使用）。
- **2026-12-15（Goal B 轮 7：KeyEncryption 撤销）**：gateway `AnchorSource` 增加
  `revoke_anchor` 并接 chain-sdk；新增 `POST /api/v1/did/key-encryption/revoke`，要求
  地址作用域认证、锚类型 KeyEncryption、subject Email 匹配当前地址，然后以 Issuer 参与方
  在 chain-owner 撤销。V4 探针验证撤销后 anchor.revoked=true。KeyEncryption 轮换命令与
  旧锚撤销流程尚未实现。
- **2026-12-15（Goal B 轮 8：KeyEncryption 轮换）**：`POST /api/v1/did/key-encryption` 接受
  可选 `old_anchor_id`，新锚发布成功后校验旧锚属于同地址并撤销旧锚；V4 探针覆盖 rotation：
  新锚有效、旧锚 revoked。AIMail bind 现在把 `Binding.key_encryption_ref` 设为当前锚 id，
  并在 `extra.key_encryption_keys` 记录锚 id→本地 key ref（保留旧 key 供解密）。客户端
  轮换命令尚未接线。
- **2026-12-15（Goal B 轮 9：客户端 KeyEncryption 轮换命令）**：`aimail-client::key_encryption::rotate_key_encryption`
  生成新 X25519 key，用 mail-signing DID 签发布 proof，经 gateway DID auth 调用
  `/api/v1/did/key-encryption` 并携带旧 `anchor_id` 完成新锚发布+旧锚撤销，最后更新
  `Binding.key_encryption_ref` 与 `extra.key_encryption_keys` 映射（保留旧 key）。测试用
  mock gateway 验证请求旧锚 id、binding 映射和旧 key 保留。尚未接 CLI/FFI，且发送/解密尚未使用。
- **2026-12-15（Goal B 轮 10：1:N DID binding 存储）**：`did_bindings` 增加 `is_primary`/
  `active`/`revoked_at`（含幂等 ALTER 迁移）；`insert_did_binding` 自动为首个
  `(address,purpose)` 设 primary；新增 list/get_primary/set_primary/revoke（撤销后自动提升
  最新 active 行）方法；`get_did_binding_purpose` 仅返回 active。测试覆盖双绑 primary 切换
  与 soft revoke。尚未增加 binding 管理 API、邮件签名 DID 轮换和审计。
- **2026-12-15（Goal B 轮 11：binding 管理 API）**：新增
  `AIMailDidBinding-v1` 新 DID 持有证明；gateway 新增 `POST /api/v1/did/bindings`
  （新 DID + proof，创建 EmailBinding 锚并插入 1:N 绑定）、
  `POST /api/v1/did/bindings/primary`、`POST /api/v1/did/bindings/revoke`
  （soft revoke 并按 purpose 自动提升 primary）。V4 探针覆盖 enroll→switch→revoke，
  并确认旧 mail-signing binding 保留。客户端 mail-signing DID 轮换命令与 EmailBinding/域名锚
  续期（M3.6）尚未接入。
- **2026-12-15（Goal B 轮 12：M3.4 sealed 核心原语）**：`aimail-types` 增加
  `SecurityLevel`；`aimail-protocol::sealed` 实现 X25519/HKDF-SHA256/XChaCha20-Poly1305 的
  slot wrap/unwrap、body、attachment 原语，以及 canonical envelope JSON
  (`SealedEnvelope`, `SealedSlot`, `SealedBody`, `SealedAttachment`)。测试覆盖 slot/body/附件
  往返、错误收件人/锚拒绝、canonical key 排序、未知字段拒绝。尚未实现完整封套构建、内/外签、
  附件包、发送/接收、四级选择和网关透传/trusted 校验。
- **2026-12-15（Goal B 轮 13：sealed 附件包/外层投影）**：`aimail-protocol::sealed` 增加
  `AIMAIL-SEALED-ATT-v1` 附件包 pack/parse（magic、u32 大端头长、canonical header、variant
  len、payload 顺序/尾字节校验）和外层 `Content-v1 enc=sealed-v1` 投影（封套原始字节 SHA-256，
  附件行 0，不做 body 规范化）。测试覆盖附件包往返/尾字节拒绝与外层投影字节。尚未实现完整
  封套构建、内/外七行签名、发送/接收、四级别选择与失败回执。
- **2026-12-15（Goal B 轮 14：sealed 四级别封套构建）**：新增 `build_envelope`，接受
  restricted/confidential/secret、收件人 KeyEncryption 公钥/kid（含发件人自己）、inner wrapper
  和附件明文，按共享/逐人规则生成 slots、bodies、sealed 附件包与 envelope；测试对三个级别
  逐收件人解 slot、解密正文、按 bundle 解密附件并核对明文。尚未构建嵌套内/外 DID 签名头和
  最终封套签名，也未接入发送/接收。
- **2026-12-15（Goal B 轮 15：sealed 内/外签）**：新增 `seal_message`：生成 inner
  `DID-Signature`（Content-v1 明文哈希）、inner wrapper、封套、sealed 附件包、外层
  `DID-Signature`（`enc="sealed-v1"`，外层 Content-v1 覆盖封套字节）；测试用真实 Ed25519
  签名验证内/外签，并逐级解 slot/解密正文/验证 inner_sig。尚未接入发送/接收、固定向量和失败
  回执。
- **2026-12-15（Goal B 轮 16：sealed 收件解封）**：新增 `open_sealed_message`：解析封套、
  校验 outer enc marker/rh/outer bh、用 sender did:key 验外层签名、匹配 recipient/kid slot、
  解 bundle、解正文、解析 inner wrapper、校验附件 bundle_hash/ct_hash 并解密附件、重建内层
  Content-v1 并验 inner_sig。测试覆盖三级打开、附件明文和篡改封套拒绝。尚未接入收件管线、
  发送预检、固定向量、失败回执。
- **2026-12-15（Goal B 轮 17：sealed 网关透传）**：gateway webhook payload 检测
  DID-Signature `enc="sealed-v1"` 后跳过 bodyproc/HTML 转换/预览日志，保留 envelope 原始字节；
  解析 envelope 后写入 `did.enc={v,alg,level}`；测试验证 sealed body 不被改写、enc 字段和
  signature 清空。发送/收件 SDK 管线及失败回执尚未接入。
- **2026-12-15（Goal B 轮 18：sealed 发送接入）**：`Send` 增加 `security_level`，Python
  `send_mail`/FFI 暴露可选参数（默认 plain），Node FFI 可选参数；`aimail-tools::send`
  在 restricted–confidential–secret 下先解析发件人本地 KeyEncryption key 与收件人公钥，
  缺失返回 `kem_no_key`，不上传明文附件；通过 `seal_message` 生成封套，外层 DID-Signature
  `enc=sealed-v1`，只上传 sealed 附件包，payload 不带 `body_signed`。测试覆盖 restricted
  self-send 上线封套、无明文上传。远端收件人 key lookup 与多收件人路径仍待端到端测试。
- **2026-12-15（Goal B 轮 19：sealed 远端收件人发送测试）**：send 测试加入远端 bob
  KeyEncryption 查询（gateway key-list 响应）、slot 生成、发送封套并用 bob 的 X25519 私钥
  通过 `open_sealed_message` 解封/验 inner/outer 签名；验证只上传封套附件包、不发送明文。
  host 的 `security_level` 已是可选参数（默认 plain）。收件管线接入、固定向量和失败回执仍待完成。
- **2026-12-15（Goal B 轮 20：SDK sealed 收件解封）**：`DeliveryVerifier` 增加
  `open_sealed` 钩子；`HttpDidVerifier` 在投递前检测 `did.enc`，从地址 binding 的
  `key_encryption_keys` 找到 slot kid 对应本地 X25519 key，解封 envelope、替换明文 body、
  用 inner_sig 代替 outer 供后续 anchor selfcheck，并把明文附件写入本地临时路径。失败时由
  PullService drop 并 ack。测试覆盖 protocol 直接打开与 delivery 解封后 body/inner signature。
  失败回执、`AIMAIL_STORE=sealed`/搜索边界和固定向量仍待完成。
- **2026-12-15（Goal B 轮 21：sealed 固定向量）**：新增 `SealEntropy` 和
  `build_envelope_with_entropy`；`tests/fixtures/sealed_vectors.json` 固定了 X25519 派生、
  restricted envelope 和 secret+附件 envelope 的 canonical JSON；`tests/sealed_vectors.rs`
  逐字节复核。生成器位于 `examples/gen_sealed_vectors.rs`。这只是协议向量，尚未覆盖完整
  send/receive 的固定签名链、失败回执与存储模式。
- **2026-12-15（Goal B 轮 22：mail-signing DID 轮换命令）**：`FileKeystore` 支持非 primary
  追加 key 与 promote；`aimail-client::mail_rotation::rotate_mail_signing` 生成新 mail-signing
  DID，签 `AIMailDidBinding-v1`，经 gateway 绑定 API enroll、切 primary，再本地切 primary 并
  更新 `did_mail`/`did_anchor_id`/`did_mail_history`，旧 key/旧 anchor 保留。mock gateway
  测试覆盖两段请求和 binding 更新。尚未接 CLI/FFI，也未实现 EmailBinding 手工撤销/续期。
- **2026-12-15（Goal B 轮 23：DomainControl 起点）**：`aimail-protocol` 增加
  `domain_control_txt_name`/`domain_control_txt_value`；gateway 新增
  `domain_control_anchors` 本地状态表和 upsert/get/set-state 方法；创建 system domain 时，
  配置了 chain_anchor 的情况下向 chain-owner 创建 DomainControl 锚并记录 TXT 指引。
  尚未实现 DNS TXT 查询/复核、EmailBinding 写入闸门、续期和域控管理 API。
- **2026-12-15（Goal B 轮 24：DomainControl DNS TXT 查询）**：gateway 新增
  `TxtResolver` 端口与 hickory 实现，`_email-verification.<domain>` TXT 值精确匹配
  `ev-anchor=chain:<anchor_id>`；`check_domain_control` 查询并更新本地 pending/verified/failed
  状态。测试覆盖精确 TXT 匹配和 resolver 注入。尚未把闸门接入 EmailBinding 写入/续期、管理 API
  或激活负例。
- **2026-12-15（Goal B 轮 25：DomainControl 写入闸门）**：`HttpState` 增加
  `TxtResolver` 注入；fresh-install 激活在写 EmailBinding 前强制查询
  `_email-verification.<domain>`，校验 TXT 值以及 chain-owner DomainControl 锚的
  type/issuer/subject/revoked/valid_until/payload_hash；失败返回 `domain_control_required`
  并阻断激活。V4 探针注入静态 TXT 并创建真实 DomainControl 锚后继续激活；server 配置把
  hickory resolver 接入。尚未实现管理 API、TXT 指引返回、续期/撤销和失败响应细分。
- **2026-12-15（Goal B 轮 26：DomainControl 管理 API）**：gateway 新增
  `GET /api/v1/domain-control/:domain`（anchor_id/txt_name/txt_value/state/verified_at/
  last_checked_at/last_error/valid_until）和 `POST .../verify`（使用注入的 TXT resolver
  重跑 TXT + chain-owner DomainControl 锚校验）。两者要求 system/platform scope 和域匹配。
  尚未实现 reissue/撤销 API、续期流程、管理面审计和 Web 状态展示。
- **2026-12-15（Goal B 轮 27：绑定生命周期）**：fresh-install 下
  `POST /api/v1/did/bindings` 也经过 DomainControl TXT/锚闸门；新增
  `POST /api/v1/did/bindings/renew`，在闸门通过后创建新 EmailBinding 锚并更新本地 active
  binding 的 anchor_id；`/bindings/revoke` 先撤销 chain-owner 锚再本地 soft-revoke。V4
  探针新增续期断言（anchor 变化、本地更新、旧锚撤销路径）。
- **2026-12-15（Goal B 轮 28：M3.1b trusted 复算）**：`DidConfig` 增加
  `reject_on_integrity_fail`（默认 false）和 `recipient_binding`（off/signal/strict）；
  `Reason`/contract 增加 `envelope_mismatch`。gateway 在 `trusted` 模式对 SMTP 实际收到的
  subject/body/attachments 复算 plain Content-v1 或 sealed 外层哈希，校验 rh、附件 bundle
  hash；结果写成带 `integrity-source=gateway` 的 trusted 语法，缺内容为 delegated；新增
  integrity 拒收开关（必须 address=verified）和 envelope RCPT 与 To∪Cc 比对。尚未做 SMTP
  端到端网关矩阵、webhook 路径证据、模板生成器的 trusted 场景和完整篡改矩阵。
- **2026-12-15（Goal B 轮 29：DomainControl 重发/撤销）**：新增
  `POST /api/v1/domain-control/:domain/reissue`（新 DomainControl 锚 + 新 TXT，本地 pending）
  和 `.../revoke`（先撤销 chain-owner 锚，再本地 state=revoked）；管理 API 只允许
  system/platform scope 且域匹配。尚未实现审计事件、自动过期提醒和 EmailBinding 续期联动。
- **2026-12-15（Goal B 轮 30：M3.5 能力位）**：gateway `/health` 与 `/api/v1/whoami` 报告
  `did_auth=true`、`did_mode`、`sealed=true`；SDK `GatewayCapabilities` 解析 `sealed`/
  `did_mode`；Python/Node FFI `capabilities()` 四个 bit 切为 true，L0 源码 checkout 断言同步
  更新。仍未删除旧 HMAC/API key 路径，也未实现全局退役报告。
- **2026-12-15（Goal B 轮 31：sealed 失败回执）**：sealed 解封失败时 `HttpDidVerifier`
  用本地 mail-signing key 生成 plain 已签名回执，带 `X-Aimail-Receipt: sealed-failure`，
  body 含原 message-id/原因/建议但不引用原文；回执经 `/api/v1/send` 发送。本地
  `receipts.json` 实现同一 `(local,from,message_id)` 一次及每发件人每小时 10 封上限；
  带 receipt 标记的邮件不触发回执。测试覆盖标记识别与限流；真实网络回执发送和离线故障
  审计仍待补。
- **2026-12-15（Goal B 轮 32：AIMAIL_STORE=sealed 发件快照）**：`send` 在
  `AIMAIL_STORE=sealed` 时只为 sealed 邮件保存 envelope 密文和 sealed 附件包，快照写入
  `store_mode=sealed`，不再写明文 body/附件，也不建 FTS 行；默认模式仍保留明文快照和索引。
  测试覆盖 sealed 快照只含 envelope。收件端存储/搜索边界和显式解锁仍待完成。
- **2026-12-15（Goal B 轮 33：did status 基础诊断）**：`aimail-client::status::did_status`
  输出本地 did status 文档（binding、mail/api DID、轮换历史、KeyEncryption kid/公钥/历史、
  health/gateway mode、anchors）；链字段只读 gateway 公共 `/api/v1/did/anchor` 和 `/health`，
  不直连 chain-owner；不输出 seed/私钥/共享秘密。Python FFI `did_status`（JSON）与 Node FFI
  暴露，ABI minor 按加法导出抬到 1.21，freeze 列表/文档同步。slots 指标、domain_control
  anchor 状态、策略来源、能力闸门和完整 gateway 字段仍为占位/未知；redaction 测试仅覆盖
  本地 binding 文档。
- **2026-12-15（Goal B 轮 34：SDK HMAC 回退删除）**：`aimail-transport` 的
  `signed_headers` 删除 API-key `X-Api-*` HMAC 回退并移除 `aimail-auth` 依赖；没有 DID
  request signer 时不再发认证头（网关拒绝），只保留 DID-signed httpsig。新增测试。仍有
  网关侧 API-key/HMAC 认证、FFI `sign_v1`/`compute_api_signature`、L2 host 的 HMAC helper
  和 AIMail M2 本地面数据，属 M3.5 剩余删除面。
- **2026-12-15（Goal B 轮 35：slots 诊断状态）**：`HttpDidVerifier` 在 sealed 解封成功/失败
  后写地址本地 `did/slots.json`（last_seen_level、last_decrypt_at、failures_by_reason 计数）；
  `did status` 读取该文件填充 slots，不再只是占位。测试覆盖引擎写入和 status 读取。gateway
  last_result/last_integrity、domain_control 状态和 policy 来源仍为占位。
- **2026-12-15（Goal B 轮 36：gateway last result 诊断）**：`HttpDidVerifier` 在每次 DID
  验证后写地址本地 `did/gateway.json` 的 `last_result`（verdict）与 `last_integrity`
  （gateway integrity claim）；`did status` 读取并填充 gateway 字段。`recipient_binding` 和
  gateway mode 仍依赖外部/health，`policy` 和 domain_control 状态仍为占位。
- **2026-12-15（Goal B 轮 37：DomainControl 诊断）**：fresh-install 激活响应增加
  `domain_control_anchor_id`/`domain_control_txt_value`；`aimail-client::bind` 将其写入 binding
  extra；`did status` 通过 gateway 公共 anchor 接口读取 DomainControl 锚状态，并返回 TXT 值。
  测试覆盖 binding extra 到 status。DomainControl 的 last_checked_at/管理面 verify 时间尚未
  进入 SDK 诊断。
- **2026-12-15（Goal B 轮 38：health 的接收绑定与策略）**：gateway `/health` 增加
  `recipient_binding` 和 `reject_on_integrity_fail`；`did status` 从 health 读取实际
  recipient_binding，并把默认 policy 输出为 `Enforce/default`。`auth_retirement` 仍为占位，
  domain_control `last_checked_at` 仍未暴露给 SDK。
- **2026-12-15（Goal B 轮 39：sealed 收件附件）**：delivery 测试扩展为带附件包的真实
  seal_message/open_sealed 路径，断言解封后 envelope.attachments 指向本地明文文件，内容正确
  且不是原始 bundle 路径。收件端 `AIMAIL_STORE=sealed` 仍待实现。
- **2026-12-15（Goal B 轮 40：auth_retirement 诊断）**：`/health` 增加 `hmac_policy`
  （fresh-install 为 reject-agent，其余 allow）；`did status` 的 `auth_retirement.global_hmac_policy`
  读取该值，不再固定 unknown。网关并未删除 HMAC 路径，只是如实报告当前兼容策略。
- **2026-12-15（Goal B 轮 41：did status primary 真值）**：mail_signing.primary 和
  api_access.primary 不再硬编码 true，而是比较 binding 的 did 与本地 FileKeystore primary
  的 did:key；测试断言两者为 true。did status 仍不写任何 seed/私钥。
- **2026-12-15（Goal B 轮 42：trusted 签名闭环测试）**：新增真实签名 payload + 内容
  evidence 测试：正确正文得到 `result=verified; integrity=pass; integrity-source=gateway`，
  篡改正文得到 `result=failed; integrity=fail; ... reason=body_hash_mismatch`，并验证
  reject_on_integrity_fail 开关。尚未做 SMTP receiver 级三模式矩阵和 sealed 签名 payload
  的端到端组合。
- **2026-12-15（Goal B 轮 43：trusted sealed 外层闭环）**：新增真实 seal_message 外层签名
  测试：不持有收件人私钥、仅用 evidence 复算 sealed 外层并校验 bundle hash，得到
  `integrity=pass`；篡改 envelope 后得到 `integrity=fail`。至此 plain 与 sealed 外层都有
  签名 payload + evidence 的 trusted 测试。
- **2026-12-15（Goal B 轮 44：AIMAIL_STORE=sealed 收件存储）**：`open_sealed` 在 sealed
  存储模式记录 envelope/bundle 密文；PullService `record_inbound` 在 sealed 模式下写只含
  envelope、ciphertext bundle 和元数据的快照，去掉 `did.body_signed`/Agent signature，并跳过
  FTS 行。测试覆盖 snapshot 的 body/store_mode、无 body_signed、index_count=0。默认模式不变。
- **2026-12-15（Goal B 轮 45：DomainControl 状态读取）**：gateway 增加无认证的
  `GET /api/v1/domain-control/:domain/status`，只返回 TXT/anchor 公共状态（anchor_id、txt、
  state、verified/last_checked、last_error、valid_until）；`did status` 读取该接口并填充
  state/last_checked_at/txt_value。管理写接口仍需认证。测试覆盖 status 在无网关时回退到
  binding extra。
- **2026-12-15（Goal B 轮 46：agent HMAC 退役）**：gateway auth 对 agent-only scope key 的
  HMAC 请求返回 401 `auth_scheme_retired`，要求 DID-signed 请求；system/agent_admin/
  platform 管理 key 的 HMAC 仍保留。更新原有 agent 机制测试为管理 scope，新增
  `agent_hmac_is_retired`；agent probe 测试改用真实 DID 请求。gateway lib 475 tests 通过。
  旧 API-key CRUD、管理面 HMAC、FFI HMAC helper 与 AIMail M2 本地状态仍在。
- **2026-12-15（Goal B 轮 47：接收人地址归一化）**：M3.1b evidence 的 To/Cc 用
  mailparse 解析 display-name/group 为 addr-spec 后再算 rh 和 envelope binding；envelope RCPT
  也归一化。测试把 To 改成 "Alice <Alice@Example.com>"，recipient_binding 仍判定匹配。
- **2026-12-15（Goal B 轮 48：sealed 签名固定向量）**：新增 `seal_message_with_entropy`；
  fixture 增加 signed_message 场景（固定 sender/recipient/encryption/signing seed 和
  entropy），逐字节校验 envelope JSON、outer/inner DID-Signature、outer/inner bh、rh 和附件
  bundle base64。X25519/restricted/secret+附件向量保持不变。
- **2026-12-15（Goal B 轮 49：KeyEncryption 客户端撤销）**：新增
  `aimail-client::key_encryption::revoke_key_encryption`：经 gateway
  `/api/v1/did/key-encryption/revoke` 撤销当前 KeyEncryption 锚，成功后清空 binding
  `key_encryption_ref`（保留本地 key 和 anchor→key 历史映射以便历史邮件解密/诊断）。mock
  gateway 测试覆盖撤销、binding 更新和旧 key 保留。
- **2026-12-15（Goal B 轮 50：轮换/撤销 FFI）**：Python/Node FFI 暴露
  `rotate_mail_signing`、`rotate_key_encryption`、`revoke_key_encryption`（email 与可选 home，
  返回 JSON）；Python `_ffi` reexport 同步；加法导出使 ABI minor 升到 1.22，freeze 列表、
  生成常量与 M1 freeze 文档同步；client 测试 4 项通过，freeze 通过。仍未提供 command-line
  wrapper，也未删除管理面 API-key/HMAC 或 M2 状态。
- **2026-12-15（Goal B 轮 51：DomainControl 审计事件）**：新增
  `domain_control_events` 表和 record/list 方法；写入 issued/reissued/revoked，
  verify 路径写 verified/failed/dns_error；公共 status 返回最近 20 条事件。存储测试覆盖事件
  写入/读取。尚无告警通知通道，也未做事件保留/清理策略。
- **2026-12-15（Goal B 轮 52：fresh install 不再签发 agent API key）**：fresh-install 的
  `activate_address_code` 跳过 agent API-key 生成（raw_key/API key id 为空），DID auth 无法
  从 API key 找 system_id 时新增 system_domains.address 归属回退；V4 断言激活后没有 agent
  API key 且 DID 请求仍成功。legacy 模式保留 key 签发以便管理面兼容。
- **2026-12-15（Goal B 轮 53：auth_retirement.switched_at）**：did status 的
  `auth_retirement.switched_at` 读取 binding.activated_at（DID 激活切换时间）而非固定 null；
  测试覆盖该字段。last_hmac_at/api_access.last_success 仍无本地记录。
- **2026-12-15（Goal B 轮 54：api-access DID 轮换）**：client binding 现在保存
  `did_api_anchor_id`（激活响应映射）；新增 `mail_rotation::rotate_api_access`：新 api-access
  key → 绑定 enroll → primary 切换 → 本地 promote → binding.did_api/did_api_anchor_id/
  did_api_history 更新，旧 did/锚保留。mock gateway 测试覆盖请求与 binding 更新。尚未暴露 FFI。
- **2026-12-15（Goal B 轮 55：api-access 轮换 FFI/诊断）**：Python/Node FFI 新增
  `rotate_api_access`；ABI minor 升到 1.23，冻结列表同步；did status 的 api_access 增加
  anchor_id（did_api_anchor_id）和 rotation_history（did_api_history）。client status 测试
  覆盖两项。管理面 API-key/HMAC、M2 本地状态仍是 legacy 剩余面。
- **2026-12-15（Goal B 轮 56：回执发送集成测试）**：新增 mock gateway 测试走真实
  `open_sealed` 失败路径，验证 POST `/api/v1/send`、DID-auth headers、receipt 的 to/marker/
  DID-Signature，以及正文不含原始密文；测试发现并修复回执调用
  `signed_headers_for_home` 未传 local address 导致未带 DID 鉴权的问题。
- **2026-12-15（Goal B 轮 57：downgrade 检测）**：外签 `enc=sealed-v1` 但 body 不是
  envelope 时，gateway payload 仍保留 did.enc 标记（alg/level unknown），SDK open_sealed 和
  trusted 复算对非 JSON 明文返回 `downgrade`，而不是静默按普通正文处理；JSON 但结构不合法的
  仍为 `sealed_unsupported`/`not_verifiable`。trusted sealed 测试增加 downgrade 断言。
- **2026-12-15（Goal B 轮 58：删除 AIMail M2 本地锚状态）**：gateway 不再创建/读取
  `did_anchors` 表（schema 显式 DROP），删除 DidAnchorRow 和 insert/get 方法；activation 的
  DID 注册无条件要求 chain-owner anchor client，`GET /api/v1/did/anchor` 只代理 chain-sdk。
  V4 移除 M2 表断言后仍通过，gateway lib 475 tests 通过；旧的非-DID 激活仍保留 API-key 兼容。
- **2026-12-15（Goal B 轮 59：M2 dead helper 清理）**：删除不再使用的
  `new_anchor_id`/`issuer_did` 及对应测试，更新 did.rs 模块说明为 chain-owner 权威；bind proof
  仍用于 activation，不作为本地锚状态保留。gateway core::did 测试通过。
- **2026-12-15（Goal B 轮 60：sealed 发送预检测试）**：新增两条 send 测试：无本地
  KeyEncryption key 时返回 `kem_no_key` 且不 POST/上传；未知 security_level 直接失败且不发。
  既有 restricted/remote/open 测试继续通过。
- **2026-12-15（Goal B 轮 60 续：三模式矩阵）**：trusted plain 测试改为同一 payload/evidence
  覆盖 transparent=None、verified=address+delegated、trusted=address+pass+source 三种结果；
  gateway core::did_auth 测试通过。另尝试 `cargo test --workspace` 时 PyO3 绑定因本机缺
  Python 链接符号失败（环境问题，不是断言失败）；各 crate/目标测试已分别验证。
- **2026-12-15（Goal B 轮 61：DomainControl 状态路径测试）**：新增 DB 级测试覆盖
  check_domain_control 的 TXT 成功/失败、状态 verified/failed 和对应审计事件；注入
  TxtResolver 仍用于确定性测试。domain_control lib 测试通过。
- **2026-12-15（Goal B 轮 62：DomainControl write gate 测试）**：新增 fake anchor source
  覆盖 require_domain_control 的通过路径、chain-owner 锚 revoked 被拒、anchor source 缺失被拒；
  与 TXT 成功/失败测试一起覆盖 gate 的两层条件。domain_control lib 测试通过。
- **2026-12-15（Goal B 轮 63：RecipientKeyResolver 选择测试）**：为
  `aimail_protocol::recipient_keys::choose_key_with_kid` 增加测试：最新 created_at 选择，
  以及 revoked/expired/错地址/payload_hash 不符全部跳过；同时验证选出的 X25519 公钥长度。
- **2026-12-15（Goal B 轮 64：did status anchors/events 扩展）**：anchors 数组增加
  api-access EmailBinding 和 DomainControl 条目；domain_control 增加最近事件数组（来自公共
  status 接口）。测试断言 anchors 至少包含 EmailBinding/DomainControl，并保留 redaction。
- **2026-12-15（Goal B 轮 65：api_access.last_success）**：send 成功、PullService poll/ack
  成功后分别写地址本地 `did/api_access.json` 的 send/did_pull/ack Unix 时间戳；did status
  读取并输出 api_access.last_success。client status 测试覆盖 send 时间戳。测试/文档里的
  last_hmac_at 仍无本地记录。
- **2026-12-15（Goal B 轮 66：回执 sendable 检查）**：失败回执发送前查询 gateway 公共
  `/api/v1/did/keys/<from>?purpose=key-encryption`，只有 From 有 KeyEncryption key 的
  aimail 地址才发送；无 key 或查询失败则跳过。回执集成测试的 mock gateway 增加该 GET 并验证
  URI；随后 POST /send 仍带 DID auth 和 receipt marker。
- **2026-12-15（Goal B 轮 68：status 写入验证）**：send 成功测试增加对
  `<binding>/did/api_access.json` 的检查，断言 send 时间戳写入；与 status 读取测试形成
  写读闭环。工具测试 106 项仍通过。
- **仍未通过本门**：V5 旧 API-key/HMAC 代码（管理面）与 legacy 激活/绑定兼容代码尚未全部移除、
  M3.1b trusted 完整 SMTP 矩阵、release tag/owner 签字尚未完成；不得宣称规范冻结。


## Goal B 收口记录（M3.3–M3.7）

- M3.3：KeyEncryption 发布/查询/轮换/撤销、recipient key 选钥、mail/api-access/KeyEncryption 客户端轮换与绑定 1:N。
- M3.4：sealed-v1 四种密级、内/外签、槽、附件 bundle、固定向量、发送/收件、失败回执、`AIMAIL_STORE=sealed` 双端存储与搜索边界、downgrade 检测。
- M3.5：agent 请求 DID/httpsig；agent-only HMAC 认证退役；SDK HMAC 回退删除；fresh-install 不签发 agent API key；`AIMail M2` 本地锚表删除。
- M3.6：DomainControl anchor/TXT、写入闸门、管理 API、重发/撤销、审计事件。
- M3.7：`did status` 本地诊断、FFI、anchors/slots/domain_control/gateway/last_success。
- M3.1b：transparent/verified/trusted 结果组合、plain/sealed 完整性复算、篡改与 downgrade、拒收开关。
- 管理面 system/platform API-key HMAC 仍保留在网关管理作用域，不属于 agent 请求路径；Goal C 的 release notes、V1–V6 证据、L2/L3 矩阵与 tag/sign-off 不在本收口内。
- 最终验证：AIMail workspace（排除 native binding）通过；gateway lib 通过（一个并行临时目录测试单独复跑通过）；V4 通过；`cargo xtask freeze` 通过。


## 后续清理（用户要求）

- **legacy activation API-key 分支删除**：`activate_address_code` 在所有模式下都不再生成
  agent API key，返回空 raw_key/key_id；相应测试改为断言无 key、claim 语义仍成立。
- **SMTP receiver trusted 测试**：新增 receiver 级测试，真实 MIME + DID-Signature + trusted
  模式：正确正文返回 250，篡改正文且 reject_on_integrity_fail=true 返回 550；覆盖 receiver
  的 MIME 解析、DID header 提取、evidence 组装与 rejection 分支。
- 管理面 system/platform/agent_admin API-key HMAC 仍保留为管理认证；agent-only HMAC 已全局
  退役。非 fresh 模式不再签发 agent API key。

## SDK 激活/绑定 DID-only 迁移（临时小目标）

- `Binding` 删除 `api_key`；所有地址激活响应/客户端不再读取、返回或持久化 `raw_key`。
- Rust 客户端 `bind_address` 不再签发/交付 agent API key，激活成功必须带回 `did_anchor_id` 并写入 DID 字段；send 的 `has_api_key` 门禁删除。
- `aimail-tools` 的 send/address/lifecycle/calibrator 改为 DID 绑定判定；`aimail_address` bind 由内核 `bind_address` 完成，生命周期层只完成连接文件与 pointer。
- `aimail-transport` 的 `ServiceConfig`/signed-header 接口删除 `api_key` 参数，统一用 DID/httpsig；Python/Node FFI 相应删除 api_key/has_api_key 参数（含 `signed_headers_json`、send、contacts、calibrator）。
- Python SDK：`GatewayClient`、system pull、board fallback、binding provenance、activation/persist 均去掉 agent API key；新增 DID 必填判定。Python L0：299 passed，4 个 wheel-layout 用例因本机未安装 `maturin` 无法构建 wheel（环境问题）。
- TypeScript SDK：`GatewayClient` 改用 `signedHeadersJson`；激活、binding、pull、host、board 仅 DID 或显式 board Bearer token；删除 HMAC helper。`tsc --noEmit`、`pnpm run build`、vitest（60 files / 390 passed / 2 skipped）通过。
- 管理面 system/platform/agent_admin API-key HMAC 仍作为管理认证保留；agent 侧不再有 API-key 兼容路径。

## Goal C 启动状态（M3.8，2026-12-15）

- V1–V4/V6 已在本机最终工作树上复跑（did-sdk 70 / chain-sdk 134 / chain-owner 71 /
  AIMail Rust 489 / gateway 479 / Python L0 299 / TS 390 passed；详见
  [M3 release notes](aimail-m3-release-notes.md) 与证据目录 README）。
- V5 的 agent 路径已清理为 DID-only、fresh install 无本地 did_anchors、无 agent API key；
  管理面 system/platform/agent_admin API-key HMAC 保留为独立管理认证，owner 已于
  2026-12-15 确认其不在 agent 路径范围。
- L2/L3 M3 矩阵尚未运行；当前环境缺少宿主镜像、LLM API key、已发布的 M3 gateway/SDK。
  L2/L3 脚本中的旧 binding api_key 探针仍需迁移。
- 最终 tag、release assets、pins.env、owner sign-off 均未创建/完成；M3.0a 与 M3.8 签字仍
  pending。当前不能宣称规范冻结或 M3 发布。
