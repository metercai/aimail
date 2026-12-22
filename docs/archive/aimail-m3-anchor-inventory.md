# AIMail M3 锚定物清单与安全风险

日期：2026-12-17  
状态：当前实现快照（分析文档，不新增协议行为）  
范围：`aimail`、`aimail-gateway`、`aimail-advanced`、`chain-owner` 的 M3 锚定实现。

## 0. 摘要

当前 AIMail M3 真正使用的链上（chain-owner）锚只有三类：

1. `EmailBinding`：`DID ↔ 邮箱地址` 的绑定锚。
2. `KeyEncryption`：某地址的 X25519 加密公钥锚。
3. `DomainControl`：某域名由某个 issuer 控制的锚，配合 DNS TXT 使用。

`chain-owner` 本身还支持 `DidDocument`、`Warrant`、`Delegation`、`OrgMembership`、
`IssuedVc`、`GatewayAccess`、`Custom` 等锚类型，但 AIMail M3 没有把它们作为产品锚使用。
下文只把这三类称为“M3 链上锚”。

另外还有两类容易和链上锚混淆的本地对象：

- **地址拉取锚**：`address_anchor` / `X-Aimail-Anchor`，是客户端本地工作区锚的 opaque witness，
  用于阻止编辑本地 binding 后把邮箱“搬到”另一个客户端；它不在 chain-owner，不构成链上信任。
- **本地引用**：`did_bindings`、`did_anchor_id`、`did_api_anchor_id`、`key_encryption_ref`、
  `domain_control_anchor_id` 等，是指向锚记录的索引/引用，不是新锚类型。

M3 的信任根是**集中式的**：chain-owner（及其 root、Issuer 参与者、attestation signer）和
Gateway 的 issuer 配置仍是信任权威。M3 不能对外声称“无需信任服务商”。

## 1. 三类锚的共同模型

### 1.1 AnchorRecord

锚记录由 chain-owner 保存，`AnchorRecord` 的主要字段：

| 字段 | 含义 |
|---|---|
| `anchor_id` | chain-owner 分配的 `0x` + 64 位十六进制序号（当前 centralized 实现为单调序号） |
| `anchor_type` | `EmailBinding` / `DomainControl` / `KeyEncryption`（M3 使用） |
| `submitter_id` | 提交者的 participant id |
| `issuer_did` | 签发者 DID；当前要求等于参与者的 `controller_did` |
| `delegated_by_did` | 委托签发者，普通签发为空 |
| `payload_hash` | 对规范 preimage 的 BLAKE2b-256，带 `blake2b:` 前缀 |
| `revoked` | 是否撤销；撤销优先于有效期 |
| `created_at` | 创建时间（Unix 秒） |
| `valid_until` | 过期时间；`0` 表示永久 |
| `subject` | `Email(email)` 或 `Domain(domain)`；M3 锚按类型要求 subject |
| `public_payload` | 当前仅 `KeyEncryption` 使用，保存 `{did, enc_pub_b64}` |

`chain-owner` 不保存 preimage 原文，只保存 `payload_hash`、subject 和公开载荷；preimage 的
规范字节由 `aimail-protocol` 和 SDK 重新构造。链上记录只能证明“某 issuer 在某个时间提交了
这个 hash”，不能单独证明邮箱归属；归属还依赖 Gateway 的地址鉴权、DID binding 和
DomainControl/TXT 闸门。

### 1.2 Preimage 与 hash

规范实现在 `rust/crates/aimail-protocol/src/anchor.rs`：

```text
EmailBinding-v1\n{did}\n{email}\n{issuer_did}\n

DomainControl-v1\n{domain}\n{issuer_did}\n

KeyEncryption-v1\n{did}\n{email}\n{issuer_did}\n{enc_pub_b64}\n
```

- 邮箱统一转小写，域名按规范处理；
- 字段必须非空，不能包含 CR/LF；
- hash 为 BLAKE2b-256，表示为 `blake2b:<hex>`；
- 另有 `KeyEncryptionPublish-v1`（`address`, `enc_pub_b64`, `ts`, `signing_did`），这是
  “地址所有者允许发布新加密公钥”的请求证明，不是链上锚的 preimage。

### 1.3 生命周期判定

`anchor::state` / `anchor::check`：

- 先校验锚类型；
- 再校验 `payload_hash`；
- `revoked == true`：立即失效；
- `valid_until` 为 `0` 视为永久，否则 `now > valid_until` 视为过期；
- 撤销优先于过期。

Gateway 创建 M3 锚时通常设置 365 天；但 chain-owner 允许提交者设置任意 `valid_until`
（包括 `0`）。因此“1 年”是 Gateway 的策略，不是 chain-owner 的强制上限。

### 1.4 签发链路

```text
SDK / Host
   │ 地址 API key + 地址 DID proof / 地址授权
   ▼
Gateway
   │ 构造 preimage → payload_hash
   │ 以参与方身份调用 chain-sdk
   ▼
chain-owner
   │ chain-account 签名认证 + participant 角色 + 类型/subject/domain 校验
   │ 保存 AnchorRecord（hash、subject、public_payload）
   ▼
后续读取（Gateway / SDK）→ 重新构造 preimage、核对 hash、生命周期和 subject
```

Gateway 的锚来源由 `[chain_anchor]` 配置，核心字段：

- `participant_id`：在 chain-owner 注册的参与者 id；
- `controller_did`：当前为 `did:web`，即签发者/参与者身份根；
- `operator_key` / `participant_did_key`：chain-account 与 participant DID 密钥；
- `attestation_trust_root`：可选，G8 attestation signer 的 pin；
- `key_vault_path` 等：链侧密钥库。

anchor issuer 来自 `AnchorSource::participant_did()`（当前即配置的 `controller_did`），不是
地址 `did_mail` / `did_api`，也不是 `AimailClientId`。

### 1.5 chain-owner 侧的校验边界

`chain-owner` 在 `services/centralized-chain/src/api.rs` 中：

- 写请求必须以 chain-account 的 sr25519 签名认证，且参与者是 active 的 `Issuer` 或
  `ChainOwner`；
- 普通 `create_anchor` 的 `issuer_did` 必须等于认证参与者的 `controller_did`；
- 锚类型必须已注册；
- 对 M3 三类锚强制 subject 类型：`EmailBinding`/`KeyEncryption` 必须是 Email，
  `DomainControl` 必须是 Domain；
- subject 的域名必须在参与者的 `authorized_domains` 中；
- `payload_hash` 不能为空；
- 只有 submitter 或 chain-owner root 可以撤销/续期；
- 没有撤销的锚可以续期，永久锚不能续期；
- 锚 ID 是单调序号，不是随机值。

chain-owner **不校验 AIMail 的 preimage 内容**。它只校验锚类型、subject 类型、issuer/domain
权限、hash 非空和生命周期；preimage 的重新计算由 Gateway 和 SDK 负责。

### 1.6 G8 attestation

chain-owner 的 `/anchors/{anchor_id}/attested?nonce=...` 使用
`AnchorAttestation-v1\n{nonce}\n{attested_at}\n{anchor_json}` 生成 Ed25519 proof，proof 的
`signer` 是一个 `did:key`，配置来自 `[attestation]`（seed 环境变量或 KeyVault）。

Gateway 的 `AnchorSource::get_anchor_attested` 只有在配置了 `attestation_trust_root` 时才调用
`verify_attested_anchor`；未配置时直接把 attestation 返回。SDK 的 `DeliveryVerifier` 只在配置了
trust root 时请求带 nonce 的 attested 版本并验签；没有 trust root 时接受普通 anchor JSON。
因此 G8 在 M3 是**可选的链读加固**，不是默认强制。

## 2. EmailBinding

### 2.1 锚定物

`EmailBinding` 把 `did`、邮箱地址和 issuer DID 绑定到同一个 hash。M3 中一个地址至少有：

- mail-signing DID 的 EmailBinding；
- api-access DID 的 EmailBinding（如果激活时创建）。

local `did_bindings` 表保存 `(did, address, purpose, anchor_id, active, primary)`；它是 anchor
的本地索引，不是第二权威。

### 2.2 签发

1. **激活时创建**
   - `aimail-gateway/src/core/api/activation.rs` 为 `did`（mail-signing）和 `did_api`
     （api-access）创建 EmailBinding；
   - 仅在本地没有对应 DID binding 时创建；
   - payload 由 `email_binding_preimage(did, email, issuer)` 计算；
   - subject 为 `Email(email)`；
   - `valid_until = now + 365 天`；
   - `public_payload = None`；
   - 写入 `did_bindings` 后返回 `did_anchor_id` / `did_api_anchor_id`。

2. **DID binding 管理**
   - `POST /api/v1/did/bindings`（`aimail-gateway/src/core/api/bindings.rs`）：
     地址作用域认证 + 新 DID 对
     `AIMailDidBinding-v1`（见 `aimail-protocol::anchor::did_binding_preimage`）的签名；
     写 chain-owner EmailBinding；写本地 `did_bindings`。
   - `POST /api/v1/did/bindings/renew`：重新生成当前 binding 的 EmailBinding，并更新
     `did_bindings.anchor_id`。
   - `POST /api/v1/did/bindings/revoke`：撤销 chain-owner 上该 binding 的锚，并把本地 binding
     标记为 inactive。
   - `POST /api/v1/did/bindings/primary`：切换 primary；不创建新锚。

3. **邮件签名 DID 轮换**
   - `aimail-client/src/mail_rotation.rs` 生成新的 mail-signing key，调用 binding enroll，
     新锚写入后再切换 primary；
   - 代码没有自动撤销旧 EmailBinding；旧 DID 及其 anchor 保留为历史，旧 anchor 在过期或被
     手工 revoke 前仍可被验证。

### 2.3 验证与使用

1. **Gateway 入站邮件归因**
   - `aimail-gateway/src/core/did_auth.rs` 对 `DID-Signature` 的签名 DID 做本地 Ed25519
     验签，从消息的 `vc` 字段取出 anchor id，读取 chain-owner 锚；
   - 检查撤销、过期、类型、`payload_hash`；
   - 重新构造 `EmailBinding(did, from, issuer)` 并比对 hash；
   - 产生 `DID-Auth-Results`，`verified` 结果还受 Gateway 的 `transparent`/`verified`/`trusted`
     模式和 strict/recipient_binding 配置影响。
   - `aimail-gateway/src/core/smtp/receiver.rs` 把上述结果用于入站邮件的验收/拒绝。

2. **SDK 本地验真**
   - `aimail-engine/src/verify.rs` 从 Gateway/链读得到 anchor 记录后重新构造 EmailBinding
     preimage，调用 `anchor::check`；
   - 这是本地规则，不把 Gateway 的 `verified` 当成事实。

3. **DID 请求认证**
   - `aimail-gateway/src/core/api/auth.rs::did_auth_layer` 的 `X-Aimail-Did` 认证校验请求签名、
     时间窗、nonce、local `did_bindings` 和 purpose=`api-access`；
   - 这条路径**没有读取/校验 chain-owner 的 EmailBinding 锚**，因此锚撤销/过期/链不可用不会自动
     使本地 `api-access` DID 认证失效；需要显式 revoke binding 或后续改造。

4. **读取接口**
   - `GET /api/v1/did/anchor/:anchor_id`（无 nonce）返回最小投影字段；
   - 带 `nonce` 返回 chain-owner 的 `AttestedAnchor`；
   - chain-owner 自身的 `/anchors/:id` 返回完整 `AnchorRecord`，`/anchors/:id/attested` 返回完整
     anchor JSON 的 attestation。
   - 这些读取接口是公开读，凭据是 anchor id，不要求 API key。

### 2.4 主要风险

- **集中式 issuer 权限**：Gateway issuer 可以为其 `authorized_domains` 内任意邮箱创建/撤销
  EmailBinding；chain-owner/root 或 participant 密钥被攻破即破坏信任根。
- **旧锚没有自动撤销**：DID 轮换和 binding renew 只新增锚，旧 EmailBinding 在过期/手工 revoke
  前仍可验证；旧 DID 仍能通过旧锚验证历史签名。如果业务认为旧 DID 应立刻失效，当前路径不足。
- **过期/历史验证**：默认有效期 365 天；超出 valid_until 的旧邮件的验证依赖锚的生命周期，
  存在“历史可验证性”与“有效期”冲突。
- **本地 binding 漂移**：chain-owner 撤销了锚，但本地 `did_bindings` 可能仍是 active；DID 请求认证
  只看本地 binding，可能继续接受已撤销/过期锚的 API-access DID。
- **公开枚举**：anchor id 是可预测的 `0x...` 序号；公开 by-id 和 chain-owner 列表/详情接口会暴露
  锚存在性和部分内容。Gateway 的最小投影能减少字段，但带 nonce 的 attested 响应和 chain-owner
  原始读取会返回完整 anchor JSON。
- **G8 可选**：未 pin `attestation_trust_root` 时，Gateway/SDK 会接受未验签或普通记录；
  “有 attestation”不等于“已强制验证”。
- **subject 粒度**：`authorized_domains` 是域名级授权，不是邮箱级授权；Gateway 的地址认证是
  实际防线。issuer 权限过宽或 Gateway 私钥泄漏会影响同域全部地址。
- **公共信任链**：M3 的锚仍由 chain-owner 集中持有；chain-owner 故障/回滚/不可用会影响验证，
  不能视为防运营方攻击的去中心化信任。

## 3. KeyEncryption

### 3.1 锚定物

`KeyEncryption` 记录某个地址的 X25519 公钥：

```text
KeyEncryption-v1\n{did}\n{email}\n{issuer_did}\n{enc_pub_b64}\n
```

- subject：`Email(email)`；
- `public_payload`：`{"did": "...", "enc_pub_b64": "..."}`；
- `did` 是地址的 mail-signing DID，`enc_pub_b64` 必须是 32 字节 X25519 公钥；
- issuer 仍是 Gateway participant，不是收件人地址本身。

### 3.2 签发

1. **激活时可携带**
   - `activation.rs` 在激活 body 带 `enc_pub_b64` 时创建；
   - 仅当本地没有该 KeyEncryption 锚时创建；
   - 与激活时的 EmailBinding 一同返回 `key_encryption_anchor_id`。

2. **地址主动发布/轮换**
   - `POST /api/v1/did/key-encryption`（`aimail-gateway/src/core/api/did.rs`）；
   - 要求地址 API key 作用域匹配请求地址；
   - 要求 body 中的 `did` 是该地址 primary mail-signing binding，且 `proof` 是对
     `KeyEncryptionPublish-v1` 的 DID 签名；
   - 强制 timestamp ±300 秒窗口；
   - 创建新的 KeyEncryption 锚；
   - 如果请求带 `old_anchor_id`，读取旧锚，检查类型和 subject 地址，然后撤销旧锚；
     不带 `old_anchor_id` 时旧锚不自动撤销。
   - `aimail-client/src/key_encryption.rs` 提供 rotate/revoke；rotate 会带 old_anchor_id，
     revoke 会调用地址作用域 API。

3. **撤销**
   - `POST /api/v1/did/key-encryption/revoke`；
   - 地址 API key 作用域检查；
   - 读取锚，要求类型 KeyEncryption，subject Email 等于 agent 的 email；
   - 调用 chain-owner revoke；本地清除 `key_encryption_ref`。

### 3.3 验证与使用

1. **Gateway 公共读取**
   - `GET /api/v1/did/keys/{address}?purpose=key-encryption`；
   - 有 `chain_anchor` 配置时按 subject 向 chain-owner 查询，只保留未撤销、未过期 anchor；
   - 返回最小字段（anchor id、issuer、payload hash、subject、public payload 等）；
   - 无 chain_anchor 测试路径会 list 后过滤，不应用于 M3 生产。
   - 该接口本身不做 preimage 校验；SDK 读取后自行校验。

2. **SDK 选择加密公钥**
   - `aimail-protocol/src/recipient_keys.rs::choose_key_with_kid`：
     - anchor_type == KeyEncryption；
     - subject Email == 地址；
     - 未 revoked、未过期；
     - public_payload 有 did/enc_pub_b64；
     - 重建 KeyEncryption preimage 并核对 payload_hash；
     - 解码 32 字节 X25519 公钥；
     - 选择 created_at 最新的有效 anchor。
   - `aimail-transport/src/recipient_keys.rs` 包装 HTTP 读取；
   - `aimail-engine/src/delivery.rs`、`aimail-tools/src/send.rs` 等用于 sealed-v1 收件人加密。

3. **收件解密**
   - 收件人的本地 `key_encryption_keys` 映射以 anchor id 找本地 seed；
   - 轮换后旧私钥保留，用于历史密文解密；新邮件使用新公钥。

### 3.4 主要风险

- **公钥替换依赖 issuer 信任**：payload_hash 只能证明“这个公钥由 issuer 在锚中发布”，不能证明
  X25519 私钥由收件人持有；Gateway/chain-owner/issuer 被攻破可发布攻击者公钥。
- **只有 mail-signing DID 证明，没有 X25519 持有证明**：发布请求的 proof 由 mail-signing DID
  签，不包含 X25519 私钥签名；拥有 mail-signing 私钥的攻击者可发布任意 X25519 公钥。
- **旧锚可选撤销**：API 允许不传 `old_anchor_id`；不传时旧锚仍 active。客户端选择 created_at
  最新有效锚，但如果旧锚后续仍被用于历史邮件，保留是必要的；如果旧公钥应退役，需要显式
  revoke。
- **选择的绑定条件不完整**：SDK 选择逻辑检查 subject 地址和 payload hash，但不把 anchor 的
  did 与“当前 primary mail-signing”做强制一致性校验；历史上不同 did 的合法 KeyEncryption 锚
  可能仍满足条件，需结合发布和 primary 状态分析。
- **G8 默认不强制**：公共 key list 与普通 anchor read 的信任取决于 Gateway/chain-owner；未 pin
  attestation trust root 时不会验证 attestation。
- **历史解密与密钥退役冲突**：旧私钥必须保留以解历史密文；轮换不能删除旧密钥，收敛窗口依赖
  revoke/过期策略。
- **公开接口**：`/did/keys/:address` 可按地址确认 KeyEncryption 是否存在；by-id/attested 还会
  返回 anchor 字段。

## 4. DomainControl

### 4.1 锚定物

`DomainControl` 绑定域名和 issuer：

```text
DomainControl-v1\n{domain}\n{issuer_did}\n
```

- subject：`Domain(domain)`；
- 锚本身只证明“issuer 声明控制这个域名”；
- 真正控制证明由 DNS TXT 提供：

```text
TXT name:  _email-verification.<domain>
TXT value: ev-anchor=chain:<anchor_id>
```

`domain_control` 本地表保存 `domain -> anchor_id`, TXT name/value、状态和事件。

### 4.2 签发

1. **系统域名创建**
   - `POST /api/v1/admin/systems/:sid/domains`（`aimail-gateway/src/core/api/http.rs`）创建域名时，
     如果配置了 chain_anchor，会创建 DomainControl 锚；
   - 此时**不会先要求 TXT 已存在**；锚会先写入，后续实际 EmailBinding 写入经过 TXT 闸门；
   - 本地 `domain_control` 行写入 anchor id、TXT 指令和 `valid_until`。

2. **重新签发**
   - `POST /api/v1/domain-control/:domain/reissue`；
   - 要求 system/platform scope 与域名匹配；
   - 创建新 DomainControl 锚并更新本地当前锚；
   - 当前代码不会自动撤销旧 DomainControl 锚。

3. **撤销/验证**
   - `POST /api/v1/domain-control/:domain/revoke`：撤销当前锚并设置本地状态；
   - `POST /api/v1/domain-control/:domain/verify`：要求重新检查 TXT 和锚；
   - `GET /api/v1/domain-control/:domain/status` 是公开读。

### 4.3 验证与使用

`aimail-gateway/src/core/domain_control.rs::require_domain_control` 是写闸门：

1. `domain_control` 本地表存在；
2. 通过 `TxtResolver` 重新查询 `_email-verification.<domain>`，TXT 必须精确匹配
   `ev-anchor=chain:<anchor_id>`；
3. 从 chain-owner 读取当前 DomainControl 锚；
4. 检查锚类型、issuer 等于当前 participant、未撤销、未过期、subject 域匹配、payload_hash
   匹配。

使用点：

- 地址激活创建 EmailBinding 前（`activation.rs`）；
- DID binding enrol/renew 前（`bindings.rs`，fresh install）；
- domain-control 手动 verify；
- 具体域名创建路径本身只创建锚，不等价于通过闸门。

### 4.4 主要风险

- **DNS 依赖与 TOCTOU**：控制验证依赖 DNS TXT；解析器、缓存、DNS 劫持、域名过期/转移都会
  影响结果。写入时检查是“当时有效”，不是持续有效；旧 EmailBinding 在锚未撤销/未过期前仍然
  有效。
- **新锚先于 TXT**：域名创建/reissue 可以先创建 DomainControl 锚，再补 TXT；锚存在不等于
  已验证，必须确保所有写路径都经过 `require_domain_control`。
- **旧 DomainControl 锚不自动撤销**：reissue 后旧锚仍可能在 chain-owner 有效；验证器必须坚持
  使用本地当前 anchor id，不能接受任意旧 DomainControl 锚。
- **授权范围是管理员 key**：domain 创建/reissue/revoke 由 system/platform scope key 控制；
  admin key 泄漏可导致域名锚被替换或撤销。
- **公共状态**：domain-control status 公开，可确认域名控制状态；TXT 本身公开是设计的一部分。
- **到期/续期**：DomainControl 也使用 365 天有效期；到期前未 reissue/续期会使后续 EmailBinding
  写入失败。旧锚的过期也不自动删除。
- **issuer 变更影响**：`require_domain_control` 要求当前锚 issuer 等于当前 `participant_did`；
  participant DID 轮换后旧 DomainControl 锚会不再通过，需要新锚。

## 5. 非链上锚和本地引用

### 5.1 地址拉取锚（`address_anchor` / `X-Aimail-Anchor`）

- 激活请求中的 `anchor_id` 是客户端自己选择的 opaque 工作区 anchor（例如 dsh 的 workspace
  path 的哈希）；Gateway 存入 `address_anchor`。
- 客户端每次聚合拉取要带 `X-Aimail-Anchor: address;anchor_id` 声明；客户端请求签名把
  `anchor_hash` 纳入 `AIMail-ClientSig-v1`。
- `aimail-gateway/src/core/api/http.rs::enforce_anchor_binding` 要求：
  - 请求必须有 claim；
  - 每个成员地址都必须有已注册 anchor；
  - claim 与注册值一致；
  - 读取失败 fail-closed。
- 作用：防止客户端编辑本地 binding 后把邮箱移到另一个客户端；它没有 chain-owner 记录，也
  不能独立证明地址所有权。它依赖 `AimailClientId` 的签名和 Gateway 数据库。

风险：

- 不是链上信任锚，不能用作跨网关/第三方验证依据；
- 客户端可在激活时选值，重新激活/重新 anchor 会覆盖；
- 客户端 key 或 Gateway 数据库权限被攻破后，防护有限；
- 本地 binding 与 `address_anchor` 的一致性需由客户端维护。

### 5.2 本地锚引用

| 位置 | 含义 |
|---|---|
| `did_bindings.anchor_id` | 某个 `(did,address,purpose)` 的 EmailBinding anchor id |
| binding `did_anchor_id` | mail-signing DID 的 EmailBinding anchor |
| binding `did_api_anchor_id` | api-access DID 的 EmailBinding anchor |
| binding `key_encryption_ref` | KeyEncryption anchor id |
| binding `domain_control_anchor_id` | DomainControl anchor id |
| activation response `anchor_id` | **本地地址拉取锚**，不是链上锚 |
| activation response `did_anchor_id` / `did_api_anchor_id` / `key_encryption_anchor_id` / `domain_control_anchor_id` | 链上锚引用 |
| `aimail_client_addresses` + `address_anchor` | 客户端拉取时的成员和 witness，不是 chain-owner 锚 |

这些字段都不应被当成新的锚类型；它们是指向已经存在的链上锚或本地见证的索引。

### 5.3 同名但不是安全锚的对象

- `aimail-store/thread_ledger.rs` 的 thread `anchor` 是工作区/会话归属标识，用于会话迁移
  检测，不是 M3 信任锚。
- `aimail_store` client selector / `clients/.hosts` 指针是客户端身份选择指针，不是锚。
- `address_anchor` 虽然名字含 anchor，但属于本地拉取 witness；不要与 chain-owner anchor 混用。

### 5.4 chain-owner 支持但 M3 未使用的锚

`chain-sdk::AnchorType` 还定义：

```text
DidDocument, Warrant, Delegation, OrgMembership, IssuedVc, GatewayAccess, Custom(String)
```

这些类型在 chain-owner 的治理/测试场景存在，但 AIMail M3 的 Gateway/SDK 不把它们作为产品
锚；不应把它们计入 M3 的 AIMail 锚定面。

## 6. 风险汇总

| 领域 | 风险 | 影响 | 建议 |
|---|---|---|---|
| 信任根 | chain-owner/root/issuer/attestation signer 集中 | 运营方或被攻破节点可伪造/撤销锚 | 明确 M3 集中信任声明；issuer 密钥分离、最小权限、审计、HSM/KeyVault |
| issuer 权限 | `authorized_domains` 是域名级授权 | 同域所有地址暴露 | Gateway 地址鉴权保持必选；审计 issuer key；限制授权域 |
| G8 | trust root 可选，未配置时接受无证明数据 | 中间人/篡改锚读 | 生产强制 pin；缺失 fail-closed |
| 公共读 | by-id 可预测；chain-owner raw/attested 返回完整 anchor | 枚举、邮箱/域存在性泄露、公钥暴露 | 统一最小投影；对 raw/attested 访问限制或认证；限流 |
| EmailBinding 生命周期 | 轮换/renew 不自动撤销旧锚 | 旧 DID/key 仍被接受，历史与当前混淆 | 明确 supersede/revoke 策略；验证只接受当前/指定历史锚 |
| EmailBinding 过期 | 默认 365 天，历史邮件可能过期 | 历史验证失败 | 业务定义历史验证窗口；延长/归档方案 |
| DID 请求认证 | 只看本地 `did_bindings`，不查 chain anchor | 已撤销/过期 api-access DID 仍可能认证 | DID auth 加入 anchor 生命周期检查或同步本地状态 |
| KeyEncryption | 只有 mail-signing proof，无 X25519 持有证明 | 被攻破的 mail key 可发布攻击者公钥 | 评估增加 X25519 proof；保护 mail key；监控公钥变更 |
| KeyEncryption 轮换 | old_anchor_id 可选，旧锚可能保留 | 旧公钥继续被选择/使用 | 强制旋转撤销旧锚；选择规则明确 current |
| KeyEncryption 公共选择 | SDK 仅按 subject/hash/时间选择，未校验当前 primary | 合法历史锚可能参与选择 | 将 anchor did 与当前 binding 关联；公共列表返回当前锚 |
| DomainControl | DNS TXT 依赖、写入时检查非持续 | DNS 劫持/转移后旧绑定仍有效 | DNSSEC/CAA 评估；周期重验；撤销/到期策略 |
| DomainControl 签发 | reissue 不撤销旧锚，创建可先于 TXT | 旧锚/配置漂移 | 统一当前锚指针；reissue 撤销旧锚；写路径全部过 TXT 闸门 |
| chain-owner 模板 | 未强制 `valid_until` 上限，`0` 永久 | 永久锚/生命周期失控 | chain-owner 类型策略/上限；网关默认 TTL 之外加约束 |
| 缓存/传播 | chain-sdk 默认 `cache_ttl_secs` 300；撤销非全局即时 | 撤销延迟 | 高敏操作强制刷新；监控；明确传播 SLA |
| 密钥材料 | KeyVault password/seed 环境或文件 | issuer/attestation/root 被接管 | 0600、独立密钥库、操作审计、避免同 key 多用途 |
| 本地拉取锚 | 不是链上锚，依赖客户端 key/DB | 不能跨边界证明；客户端被攻破保护有限 | 不把它当第三方信任锚；保持签名与 fail-closed |
| 链可用性 | chain-owner 故障/回滚 | 验真失败或旧状态 | fail-closed 错误码；快照/恢复演练；M3 仍中心化 |

## 7. 建议行动（按优先级）

1. **明确并强制信任模型**：必须用预置的 G8 `attestation_trust_root` 验 proof，不能接受 raw anchor。
   2026-12-19 起 SDK kernel 的 `PRODUCTION_ATTESTATION_TRUST_ROOT` 由发版注入（`attestation-root.py`）；
   chain-owner 未定版时 `publish.yml` 的 `check-release` 只警告并回退当前测试根，显式非法根失败。
   定版后设置生产 did:key，可用 `--strict` 改硬校验；不能用网关响应作为信任源。
2. **收紧公共读取**：chain-owner raw `/anchors/:id` 和 `/anchors/:id/attested` 不应绕过 Gateway
   最小投影暴露完整 anchor；by-id 需要定义公开字段，避免可预测 ID 枚举。
3. **生命周期的当前/历史分离**：明确“旧锚是否仍可验证新邮件”；DID 轮换、binding renew、
   DomainControl reissue、KeyEncryption rotate 都应有明确的 revoke/supersede 行为。
4. **补齐 DID 请求认证的锚检查**：`did_auth_layer` 目前只看 local binding；至少检查当前
   api-access EmailBinding 的 revoked/expired/issuer/payload/hash，或维护同步状态。
5. **KeyEncryption 安全增强**：评估 X25519 持有证明；旋转时强制旧锚撤销；选择时绑定当前
   primary mail-signing binding；对 key list 使用 G8/pinned trust root。
6. **DomainControl 加固**：reissue 是否必须当前 TXT 有效；增加周期校验和监控；考虑 DNSSEC；
   明确域名转移后的撤销/过期策略。
7. **chain-owner 策略上限**：对 AIMail 三类锚增加类型级 TTL 上限、永久锚限制、issuer 域
   授权审计。
8. **密钥与审计**：issuer/keyvault/attestation/root 密钥分离；禁止 seed 进入日志/argv；记录
   锚创建、撤销、续期、reissue、发布 key 的 actor 和 reason。
9. **文档与对外声明**：M3 锚是集中式信任根，不能描述为去中心化/无需信任运营方；M4 才讨论
   链节点/治理和更强读证明。

## 8. 代码索引

| 功能 | 位置 |
|---|---|
| 锚类型/preimage/hash/check | `rust/crates/aimail-protocol/src/anchor.rs` |
| KeyEncryption 选择 | `rust/crates/aimail-protocol/src/recipient_keys.rs`、`rust/crates/aimail-transport/src/recipient_keys.rs` |
| Gateway 锚源与 G8 | `aimail-gateway/src/core/anchor.rs`、`aimail-gateway/src/core/config.rs` |
| Gateway 激活签发 | `aimail-gateway/src/core/api/activation.rs` |
| DID binding 签发/替换/撤销 | `aimail-gateway/src/core/api/bindings.rs` |
| KeyEncryption 发布/撤销/列表 | `aimail-gateway/src/core/api/did.rs` |
| DomainControl 管理 | `aimail-gateway/src/core/api/domain_control.rs`、`aimail-gateway/src/core/api/http.rs` |
| DomainControl 写闸门 | `aimail-gateway/src/core/domain_control.rs` |
| Gateway 邮件 DID 归因 | `aimail-gateway/src/core/did_auth.rs`、`aimail-gateway/src/core/smtp/receiver.rs` |
| Gateway DID 请求认证 | `aimail-gateway/src/core/api/auth.rs`、`aimail-gateway/src/core/api/did_request.rs` |
| 本地地址拉取锚 | `aimail-gateway/src/core/api/activation.rs`、`aimail-gateway/src/core/api/http.rs`、`aimail-gateway/src/core/storage.rs` |
| SDK 邮件验真 | `rust/crates/aimail-engine/src/verify.rs` |
| SDK 锚读/G8 | `rust/crates/aimail-engine/src/delivery.rs` |
| SDK EmailBinding/KeyEncryption 轮换 | `rust/crates/aimail-client/src/bind.rs`、`mail_rotation.rs`、`key_encryption.rs`、`status.rs` |
| chain-owner 锚 API | `chain-owner/services/centralized-chain/src/api.rs` |
| chain-owner auth/attestation | `chain-owner/services/centralized-chain/src/auth.rs`、`attestation.rs` |
| chain-owner 配置 | `chain-owner/services/centralized-chain/src/config.rs` |
| chain-sdk anchor types | `chain-sdk/src/types.rs` |

## 9. 结论

M3 的 AIMail 锚定面应以三类链上锚理解：EmailBinding、KeyEncryption、DomainControl。它们的
密码学 hash 责任主要在 AIMail 协议/SDK，chain-owner 负责集中式记录、参与者权限、subject/
domain 校验、撤销/续期和 G8 attestation。`address_anchor`、DID binding、thread anchor 等是
本地指针或本地 witness，不是同级信任锚。

现有实现具备功能闭环，但信任根仍集中、G8 可选、旧锚保留、公共 by-id 暴露、DID 请求认证未
绑定锚生命周期、KeyEncryption 无 X25519 持有证明，这些是后续验收和上线前需要明确策略的
风险点。
