# M3 执行计划（重构版 v8）

> 状态：**待评审**（2026-12-15）。
> 本版按“目标 → 架构 → 契约 → 任务 → 排期 → 验收 → 风险 → M4 接缝”重写，**不再保留 v2–v7 的增量修改叙述**；
> 历史核对/差异审计见 [`aimail-m3-sdk-layer-alignment.md`](aimail-m3-sdk-layer-alignment.md)，
> 归档旧稿见 [`archive/aimail-m3-execution-plan-v7.md`](archive/aimail-m3-execution-plan-v7.md)。
> 关联规范：[协议规范](aimail-protocol-spec.md)、[功能闭环](aimail-m3-functional-closure.md)、
> [规范验证门](aimail-m3-sdk-spec-validation.md)、[S3 需求](aimail-m3-did-sdk-s3-requirements.md)、
> [决策登记](aimail-m3-decision-register.md)。
> 目标版本线：**did-sdk 0.3.0（单一基础 SDK；tag 待打）→ chain-sdk v0.2.0（服务侧超集）→ chain-owner v0.2.0**。
> M3 里程碑补充（2026-12-17）：将 **Self Identity / Service Identity（方案 B+）**纳入 M3 范围，
> 在 did-sdk、chain-sdk、chain-owner-sdk、chain-owner、Gateway/Advanced 和 AIMail client
> 上落地；见 [`aimail-self-identity-implementation-plan.md`](aimail-self-identity-implementation-plan.md)。
> 不新增独立契约文档，只升级现有 SDK 契约。

## 0. 摘要

### 0.1 M3 交付什么

M3 把 M2 的“能验真”补成**功能闭环**：

1. **入口**：网关支持 `transparent` / `verified` / `trusted` 三种模式；`verified` 做地址/锚点归因，
   `trusted` 另做入口完整性复算；SDK 始终自验，不把网关结论当最终权威。
2. **私密**：`sealed-v1` 四密级（`plain`/`restricted`/`confidential`/`secret`）、附件、KEM 槽、
   内外两层签名与失败回执。
3. **身份**：`httpsig` DID 请求签名、nonce/防重放、DID 直接作为用户/agent 鉴权方式；
   `DomainControl` + DNS TXT 闸门。**M3 是全新安装，不保留 M1/M2 HMAC 兼容或退役路径。**
4. **锚服务**：chain-owner 是唯一锚权威，网关是 Issuer/代理；SDK 只经网关的 chain-sdk 接口读锚；
   G8 锚读证明、G9 domain 边界、KeyEncryption、SDK/did-sdk 分层收口。**不保留 M1/M2 旧锚兼容。**

### 0.2 已定决策

| 项 | 结论 |
|---|---|
| G8 锚读证明 | **A**：chain-owner attestation + nonce；网关可拒服务，不能篡改/重放；SDK 验 proof |
| G9 domain 边界 | **A**：typed `AnchorSubject` + `authorized_domains`；subject 是 issuer 声明，chain-owner 不解析 mail preimage |
| D3 did-sdk/chain-sdk 边界 | did-sdk = 面向 SDK/client 的**单一基础 SDK**（无 Client/Server 模式，无 did:web）；chain-sdk = 服务侧**超集**（did:web、参与方/发行方签名、服务侧 VC 组装、链访问） |
| D4 did-sdk 分层 | **S3**：AIMail 用户侧 DID/签名/密钥接口归位 did-sdk；VC holding/verification 属于 did-sdk 基础能力 |
| M1/M2 兼容 | **不做**：M3 以全新安装为前提；无旧锚/旧 vc/旧 key/旧客户端/HMAC/旧库迁移 |
| 网关模式 | `transparent` = 透明转发（旧 a）；`verified` = 可信路由（旧 b）；`trusted` = 可信网关（旧 c） |
| 密级 | `plain` = C0；`restricted` = C1；`confidential` = C2；`secret` = C3 |
| 版本线 | did-sdk 0.3.0（统一基础 SDK，tag 待打）→ chain-sdk v0.2.0（服务侧超集）→ chain-owner v0.2.0 |
| 规范冻结 | **M3.0a** 验证门（V1–V6）通过后才冻结；M3.0b/M3.0c/M3.0d 只按冻结契约实现 |

完整的 Q1–Q33 与历史决议见 [决策登记](aimail-m3-decision-register.md)。

### 0.3 完成定义

M3 完成时同时满足：

- 三种入口模式可运行；`transparent` 无结果头、SDK 全自验；`verified` 只在“锚定失败 + 归因通过”时 550；
  `trusted` 复算 `plain` 明文与 `sealed` 外层，完整性拒收默认关且必须过归因。
- 四密级各一例；网关库/日志/抓包与 chain-owner 库/日志无正文/附件明文；无槽/无公钥/降级/失败回执有明确结果。
- 用户/agent API 从 M3 第一版即使用 DID 鉴权；没有 HMAC 兼容路径、旧 key 或退役条件；
  `DomainControl` 从新写入/续期起强制执行。
- 新锚只在 chain-owner；网关不承担旧锚数据源/回退/alias；G8/G9 负例通过。
- AIMail 用户 SDK 走 **单一 did-sdk**（S3），不再直接面对 keyvault-core；did-sdk 核心契约覆盖
  DID methods + VC wallet + selective disclosure + VC/VP verification；chain-sdk 是服务侧超集。
- 证据包、L0/L2/L3（至少最小矩阵）、发布门禁、版本矩阵与 release note 齐全。

### 0.4 估算与排期

- **约 104 人日**（去除 M1/M2 兼容）；3 条并行工作流约 **14–15 周**（含评审/等待窗口）。
  单人推进约 **23–24 周**。
- 关键路径：`M3.0a 验证 → M3.0c did-sdk + M3.0d chain-sdk 超集 → M3.2/M3.4/M3.5 → M3.8`；
  另一条：`M3.0a → M3.0b 锚服务 → M3.1 → M3.1b → M3.8`。详见 §4。

### 0.5 M3 里程碑补充：Self Identity / Service Identity（B+）

本次 M3 增补将服务/客户端进程自举 DID 的生命周期管理和绑定管理纳入交付范围：

- did-sdk：`SelfIdentityManager`（ID=DID lifecycle）迁移和扩展接口；
- chain-sdk：`ServiceIdentityManager`（稳定 ServiceID + ServiceDID/IssuerDID、authority、
  participant/issuer、leader/issuer）；
- chain-owner-sdk/chain-owner：service registry/authority、did:key participant、G8 独立
  did:key attestation identity；
- Gateway/Advanced：ServiceID/ServiceDID/IssuerDID 注入和锚签发；
- AIMail client：生命周期收敛到 did-sdk，`AimailClientId = did` 不变；
- HA 多 active ServiceDID、客户端服务绑定只预留接口/数据结构，本次不实现、不交付。

实施边界、契约升级清单、阶段和决策点见
[`aimail-self-identity-implementation-plan.md`](aimail-self-identity-implementation-plan.md)；
阶段 0 已冻结（2026-12-17）；实现和本地验证证据见
[`aimail-self-identity-m3-evidence.md`](aimail-self-identity-m3-evidence.md)，冻结记录见
[`aimail-self-identity-phase0-freeze.md`](aimail-self-identity-phase0-freeze.md)。
本补充不创建新契约文档，升级现有 did-sdk / chain-sdk / chain-owner-sdk / chain-owner
service 契约；阶段 0 契约与决策已冻结，实现与本地验证已完成，最终 release/CI 门禁复跑。

---

## 1. 目标、边界与信任声明

### 1.1 目标

- **G1 入口**：三模式、地址归因、可选入口完整性、结果头、SDK 交叉校验与策略管道。
- **G2 私密**：`sealed-v1` 四密级、附件、KEM 槽、两层签名、失败回执。
- **G3 身份**：DID 请求签名、非对称绑定、nonce、DomainControl、轮换/撤销；DID 直接生效。
- **锚权威**：chain-owner 独立服务；网关以 Issuer 参与；SDK 经网关读取；G8/G9；全新锚链。
- **SDK 分层**：did-sdk ⊂ chain-sdk ⊂ chain-owner；did-sdk 是用户侧单一基础 SDK，chain-sdk 是服务侧超集；AIMail 用户 SDK 以 did-sdk 为核心身份层（D3/D4）。

### 1.2 不在 M3（M4 或明确排除）

- chain-owner 的真实链后端、链上治理、链上发行准入、HA/去中心化（M4）。
- 撤销自动上链/全局即时传播；M3 只做“手工撤销 + 下次查询生效 + 到期/告警”。
- VC/Delegation/Issuer 等非核心锚类型的链上化；按 M4 立项。
- 前向保密棘轮、群组/列表重封装、托管/escrow、指令类邮件 `aud`。
- 在 did-sdk 内引入邮件/锚定字节或链访问；禁止反向依赖 chain-sdk/chain-owner。
- **M1/M2 状态、客户端、密钥、旧锚、HMAC、旧数据库与迁移别名**：M3 以全新安装为前提，不做兼容。

### 1.3 对外信任声明

- **chain-owner 是锚权威**；网关是 **Issuer 提交方 + 读代理**，不是锚权威。网关可拒绝/延迟服务，
  但对读响应不能篡改/重放；G8 attestation 让 SDK 验证读完整性。
- 网关与 chain-owner 都不持有用户签名/加密私钥或共享秘密；网关不能签邮件或冒用地址 API。
- chain-owner 运营方/root 仍是 **中心化信任根**；G8 operator attestation、DomainControl TXT、
  DID 鉴权都不等于去中心化。M4 才换链后端/治理。
- 所有对外材料必须遵守上述口径；不得写“无需信任服务商”“锚记录在网关/由网关持有”等。

### 1.4 版本、全新安装与规范冻结

- 版本线：did-sdk 0.3.0（统一基础 SDK；尚未 tag）→ chain-sdk v0.2.0（服务侧超集）→ chain-owner v0.2.0。
  本地 did-sdk 已同步到 `c2c69ce`；`v0.3.0` tag 仍缺失。
- 规范冻结门见 §2.6 与 [验证门](aimail-m3-sdk-spec-validation.md)；**V1–V6 未通过前不得宣称冻结**。
- **全新安装**：M3 不做 M1/M2 状态迁移，不保留旧锚 import/alias、旧 vc、旧 key、旧 HMAC、
  旧客户端能力位或 N-1 兼容；数据库/锚/认证状态按 M3 新建。

## 2. 架构与契约

### 2.1 三层 SDK 与 S3

```text
AIMail 用户 SDK ── did-sdk（单一基础 SDK）── keyvault-core       （用户侧；不访问链）
网关（chain-sdk Issuer）── chain-sdk（服务侧超集）── did-sdk ── keyvault-core
chain-owner / chain-owner-sdk ── chain-sdk ── did-sdk
```

- **did-sdk**：面向 SDK/client 的**单一基础 SDK**；DID methods（`did:key`/`did:peer`）+ VC wallet +
  selective disclosure + VC/VP verification；无 Client/Server 模式，无 `did:web`，无链访问，
  不依赖 chain-sdk/chain-owner。
- **chain-sdk**：服务侧 SDK，**did-sdk 的超集**；包含 did-sdk 基础能力并增加 `did:web`、
  参与方/发行方签名、服务侧 VC 组装/验证；唯一链访问层；re-export did-sdk/keyvault。
- **chain-owner**：唯一锚权威；集中式服务；M4 才换真实链/HA。
- **D3/D4**：did-sdk 是单一基础 SDK（D3），AIMail 用户侧 DID/签名/密钥接口迁入 did-sdk（D4=S3）。
  did-sdk 需要：
  多 DID/密钥、显式 signer、已有 `did/keys/<keyid>` 挂接、主机 `KeyVault` 注入、DID 级验签、
  DID resolver 扩展点、VC holding/verification、crypto facade；`did:web`/服务侧 VC 组装归
  chain-sdk（提供 did:web/chain resolver）。AIMail 保留
  地址/用途/primary/历史策略与邮件/锚定字节。详细场景矩阵与根因见
  [S3 需求](aimail-m3-did-sdk-s3-requirements.md) 与 did-sdk 契约 §1.4/§1.5。
- **通用访问规则**：用户侧 SDK 的锚/证明、KeyEncryption 公钥、跨网关锚源、链记录 DID/参与方/权限、
  撤销/事件、`did status` 的链字段，一律**经网关的 chain-sdk 接口**；SDK 不得配置 `chain_owner_url`，
  不直连 chain-owner/链节点/chain-owner-sdk 治理接口。只有 gateway/ops/测试 fixture 可直接使用
  chain-sdk/chain-owner-sdk（setup/证据），这不构成用户 SDK 路径。

### 2.2 锚服务边界与读写路径（G8/G9）

**写入**：网关以 chain-owner `Issuer` 参与者提交本域锚；chain-owner 校验角色/类型/issuer 的
`authorized_domains`；新 `EmailBinding`/`DomainControl`/`KeyEncryption` 只写 chain-owner。
网关没有本地锚权威或旧锚迁移源；不保留 M2 `did_anchors` 数据。

**读取**：SDK → 网关的 chain-sdk 锚读接口 → chain-owner。chain-owner 返回
`AttestedAnchor { anchor_json, proof }`：

```text
签名输入：AnchorAttestation-v1\n{nonce}\n{attested_at}\n{anchor_json}
proof：version / nonce / attested_at / signer(did:key) / signature(lowerhex)
nonce：SDK fresh 生成，经网关原样透传；SDK 固定 attestation trust root
```

- G8：网关可以拒绝/延迟，但不能改 `anchor_json`/proof、换 nonce、重放旧响应；无证明/旧 nonce/
  错签名/非请求 anchor_id 必须拒绝。未签名 GET 只用于内部/管理。
- G9：`AnchorSubject` 线形为 `{"kind":"Email","value":"..."}` 或
  `{"kind":"Domain","value":"..."}`；EmailBinding/KeyEncryption 用 email，DomainControl 用 domain。
  subject 是 issuer 声明，chain-owner 不解析 mail preimage；payload 真实性仍依赖 gateway 产品面的
  用户 proof。越域/空授权/类型错配返回 `DOMAIN_NOT_AUTHORIZED`。
- 配置：SDK `anchor_sources` 每项带 `attestation_trust_root`；网关内部配置 `[anchor] provider=chain-owner`、
  `chain_owner_url`、`chain_owner_attestation_trust`；SDK 不出现 `chain_owner_url`。

### 2.3 网关模式与结果

| 模式 | 地址/锚归因 | 完整性复算 | 结果头 | 550 条件 |
|---|---|---|---|---|
| `transparent` | 不做 | 不做 | 不写；外部结果头仍剥 | 无 |
| `verified` | 做 | 不做（`integrity=delegated`） | 做 | 锚定失败 + 归因通过（唯一） |
| `trusted` | 做 | 做（`pass`/`fail`/`delegated`） | 做，带 `integrity-source=gateway` | 锚定失败+归因通过；或完整性失败+归因通过+`reject_on_integrity_fail=true` |

- `DID-Auth-Results` 是**字符串**，必须含 `result/integrity/address`；SDK 用 `parse_entry_results` 并
  以自身 selfcheck 为准，冲突写 `address-conflict` 台账。
- `trusted` 的完整性拒收默认**关闭**；开启也必须先通过归因；SDK 永不采信 `integrity=pass`。
- `recipient_binding` 独立于 mode：`off` 不检查；`signal` 记 `envelope_mismatch` 不拒；`strict` 仅
  封闭域显式开启，按信封 RCPT 与头 To∪Cc 比较（Bcc/转发边界写入文档）。默认 `off`。

### 2.4 密级与 `sealed-v1`

| 级别 | 正文 | 附件 | 槽 |
|---|---|---|---|
| `plain` | 明文签名，不加密 | 不加密 | 无 |
| `restricted` | 所有人共享一份 | 每附件共享一份 | 每人一个，解出同一 bundle |
| `confidential` | 每收件人独立一份 | 附件共享 | 每人一个；正文逐人、附件可对照 |
| `secret` | 每收件人独立一份 | 每附件每人独立一份 | 每人一个；正文/附件全逐人 |

- 收件人 = To ∪ Cc ∪ {From 自己}（去重、小写）；Bcc 不新增。`plain` 不查对方加密能力；
  `restricted`–`secret` 查不到 `KeyEncryption` ⇒ `kem_no_key`，**不静默降级为 plain**。
- 外签覆盖整份封套原始字节；内签/明文哈希在密文内；附件包内容寻址、跨网关按 `bundle_hash` 定位；
  详细字节见 [协议规范](aimail-protocol-spec.md) §6。
- 失败回执：仅对可发送地址、带 `X-Aimail-Receipt: sealed-failure`、不回执回执。

### 2.5 身份、鉴权与域控

- `httpsig`：`AIMail-HttpSig-v1` + address 行、`X-Aimail-Did/Address/Timestamp/Nonce/Signature`；
  废弃 `AIMail-Request-v1`；所有请求带 nonce，TTL 600s，验签后原子入表。
- DID 用途分离：`mail-signing` 与 `api-access` 不能互签；地址作用域绑定；issuer 来自配置/锚记录，
  不从请求 Host 推断。
- DID 鉴权直接生效：用户/agent API 使用 api-access DID，不保留 HMAC/API key 兼容路径；
  没有 M1/M2 共享秘密、旧 key 或退役状态。
- `DomainControl`：写/续 EmailBinding 前验证 chain-owner `DomainControl` 锚与新鲜 DNS TXT
  `ev-anchor=chain:<anchor_id>`；缺锚/缺 TXT/变更/超时一律拒绝写入（超时用可重试错误）；
  M3 新写入全部走闸门，不保留旧 EmailBinding 迁移；域名易主只影响后续写入，已发锚的自动撤销在 M4。
- 轮换/撤销：只加不替换，同一 `(address,purpose)` 唯一 primary；轮换前的 key/锚保留验证历史；
  EmailBinding 手工撤销/续期；自动/全局传播留 M4。

### 2.6 规范验证门（M3.0a）与版本线

- **V1 依赖/版本**：临时 workspace 精确 pin did-sdk 0.3.0 / chain-sdk v0.2.0 / chain-owner v0.2.0；
  `cargo tree -d` 无重复 did-sdk/keyvault；chain-owner 无 direct did-sdk/keyvault；re-export 覆盖。
- **V2 线协议**：KeyEncryption、public_payload、AnchorSubject、AttestedAnchor 的 golden fixtures 与 API 编译。
- **V3 安全负例**：G8 篡改/nonce/重放/错签名；G9 越域/空授权/类型错配；权限/载荷。
- **V4 跨仓链路**：SDK → gateway(chain-sdk) → chain-owner；SDK 无 direct chain-owner/链调用。
- **V5 全新安装**：无 M1/M2 数据、旧锚/旧 vc/旧 key/旧客户端/HMAC；版本矩阵；M3 不运行 Chain 后端。
- **V6 D3/S3**：did-sdk 单一基础 SDK（无 Client/Server、无 did-sdk-client/server 产物、无 did:web）；
  多 DID、显式 signer、主机已有 key 挂接、主机 KeyVault、DID 验签、用户确认、VC/VP verification、
  DID resolver 扩展点（did:web 由 chain-sdk 提供）、AIMail 用户侧无 direct keyvault；
  chain-sdk 服务侧超集（did:web/participant/VC 组装）；GW 不回归。
- 详细清单、基线结果与冻结判据见 [规范验证门](aimail-m3-sdk-spec-validation.md)。**基线 PASS 不等于 target 实现**；
  G8/G9/KeyEncryption/attestation/typed subject/S3 都是 M3 target。

## 3. 工作分解（WBS）

> 估算单位：人日。任务以“产出 + 验收 + 依赖”定义；细节测试/证据见 §5 与规范验证门。
> 任务间可有并行；但不能绕过 M3.0a 的规范冻结。

| 任务 | 估算 | 主责 | 依赖 |
|---|---:|---|---|
| M3.0 评审裁决、契约、全新 schema/版本 pin | 3 | 四仓 | — |
| **M3.0a SDK 规范跨仓验证与冻结（V1–V6）** | **3** | 三 SDK 仓 | M3.0；G8/G9=A；D3/D4 |
| **M3.0b chain-owner/chain-sdk 锚服务接入（G8/G9、KeyEncryption、public_payload、onboarding）** | **15** | 四仓 | M3.0a |
| **M3.0c D3/D4：did-sdk 统一基础 SDK + AIMail SDK 切换** | **12** | did-sdk + aimail | M3.0a |
| **M3.0d chain-sdk 服务侧超集（did:web、participant/service、服务 VC 组装/校验）** | **5** | chain-sdk | M3.0a |
| **M3.0e Self Identity / Service Identity（方案 B+）** | 待排期（阶段 0 契约已冻结） | did-sdk、chain-sdk、chain-owner、Gateway/Advanced、aimail | M3.0a |
| M3.1 网关 verified + results | 6 | gateway | M3.0b、M3.0d |
| M3.1b 网关 trusted + recipient_binding | 6 | gateway | M3.1、M3.4.0 |
| M3.2 SDK 交叉校验 + Enforce 默认/覆盖 | 4 | aimail | M3.0c、M3.1 |
| M3.3 KeyEncryption 锚 + 最小轮换 | 6 | 相关仓 | M3.0b、M3.0c |
| M3.3b 绑定/锚最小轮换与手工撤销 | 4 | 相关仓 | M3.0b、M3.3、M3.5 |
| M3.4 sealed-v1（向量、协议、四密级、附件、收件、回执） | 16 | aimail + gateway | M3.0c、M3.3、M3.0b |
| M3.5 httpsig + 网关验签/nonce + DID 鉴权（无 HMAC 兼容） | 8 | 相关仓 | M3.0c、M3.0b |
| M3.6 DomainControl + DNS TXT 自动化 | 5 | gateway + aimail | M3.0b |
| M3.7 did status（含链字段/轮换/鉴权诊断） | 3 | aimail | M3.3–M3.6、M3.0c |
| M3.8 证据、L2/L3（最小矩阵）、发布 | 8 | 相关仓 | 全部 |
| **合计** | **104** | | **约 14–15 周**（3 条并行工作流） |

### M3.0 评审裁决、契约、全新 schema 与版本 pin（3 人日）

- 评审签字：架构/信任声明、G8/G9=A、D3/D4、命名、版本线、Q 表（见决策登记）。
- 产出：ADR、contract lock、协议规范与三 SDK 契约同步、**M3 全新数据库/锚/认证 schema**、版本 pin 策略。
- 验收：`cargo xtask freeze` 含新向量；M3 可从空状态初始化；评审签字；未决项按 owner 裁决关闭。
- 不实施 target 功能；did-sdk 由 M3.0c、chain-sdk 服务侧超集由 M3.0d 实现，M3.0a 负责先验证接口。

### M3.0a SDK 规范验证与冻结（3 人日）

- 产出：V1–V6 验证证据；golden fixtures；依赖/版本树；G8/G9 安全负例；D3/S3 场景编译/行为；契约冻结签字。
- 覆盖：§2.6 与 [验证门](aimail-m3-sdk-spec-validation.md)；`cargo test --locked --all-features` 基线 PASS 只是起点。
- 允许在临时 workspace/分支做**可删除探针**验证契约（接口/字节/负例）；探针不是 target 实现，
  不提前对外宣称功能完成。
- 验收：三仓契约/版本/错误码一致；D3/D4 场景已定义；M3.0b/M3.0c/M3.0d 只能按冻结契约实现。
- 依赖：M3.0；G8/G9/A、D3、D4/S3。**阻塞**：M3.0b、M3.0c、M3.0d。
- 证据：`tests/evidence/l3/m3-sdk-spec-<date>/`。

### M3.0b chain-owner/chain-sdk 锚服务与网关接入（15 人日）

- **chain-sdk v0.2.0**：`KeyEncryption` 一等变体；`AnchorRecord.public_payload`（`enc_pub_b64`）；
  `AnchorSubject`；`AttestedAnchor`/`get_anchor_attested`；scoped create；re-export did-sdk/keyvault；
  依赖 did-sdk 0.3.0；G8/G9 目标。
- **chain-owner v0.2.0**：依赖清理（不 direct did-sdk/keyvault）；存储/返回 payload/subject；
  注册三类锚类型与 gateway Issuer 参与者；attestation key；domain 校验；
  bootstrap/测试 genesis/health；仍只用 centralized 后端。**不做旧锚 import/alias。**
- **gateway**：chain-sdk anchor-client（Issuer）；新锚只写 chain-owner；`/api/v1/did/anchor/:id` 保留为
  SDK 入口但改为 chain-sdk 代理；**无本地 `did_anchors` 权威或旧数据源**；G8 透传 proof；G9 提交 subject；
  服务链密钥隔离。
- **AIMail 读侧**：AnchorResolver/RecipientKeyResolver 消费 chain-sdk 锚读契约（经网关）；adapter 映射
  `anchor_type`/`issuer_did`/`valid_until`/`public_payload`/subject；`vc@origin` 指向网关源；
  SDK 不直连链/chain-owner。
- 验收：chain-owner only；权限负例；G8/G9 负例；chain_unavailable/写失败；
  版本矩阵；onboarding 可复跑。详细判据 §5 A1–A4、A6–A11。
- 依赖：M3.0a。**阻塞**：M3.1、M3.3、M3.6、M3.3b。

### M3.0c D3/D4：did-sdk 统一基础 SDK 与 AIMail 切换（12 人日）

- **did-sdk target（0.3.0 发布前）**：按 [S3 需求](aimail-m3-did-sdk-s3-requirements.md)：
  单一 `DidSdk`、移除 `Client`/`Server` 模式与 `did-sdk-client`/`did-sdk-server` 产物；
  移除 did:web/`Centralized` 后端/服务 profile；多 DID/key、显式 signer、已有 `did/keys/<keyid>`
  挂接、主机 `KeyVault` 正式注入、DID 级验签、DID resolver 扩展点、VC holding/verification、crypto facade；
  保持 VC/SD 线格式；`assemble_vc_with_proof` 等归 chain-sdk。
- **AIMail**：用户侧身份/签名/验签/keystore 接口改用 did-sdk；移除直接 keyvault-core 依赖；
  AIMail 保留地址/purpose/primary/历史策略与邮件/锚定字节；**不保留 M2 密钥/签名兼容**。
- **绑定**：M1/M2 未正式生产，不做迁移；`did-sdk-client`/`did-sdk-server` 的 Python/Node 绑定
  直接按新边界重写覆盖（基础归 did-sdk，服务归 chain-sdk），不保留模式别名。
- **测试**：一地址多 DID、主机已有 key 挂接、按 DID 签名、用户拒绝、错误 key、无权限 vault；
  VC/VP verification、HTTPSig/写锚/收件验签回归；无 did-sdk Server/did:web/Client-Server 残留。
- 验收：§5 S1–S8；AIMail 无 direct keyvault（含 aimail-protocol）。
- 依赖：M3.0a。**阻塞**：M3.2/M3.4/M3.5；与 M3.0b 并行。
- 不把 did-sdk 变成邮件/锚点字节层；不在 aimail SDK 里重写第二套 DID/VC/SD。

### M3.0d chain-sdk 服务侧超集（5 人日）

- 依据 D3：chain-sdk 包含单一 did-sdk 基础 SDK 并 re-export；不再使用 `did-sdk<Server>`。
- 提供 did:web/chain DID resolver 给 did-sdk；增加/保留 `did:web`、参与方/发行方 DID 签名、
  服务侧 VC 组装/验证、服务侧 SD 与链访问；
  `did_sdk::DelegationAuthorization` 等基础类型经 chain-sdk re-export 供下游使用。
- 验收：§5 S6–S8；chain-sdk 的 did:web/VC/VP/SD 测试与 gateway/chain-owner 回归通过；
  无第二份 did-sdk/keyvault、无重复 VC wallet/SD 实现。
- 依赖：M3.0a；与 M3.0b 并行；与 M3.0c 对齐基础 SDK 接口。

### M3.1 网关 verified + 结果头（6 人日）

- 入站地址检查、归因、`DID-Auth-Results` 字符串、550 唯一分支、模式配置、能力位；
- results/parse 与 SDK 交叉校验契约同步；`verified` 默认；`transparent` 无结果头；
- 验收：E1–E5、E9；伪造 vc 只标记不拒；锚不可用不误拒；SDK 冲突以自己为准。
- 依赖：M3.0b、M3.0d。

### M3.1b 网关 trusted + recipient_binding（6 人日）

- 用同一 `aimail-protocol` 复算外签（plain 明文 + sealed 外层，不解密）；
  `integrity=pass|fail|delegated` + source；完整性拒收开关；`recipient_binding` 三档；
- 验收：E6–E8、E10–E12；SDK 永不自弃 selfcheck；结果矩阵/篡改矩阵。
- 依赖：M3.1、M3.4.0（sealed 外层字节）。

### M3.2 SDK 交叉校验 + Enforce 默认/覆盖（4 人日）

- `results` 解析/交叉校验、`address-conflict` 台账、VerdictPolicy 接入、Enforce 默认与地址/域覆盖；
- 验收：E2/E5/E10、I1–I4、I7 的 SDK 侧；冲突以自己为准；不采信 integrity pass。
- 依赖：M3.0c、M3.1。

### M3.3 KeyEncryption 锚 + 最小轮换（6 人日）

- 地址激活/发送时生成 `KeyPurpose::KeyEncryption` seed，发布 did:key/KeyEncryption 锚；
  `RecipientKeyResolver` 经网关 chain-sdk 读；无公钥/失败回执/轮换新增+旧撤销；自己槽；
- 验收：P6/P9/P10、A8；不静默降级；轮换前邮件可解、新邮件用新钥；chain-owner 为权威。
- 依赖：M3.0b、M3.0c。

### M3.3b 绑定/锚最小轮换与手工撤销（4 人日）

- mail-signing/api-access 用途分离、1:N 绑定、primary 切换/历史、EmailBinding 撤销/续期、
  DomainControl/KeyEncryption 撤销；仅授权者；只加不替换；
- 验收：I11–I13、A2；轮换前的邮件仍 verified；自动传播留 M4。
- 依赖：M3.0b、M3.3、M3.5（SDK 侧可先后）。

### M3.4 sealed-v1（16 人日）

- 子任务：M3.4.0 向量/字节（3）；M3.4.1 协议 crate（5）；M3.4.2 发送（3）；
  M3.4.3 收件/网关透传（4）；M3.4.4 失败回执（1）。
- 产出：四密级、槽、内/外签、附件包、收件解封、`AIMAIL_STORE=sealed` 搜索边界；
  **不做旧客户端能力闸门/旧实现兼容。**
- 验收：P1–P4、P6–P11、E13；三处无明文；无槽/降级/失败回执；跨网关 bundle_hash。
- 依赖：M3.0c、M3.3、M3.0b、M3.4.0。

### M3.5 httpsig + DID 鉴权（8 人日）

- 子任务：M3.5.0 向量（1）；M3.5.1 SDK 请求身份（4）；M3.5.2 网关验签/nonce/DID 鉴权（3）。
- 规范：`AIMail-HttpSig-v1` + address 行、`X-Aimail-Did/Address/Timestamp/Nonce/Signature`；
  废弃 `AIMail-Request-v1`；nonce TTL 600s、唯一、原子入表；purpose/binding/时间窗/撤销；
  **M3 从第一版使用 DID 鉴权，不保留 HMAC/API key 兼容、没有迁移或退役阶段。**
- 验收：I1–I4、I7、I11–I13；SSE/重放/撤销/轮换；不承诺 M4 以外的全局即时。
- 依赖：M3.0c、M3.0b；与 M3.3/M3.6 共用 schema 时先定字段。

### M3.6 DomainControl + DNS TXT 自动化（5 人日）

- 子任务：M3.6.0 锚/数据/API（2）；M3.6.1 DNS 查询/复核（1）；M3.6.2 写入闸门/续期（1）；
  M3.6.3 通道/状态/测试（1）。
- 产出：chain-owner DomainControl 锚；`_email-verification.<domain>` TXT `ev-anchor=chain:<anchor_id>`；
  写/续前强制新鲜查询；状态机/告警；管理 API；`did status` 域字段；测试 DNS。
- 验收：D1–D4、D6–D8；缺 TXT/变更/超时拒绝写入；无存量迁移；已发锚自动撤销留 M4。
- 依赖：M3.0b。

### M3.7 did status（3 人日）

- 本地 CLI/FFI 只读诊断（不新增 agent 工具）：链字段、轮换/撤销、KeyEncryption、DID 鉴权、
  DomainControl、能力位；不输出 seed/私钥/共享秘密；链字段只经网关 chain-sdk 获取；
- 验收：字段快照/契约测试、redaction、无 direct chain-owner。
- 依赖：M3.3–M3.6、M3.0c。

### M3.8 证据、L2/L3、发布（8 人日）

- L0/L2 全量、最小 L3、安全演练、M3 全新 schema 初始化、发布/tag、release note、pins、版本矩阵；
- 验收：§5 全部；发布门禁；`M3` tag；无未决 blocker。
- 依赖：全部。

## 4. 排期与关键路径

```text
W0    评审裁决 + M3.0；M3.0a 规范验证（W0–W1）
W1–W3 M3.0b chain-owner/chain-sdk 锚服务（G8/G9）
W1–W4 M3.0c D3/D4 did-sdk 统一基础 SDK/AIMail 切换（可与 M3.0b 并行）
W1–W2 M3.0d chain-sdk 服务侧超集（did:web/服务 VC）
W3–W4 M3.1 verified + results
W4–W5 M3.2 交叉校验；M3.3 KeyEncryption；M3.6 域控
W5–W7 M3.4 sealed；M3.1b trusted；M3.5 httpsig
W7–W8 M3.7 did status
W9–W10 M3.8 证据/L3/发布；总计约 14–15 周（含评审/等待）
```

- 三条并行工作流：**锚服务/网关**（M3.0b/M3.0d/M3.1/M3.3/M3.6）、**SDK/身份**（M3.0c/M3.2/M3.4/M3.5）、
  **验收/运维**（M3.7/M3.8）。M3.0a 未通过时不得把 SDK/契约工作提前冻结。
- M3.4.0 的 sealed 向量是全链路的中间证明点；M3.8 的出口证据是最终证明。


## 5. 验收与证据

> 本节判据引用任务编号；字节/线协议以 [协议规范](aimail-protocol-spec.md) 和三份 SDK 契约为准。
> 旧的详细设计编号见 [归档 v7 计划](archive/aimail-m3-execution-plan-v7.md)。

### 5.1 出口判据 → 任务 → 测试 → 证据

**锚服务（chain-owner 独立锚权威）**

| # | 判据 | 任务 | 测试/证据 |
|---|---|---|---|
| A1 | **锚记录只在 chain-owner**：新 `EmailBinding`/`DomainControl`/`KeyEncryption` 记录出现在 chain-owner DB/audit；网关 `did_anchors` 无新权威记录 | M3.0b | chain-owner DB/snapshot + gateway DB 对比 |
| A2 | **网关以 Issuer 参与者提交**：能创建/读取/撤销三类锚（`KeyEncryption` 一等变体）；非 Issuer/错误签名被 403/401；不暴露用户私钥 | M3.0b/M3.3/M3.6 | 权限负例 + chain-owner audit + 配置检查 |
| A3 | **SDK 经网关的链访问接口（内含 chain-sdk）读取（网关再访问独立锚服务）**：`AnchorResolver`/`RecipientKeyResolver` 经网关的 chain-sdk 接口读取、不直接访问链；记录 adapter 正确映射 `anchor_type`/`issuer_did`/`valid_until`/`public_payload`；来源/allowlist 校验 | M3.0b/M3.1/M3.3/M3.4 | SDK 台账、锚来源抓包、读路径用例 |
| A4 | **chain-owner 不可用**：verified/trusted 读侧 `chain_unavailable`（收+标记，不 550）；SDK 标记；锚写入/轮换/续期失败不放宽 | M3.0b/M3.1 | 停机/超时用例 + 响应记录 |
| A6 | **信任边界**：chain-owner DB/审计不含用户签名/加密私钥或共享秘密；chain-owner 运营方集中治理；网关无锚权威；对外材料符合 §1.3 | M3.0b/M3.8 | DB 扫描 + 权限演练 + 发布说明核对 |
| A7 | **chain-owner 版本/类型/handshake**：锚类型注册成功；版本矩阵（chain-owner/chain-sdk/did-sdk）互操作测试通过；onboarding 可复跑 | M3.0a/M3.0b/M3.0c/M3.0d | 版本矩阵测试、bootstrap 记录、失败用例 |
| A8 | **KeyEncryption 公钥载荷（Q33 已决）**：chain-sdk `AnchorRecord.public_payload` 经 chain-sdk 读代理提供；chain-owner 存储/返回；SDK 用 payload_hash 核对，负例（篡改/缺失）失败，不走网关独占数据 | M3.0b/M3.3 | 载荷获取/校验用例 + 伪造 payload 失败 |
| A9 | 网关代理的锚读带 chain-owner attestation；SDK 验证证明；无证明/篡改/重放的响应被拒；网关无法伪造锚记录 | M3.0b | 证明验证/篡改/重放负例 |
| A10 | chain-owner 对 EmailBinding/DomainControl/KeyEncryption 的 typed subject 校验 `authorized_domains`；越域提交被拒 | M3.0b | 越域负例 + chain-owner audit |
| A11 | **通用访问规则**：用户侧 SDK 对锚/证明/KeyEncryption 公钥/链 DID/参与方/撤销/事件/跨网关/`did status` 链路字段均只经网关 chain-sdk 接口；SDK 无 `chain_owner_url`、无直接 chain-owner/链调用 | M3.0b/M3.2/M3.7 | 依赖/配置扫描 + 路径抓包/台账 + 负例 |

**D3/D4：did-sdk 与 chain-sdk 功能边界**

| # | 判据 | 任务 | 测试/证据 |
|---|---|---|---|
| S1 | **多 DID/显式 signer**：同一 `DidSdk` 能创建或挂接多个 did:key（如 mail-signing/api-access），按 DID 签名；不依赖单一 active key | M3.0c/M3.2/M3.5 | 多地址/多用途集成；按 DID 签名矩阵 |
| S2 | **主机已有密钥挂载**：主机持久化的 did:key/keyid 可挂载到 did-sdk；重启后可读；不要求 M2 密钥格式或旧签名兼容 | M3.0c | 主机 key 重启加载 + 签名往返 |
| S3 | **主机 KeyVault**：AIMail 地址 Keystore 通过正式基础 SDK 注入 did-sdk；无密码/async 布局兼容；AIMail 仍持有地址、purpose、primary、历史策略 | M3.0c | Keystore 注入单测 + 地址目录回归 |
| S4 | **依赖收口**：AIMail 用户侧 crates（含 `aimail-protocol`）不直接依赖 keyvault-core；did-sdk 提供所需 crypto facade；无重复 keyvault | M3.0c | `cargo tree`/`grep` + 版本矩阵 |
| S5 | **用户确认**：按 DID 签名保留 `SigningContext`/host handler；拒绝为 `UserRejected`；错误 DID/key/未授权签名被拒 | M3.0c/M3.5 | 拒绝/错误用例 |
| S6 | **VC/SD/verify 在 did-sdk**：VC wallet、selective disclosure、`verify_vc`/`verify_vp` 均在单一基础 SDK；现有线格式不回归；VC/SD 测试通过 | M3.0a/M3.0c | did-sdk 现有测试 + 新增 verify 用例 |
| S7 | **chain-sdk 服务侧超集**：包含 did-sdk base；`did:web`、participant/service signing、服务侧 VC 组装/校验；GW 不持有用户私钥 | M3.0b/M3.0d | gateway/chain-sdk 回归 + DB/配置扫描 |
| S8 | **D3 结构**：did-sdk 无 `DidSdk<Client>`/`<Server>`、`did-sdk-client/server` 产物、did:web/Centralized profile；chain-sdk 不再使用 did-sdk Server；无第二份 wallet/SD 实现 | M3.0a/M3.0c/M3.0d | 编译/API/依赖扫描 + `cargo tree` |

**私密**

| # | 判据 | 任务 | 测试/证据 |
|---|---|---|---|
| P1 | A→B sealed：网关库/日志/抓包（以及 chain-owner 库/日志）无正文与附件明文 | M3.4.2/3/M3.0b | canary 扫描（§5.5）；DB/日志/pcap |
| P2 | B 解封后内签 verified；替换一个密文字节 ⇒ 解封或外签失败，不得投递为“通过” | M3.4.1/3 | 向量负例；篡改单测 |
| P3 | 附件加密上传、解密后哈希匹配；替换任一段失败 | M3.4.2/3 | 附件向量/集成 |
| P4 | 收件人无槽 ⇒ `kem_no_slot`、不投 LLM、不索引 | M3.4.3 | 台账 + 搜索索引检查 |
| P6 | 发件人可读自己发过的 sealed（self slot） | M3.4.2 | 发送方拉回/解封 |
| P7 | 对端声明 sealed 却收明文 ⇒ 降级告警（严格拒） | M3.4.3 | downgrade 用例 |
| P8 | 四级各一例：plain 明文；restricted 共享；confidential 正文逐人不同；secret 附件也逐人 | M3.4.2 | 四级样例（密文数量/字节 diff） |
| P9 | 选密级但无加密公钥 ⇒ `kem_no_key`，且没有任何明文发出 | M3.3/4.2 | 失败响应 + 上传/发送抓包为空 |
| P10 | 对端解不开 ⇒ 发件人收到自动回执（含原因与建议） | M3.4.4 | 回执样例 + 防环 |
| P11 | 两向量 + 解封后内签 verified；本地存储/搜索边界；外签失败拒绝 | M3.4.0/1/3 | L0 向量；AIMAIL_STORE 用例 |

**身份**

| # | 判据 | 任务 | 测试/证据 |
|---|---|---|---|
| I1 | 每个 DID 请求带 nonce；重放 ⇒ 409 `replay_detected` | M3.5.1/2 | 抓包 + 重放用例 |
| I2 | 用 mail-signing 钥匙签 HTTP ⇒ 401（purpose 不匹配） | M3.5.1/2 | 负例 |
| I3 | 用 api-access 钥匙签邮件 ⇒ SDK 侧拒签 | M3.5.1 | 本地拒签用例 |
| I4 | 网关 DB 快照无可冒充该地址的材料 | M3.5.2 | 快照扫描 + 渗透演练 |
| I7 | 归属/时间窗/用途/未绑定错误码可归因 | M3.5.2 | 401/403 用例 |
| I11 | **mail-signing 轮换**：新邮件用新 DID/锚，轮换前邮件仍 verified；轮换前绑定/锚保留验证历史 | M3.3b | 轮换前后两封 + 锚记录 |
| I12 | **api-access 轮换/撤销**：轮换后旧 DID 按声明过渡策略失效；非授权撤销被拒；仅一个 primary | M3.5/M3.3b | 请求矩阵 + 审计 |
| I13 | **手工撤销/续期**：EmailBinding 撤销下次查询生效；续期过 TXT 闸门；已撤销不可续活；M3 不声称全局即时 | M3.3b/M3.6 | 撤销/续期/失败样例 |

**信任入口**

| # | 判据 | 任务 | 测试/证据 |
|---|---|---|---|
| E1 | verified 只在“锚定失败 + 归因通过”时 550；其余放行 | M3.1 | 归因矩阵；SMTP 抓包 |
| E2 | SDK 与网关结论冲突以 SDK 为准，台账有 `address-conflict` | M3.2 | 正反两冲突 |
| E3 | `results.integrity=delegated` 不被任何代码路径读作通过 | M3.1/2 | 静态检查 + 单测（`is_authoritative_for_integrity`） |
| E4 | 伪造 `vc` 的邮件不被拒收只标记 | M3.1 | 用例/抓包 |
| E5 | results 缺失/坏格式走 selfcheck | M3.2 | 负例 |
| E6 | **trusted 复算准确**：plain 明文与 sealed 外层各一例，网关复算结果与 SDK 自算一致；篡改正文/封套/附件包 ⇒ `integrity=fail` | M3.1b | 同一封在三种模式下的结果矩阵 + 篡改矩阵 |
| E7 | **trusted 拒收门禁**：完整性 fail 默认投递；开启开关后只有归因通过才 550；头被改 ⇒ 只标记 | M3.1b | 配置两态用例 + SMTP 响应 |
| E8 | **不可计算不冒充通过**：头损坏/did 不支持 ⇒ `integrity=delegated`；锚不可用只影响 address 结果 | M3.1b | 负例 + 结果样例 |
| E9 | **transparent 语义**：无结果头、不拒收、外部结果头仍剥、sealed 仍不透明透传 | M3.1/M3.1b | transparent 回归用例 |
| E10 | **SDK 不采信 `integrity=pass`**：网关 pass + 本地 selfcheck fail ⇒ 本地拒；无 `integrity` 免检路径 | M3.2/M3.1b | 冲突用例 + 台账 |
| E11 | **trusted 跨网关**：远端锚不可用时内容复算仍正确；地址 unknown 不改变 integrity | M3.1b | 跨网关/远端锚用例 |
| E12 | **`recipient_binding` 三档**：off 不检查；signal 记 `envelope_mismatch`、不拒；strict 仅封闭域开启并 550；Bcc/转发边界文档化 | M3.1b | 三档用例 + 文档 |
| E13 | **sealed 附件可移植**：跨网关/id 重排仍按 `bundle_hash` 定位；secret 逻辑附件数不膨胀；附件包正负例 | M3.4.0/1/2/3 | 附件包向量 + 跨网关用例 |

**域控**

| # | 判据 | 任务 | 测试/证据 |
|---|---|---|---|
| D1 | 缺 TXT 时**新写/续 `EmailBinding` 被拒**（`domain_control_required`），无新锚行 | M3.6.2 | 激活/续期拒绝响应 + DB |
| D2 | TXT 指向错误 anchor_id/域名被改 ⇒ 同样被拒 | M3.6.2 | 负例 |
| D3 | DNS 超时/SERVFAIL ⇒ 明确可重试错误且**不放行**，不误判为通过 | M3.6.1/2 | mock DNS 用例 |
| D4 | 正确 TXT ⇒ 写/续成功；**写前新鲜查询**（不靠陈旧缓存） | M3.6.1/2 | 查询日志时间戳 |
| D6 | 域名易主/TXT 变更 ⇒ 后台标记未验证、后续续期失败；已发锚按 `valid_until` 仍在有效期内（自动撤销留 M4） | M3.6.1/2 | 状态机 + 用例 |
| D7 | 同域多 system 共享锚；多网关可各发一条 TXT（各自 anchor_id 精确匹配） | M3.6.0/1 | 集成用例 |
| D8 | **DomainControl 锚在 chain-owner**（不在网关）；TXT 指向 chain-owner 的 `0x…` 锚 ID；网关以 Issuer 写入，非 Issuer 被拒 | M3.0b/M3.6 | chain-owner DB/audit + 权限负例 |

### 5.2 L0（每次 PR/CI 必过）

- `cargo test`（rust 全 crate）、`cargo xtask vectors`、`cargo xtask freeze`、`xtask gen --check`；
- TS（vitest）与 Python（pytest）全部，含新向量的三方消费；L0 增新向量注册 5 处；
- gateway `cargo test`（lib+bin）、fmt/clippy；CI 矩阵不变；
- 命名契约：配置/API/协议/诊断只接受 `transparent`/`verified`/`trusted` 与
  `plain`/`restricted`/`confidential`/`secret`；输入 a/b/c 或 C0–C3 必须拒绝
  旧值必须拒绝，不做迁移层转换；输出不得再出现旧代号。
- 域控：DNS mock/本地 DNS 服务器测试（正确/错误/超时/易主/多 TXT）、写入闸门与续期单测；
- 网关：transparent/verified/trusted 结果矩阵（同一封 plain/sealed 三模式）、篡改矩阵、`integrity-source`、
  `recipient_binding` 三档、`envelope_mismatch`、trusted 不解密/不读内签的断言；
- chain-owner 接入：wiremock/真实服务测试锚记录适配、参与者/Issuer 权限、锚类型注册、
  chain-owner 超时/404/403/409；chain-owner 仓自身 `cargo test`（若改）；
  **G8 attestation 验证/nonce/篡改/重放与 G9 domain 负例**。
- **D3/S3 did-sdk**：单一 `DidSdk`、无 Client/Server/did:web/did-sdk-client/server；多 DID/
  显式 signer/已有 key 挂接/主机 KeyVault/DID 验签/用户确认/VC holding+verification；VC/SD 回归；
  AIMail 用户侧依赖扫描无 direct keyvault；chain-sdk 服务侧超集场景不回归。
- 边界：`check-core-boundary.py` 只减不增；`check-contract-single-source.py` 等既有脚本；
- 新增：secret-scan 测试（`did status`/日志/台账不含 seed/私钥）；M3 核心回归用例全绿。

### 5.3 L2（宿主矩阵）

- 五宿主 + PI-Desktop；quick（s1–s4+neg）必过；full（含 s9）按发布节奏；
- openclaw 按 **Q10**：四宿主矩阵 + openclaw 单跑（或 `--serial`）；不得用固定 sleep 换绿；
- M3 新增（建议）：`s10` sealed restricted + 1 附件 + 内签验证；`s11` **新地址 DID 鉴权**；
  `s12` **trusted / recipient_binding 配置下的入站结果与 SDK 判决一致**（同一封在三种模式下
  SDK 结论不变）；
  附件/无槽/降级可放 full；阶段加入前先在评审定资源预算；
- **L2 fixture 必须启动 chain-owner（集中式服务）并完成 gateway 参与者/锚类型 bootstrap**；
  宿主链路经 chain-owner 读写锚；chain-owner 停机/重启场景在证据中单列。
- **L2 至少一个 S3 多 DID/主机密钥样例**：服务重启后主机 key 可加载；新邮件按 DID 选择密钥。
- PI-Desktop：gate 重跑，版本随 SDK；证据含 `.piplug` 哈希。

### 5.4 L3（Q8 已决：M3 至少一条最小矩阵）

- 真机/跨进程覆盖：加密跨语言（Rust↔Python↔Node 互发互解）、DID 请求鉴权（重放/用途/撤销）、
  **DID-only 全链**、verified 归因（真实 SMTP）、无槽/降级/失败回执；
- trusted 真实 SMTP 篡改/跨网关复算、`recipient_binding` 边界、附件包跨网关、手工轮换/撤销；
- **chain-owner 跨进程锚读写**：gateway Issuer 写锚、SDK 经网关的链访问接口（内含 chain-sdk）读取、chain-owner 审计；
  chain-owner 重启/不可用降级；非 Issuer 拒绝；
- 断言不能只看网关日志：必须读 SDK 台账、接收方解封结果、附件哈希；
- 证据目录与 L2 同结构；不把“L3 未跑”写成“通过”。

### 5.5 安全证据做法（必须可复跑）

1. **唯一 canary**：正文里放随机 canary A，附件里放随机 canary B（不要放 Subject，避免与
   明文元数据口径混淆）。发送后：
   - 网关 SQLite（含 WAL/journal）全文 grep A/B = 0；
   - 网关日志（含 debug 级别重新打开后的本地复跑）grep = 0（注意 `records.rs` 的 80 字符
     preview 与 `factory.rs` 的 decoded_preview 是已知泄漏面，必须修）；
   - 抓包：本地环回/非 TLS 测试网关抓客户端↔网关字节，grep A/B = 0；TLS 环境记录“未解密，
     以网关进程内导出代替”并说明；
   - 网关附件目录与 `pending_deliveries` payload grep = 0。
   - **chain-owner 的 DB/snapshot/audit/日志** grep A/B = 0（它只应看到锚 hash/元数据，
     不应收到正文或附件密文之外的明文；若实现把附件/正文转给它，视为越界）。
2. **库快照无冒充材料**：以 DID 鉴权的地址，导出 DB + 配置（**不含**外部 seal/admin 密钥）后：
   - 不能还原该地址的共享密钥、不能签出被网关接受的其他认证请求；
   - 网关/chain-owner 库中无私钥/seed、无该地址的长期共享秘密；
   - 渗透演练：以快照为起点尝试冒充，记录尝试与拒绝结果；DID 鉴权为 M3 唯一用户/agent 路径。
3. **重放/用途/伪造 vc**：见 §5.1 I1/I2、E4；证据含请求抓包与网关响应码。
4. **降级/无槽**：构造对端声明 sealed 的明文信与无槽密文信，展示告警/不投递/不索引。
5. **本地搜索/存储**：`AIMAIL_STORE=sealed` 下 index 不含明文（或禁用）；默认模式含 FTS 正常；
   索引文件权限 0600。
6. **域控**：记录 TXT 查询 name/value/时间与结果（mock DNS 可重放）；缺/错/超时三种拒绝
   响应；域名易主后的状态与已发锚有效期；避免把“TXT 未解析”记成“已验证”。
7. **入口模式/完整性**：同一封在三种模式下的结果矩阵；plain/sealed 篡改（正文/封套/附件包/
   头）；`integrity=delegated` 的触发路径；`recipient_binding` 三档；证明 trusted 不调用解密/
   不读内签；transparent 无结果头；SDK 不依赖 mode。
8. **生命周期**：轮换前后两封/两组请求的验证结果；手工撤销/续期的权限与生效时间；
   `did status`/审计里的 primary/轮换前记录；附件包按 hash 跨网关定位。
9. **锚权威**：chain-owner DB/snapshot/audit 中的锚记录 vs gateway DB（新锚不得在网关）；
   网关 Issuer 权限负例（非 Issuer/错误签名）；chain-owner 库不含用户私钥/共享秘密；
   chain-owner 不可用时 `chain_unavailable`/写入失败；**G8 attestation
   验证/nonce/篡改/重放、G9 越域/空授权负例**。

### 5.6 发布门禁

- **chain-owner 先发版/打 tag**（或冻结已发布版本），gateway 再出 staging tag 联调，再正式
  `v1.2.0`；aimail SDK 与 gateway 分别发版；
- `tests/env/pins.env` 更新 `GATEWAY_VERSION` 与四个资产 sha256；`check-version-consistency.sh`；
- release note 必含：新能力位/字段说明、四级（`plain`/`restricted`/`confidential`/`secret`） 语义与无前向保密声明、集中式锚定声明、
  **锚记录在独立 chain-owner（不在网关）的信任说明、chain-owner onboarding/参与者/锚类型步骤、
  chain-owner 版本矩阵**、
  **域名 TXT 上线步骤与角色责任**、**DID 鉴权说明**、
  **transparent/verified/trusted 的运营配置与 trusted 默认不拒收**、**recipient_binding=strict 的 Bcc/转发边界**、
  **sealed 附件包格式与限额口径、轮换/撤销步骤**、
  已知限制（L3 范围等）；
- 打 `M3` tag，发布 tag 另记。

---

## 6. 风险与回滚

| 风险 | 触发/影响 | 缓解/回滚 |
|---|---|---|
| chain-owner onboarding/权限错 | 锚类型未注册、gateway 参与方角色错导致写入失败 | M3.0b 脚本 + 启动自检 + 预发演练；失败显式报错，不落本地假锚 |
| chain-owner 单实例/无 HA | 服务停机/单点故障 | M3 运维备份/健康/告警；读侧 `chain_unavailable`，写侧显式失败；M4 HA |
| 版本/依赖漂移（含 D3/S3） | did-sdk/chain-sdk/chain-owner 版本不齐；AIMail 仍绕过 did-sdk；chain-sdk 仍用 did-sdk Server | M3.0a V1/V6 版本矩阵；D3/S3 需求冻结；`cargo tree -d`；M3.0c/M3.0d 移除旧边界/direct keyvault |
| G8 读路径篡改/重放 | 旧代码读响应未签名；gateway 可改结果 | A：attestation + fresh nonce + trust root；M3.0a 负例；未签名 GET 仅内部 |
| G9 Issuer 越域 | 非授权地址/域提交锚 | A：typed subject + `authorized_domains`；403；记录 issuer 声明限制 |
| S3 主机密钥/用户确认回归 | 主机 key 不能挂载、签名被拒或 UX 变化 | did-sdk 保留 confirm/`UserRejected`；主机 key 样例；M3.0c 先做加载用例 |
| D3 结构重构回归 | 移除 Client/Server/did:web 后 chain-sdk 服务侧/绑定/下游编译失败 | M3.0a 冻结边界；M3.0c/M3.0d 同步；chain-sdk/chain-owner/gateway 编译矩阵；不保留双实现 |
| VC/SD 回归 | did-sdk 统一基础 SDK 重构影响现有 VC/VP | D3 冻结 VC/SD wire/API；VC holding/verification 纳入基础 SDK；现有 did-sdk 测试必跑；chain-sdk 服务扩展回归 |
| KeyEncryption 公钥无权威存储 | SDK 需要 enc_pub | Q33：`public_payload` 存 chain-owner，payload_hash 核对；网关独占数据不可接受 |
| 信任口径错误 | 对外把网关/运营方说成去中心化 | §1.3 口径；发布说明区分 Issuer 提交方与 chain-owner 权威；M4 才换链 |
| trusted 复算误判 | MIME/编码/附件包导致误 fail；或 SDK 误信 gateway integrity | 使用原始字节与同一 `aimail-protocol`；默认不拒收；SDK 永远 selfcheck；transparent 回滚 |
| `recipient_binding=strict` 误伤 | Bcc/转发/别名导致 550 | 默认 off；仅封闭域显式开启；signal 先观察；边界文档化；可回退 |
| sealed 附件包/限额 | 附件包体积膨胀/未来旧包版本不可读 | 版本化向量；逻辑附件数不膨胀；跨网关按 bundle_hash；超限显式失败 |
| 轮换/撤销误操作 | 切错 primary/撤错锚，轮换前邮件不可验/通道中断 | 只加不替换；先切新后撤旧；权限/审计/演练；已撤锚不可续活 |
| 全新 schema 初始化失败 | 空库启动失败或数据不一致 | schema 版本门 + 备份/重建脚本；M3 空库初始化演练 |
| nonce 表膨胀/性能 | SSE/ack/上传每请求写入 | TTL 600s、索引、验签后原子写；压测；必要时窗口/分库优化 |
| DNS 不可用/域名易主 | 误判 TXT 或已发锚在有效期内仍有效 | 写前新鲜查询；失败拒绝写入；状态机/告警；M4 做自动撤销与全局传播 |
| 范围扩张压缩质量 | 104 人日 + D3/S3 + 锚服务/域控/L3 | 关键路径优先；L3 取最小矩阵；砍额外覆盖而非安全证据；任务/估算见 §3 |
| 文档/线协议漂移 | results 字符串/JSON、字段名、版本混用 | M3.0 contract-lock；冻结向量；跨仓同文件消费；发布前 matrix 检查 |

**回滚**：sealed 开关关闭（新邮件回 `plain`，已生成密文仍可解）；附件惰性解密；
DID 鉴权故障时回滚上一版 M3 镜像/暂缓新流量，**不回退 M2 HMAC**；`verified`/`trusted` 误伤切
`mode=transparent`，或关闭 `reject_on_integrity_fail`/`recipient_binding`；错误公钥撤销该
`KeyEncryption` 锚并重发；轮换/撤销误操作按新签发恢复（已撤锚不可续活）。**chain-owner 故障不得退回“网关持有锚”**：读侧 `chain_unavailable`，
写侧显式失败；恢复用 chain-owner 备份/snapshot。

## 7. M4 接缝（防止把 M3 做成链功能）

- **M4 才做**：chain-owner 后端从 centralized SQLite 换真实链/HA、链上治理/发行方准入、撤销自动传播、
  链上锚类型（VC/Delegation/Issuer 等按需立项）。
- **M3 必须冻结的接缝**：
  1. 锚读写只经 chain-sdk/chain-owner 契约；网关/SDK 不直接依赖链节点或 chain-owner 内部表。
  2. `EmailBinding`/`DomainControl`/`KeyEncryption` 的 preimage、payload_hash、anchor_id 引用格式定死；
     M4 只换读写/证明，不改字节。
  3. issuer 用配置并保留历史 `issuer_did`；M4 加 `chain_role` 不改历史。
  4. DomainControl DNS/状态机与锚存储解耦；M4 只换 chain-owner 后端。
  5. DID 鉴权从 M3 第一版生效；M4 不做 HMAC 退役。
  6. anchor 记录可枚举（域、地址、issuer、payload_hash、valid_until），供链迁移。
  7. `trusted` 的内容复算与锚源解耦；M4 换锚源不改完整性语义。
  8. chain-owner 内部后端可替换；gateway/SDK 的锚接口与结果语义不改。
  9. `AttestedAnchor` 的 M3 attestation 可被 M4 chain proof 替换；SDK 验证入口/接口形状不变，
     不得把 M3 attestation 公钥/格式硬编码进业务层。
- M4 专项反推清单见归档 v7 计划 §11；不把 trusted/域名控制等 M3 已做项重复列入 M4。

## 8. 附录

### A. 文档与契约

| 文档 | 用途 |
|---|---|
| [协议规范](aimail-protocol-spec.md) | 邮件/锚定/外内签/错误码/向量的权威字节规则 |
| [功能闭环](aimail-m3-functional-closure.md) | M3 功能设计基线（范围以本计划为准） |
| [SDK 分层审计](aimail-m3-sdk-layer-alignment.md) | 三 SDK 差距、根因、D3/G8/G9/D4 证据 |
| [规范验证门](aimail-m3-sdk-spec-validation.md) | M3.0a V1–V6、基线、冻结判据 |
| [S3 需求](aimail-m3-did-sdk-s3-requirements.md) | D3 定位、did-sdk/chain-sdk 边界、SDK-first 场景、D4 根因与目标接口 |
| [决策登记](aimail-m3-decision-register.md) | Q1–Q33、D3/D4、G8/G9 的签字/变更追踪 |
| [归档 v7](archive/aimail-m3-execution-plan-v7.md) | 旧版详细设计与历史过程（不作为当前规范） |
| did-sdk / chain-sdk / chain-owner 契约 | 三 SDK 分层、target 接口与版本矩阵（各自仓） |

### B. 关键命令

```bash
# AIMail
cd rust && cargo test --locked --all-features && cargo xtask freeze

# did-sdk / chain-sdk / chain-owner（验证基线）
cargo test --locked --all-features
cargo tree -d

# gateway（M3 实现后）
cargo test --locked --all-features

# 证据
# tests/evidence/l3/m3-sdk-spec-<date>/{baseline,dependency,wire,security,legacy,sdk-first,release}
```

### C. 版本矩阵

| 仓 | M3 target | 说明 |
|---|---|---|
| did-sdk | 0.3.0（tag 待打） | 单一基础 SDK：无 Client/Server、无 did:web；VC wallet/SD/VC 校验统一 |
| chain-sdk | v0.2.0 | 服务侧超集：did:web、服务 VC 组装、re-export、KeyEncryption、public_payload、G8/G9、验证门 |
| chain-owner | v0.2.0 | 依赖清理、payload/subject、onboarding、attestation |
| aimail | M3 | 用户 SDK 走 did-sdk；gateway 经 chain-sdk 访问 |

> 不混用 did-sdk 0.2.1/0.3.0；不在 M3 运行 chain-sdk Chain 后端；证据必须能复跑。
