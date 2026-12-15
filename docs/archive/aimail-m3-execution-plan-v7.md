# M3 执行计划（评审稿 v7）：目标、结构设计、组件任务、执行步骤与验收

> 状态：**待评审**（草稿 v7，2026-12-15）。
> **v7 决策**：G8 锚读证明选 A（网关可拒服务、不可篡改/重放；chain-owner attestation + nonce）；
> G9 domain 选 A（typed subject + `authorized_domains`）；U1 的“SDK→网关→chain-sdk/chain-owner”
> 规则适用于所有链派生数据访问；新命名：网关 `transparent`/`verified`/`trusted`，密级
> `plain`/`restricted`/`confidential`/`secret`。新增 **M3.0a 规范跨仓验证与冻结门**
> （[`aimail-m3-sdk-spec-validation.md`](aimail-m3-sdk-spec-validation.md)），通过后才进 M3.0b；
> 当前 did-sdk/chain-sdk/chain-owner 基线测试通过，但 target 功能未实现。D4 证据已核对，待选方案。
> **v6 对齐**：按 owner 修正 **U1 读路径**：**SDK → 网关（内含 chain-sdk）→ 独立锚服务 chain-owner**，
> 网关是服务侧 chain-sdk 访问代理、**不是锚权威**；SDK 不直接访问链/chain-owner。网关入口模式
> 改语义值 `transparent`/`verified`/`trusted`，SDK 密级改语义值
> `plain`/`restricted`/`confidential`/`secret`（§0.6）。先核对 did-sdk/chain-sdk/
> chain-owner 实际代码、补规范并前置实施（§3.5，审计底稿
> [`aimail-m3-sdk-layer-alignment.md`](aimail-m3-sdk-layer-alignment.md)）。
> **v5 对齐**：按 owner 的三层嵌套（**did-sdk ⊂ chain-sdk ⊂ chain-owner**）与实际信任关系，
> 关闭 U1–U13（见 §2.6 决议；U1 已由 v6 修正）：SDK 经网关的链访问接口（网关内含 chain-sdk）取锚；网关再经 chain-sdk 访问独立锚服务，SDK 不直接访问链；
> chain-owner 为独立锚权威（网关不能干涉/改锚）；`KeyEncryption` 补为 chain-sdk 一等锚类型并
> 增加公开载荷；M2 旧锚由 chain-owner import/alias 承载（不在网关设运行时桥）；
> 版本线统一到同一 did-sdk → chain-sdk → chain-owner 嵌套链（§3.4）。
> v4 的 chain-owner 接入、信任声明修正、问题清单清理继续有效。
>
> **v4 修正（owner 第三轮意见）**：
> ① **锚记录不在网关**，而在**独立主体/独立服务 chain-owner 的 `centralized-chain-service`**；
> 网关只是以 `Issuer` 参与者身份提交本域锚，SDK 通过网关的链访问接口（网关内含 chain-sdk，再访问独立锚服务）解析锚。M3 把
> **chain-owner 仓纳入**（连同 chain-sdk）；chain-owner 当前是集中式服务，**M4 才升级为链后端/
> 去中心化治理/HA**。M3 的真实声明相应修正（见 §1.4）。
> ② 已排查清楚的问题**回写进对应章节**；§2.6 只保留**未解问题清单**（v5 已逐项作答）。
>
> **v3 定界（owner 第二轮意见）**：M3 = **功能闭环版本**，标准是“功能覆盖”；M4 = **围绕链的
> 治理与优化升级**。凡属功能闭环的项（含 gateway **transparent/verified/trusted 三种入口模式**、`recipient_binding`
> 等功能项）都在 M3 踩坑做出来，不把非链任务拖给 M4。
> v3 据此：把 trusted（入口完整性复算）与 `recipient_binding` 前移进 M3；补手工轮换/撤销等
> 生命周期功能；给出功能闭环复核问题清单（已解项回写各章；v4 起 §2.6 只留未解项，v5 已逐项作答）；再次收敛 M4 只保留
> 链上锚定与治理（§11）。
>
> v2 按 owner 评审意见重新界定 M3：在 v1 三条闭环之上**新增两项**——
> ① `DomainControl` + DNS TXT 自动化；② SDK↔网关 API 鉴权改为 DID 签名模型、HMAC 具备退役条件。
> 原版 [`aimail-m3-functional-closure.md`](aimail-m3-functional-closure.md) §1.2 把这两项放在 M4；
> 本版将其移入 M3，修订设计边界，并按“新 M3 边界”反推 M4 仍需实现的锚定（§11）。
> 与 v1 的差异核对见 §2.5。
> 依据：[`aimail-m3-handoff.md`](aimail-m3-handoff.md)、[`aimail-m3-functional-closure.md`](aimail-m3-functional-closure.md)（规范）、
> [`aimail-protocol-spec.md`](aimail-protocol-spec.md)、[`aimail-core-master-plan.md`](aimail-core-master-plan.md)、
> [`aimail-m2-summary.md`](aimail-m2-summary.md)。
> 事实基线：`aimail` main `dda1a7e9`（M2 tag 已打）；`aimail-gateway` main `d4365fd`（`v1.1.0` = `M2`）；
> **`chain-owner` main `7977e9b`（`v0.1.0` tag；`centralized-chain-service`）**；
> 上游 `did-sdk`/`keyvault-core` 由本仓钉在 `c2c69ce`（0.3.0），`chain-sdk` 由网关钉在 `d459f90`
>（chain-owner v0.1.0 依赖 `chain-sdk v0.1.1` / `did-sdk v0.2.1`）；版本对齐见 §2.1/§3.3。
> 本文中【事实】= 已核对代码；【建议】= 待评审会裁决；【待拍板】= 评审 Q 项（§9）。
> 【V2 新增】标记 v2 扩界（DomainControl/HMAC 退役）；【V3 新增】标记本轮功能闭环补齐
> （trusted、recipient_binding、生命周期手工操作等）。
> 【V4 新增】标记 chain-owner 独立锚服务接入与信任模型修正。

---

## 0. 评审摘要（先读这一节）

### 0.1 一句话

M3 把 M2 的“能验真”补成“功能闭环”：**入口地址维度（address）+ 正文/附件加密（`sealed-v1`）**
+ SDK↔网关 DID 签名鉴权（`httpsig`），同落地 `Enforce` 默认、按地址/域覆盖、`KeyEncryption`
锚最小轮换、发送侧 四级（`plain`/`restricted`/`confidential`/`secret`） 显式密级与失败回执、`did status` 可诊断。
【V2 新增】M3 还要补齐**域控制自动化**（`DomainControl` 锚 + DNS TXT 校验，写/续
`EmailBinding` 前强制）和**API 鉴权收口**（DID 成为 SDK 的正式鉴权模型，HMAC 只作过渡且
满足可退役条件）。
【V4/V5】**锚记录由独立主体 `chain-owner`（`centralized-chain-service`）持有与签发，
不在网关**；网关以 `Issuer` 参与者身份提交本域锚；**SDK 经网关的 chain-sdk 访问接口
解析锚（网关再访问 chain-owner；SDK 不直接访问链）**。M3 的
chain-owner 仍是**集中式模拟链服务**，M4 才把后端升级为真实链/去中心化治理/HA。对外材料
**不得**表述为“无需信任服务商”，也不得把“链”说成已是去中心化链。
【V5】功能闭环的四条硬要求：**SDK 自主控制四级密级（`plain`/`restricted`/`confidential`/`secret`）**、**网关 transparent/verified/trusted 三模式**、
**独立锚服务（网关不能干涉）**、**SDK↔网关 DID 鉴权（网关无密钥、不能代签/冒充 SDK）**。
【V3 新增】**gateway 的三种入口模式 transparent/verified/trusted 全部在 M3 落地**（trusted = 地址维度 + 网关复算
完整性，不解密），并补齐 `recipient_binding`（off/signal/strict）与非链功能项；
**M3 的标准是功能覆盖，M4 的标准是链上治理与优化**——不能用“留给 M4”掩盖功能缺口。
> **目标核对结论（详见 §2.5）**：v1 对原版 M3（`aimail-m3-functional-closure.md`）逐条覆盖、
> 无遗漏；v2 的差异是 owner 把原版 §1.2 的两项（DomainControl+DNS 自动化、HMAC 具备退役条件）
> 从 M4 移入 M3；**v3 进一步把原 M4 的 trusted 与 `recipient_binding` 等非链功能项前移**
> （详见 §2.5 D9/D10 与 §2.6 决议答案），并据此修订出口、任务编号、工期与 M4 边界（§11）。

### 0.2 本次核对得到的、会影响排期的 18 个硬事实

| # | 事实 | 对计划的影响 |
|---|---|---|
| F1 | 网关目前**没有邮件验签实现**：`DID-Signature` 只保存不解析；唯一验签是激活时的 `verify_bind_proof` | M3.1 的“归因”不是复用现成网关代码，而是新接 `aimail_protocol::mail::parse_header/signing_preimage` + `chain_sdk::verify_ed25519` |
| F2 | SDK 的 `VerdictPolicy` 默认是 `Off`，且**只有 `aimail-preprocess` 读它**；`HttpDidVerifier` 对 `Reject` 始终 drop | M3.2“切 Enforce 默认”一半工作是把策略管道接进 `PullService`/`DeliveryVerifier`，不是改一行默认值；否则“Record/Enforce 覆盖”是空话 |
| F3 | `RecipientKeyResolver` 只有 trait + `NoRecipientKeys`，未接锚定查询；`Keystore` 端口没有非对称加密/协商能力 | M3.3 需扩展 host 端口（X25519 公钥、协商、kid/revoked/valid_until），并实现锚解析 |
| F4 | `aimail-protocol` 已有 `enc=sealed-v1` 首行、`sealed_unsupported` 拒收、`KeyEncryption` preimage、`KemSlot`、`CapabilitySet`、`Reason` 四个 sealed 码；**但没有任何封套、httpsig、X25519/HKDF/XChaCha20 依赖** | 可复用的“形状”多，“实现”为零；M3.4/M3.5 是真正的新增代码 |
| F5 | `keyvault-core` 只导出 Ed25519 / did:key / BLAKE2b / base64url 等，**没有 X25519、HKDF、XChaCha20-Poly1305、KEM**；did-sdk 0.3.0 已删除邮件层 | sealed/httpsig 必须由 `aimail-protocol` 自持；**不改 did-sdk**；网关不做加解密（只搬密文），无需新增密码依赖 |
| F6 | 设计 §4.1 的 `AIMail-HttpSig-v1` 与协议规范 §7.2 的 `AIMail-Request-v1` **是两套不同规范形**；且设计版**没有把 address 放进签名基串**（违反 N26，签名可被搬到另一地址） | 评审必须先拍板唯一规范形（Q11）；否则 M3.5 无法写向量 |
| F7 | confidential/secret 有**逐收件人语义不同的正文/附件密文**，而设计只有“一个外签、一个 `Content-v1(sealed)` 投影” | 外签对象必须重新定义（见 §4.2）：建议外签覆盖**整个封套字节**；否则单个 `bh` 无法同时覆盖 N 份不同密文 |
| F8 | 网关 `did_bindings` 主键是 `(did,address)`（无法同时存 mail-signing 与 api-access）；`did_anchors` 无 `enc_pub`；`SCHEMA_VERSION=1` 启动时严格相等校验；没有 mode/nonce/auth_scheme/能力位 | 需要**版本化迁移框架**（不能只靠 `CREATE TABLE IF NOT EXISTS`），否则 M3.3/M3.5 的 per-purpose 绑定与加密锚无处落地 |
| F9【V2】 | `DomainControl` 目前**只有** `aimail-protocol::anchor::domain_control_preimage`、`AnchorType` 与错误码 `domain_control_required`；网关从不创建/校验 DomainControl 锚，激活直接写 EmailBinding；没有续期 API，也没有任何 TXT 解析代码 | M3.6 是从零实现：锚签发、DNS 查询、缓存、写入闸门、管理 API、迁移；协议字节可复用，**不要改 preimage** |
| F10【V2】 | 网关已有 `hickory-resolver 0.24`（配了自定义 nameserver 选项，当前用于 MX）与 `system_domains` 管理注册；但域注册只代表“运营方登记域名”，**不代表域名控制权已验证** | DNS 自动化复用现有 resolver 与域注册记录；验证状态与 anchor 必须独立持久化；存量域没有锚，需要迁移策略（Q20） |
| F11【V2】 | HMAC 是当前**唯一**请求鉴权：`auth_layer` 强制 `X-Api-Identity/Timestamp/Signature`，秘密材料在 `api_keys.key_hash`；重放保护可选且只在内存；不存在 `auth_scheme`、`AIMAIL_AUTH`、DID 主体；`AUTH_SCHEME_RETIRED` 错误码已冻结但从未使用 | M3.5 要把 DID 变成 SDK 的正式鉴权模型（不是只加一条旁路），并实现按地址/全局的 HMAC 退役条件与拒绝码；迁移与回滚必须可执行 |
| F12【V2】 | `api-access` 用途从未生成或绑定：激活只绑定 `mail-signing`，且 `did_bindings` PK 还挡住了两种 purpose 并存；SDK `capabilities()` 仍硬编码 false；网关 `whoami`/`health` 不报告 `did_auth`；没有 `/enroll` ap-access 绑定流程 | M3.5 需新增 api-access DID 的生成/绑定/轮换路径（新地址默认 DID 的前提），并让能力探测真实可用 |
| F13【V3】 | gateway 没有 transparent/verified/trusted 配置，也没有任何入口完整性复算（trusted）或 `recipient_binding` 配置/结果字段；原 M4 文档把 trusted、`recipient_binding=strict` 放在 M4 | **两者都是功能闭环项，M3 必须做**：需要网关用同一份 `aimail-protocol` 复算外签（含 sealed 外层与 plain 明文）并产出 `integrity=pass\|fail\|delegated` + 来源；`recipient_binding` 的三档与 `envelope_mismatch` 结果/审计 |
| F14【V3】 | 生命周期只有“激活时创建”：没有 mail-signing/api-access 的 `did_bindings` 1:N 轮换、邮箱绑定（EmailBinding 锚）的手工撤销/续期；`KeyEncryption` 也只规划了轮换；SDK 没有按地址切换/退役的诊断与审计 | M3 的功能闭环含“最小轮换/手工撤销（下次查询生效）”：补 `did_bindings` 1:N、EmailBinding 手工撤销/续期、旧键保留验证历史；自动传播/全局失效才归 M4 链 |
| F15【V4】 | `chain-owner`（`v0.1.0`，main `7977e9b`）已有独立 `centralized-chain-service`：锚定/参与方/DID/治理/委托/审计/事件/快照；锚读公开，锚写需 `Issuer`/`ChainOwner` 的 sr25519 链账户签名；当前**单实例 SQLite**，Chain 后端为 POC（写链 `Unsupported`），HA 延后 | M3 **必须把 chain-owner 纳入交付边界**：它是锚记录权威；M3 只使用其 centralized 服务；**M4 才把它的后端升级为真实链/HA/去中心化治理**（§11） |
| F16【V4】 | 目前网关把锚存在自己的 `did_anchors` SQLite，SDK 通过网关 `GET /api/v1/did/anchor/:id` 读锚；网关/SDK 均未引用 chain-owner；网关没有 chain-owner 参与者身份、链账户密钥或写入客户端 | M3 要让 **chain-owner 成为锚权威**：网关以 Issuer 参与者写锚、SDK 经网关的链访问接口（内含 chain-sdk）读取 chain-owner；网关本地锚表只作 M2 迁移数据源（§4.0），不再参与运行时读锚；新增 M3.0b 接入任务 |
| F17【V4/V5】 | chain-owner 契约与 aimail 的差异：`chain_sdk::AnchorType` **无 `KeyEncryption`**；`AnchorRecord` **无 `enc_pub`/公开载荷**；锚类型不会默认注册（需 root 注册）；`anchor_id` 是 `0x`+64 hex 单调序号（不是 M2 的随机 64 hex）；记录 JSON 的 `anchor_type` 是 `{"kind":…}` 对象且带 `submitter_id/delegated_by_did/created_at`；网关参与者及链账户需另行 provisioning | **M3.0b 必须做**：chain-sdk 补 `KeyEncryption` 一等变体 + `AnchorRecord.public_payload`（Q31/Q33）；chain-owner 升级依赖、import/alias 旧锚、onboarding；gateway 链客户端、类型注册、记录适配；**不能**把 chain-owner 当“网关已有锚接口的替代 URL”直接接 |
| F18【V4/V5】 | 版本/兼容事实：chain-owner v0.1.0 依赖 `chain-sdk v0.1.1`、`did-sdk v0.2.1`；本仓钉 `did-sdk/keyvault-core c2c69ce`（0.3.0）；网关钉 `chain-sdk d459f90`（v0.1.1 之后）；三仓版本未成一条嵌套线 | **M3.0 冻结嵌套版本线**：did-sdk/keyvault 0.3.0（补 tag）→ chain-sdk 新版本（建议 v0.2.0，含 KeyEncryption/public_payload）→ chain-owner 新版本（建议 v0.2.0，钉同一 chain-sdk）；不放任 0.2.1/0.3.0 混用；跨仓互操作测试（锚记录、签名/权限、canonical 字节） |

### 0.3 关键路径（决定工期）

```text
W0 评审裁决 + 契约冻结（Q1–Q7/Q11–Q15/Q20–Q23/Q26–Q33）+ 向量骨架
   │
   ├─ W0–W1 **SDK 规范跨仓验证与冻结（M3.0a，V1–V5）**──────────┐
   ├─ W1–W2 **chain-owner 接入 + 锚服务边界 + 迁移（M3.0b）**────┤
   ├─ W2 网关 verified + results（M3.1）──────────────────────────┤
   ├─ W1 网关/上游版本与 issuer 事实修正（M3.0）                 │
   │                                                             ├─ W3 SDK 交叉校验 + Enforce 默认（M3.2）
   ├─ W3 KeyEncryption 锚 + 端口扩展（M3.3）────────────────────┤
   ├─ W3–W4 绑定/锚最小轮换与手工撤销（M3.3b）──────────────────┤
   ├─ W3–W4 DomainControl 锚 + DNS TXT 自动化（M3.6）────────────┤
   │                                                             │
   ├─ W2 先写 sealed/httpsig 向量（M3.4.0 / M3.5.0）并冻结       │
   │      │                                                      │
   │      ├─ W3–W5 sealed 协议 + 发送/接收/附件/回执（M3.4）────┤
   │      ├─ W4–W5 入口完整性 trusted + recipient_binding（M3.1b）┤
   │      └─ W3–W4 httpsig 协议 + SDK 签请求（M3.5a）            │
   │                                                             │
   └─ W4–W6 网关验签/nonce/DID 默认/HMAC 退役（M3.5b）──────────┤
      W6–W8 退役执行/operator DID（M3.5c，条件触发）─────────────┤
                                                                 │
   W7–W9 did status（M3.7）+ 安全证据 + L2/L3（M3.8）────────────┤
   W9–W10 发布、tag（M3.8）──────────────────────────────────────┘
```

**最早能证明方向正确的中间点**：M3.4.0 的 sealed 向量被 Rust/Python/Node 三方消费通过；
真正的出口在 M3.8 的“抓库/抓日志/抓包三处无明文 + 网关库无冒充材料 + TXT 闸门生效 +
transparent/verified/trusted 结果一致 + 关掉 HMAC 后 SDK 全链路仍通”。

### 0.4 工作量与排期（估算，人日）

| 任务 | 估算 | 主责仓 | 依赖 |
|---|---:|---|---|
| M3.0 评审裁决、契约冻结、版本/迁移框架 | 3 | 四仓 | — |
| **M3.0a SDK 规范跨仓验证与冻结（V1–V5）**【V7】 | 3 | 三 SDK 仓 | M3.0；G8/G9=A；D4 方案 |
| **M3.0b chain-owner 锚服务接入（含 G8 attestation/G9 domain）、参与者/链客户端、SDK 经网关读锚、旧锚 import/alias**【V4/V5/V7】 | 18 | 四仓 | M3.0a；三仓版本线冻结 |
| M3.1 网关 verified + 结果头 | 6 | gateway | M3.0、M3.0b（锚查询） |
| **M3.1b 网关 trusted（完整性复算）+ `recipient_binding`**【V3】 | 6 | gateway（+aimail 读取） | M3.0、M3.0b、M3.4.0（sealed 外层字节） |
| M3.2 SDK 交叉校验 + Enforce 默认/覆盖 | 4 | aimail | M3.1 |
| M3.3 KeyEncryption 锚 + 最小轮换 | 6 | 相关仓 | M3.0、M3.0b |
| **M3.3b 绑定/锚最小轮换与手工撤销**（mail-signing/api-access/EmailBinding）【V3】 | 4 | 相关仓 | M3.0、M3.0b、M3.3、M3.5 的绑定路径（可先做网关侧） |
| M3.4 sealed-v1（向量、协议、四级、附件、收件、回执、附件包、Q13 能力闸门） | 18 | aimail + gateway | M3.0、M3.0b、M3.3 |
| M3.5 httpsig（规范形、SDK、网关验签/nonce）+ **DID 默认与 HMAC 退役条件**【V2】 | 12 | 相关仓 | M3.0；schema 与 M3.3/M3.6 共用 |
| **M3.5c 退役执行/运维作用域 DID（条件触发）**【V3】 | 4 | 相关仓 | M3.5 条件；观察窗；非 SDK 调用方迁移/豁免 |
| M3.6 **DomainControl + DNS TXT 自动化**【V2】 | 7 | gateway（+aimail 状态透出） | M3.0、M3.0b、F9/F10 事实修正 |
| M3.7 did status（含域控/HMAC 退役可诊断） | 3 | aimail | M3.3–M3.6 |
| M3.8 证据、L2/L3（至少最小矩阵）、发布 | 9 | 相关仓 | 全部 |
| **合计** | **约 103 人日** | | 3 条并行工作流（含 chain-owner）约 **13–14 周**（含评审/等待窗口；M3.5c 观察窗可并行） |

> 估算未含额外 L3 矩阵/旧客户端能力闸门的追加；若 M3 只保留单人，工期按 22–23 周计。
> 【V2 新增】M3.6 的 DNS 测试环境（可控 DNS 服务器/mock resolver）与 M3.5 的“关掉 HMAC 跑宿主矩阵”
> 已计入；不含生产 30 天观察期的日历时间（见 Q22）。
> 【V3 新增】M3.1b 的 trusted（明文 + sealed 外层复算）与 `recipient_binding` 测试、M3.3b 的
> 轮换/撤演练已计入；若 trusted 只在 L3 跑而不进 L2，可省约 1–2 人日（不建议）。
> M3.5c 是**条件触发收尾**（HMAC 观察窗/operator DID），不阻塞功能闭环的代码出口；但它属于
> M3 的退役执行，**不转给 M4**。若观察窗跨出 M3 日历，按“M3 后维护发布”处理。
> M3.0b 的 18 人日包含：chain-sdk 补 `KeyEncryption` 一等变体 + `AnchorRecord.public_payload`；
> chain-owner 升级依赖/旧锚 import-alias/公钥载荷/onboarding；gateway chain-sdk Issuer；
> SDK 经网关的 chain-sdk 读接口访问锚；**G8 锚读证明 + G9 domain 校验（owner 已选 A）**；版本线互操作测试（Q31/Q33 已有规划侧答案）。若旧锚 import
> 需要更复杂的契约变更，再加 2–3 人日。
> 【V7】**G8/G9 已选 A**：chain-sdk/chain-owner 另加的 6 人日已计入 M3.0b 的 18；M3.0a 的 3 人日
> 是跨仓规范验证与冻结门（未通过不进入 M3.0b）。D4（aimail 是否直依 did-sdk）仍待 owner 选方案，
> 若选 S1/S3 另计。

### 0.5 评审确认项（v7 已给规划侧答案，见 §2.6/§9/§3.5）

**Q1（协议版本）、Q2（密码原语归属）、Q3（密级字节布局：`plain`/`restricted`/`confidential`/`secret`）、Q4（默认密级/覆盖 API）、
Q5（KeyEncryption 权限与端点）、Q6（verified 模式拒收边界）、Q7（nonce/迁移存储）、
Q11（httpsig 规范形）、Q12（外签覆盖什么）、Q13（旧客户端兼容闸门）、Q14（issuer 可信来源与跨网关锚查询）、
Q15（results 载荷契约）、**Q20（DomainControl 迁移/强制时点）**、**Q21（DNS 语义/不可用处理）**、
**Q22（HMAC 退役范围/时点）**、**Q23（新绑定鉴权默认）**、**Q26（trusted 的结果/拒收语义）**、
**Q27（`recipient_binding` 语义）**、**Q28（最小轮换/手工撤销范围）**、**Q29（sealed 附件包）**、
**Q30（锚源/legacy 迁移）**、**Q31（chain-owner 类型/onboarding/版本）**、
**Q33（KeyEncryption 公钥载荷）**。
**【V7】G8 锚读证明、G9 domain 校验已选 A；D4（aimail SDK 是否直依 did-sdk）证据已核对，仍待选方案**（见 §3.5）。
**其余可在第一周内落 ADR。

### 0.6 语义命名（v7，替代 a/b/c 与 C0–C3）【V7】

**网关入口模式值**（`[did].mode`、whoami/health、API 参数）：

| 语义值 | 含义 |
|---|---|
| `transparent` | 透明转发：不剥离外部结果以外不做地址/完整性检查，不写结果头（旧 mode a） |
| `verified` | 可信路由：只做地址/锚点归因；完整性交给 SDK；锚定失败且归因通过才 550（旧 mode b） |
| `trusted` | 可信网关：地址归因 + 网关复算外签（不解密）；完整性拒收受独立开关与归因约束（旧 mode c） |

**SDK 密级值**（`security_level`、封装/诊断/配置）：

| 语义值 | 含义 |
|---|---|
| `plain` | 明文签名，不加密；不查收件人加密能力（旧 C0） |
| `restricted` | 正文/附件密文所有收件人共享；每人独立 KEM 槽但同一 bundle（旧 C1） |
| `confidential` | 正文密文逐收件人；附件密文共享（旧 C2） |
| `secret` | 正文与附件密文均逐收件人（旧 C3） |

**规则**：a/b/c 与 C0–C3 只作历史对照，不能再作为配置/API/协议/日志值；旧客户端解析到旧值时
在 M3 明确拒绝或由迁移层转为新值并告警（不静默接受）。文档后文统一使用语义值。

---

## 1. 目标与范围

### 1.1 里程碑目标

| 域 | M3 目标 | 可验收的闭环 |
|---|---|---|
| **锚定服务（G1/G2/G3）【V4】** | **独立 chain-owner（`centralized-chain-service`）持有锚记录/参与方/审计**；网关以 `Issuer` 参与者提交本域锚；SDK 经网关的链访问接口（内含 chain-sdk）读取 chain-owner；M3 用 centralized 服务，M4 才换真实链后端/HA/去中心化治理 | 网关 DB 不再是锚权威；新锚只在 chain-owner；非 Issuer 写入被拒；锚撤销/续期/审计可查；chain-owner 不可用 ⇒ `chain_unavailable` 不误拒 550；SDK 经网关的 chain-sdk 接口读锚 |
| 入口（G1） | 网关 **transparent/verified/trusted 全部**：verified 地址维度检查、失败归因、`DID-Auth-Results`、SDK 交叉校验；**trusted 网关复算外签（不解密）**；`Enforce` 默认，按地址/域覆盖 | 只有“锚定失败 + 归因通过”才 550（trusted 完整性拒收另受运营开关控制且同样过归因）；其余收 + 标记；transparent 无结果头、SDK 自验；冲突时 SDK 以自己的 selfcheck 为准并留台账 |
| **接收绑定（G1）【V3】** | `recipient_binding = off/signal/strict`：信封收件人与头 To∪Cc 比对（与 Bcc 语义无关），signal 记 `envelope_mismatch`，strict 在封闭域拒收 | 三档可配；strict 只在运营显式开启后拒收；Bcc/转发边界写进文档；结果/审计可查 |
| **域控（G1/G3）【V2】** | **`DomainControl` 锚 + DNS TXT 自动化**：域注册时经 gateway 在 chain-owner 签发锚并给出 TXT；网关自动解析/缓存/复核；**每次写/续 `EmailBinding` 前强制校验**；缺失明确失败 | 缺 TXT ⇒ 明确拒写；TXT 指向错误锚/chain-owner 不可用 ⇒ 明确处理；域名易主/TXT 消失 ⇒ 后续校验失败；旧锚受 `valid_until` 约束；证据含 TXT 查询与 chain-owner 审计 |
| 私密（G2） | `sealed-v1`：`KeyEncryption` 锚在 chain-owner 发布 → 含自己的 KEM 槽 → 正文/附件加密 → 内签 + 外签 → 收件解封验内签；四级（`plain`/`restricted`/`confidential`/`secret`） 由发件人选择；无槽/降级/无公钥/失败回执 | 网关库/日志/抓包（以及 chain-owner 库/日志）看不到正文与附件明文；四级各一例；解封后内签 verified；收件人从 chain-owner 解析加密锚 |
| 身份（G3） | `aimail-protocol::httpsig` + 网关验签 + nonce；**DID 成为 SDK↔网关 API 的正式鉴权模型**；按地址迁移/度量；HMAC 只作过渡并具备退役条件【V2】 | 每请求带 nonce；重放 409；用途不匹配 401；新地址默认 DID；切到 DID 后旧 `api_key` 撤销不影响 DID；关掉 agent 作用域 HMAC 后全链路仍通；HMAC 触发 `auth_scheme_retired` |
| 裁决 | `VerdictPolicy` 真接入 PullService/交付裁决；默认 `Enforce`；按地址/域覆盖 | 三种策略行为、覆盖顺序、回退均有测试 |
| 发行【V3 扩】 | `did_bindings` 1:N + purpose（网关授权表）；**mail-signing/api-access 绑定与 EmailBinding/KeyEncryption/DomainControl 锚在 chain-owner 的最小轮换 + 手工撤销 + 续期** | 轮换后旧邮件仍可解/可验、新邮件用新钥；手工撤销下次查询生效；无锚发送 → `kem_no_key`；锚操作写 chain-owner 审计 |

### 1.2 “完成”的定义（以设计 §6 为准，不降级）

1. **入口**：**transparent/verified/trusted 三模式全部可运行**。verified 只在“锚定失败 + 归因通过”时 550；
   trusted 由网关用同一份 `aimail-protocol` 复算外签（`integrity=pass|fail`，不解密），
   完整性拒收默认关闭、开启后也必须过归因；transparent 不写结果头、SDK 自验。其余放行并写
   `DID-Auth-Results`；SDK 与网关冲突时以 SDK 为准并留 `address-conflict` 台账；
   `results.integrity=delegated` 不被任何代码路径读作完整性通过。
   **`recipient_binding=off|signal|strict` 三档可配**（signal 记 `envelope_mismatch`；
   strict 仅封闭域运营显式开启）。
2. **私密**：plain/restricted/confidential/secret 四级由发件人选择；密文、附件、槽位、内外两层签名、无槽/降级/
   `kem_no_key`/失败回执都有可执行用例；网关侧三处看不到明文。
3. **身份**：每个 DID 请求带 nonce 与时间戳；重放 409；用途不匹配 401。**SDK↔网关的 API 鉴权
   以 DID 签名为正式模型**：新地址默认 DID，存量地址按四条件切换并度量；HMAC 仅作过渡，
   **具备退役条件**（可按地址/全局拒绝、可观测 HMAC=0、可回滚到重新签发的新 key）；
   网关库快照中不存在可冒充地址的共享秘密材料。
4. **域控【V2】**：`DomainControl` 锚 + DNS TXT 校验自动化；每次写/续 `EmailBinding` 前强制
   重新校验；缺 TXT/锚不符明确失败，不“先绑后补”；域名易主或 TXT 变更后，后续写入失败，
   旧锚受 `valid_until` 有界窗口约束（撤销传播仍按原边界留 M4）。
5. **生命周期【V3】**：`did_bindings` 1:N（purpose 独立）支持 mail-signing/api-access 的新增 →
   切 primary → 旧行保留验历史；EmailBinding 锚可手工撤销、续期；KeyEncryption/DomainControl 可
   轮换/撤销；撤销“下次查询生效”（M3 不做自动传播/全局失效，那是链能力）。
6. **退役执行【V3】**：条件满足后由 **M3.5c** 完成 operator DID、admin/operator 迁移与 HMAC
   代码删除；观察窗若跨出 M3 日历，作为 M3 后维护发布跟踪，**不转入 M4**。
7. **锚定服务【V4】**：**锚记录只在 chain-owner**（`centralized-chain-service`），网关只以
   `Issuer` 参与者提交本域锚并读 chain-owner；SDK 通过网关的链访问接口（网关内含 chain-sdk，再访问独立锚服务）解析锚；网关本地锚表
   不是权威（仅 legacy/reference）；`chain-owner` 的 chain 后端/HA/去中心化治理是 M4。

**不算完成**（设计 §0.2 原样保留）：只在 plain 明文通过或用“自动”选级；加密只做正文不做附件；
解封后不验内签；把 `integrity=delegated` 当通过；用网关结论头代替 SDK 复算；为绿灯放宽鉴权
或跳过归因（伪造 `vc` 直接拒收）。
**V2 追加不算完成**：DomainControl 用人工勾选/运营口头确认/“先绑后补 TXT”代替 DNS 校验；
只做双轨而没有可执行的 HMAC 拒绝/退役路径；只测 HMAC 通道而没证明关掉 HMAC 后 SDK 仍可用。
**V3 追加不算完成**：把 trusted / `recipient_binding` / 生命周期手工操作继续留给 M4；
trusted 只看网关日志而未证明 `integrity=pass` 与 SDK 自算一致；把网关 `integrity=pass` 当作
SDK 可免检；`recipient_binding=strict` 不写清 Bcc/转发误伤边界就默认开启。
**V4/V6 追加不算完成**：仍把锚写进/读自网关本地库或让网关充当锚权威；SDK 绕过网关直接访问
chain-owner/链，或把网关本地 `did_anchors` 当锚源；不设锚读证明却声称“网关不能干涉”覆盖读响应；
把 chain-owner 的 chain 后端/HA/去中心化治理提前当 M3 成果；不写明网关与 chain-owner 是
独立主体（把“锚由网关决定”写进对外材料）；不验证 Issuer 权限/参与者签名就往 chain-owner 写锚。

### 1.3 边界

**做**：**把 chain-owner 纳入 M3 作为独立锚服务**（锚记录/参与者/审计；gateway Issuer 写、SDK 经网关的链访问接口（内含 chain-sdk）读取）、
**transparent/verified/trusted（含 trusted 完整性复算）**、`recipient_binding`、四级密级与附件加密、`httpsig`/nonce、
**DID 作为 SDK↔网关正式鉴权模型 + 按地址迁移/度量 + HMAC 退役条件【V2】**、`Enforce` 默认与覆盖、
**`did_bindings` 与各锚的最小轮换/手工撤销/续期【V3】**、`KeyEncryption` 锚最小轮换、
**`DomainControl` 锚 + DNS TXT 自动化与写入闸门【V2】**、`did status` 扩展。

**不做（M4 或明确排除）**：**chain-owner 的真实链后端/HA/去中心化治理**（M4 的链升级）、
真实链节点接入、撤销自动传播/全局失效（链能力）、前向保密棘轮、群组/列表/转发重新封装；
**【V3】收尾不塞给 M4**：HMAC 代码的物理删除、admin/operator 作用域迁移与 operator DID
放入 **M3.5c（条件触发）**（依赖退役条件/观察窗）；board Bearer 属独立鉴权面，另行运维迁移；
**发行方准入治理 `chain_role`** 留在 M4（M3 只做 DNS 控制权校验，不做发行方角色治理）。

**用户可见面**：申请页/激活流程、`aimail_address` 工具名与参数、welcome/身份卡链路不变；
新增的是**发送级别选择**、**DID 请求身份**、**可诊断状态**与失败语义；【V2】域名注册/验证的
管理面新增 TXT 名称/值与验证状态展示，SDK 侧只透出 `domain_control_required` 等错误与状态。

### 1.4 对外表述

**v7 修正后的唯一口径**（替换 v1–v6 的“锚记录由网关持有/由 SDK 直读”表述）：

1. M3 是**功能闭环**，锚定仍是**集中式**，但**锚记录不在网关**：锚记录、参与方与审计由
   **独立主体 chain-owner 的 `centralized-chain-service`** 持有；网关只是以 `Issuer` 参与者
  身份提交本域锚（`EmailBinding`/`DomainControl`/`KeyEncryption`）的一方；SDK 经**网关的
   chain-sdk 锚读接口**解析锚（网关再访问 chain-owner；SDK 不直接访问链）。M4 才把 chain-owner 的后端从 centralized 服务升级为真实链/去中心化
   治理/HA。
2. **服务商不能读密文**：网关与 chain-owner 都看不到正文/附件明文；chain-owner 只持有锚记录、
   payload hash、公开载荷（如 KeyEncryption `enc_pub`）、参与者与审计，用户加密私钥/邮件签名
   私钥只在设备侧。
3. **服务商库里没有可冒充地址的秘密**：网关库与 chain-owner 库都不含用户地址的签名私钥、
   加密私钥或共享 HMAC 秘密（迁移后）；网关的 chain-account 服务密钥只能用于提交锚，不能签
   邮件或冒用地址 API。网关仍可拒绝服务、影响可用性；**决定/撤销锚记录与治理参与者的是
   chain-owner 运营方（root/ChainOwner）**，不是网关。其锚写入受 `Issuer` 角色与签名权限约束。
   **注意**：G8 已选 A（anchor attestation）；M3.0b 实现前，当前代码的读响应仍未签名，本声明
   只覆盖写权限/锚权威；实现后读完整性由 SDK 验证证明。
4. **仍然是中心化信任根**：chain-owner 运营方持有 centralized 服务；`DomainControl` 的 DNS TXT
   只证明域名控制权；DID 鉴权只把 SDK 请求从共享秘密换成签名——两者都**不等于去中心化**。
5. 任何发布说明、README、演示材料不得写“无需信任服务商”“去中心化验证”“锚记录在网关/由网关
   决定”。这四条信任边界必须在 release note 和 FAQ 中明说；M4 才更新为链后端口径。

---

## 2. 基线核对（文档 vs 代码）

### 2.1 版本与仓库基线

| 项 | 当前值 | M3 处理 |
|---|---|---|
| `aimail` | main `dda1a7e9`；`M2` tag | 直接在 main 迭代，不建 M3 分支；结束打 `M3` tag（与发布 tag 分开） |
| `aimail-gateway` | main `d4365fd`；`v1.1.0` = `M2` tag | 目标发布 `v1.2.0`（待评审） |
| **`chain-owner`【V4/V5】** | main `7977e9b`；`v0.1.0`；`centralized-chain-service` | **M3 纳入**：作为独立锚服务；建议目标 **`v0.2.0`**（依赖 chain-sdk 新版；含 KeyEncryption 锚、public_payload、旧锚 import/alias、onboarding；仍只用 centralized 后端）；M4 才做 chain 后端/HA/去中心化 |
| SDK 包 | npm `agent-aimail 0.7.0` / PyPI `0.5.0` | 目标 `0.8.0` / `0.6.0`（待评审） |
| PI-Desktop | `aimail.pi-desktop 0.2.9` | 跟随 SDK 版本递增，`.piplug` gate 重跑 |
| 协议 | `mailproto 0.1` / `anchorproto 0.1` / ABI 1.20 | 建议保持 0.1/0.1，新增 `sealed 0.1`、`httpsig 0.1` 常量；ABI 1.20→1.21（仅新增可选面） |
| `did-sdk` / `keyvault-core` | 本仓钉 `c2c69ce`（0.3.0）；本地 checkout 已同步到该 commit；**无 0.3.0 tag、未上 crates.io**；chain-owner v0.1.0 用 `did-sdk v0.2.1` | M3.0 给 did-sdk 0.3.0 补 tag/冻结 rev；**M3 不改 did-sdk 代码**；chain-sdk/chain-owner 升到同一 did-sdk 0.3.0，做互操作测试（F18） |
| `chain-sdk` | 网关钉 `d459f90`（v0.1.1 之后）；chain-owner v0.1.0 钉 `v0.1.1` tag | **M3 目标 `v0.2.0`（建议）**：补 `KeyEncryption` 一等锚类型 + `AnchorRecord.public_payload`；网关/chain-owner 同一版本；**M3.0 冻结嵌套版本线**；M4 才补 Chain 后端 |
| 网关钉的 protocol rev | `aimail-protocol 30d3e8f4` | 每次联调/发版前抬到本仓 M3 提交；release 仓可独立构建 |

### 2.2 事实修正（交接文档/设计的表述与代码不一致处）

| # | 文档说法 | 代码事实 | 处理 |
|---|---|---|---|
| 1 | `FileKeystore` 在 `rust/crates/aimail-host` | 实现在 `rust/crates/aimail-store/src/keystore.rs`；`aimail-host` 只有端口与测试替身 | 任务按真实路径定位；文档修订 |
| 2 | `RecipientKeyResolver` M2 已接锚定查询 | 只有 trait + `NoRecipientKeys`；`Keystore` 无 X25519 能力 | M3.3 实装；端口扩展 |
| 3 | M2 策略默认 `Record`，M3 切 `Enforce` | `VerdictPolicy::default()` 是 `Off`，且未接入 PullService；M2 的 `HttpDidVerifier` 实际按 Enforce 行为 drop | M3.2 先接入策略管道，再切默认；保留 M2 行为可实现性 |
| 4 | 网关可复用 M2 的七行验签 | 网关从未有邮件验签；只有激活 bind proof 的 Ed25519 | M3.1 新增归因验签 |
| 5 | 设计 `KemSlot{recipient_did,eph_pub,wrapped}` | 代码 `KemSlot{recipient,ephemeral_key,wrapped_key}` | 冻结 v1 封套字段（Q12）；类型同步或加 serde 别名 |
| 6 | `auth_scheme = hmac \| did` | `AuthScheme` 的 serde 是 `hmac` / `did-signature` | 线格式统一为 `hmac`/`did`（或保留别名），落 contract 测试（Q19） |
| 7 | `did_bindings(did PK, address, purpose, primary, active…)` | 表 PK 是 `(did,address)`；purpose 只是列 | 版本化迁移到 `(did,address,purpose)`（M3.0/M3.5） |
| 8 | `results` 载荷是对象（可读 `results.address`） | 载荷 `results` 是**字符串**（`DID-Auth-Results` 头值语法），当前恒为 `""`；SDK 已有 `parse_entry_results` 且强制 `result/integrity/address` | Q15：明确字符串契约，M3.1 填字符串；SDK 解析后按 `results.address` 比较 |
| 9 | 网关可从 `vc`/请求 Host 得到 issuer | 激活时 issuer 来自请求 `Host`（可操纵输入）；旧 `did_anchors.issuer_did`/新 chain-owner 锚记录里的 `issuer_did` 才是存储值 | address 重建必须用 chain-owner 锚记录里的 issuer；新签发用可信配置（Q14） |
| 10 | 载荷 `did.enc` 已预留 | 网关 `did` 对象目前只有 signature/body_signed/rcpt/attachments/gateway_time/results，无 `enc` | M3.4 新增 `did.enc` |
| 11 | 老实现遇 sealed 报 `sealed_unsupported` | 仅 protocol 解析 `Content-v1 enc=sealed-v1` 会报；已发布 SDK 的运行时路径整体不解析编码位 | 需要显式 marker + 新代码拒收；对已发布 M2 客户端需能力闸门（Q13） |
| 12 | `did status` 已有命令可扩展 | 工具面 15 个、CLI 无 `did status`；M2 执行计划 D-8 曾取消 | M3.7 从零新增，先定表面（Q16） |
| 13 | `keyvault-core` 可提供密码原语 | 无 X25519/HKDF/XChaCha20/AEAD 公开 API；`rust/Cargo.toml` 也无 `x25519-dalek`/`hkdf` | Q2；新增依赖落在 `aimail-protocol`，网关不加 |
| 14 | 规范把 did-sdk preimage 当通用原语 | did-sdk preimage 末行不带 `\n`；base64url/padding、base58 proof 与本体系不同 | **不要**复用 did-sdk 的 preimage/签名格式；字节层只认 `aimail-protocol` |
| 15 | `chain-sdk` 可承载 KeyEncryption 锚；锚由网关持有 | `chain-sdk::AnchorType` 无 `KeyEncryption`；M3 的锚不能留网关，必须由 chain-owner 持有 | M3 接 chain-owner；`KeyEncryption` 补为 chain-sdk 一等变体并注册锚类型；**M3 不再保留网关锚权威模型** |
| 16【V2】 | DomainControl 自动化已存在/可复用 | 只有 `domain_control_preimage`、`domain_control_required`；网关无锚创建、无 TXT 查询、无续期 | M3.6 从零实现；hickory-resolver 可复用（当前用于 MX） |
| 17【V2】 | SDK 已用 DID 鉴权，HMAC 只是兼容选项 | SDK/网关目前只支持 HMAC 三头；`api-access` 未生成/绑定；`AUTH_SCHEME_RETIRED` 未使用；SDK `capabilities()` 硬编码 false | M3.5 改为 DID 默认模型并实现退役条件；旧 HMAC 留过渡 |
| 18【V2】 | 域注册即代表域名归属已验证 | `system_domains` 只是运营登记；无 TXT/域名控制权证明 | M3.6 增加 DomainControl 锚与 TXT 闸门；**不改变“域名已注册”这一既有语义** |
| 19【V4】 | 锚记录由网关持有/网关是锚权威 | 网关 `did_anchors` 本地 SQLite + SDK 走网关 `/api/v1/did/anchor/:id`；chain-owner 已存在但未被任何仓引用 | M3.0b：**chain-owner 是锚权威**；网关 Issuer 写、SDK 经网关的链访问接口（内含 chain-sdk）读取；网关表只作迁移数据源 |
| 20【V4】 | chain-owner 可直接替换网关锚接口 | 记录形状不同（`anchor_type` 为 `{"kind":…}` 对象、带 `issuer_did`/`submitter_id`/`delegated_by_did`/`created_at`）、`anchor_id` 为 `0x`+64 hex；SDK 需适配器；`vc` 的 `@origin` 语义要改为 chain-owner | M3.0b 写 wire adapter；更新 `AnchorResolver`/`HttpDidVerifier` 路径、来源与配置；测试旧 M2 `vc` 兼容策略 |
| 21【V4】 | chain-owner 开箱即可写锚 | 需 root 注册锚类型（`EmailBinding`/`DomainControl`/`KeyEncryption`）并注册网关为 `Issuer` 参与者（controller did + operator SS58）；默认 genesis 仅 ChainOwner；网关无 chain 账户/参与者配置 | M3.0b onboarding：生成/保存服务链密钥、注册参与者与类型、配置网关 chain-sdk；非 Issuer 写入必须 403 |
| 22【V4】 | M2 存量锚可自然切到 chain-owner | M2 锚 ID 为随机 64 hex，chain-owner 分配单调 `0x…`；旧邮件 `vc` 引用旧 ID；chain-owner 无 import/alias | **Q30 已决**：M3.0b 在 chain-owner 做旧锚 import/alias（旧 ID 可解析或映射）；网关 `did_anchors` 仅迁移数据源、无运行时回退；新锚只写 chain-owner；M4 链迁移继续承接 |

### 2.3 可直接复用、不要重写的资产

- `aimail-protocol::lib`：`ContentEncoding{Absent,None,SealedV1}`、`parse_content_v1`
  （遇 sealed 必须 `SealedUnsupported`）、`render_content_v1_first_line`。
- `aimail-protocol::mail`：`content_v1_bytes`/`content_v1_hash`/`body_hash`/`signing_preimage`/
  `DidSignature` + `parse_header`/`render_header`（容忍未知参数）、`base64url_*`、
  `canonical_from`、`anchor_id_from_vc`/`issuer_from_vc`、`AimailBind-v1`。
- `aimail-protocol::anchor`：三种 preimage（含 `KeyEncryption`）、`payload_hash`（BLAKE2b-256）、
  `state`/`check`。
- `aimail-types`：`KeyPurpose`（三用途，kebab-case）、`BodyForm`/`DeliveryBody`、
  `DidEnvelope.results: Option<JsonMap>`、`Reason` 的 4 个 sealed 码、`VerdictPolicy`、
  `KemSlot`、`CapabilitySet`（含 `sealed-v1`、`did-http-auth`）、`AuthScheme`、`Binding`
  （已含 `did_mail/did_api/did_mail_primary/key_encryption_ref/did_binding_id`）。
- `aimail-transport`：`EntryResults`/`parse_entry_results`（`integrity=delegated` 永不权威）、
  `GatewayCapabilities{did_auth}`、统一头组装点 `signed_headers`（`service.rs:1800-1841`）。
- `aimail-store`：`FileKeystore`（`did/keys/<id>/{seed,meta.json}`、`sign_for` 校验 purpose、
  `rotate` 保留旧钥、`meta.superseded_at`）、`Store` 0600/0700、`record_nonce`（本地 nonce 索引
  可参考）、FTS 搜索（`search.rs`）。
- `aimail-engine`：纯函数 `verify`、`HttpDidVerifier` 的锚定查询/聚合、`did/rejected` 审计副本。
- `aimail-contract`：`CAPABILITY_BITS`、既有错误码（`DID_UNBOUND`/`REPLAY_DETECTED`/
  `NOT_THE_DID_OWNER`/`AUTH_SCHEME_RETIRED`、`SEALED_UNSUPPORTED`/`KEM_NO_SLOT`/`KEM_NO_KEY`/`DOWNGRADE`）。
- 网关：`did_key_pubkey`（`chain_sdk::resolve_did_key`）、`verify_bind_proof`、
  `email_binding_preimage`/`payload_hash`、`auth_layer`、附件 opaque 存储、`activation` 流程；
  `did_anchors` 表与公开锚读取路由 `GET /api/v1/did/anchor/:id` **只保留为 M3 迁移数据源/运维检索；退出运行时锚源**
  （【V4】不再是锚权威）；
  【V2】`domain_control_preimage`（protocol 已有）、`hickory-resolver 0.24`（可配 nameserver）、
  `system_domains` 域管理 API、`api_keys`/`ApiKeyRecord`（用于迁移与退役改造）。
- **【V4】chain-owner**：`centralized-chain-service` 的锚 API（`GET /anchors/{id}`、`GET /anchors`、
  `POST /anchors`、`/{id}/revoke`、`/{id}/renew`）、参与方/DID/治理/审计/快照/事件；`chain-owner-sdk`
  的 root 治理接口（注册参与者/锚类型）；`docs/CentralizedChain-Service-Contract.md` 的权限矩阵
  （读公开、写需 Issuer/ChainOwner、revoke=submitter/ChainOwner）；`/anchor-types` 注册。
- **【V4】chain-sdk**：`CentralizedChainSdk`（`SdkRole::Issuer`：chain-account sr25519 写签名、
  participant-did 断言签名、锚 create/get/revoke/renew；`Verifier` 只读）；`ChainSdk` trait 的
  `get_anchor/list_anchors/create_anchor/revoke_anchor/renew_anchor`。
- 上游：`keyvault-core` 的 Ed25519/did:key/BLAKE2b；`chain-sdk` 的 `resolve_did_key`/`verify_ed25519`。

### 2.4 真实缺口（M3 要写的新代码）

1. `aimail-protocol::sealed`、`aimail-protocol::httpsig`（两个新模块 + 向量）。
2. 网关 verified、`DID-Auth-Results`/`results`、能力位、`did.enc`。
3. `KeyEncryption` 锚的签发/查询/轮换/撤销（**chain-owner 锚 + `AnchorRecord.public_payload`**）；per-purpose `did_bindings`。
4. X25519 密钥端口、recipient 解析、封套读写、四级别、附件加密上传/下载。
5. 收件降级/无槽/老实现拒收/失败回执；本地存储与搜索边界。
6. httpsig 规范形、四头、网关六步验签、nonce 表、DID 默认/迁移/HMAC 退役条件/度量。
7. `VerdictPolicy` 接入、`address-conflict` 台账。
8. 版本化 DB 迁移、issuer 可信配置、`did status`。
9. 【V2】**`DomainControl` 锚的签发/查询/续期/撤销 + DNS TXT 查询/缓存/复核 + 写入闸门**
   （协议 preimage 已有；网关侧实现为零）。
10. 【V2】**`api-access` DID 的生成/绑定/轮换**（激活/`enroll`）与 **DID 为默认鉴权**的选路；
    `auth_scheme` 迁移状态机、HMAC 退役开关与度量。
11. 【V2】域与鉴权相关的管理面：域名验证状态/TXT 指示、退役就绪报告；`did status` 相应字段。
12. 【V3】**trusted 完整性复算**（网关侧同一份 `aimail-protocol`，plain 与 sealed 外层；不解密）
    与 **`recipient_binding`** 三档、`integrity-source`/`envelope_mismatch` 结果。
13. 【V3】**绑定与锚的生命周期手工操作**：`did_bindings` 1:N 轮换/primary 切换/撤销、
    EmailBinding 手工撤销/续期、旧键保留验证历史（M3 不做自动传播/全局失效）。
14. 【V4/V5】**chain-owner/chain-sdk 锚服务接入**：chain-sdk 补 `KeyEncryption` 一等类型 +
    `public_payload`；gateway 的 chain-sdk `Centralized Issuer` 客户端与
    chain-account/participant-did 密钥、参与者/锚类型 onboarding；所有锚写改走 chain-owner；
    **SDK 经网关的 chain-sdk 接口读取（网关再访问独立锚服务；SDK 不直接访问链）**；
    锚记录 wire adapter；chain-owner 不可用降级语义。
15. 【V4】**存量 M2 锚迁移**：chain-owner import/alias 承接旧 `vc`/旧 ID；新锚只写 chain-owner；
    旧 ID/来源/到期策略与 M4 链迁移（Q30 已决）。
16. 【V4/V5】**chain-owner 版本/权限/证据**：chain-owner v0.2.0（建议）+ chain-sdk v0.2.0 +
    did-sdk 0.3.0 的嵌套版本线、服务部署、root/Issuer 权限、审计/快照、跨版本互操作测试。

### 2.5 与原版 M3 目标（`aimail-m3-functional-closure.md`）的覆盖核对与差异【V3/V4】

**核对方法**：逐条对照原版 M3 的 §1.1（做）、§1.2（不做）、§5（实施步骤）、§6（出口判据）
与 v1/v2/v3 计划，再叠加 owner 多轮决定。v1 计划对原版 M3 §1.1/§6 **全部覆盖、无删减**；
v2 差异来自把原版 §1.2 两项（DomainControl+DNS、HMAC 退役条件）移入 M3；
**v3 按“M3=功能闭环、M4=链治理”的原则再把原 M4 的 trusted、`recipient_binding` 与
生命周期手工操作前移**，并由此改变出口判据、任务编号、M4 边界与工期。

| # | 维度 | 原版 M3（functional-closure） | v3 计划 | 差异与影响 |
|---|---|---|---|---|
| D1 | 域控制 | §1.2 明确“`DomainControl` + DNS TXT 自动化、发行方准入治理”**不做（M4）**；M2 口径是 DomainControl **人工** | **M3 做**：`DomainControl` 锚 + DNS TXT 自动校验 + 写入闸门（M3.6）；**发行方准入 `chain_role` 仍留 M4** | 新增 1 个任务、+7 人日；M4 中“DomainControl + DNS 自动化”只剩“把锚搬到链上/撤销传播/治理” |
| D2 | API 鉴权 | §1.2 “HMAC 全量退役”**不做（M4）**；M3 仅“按地址 DID/HMAC 双轨 + 切换 + 度量”，§4.4 写“30 天后标记 legacy-retirable，退役在 M4” | **M3 做**：DID 成为 SDK↔网关正式鉴权模型；新地址默认 DID、存量按四条件切换；HMAC 具备**可执行的退役条件**（可按地址/全局拒绝、度量、回滚）；**代码物理删除与 admin/operator 迁移进 M3.5c（条件触发），不推给 M4** | M3.5 扩为“DID 默认 + 退役条件”（+2 人日）；M3.5c 条件收尾（+4 人日）；M4 只保留链上治理 |
| D3 | M3 出口判据 | §6.1/§6.2/§6.3 **没有** DomainControl/TXT 用例，也**没有**“关掉 HMAC 后 SDK 仍可用”的判据；出口写着“双轨期 HMAC 仍可用” | §7.1 新增 **域控判据 D1–D7**、入口判据 **E6–E13**、身份判据 **I8–I14**（DID 默认、HMAC 拒绝、退役就绪报告、关掉 HMAC 跑全链路、轮换/撤销） | 出口证据必须新增：TXT 查询日志/拒绝写、关 HMAC 的 L2/L3、退役就绪报告、transparent/verified/trusted 矩阵、轮换/撤销；否则不算完成 |
| D4 | M3 任务结构 | §5：M3.1–M3.6（M3.5 止于“双轨切换 + 度量”） | M3.0–M3.8：M3.5 扩界；**新增 M3.6 DomainControl/DNS**；原 M3.6 `did status` → M3.7；原出口整体顺延为 M3.8 | 依赖图与关键路径变化；M3.6 可与 M3.3/M3.4 并行，但阻塞“新绑定上线” |
| D5 | M4 边界 | M4 §1.1 包含“DomainControl + DNS 自动化”“HMAC 全量退役（按地址 + 截止日）”、trusted、`recipient_binding=strict`、operator DID；§4 定义退役前置条件 | 五类从 M4 **移除（前移到 M3）**；M4 **只保留 chain-owner 的真实链后端/去中心化锚定/撤销传播/发行方准入与链治理、HA**；§11 给出反推的 M4 清单 | M4 文档需同步修订（§1.1/§2.3/§3/§4）；M4 不能把 M3 已交付的 DNS 自动化/退役就绪/trusted/接收绑定/operator DID 再算一遍 |
| D6 | 对外口径 | “集中式锚定（网关/运营方持有锚）；DomainControl 自动化在 M4” | **v4 修正**：锚记录在**独立 chain-owner 的 centralized-chain-service**，不在网关；网关只是 Issuer 提交方；M3 仍是集中式信任根；M4 才换链后端 | release note/README/FAQ 必须用 §1.4 的新口径；避免把“锚由网关决定”“链已去中心化”写错 |
| D7 | 工期与范围 | 原版 M3 估算未定；v1 约 50 人日/6 周 | 约 **103 人日/13–14 周**（3 条并行工作流，含 chain-owner；M3.0a 规范验证、G8/G9 A、M3.5c 与观察窗并行） | 需 owner 确认排期；Q20–Q23/Q26–Q33 若选更严格口径，还会再增；见 §9 |
| D8 | 设计/规范同步 | 原版 M3 §1.2/§4.4/§5/§6 与 M4 §1.1/§2.3/§3/§4 需要改；M2 文档“DomainControl 人工”/“锚在网关”的口径需标注被 M3 取代 | 本计划 §4.0/§4.9/§4.5/§4.10/§4.11/§7/§11 给出新契约；评审通过后同步修订原设计、M4 设计、handoff，并把旧表述标为“已被 M3 扩界取代” | 不做文档回改会出现“M3 做了 M4 说不做”的评审阻断点 |
| D9【V3】 | 入口模式 | 原设计 §1.2 “trusted（入口复算完整性）”**不做（M4）**；§2.7 只定义 transparent/verified；§6 只验地址归因 | **M3 做**：transparent/verified/trusted 全部落地（M3.1b），trusted 复算外签、`integrity=pass\|fail\|delegated` 并标来源；默认仍 verified、完整性拒收默认关 | 新增 M3.1b（6 人日）；网关需接 `aimail-protocol` 的内容复算与 MIME 内容管线；M4 不再重做 trusted，只换锚源 |
| D10【V3】 | 接收绑定 | §1.2 “`recipient_binding=strict`”**不做（M4）** | **M3 做**：`off/signal/strict` 三档（M3.1b），signal 记 `envelope_mismatch`，strict 仅封闭域运营显式开启 | 也属入口功能，不应拖到链里程碑；新增 1 个 Reason/结果字段与配置，M4 只做链上模式下同样语义 |
| D11【V4/V7】 | 锚记录归属 | 原版 M3 全部假设“集中式锚定 = 网关/运营方持有记录”；M4 也假设网关直连链节点 | **M3 纳入 chain-owner**：锚记录/参与方/审计在独立 `centralized-chain-service`；网关是 Issuer 参与者；SDK 经网关的链访问接口（内含 chain-sdk）读取；M4 才把 chain-owner 后端换链 | 新增 M3.0a（3 人日）+ M3.0b（18 人日）；架构、信任声明、任务、证据、M4 清单全部改；不能把 chain-owner 当作“网关的私有表” |
| D12【V4】 | M4 链访问点 | 原 M4 §2.1 写“网关直连链节点/轻客户端读锚” | 改为 **chain-owner 的 chain 后端**（chain-sdk Chain/chain-owner-sdk Chain）从 centralized 升级为链；网关/SDK 与 chain-owner 的接口优先保持稳定 | M4 设计要修订；M3 不要把 chain-sdk Chain POC 当作 M3 交付 |

**结论**：v1 计划**符合**原版 M3 目标，且纠正了原版与代码/协议规范的冲突（§2.2）。
随后 **owner 三次改变 M3 边界**：v2 加入 DomainControl+DNS/HMAC 退役条件；v3 按“M3=功能覆盖、
M4=链治理”前移 trusted/`recipient_binding`/生命周期；**v4 修正锚记录归属，把独立 chain-owner
纳入 M3（网关不再是锚权威）**。因此 v4 必须同步改：
1) 目标与出口（§1、§7）；2) 任务与排期（§5、§6）；3) M4 反向锚定清单（§11）；
4) 原设计/M4 设计/handoff 的过时表述（M3.0 的文档修订项）；5) U1–U13 答案见 §2.6。

### 2.6 U1–U13 决议答案【V6/V7】

> v4 的 §2.6 只列未解项；按 owner “根据三层嵌套（did-sdk ⊂ chain-sdk ⊂ chain-owner）、
> SDK 自主密级、GW transparent/verified/trusted、独立锚服务、DID 鉴权”的理解，**v6 规划侧逐项给出答案**。
> 这些答案已回写进 §3.4/§4.0/§4.2.7/§4.6/§4.10/§4.11/§5/§7；最终以评审签字确认。

| # | 问题 | v6 答案（规划侧） |
|---|---|---|
| **U1** | 锚源/读路径、`vc@origin`、M2 存量锚 | **v6/v7 修正（取代 v5 直读方案）**：chain-owner 是唯一锚权威；**网关是服务侧 chain-sdk 访问代理**，用户侧 SDK 不直接访问链、不直接访问 chain-owner，路径为 **SDK → 网关（内含 chain-sdk）→ chain-owner**；`vc@origin` 指向 SDK 使用的网关锚源。网关 `/api/v1/did/anchor/:id` 保留为 SDK 锚读入口，后端必须是 chain-sdk 代理（不读本地 `did_anchors`）；旧锚由 **chain-owner 在 M3.0b import/alias 承接**，网关 `did_anchors` 仅迁移数据源。**G8 owner 已选 A**：网关是代理，可拒服务但不可篡改/重放；M3.0b 在 chain-owner/chain-sdk 增加 nonce 绑定的 `AttestedAnchor`，gateway 透传、SDK 验签；未签名 GET 只留内部。 |
| **U2** | chain-owner 契约/版本/引导/公钥载荷 | **Q31/Q33 已决**：冻结嵌套版本线 **did-sdk/keyvault 0.3.0 → chain-sdk v0.2.0 → chain-owner v0.2.0**（建议版本，M3.0 冻结）；**chain-sdk 补 `KeyEncryption` 一等锚类型与 `AnchorRecord.public_payload`**，chain-owner 升级依赖并存储/返回 `public_payload`（KeyEncryption 的 `enc_pub`），SDK 用 `payload_hash` 核对。root 注册三类锚类型；网关用 root 治理/测试 genesis 引导为 Issuer 参与者（controller DID + operator SS58）；不再用 `Custom` 规避，不混用 did-sdk 0.2.1/0.3.0。 |
| **U3** | trusted 结果/拒收 | **Q26 已决**：按 §4.10；`integrity=delegated` 时 `result=address`；否则 `verified` 需 address=verified 且 integrity=pass，`failed` 在 address=failed 或（integrity=fail 且归因通过）时成立；有 `integrity-source=gateway`；不可计算用 `delegated`；完整性拒收**默认关**、开启也必须过归因；SDK 永不采信 integrity=pass。 |
| **U4** | `recipient_binding` | **Q27 已决**：按 §4.10；比较规范化信封 RCPT 与头 To∪Cc（Bcc 不参与）；默认 off；signal 记 `envelope_mismatch`/结果参数（建议 AcceptFlag）；strict 仅封闭域显式开启并 550；不要求归因（明确为运营选择，Bcc/转发误伤写入文档）。 |
| **U5** | 最小轮换/手工撤销权限 | **Q28 已决**：按 §4.11；锚写/撤销/续期经 gateway 产品面 + chain-owner Issuer 参与者双认证；issuer/ChainOwner 可撤销锚，地址所有者凭主钥证明可撤销/轮换自己的 binding；只加不替换、同一 (address,purpose) 唯一 primary、手工撤销下次查询生效；自动传播/全局失效留 M4。 |
| **U6** | sealed 附件包 | **Q29 已决**：按 §4.2.7 的 sealed 附件包（一个逻辑附件=一个 MIME 附件，`bundle_hash`/`ct_hash`，内容寻址）；secret 不放大附件数量、按包字节计大小；trusted 校验包集合；跨网关不依赖网关本地附件 id。 |
| **U7** | DomainControl 迁移/DNS/有效期 | **Q20/Q21/Q25 已决**：DomainControl 锚经 gateway Issuer 写 chain-owner；**新写/续期**强制新鲜 TXT，存量 EmailBinding 在 `valid_until` 内过渡并回填域锚；TXT 精确匹配 `ev-anchor=chain:<anchor_id>`（多条/CNAME 允许），DNS 超时/SERVFAIL 新增 `domain_control_unavailable` 且拒绝写入（不静默放行）；DomainControl/EmailBinding 建议 1 年有效，续期需重新过 TXT 闸门，已撤销不可续活。 |
| **U8** | HMAC 退役/观察窗 | **Q22 已决**：M3 交 DID 默认模型、四条件按地址切换、`hmac_policy=reject-agent`、就绪报告与演练；30 天生产观察窗作为删除实现的放量门槛（不阻塞 M3 代码出口验收）。admin/operator 迁移、operator DID、HMAC 代码删除归 **M3.5c 条件触发**（M3 后维护仍属 M3），不转 M4；board Bearer 另行迁移。 |
| **U9** | 新地址鉴权默认/回退 | **Q23 已决**：新网关+新 SDK 的新地址激活即绑 api-access DID、初始 DID、**不新发 agent HMAC key**；旧网关（无 `did_auth`）SDK 按旧机制回退并告警；DID 可用时不得再发长期 HMAC key；切换/退役地址的旧 HMAC 返回 `auth_scheme_retired`。 |
| **U10** | M4 chain-owner 链升级范围 | **Q24/Q32 已决**：M4 把 chain-owner 的后端从 centralized 服务升级为真实链（chain-sdk Chain/chain-owner-sdk Chain）、最终性/链读证明、HA、链上治理；gateway/SDK 与 chain-owner 的接口/结果语义尽量不变；三核心锚+撤销传播+发行方准入+存量迁移优先，`IssuedVc`/`GatewayAccess`/`DidDocument`/`Delegation`/`OrgMembership`/`Warrant` 逐个 ADR，不默认纳入；M4 不承担任何非链项。 |
| **U11** | v1/v2 遗留契约冲突 | **已决**：Q1 保持 mailproto/anchorproto 0.1 + 新增 sealed/httpsig 0.1、ABI 1.21；Q2 X25519/HKDF/XChaCha20 只在 `aimail-protocol`、不改 did-sdk；Q3/Q12 采用 §4.2（外签覆盖封套字节、`enc=sealed-v1`、外层附件行 0、内签放密文、槽字段 `to/kid/epk/n/wk`、附件包）；Q4 地址默认 plain、`security_level` 显式覆盖、无 auto、plain 不查能力；Q5 KeyEncryption 锚走 chain-owner + 所有者 proof，轮换新增/旧撤销；Q6 verified 模式按 §4.3；Q7 nonce 全请求 TTL 600s、验签后原子入表、按地址 auth_scheme；Q11 httpsig 采用 `AIMail-HttpSig-v1` + address 行、`X-Aimail-Did/Address/Timestamp/Nonce/Signature`、废弃 `AIMail-Request-v1`；Q13 **纳入 M3 能力闸门**（SDK 报能力、网关记录 `address_client_capabilities`；对能力缺失/未知地址 sealed 只存不投，不展示；计入 M3.4）；Q14 issuer=网关 controller DID（chain-owner 参与者）、锚源为网关的 chain-sdk 接口（网关再访问 chain-owner）；Q15 results 为字符串（`result/integrity/address` 必填）。 |
| **U12** | 出口证据/宿主范围 | **已决**：Q8 **M3 至少跑一条最小 L3**（加密跨语言、DID 鉴权、verified 归因、无槽/降级，含 chain-owner 锚路径），不要求全量；Q9 五宿主+PI-Desktop，quick 必过、full 按节奏；Q10 openclaw 维持四宿主矩阵+单跑/serial，不在产品代码修。 |
| **U13** | 用户面/诊断决策 | **已决**：Q16 `did status` 做本地 CLI+FFI 只读诊断，不新增 agent 工具；Q17 `AIMAIL_STORE=sealed` 默认禁用明文 FTS，显式解锁才可建临时索引；Q18 失败回执按 §4.7（plain 已签名、标记头、限流、不回执回执）；Q19 `KemSlot` 用 `to/kid/epk/n/wk`，`AuthScheme` 线值 `hmac`/`did`（兼容 `did-signature` 别名），进 binding。 |

**U1–U13 原问题已全部给出规划侧答案**（U1 的读路径已按 v6/v7 修正为经网关）。G8（锚读证明）
与 G9（domain 边界）owner 已选 A；D4（aimail 是否直接依赖 did-sdk）证据已核对、仍待选方案。
见 §3.5 与对齐文档。

---

## 3. 总体结构与契约定界

### 3.1 组件职责矩阵（含 did-sdk / chain-sdk / chain-owner）

| 组件 | M3 职责 | M3 **不做** |
|---|---|---|
| `aimail-protocol` | 字节层唯一实现：`Content-v1`（含 `enc=`）、sealed 封套/槽/加解密、内/外签、`httpsig` 规范形与头 | 不读文件/网络；不碰锚定查询；不定义策略 |
| `aimail-types` | 领域枚举与契约形状：密级、auth_scheme、结果类型、Reason、能力位 | 不做密码运算 |
| `aimail-host` | 端口：`Keystore` 增 X25519 公钥/协商（或新端口）；`RecipientKeyResolver` 返回带 kid/revoked/valid_until 的记录 | 不落具体文件格式 |
| `aimail-store` | `FileKeystore` 的 `key-encryption` seed（X25519 派生/协商）；binding/默认密级/策略字段；FTS 与只存密文模式；台账 | 不联网 |
| `aimail-engine` | selfcheck、`results` 交叉校验（地址冲突 + `integrity` 只记录）、sealed 收件编排（取槽→解封→内签→附件校验）、失败回执触发；【V4】**AnchorResolver/RecipientKeyResolver 经网关的 chain-sdk 读接口读取（网关再访问独立锚服务）**（HTTP+记录适配） | 不重新实现字节规则；不采信 `integrity=pass`；不把网关当锚权威 |
| `aimail-transport` | DID 请求签名、**DID 默认选路**、按地址迁移状态（四条件）、能力探测、`X-Aimail-Address` 等头、SSE/ack；HMAC 只按配置回退 | 不实现验签策略；不自行决定退役 |
| `aimail-tools` | 发信管线：密级解析、recipient key 预检、先加密再上传、内/外签、失败语义；`did status` CLI（含域控/鉴权退役状态） | 不改 `aimail_address` 参数 |
| `pysdk` / `tssdk` / `bindings` | 传输新参数/新能力位/新诊断字段；能力探测；auth_scheme/迁移状态；错误语义透传 | 不各自实现密码算法；不各自维护退役策略 |
| `aimail-gateway` | **transparent/verified/trusted（含 trusted 外签复算）**、`recipient_binding`、results、**以 chain-owner Issuer 参与者写锚/读锚**、绑定表 `did_bindings` 与迁移、上传/下载不透明字节、MIME/bodyproc 绕开、httpsig 验签、nonce、**DID 默认/HMAC 退役/度量**、能力位、`did.enc`、**DomainControl 锚 + DNS TXT 自动校验 + `EmailBinding` 写入闸门、绑定/锚最小轮换与手工撤销** | **不持有锚权威**（本地 `did_anchors` 仅迁移数据源）；不解密/不验证封套内密文；不持有用户私钥；不做发行方角色治理（M4） |
| **`chain-owner`【V4/V5】** | **独立锚服务**：`centralized-chain-service` 持有/审计锚（EmailBinding/DomainControl/KeyEncryption 一等类型 + public_payload）、参与方、DID、审计；读公开、写需 Issuer/ChainOwner 签名；M3 只使用其 centralized 后端 | **不做真实链后端/HA/去中心化治理（M4）**；不存用户邮件签名/加密私钥；不执行邮件内容校验 |
| `did-sdk` / `keyvault-core` | 只提供既有 Ed25519/did:key/BLAKE2b/base64url；M3 **不改代码**，只补 tag/pin | 不承载 X25519/KEM（Q2） |
| `chain-sdk` | M3：目标 v0.2.0，补 `KeyEncryption` 一等类型 + `public_payload`；网关经 Centralized Issuer 写锚、chain-owner 用同一版本；读链/验签继续用既有函数；版本矩阵见 §3.3 | M3 不实现真实 Chain 后端 |

### 3.2 关键数据流

**发送 sealed（restricted–secret）**

```text
agent → aimail-tools::send
  ├─ 解析 security_level（显式参数 > 地址默认 > plain）；plain 跳过密钥解析
  ├─ restricted–secret：RecipientKeyResolver 经 **网关的 chain-sdk 锚读接口**查 To∪Cc 的 KeyEncryption 锚
  │          任一缺失/过期/撤销 → 失败 kem_no_key（不发任何明文、不上传附件）
  ├─ 生成 K_body / att_seed（按级别：restricted 共享；confidential 正文逐人、附件共享；secret 全逐人）
  ├─ 先加密附件 → POST /api/v1/upload（网关只见密文字节）→ refs
  ├─ 写内签（明文 Content-v1）→ 加密 inner wrapper（body + inner_sig）
  ├─ 写封套 JSON（slots/bodies/attachments；外签覆盖整份封套字节）
  ├─ 写外签 DID-Signature（enc=sealed-v1；bh = 外 Content-v1 哈希）
  └─ POST /api/v1/send（body = 封套字节；不再写 x-aimail-body-signed）
```

**接收 sealed**

```text
gateway 入站：保持封套字节不被 bodyproc 改写 → payload{did:{signature,enc,results,...}}
      ↓
SDK DeliveryVerifier
  ├─ 先验外签 + 外 Content-v1（封套字节哈希）；失败 ⇒ signature_invalid（拒）
  ├─ 找 slot（to=self 且 kid 为本地持有的历史/主密钥）；无 ⇒ kem_no_slot（只存不投、不索引）
  ├─ X25519+HKDF 解包 bundle → 解正文/附件密文（AEAD）；MAC 失败 ⇒ not_verifiable
  ├─ 下载附件包 → 用 bundle_hash 定位 → 切自己的 variant → 校验 ct_hash → 解密 →
  │   用 plaintext hash 重建内 Content-v1
  ├─ 验内签（内 DID-Signature）→ 走 M2 verify 全维度裁决（EmailBinding 锚经 chain-sdk 锚读代理读）
  └─ 成功：默认存明文；AIMAIL_STORE=sealed 时只存密文；仅解密成功后建 FTS
```

**verified（网关入站）**

```text
DATA_END（退信分支之后、MIME 解析之前）
 ① 剥 DID-Auth-Results（外部结论一律丢弃）
 ② 解析 From + DID-Signature（多 From 逐个处理；无头者 did_absent）
 ③ did:key 离线解 + 时钟窗 ±300s；失败 ⇒ 收 + 标记（unknown）
 ④ 查锚（网关的 chain-sdk 读接口，网关再访问独立锚服务；旧 M2 锚已由 chain-owner import/alias 承接）
    + 重建 EmailBinding payload_hash
 ⑤ 仅当 ④ 失败：用头内 did/from/t/vc/bh/rh 重建七行做一次验签（不碰正文）
      归因通过 ⇒ failed + 550；归因不通过 ⇒ unknown + 收
 ⑥ results 字符串写载荷；integrity=delegated
```

**锚记录写入/读取（chain-owner 为权威，V6）**

```text
写锚（gateway 作为 Issuer 参与者）：
  activation / anchor rotate / revoke / renew
    → gateway 的 chain-sdk Centralized Issuer（sr25519 chain-account 签名）
    → chain-owner：POST /anchors {anchor_type, payload_hash, valid_until, public_payload?} / revoke / renew
    → 返回 0x… anchor_id、issuer_did=参与者的 controller_did、submitter_id、audit
  gateway 不把新锚写进自己的 did_anchors；本地表仅迁移数据源
读锚：
  gateway（verified 模式，chain-sdk Verifier）/ SDK AnchorResolver / RecipientKeyResolver（用户侧）
    → 网关的 chain-sdk 锚读接口（网关调 chain-owner 公开 GET /anchors/{id}；
      SDK 不直接访问链）
    → wire adapter 转成 aimail AnchorRecord（anchor_type 对象→字符串、issuer_did、public_payload）
  chain-owner 不可用 ⇒ 读侧 chain_unavailable（verified 模式收+标记；SDK 标记）；写侧失败（不放宽）
legacy：M2 网关 `did_anchors` 仅作一次性迁移数据源，由 chain-owner import/alias 承接；运行时不再读网关，无旧锚回退
```

**入口模式 transparent/verified/trusted 与 `recipient_binding`（M3.1/M3.1b）【V3】**

```text
mode=transparent（透明）  ：剥外部 DID-Auth-Results；不写结果头；sealed 仍按不透明字节透传；SDK 全走 selfcheck
mode=verified（可信路由）  ：上面的 verified 流程；integrity=delegated；地址拒绝 550 只在归因通过时
mode=trusted（地址+完整性）：
  1) 先跑 verified 模式的地址维度（含 550 逻辑）
  2) MIME 解析后、存储/bodyproc 之前，用同一份 aimail-protocol 复算外层：
     - plain：按规范化正文 + 主题 + 明文字节附件重建 Content-v1，比对头里 bh 并验 Ed25519
     - sealed：按封套原始字节哈希（外层 enc=sealed-v1、附件行=0）重建，验外签；不解密、不验内签
     - 不依赖 anchor 才能算完整性；锚不可用只影响 address 结果，不把“查不到锚”当 pass/fail
  3) integrity=pass|fail；无法计算（头缺失/不支持/解析失败）⇒ delegated（绝不冒充 pass）
  4) integrity=fail + 归因通过 + [did].reject_on_integrity_fail=true ⇒ 550；默认 false
     归因不通过 ⇒ 只标记、不拒收
recipient_binding（off|signal|strict，独立于 mode，默认 off）：
  规范化信封 RCPT TO 集合 vs 头 To∪Cc（Bcc 不参与）；不一致：
    signal ⇒ 记录 envelope_mismatch + 结果参数 envelope=mismatch（不拒）
    strict ⇒ 550（仅封闭域运营显式开启；Bcc/转发会误伤，文档强制声明）
结果组合：result = verified 当且仅当 address=verified 且 integrity=pass；verified 模式下
  result=address；trusted 下 integrity-source=gateway；其余见 §4.10
```

**httpsig 请求**

```text
SDK（Rust signed_headers；TS/Py 走同一 FFI）→ 按地址 auth_scheme/迁移状态选择
  did（M3 正式模型，新地址默认）| hmac（仅未退役地址的过渡回退）
  did：X-Aimail-Did/Address/Timestamp/Nonce/Signature，签名基串见 §4.5
网关 auth_layer：DID 验签/绑定/用途 → 时钟 → nonce → 归属 → 合成 principal
  或（仅 legacy 地址且全局允许）HMAC；已退役地址的 HMAC ⇒ 401 auth_scheme_retired
```

**DomainControl 写入闸门【V2】**

```text
域注册（现有 admin API）
  └─ 通过 gateway Issuer 参与者在 **chain-owner** 创建/复用 DomainControl 锚（controller_did 用配置）
     → 返回 txt_name / txt_value / anchor_id（chain-owner 分配 0x…）
域名所有者发布 TXT: _email-verification.<domain>  "ev-anchor=chain:<anchor_id>"
网关自动校验（后台 + 写前强制）
  └─ hickory-resolver 查 TXT → 精确匹配 → 更新 domain_control_state（verified/last_checked）
写/续 EmailBinding 前（激活、续期、轮换）
  ├─ 锚存在、类型/issuer 正确、未撤销/未过期
  ├─ TXT 匹配当前 anchor_id（写前新鲜校验，不能只用陈旧缓存）
  ├─ 通过 ⇒ 写 EmailBinding
  └─ 缺/不匹配 ⇒ 拒绝写入，返回 domain_control_required；DNS 不可用 ⇒ 明确错误（Q21）
```

**鉴权迁移与 HMAC 退役【V2】**

```text
新地址：激活/绑定 api-access DID ⇒ auth_scheme 初始 did（Q23）
存量地址：hmac → 满足四条（见 §4.5）→ 切 did，记录 switched_at
  切换后：SDK 只签 DID；网关默认拒绝该地址 HMAC（401 auth_scheme_retired）
  同时撤销并清除该地址 agent 作用域 api_key 秘密材料（可回滚=重新签发新 key）
全局：所有 agent 地址 did + 观察窗 HMAC=0 + 非 SDK 调用方迁移/豁免
  ⇒ 打退役就绪报告；打开“拒绝 agent 作用域 HMAC”开关（M3 可关；代码删除归 M3.5c）
```

**绑定/锚的最小轮换与手工撤销【V3】**

```text
mail-signing 轮换：新 DID 绑定（purpose=mail-signing）→ 过 DomainControl 闸门签发新 EmailBinding
  → 切 primary → 旧 binding/旧 EmailBinding 保留验历史（旧信仍 verified）→ 到期/撤销后删除
api-access 轮换：新 api-access DID 绑定 → 切 primary → 旧行保留过渡/验旧请求 → 撤销后失效
EmailBinding：手工撤销（issuer/运营；下次查询生效；旧信不再 verified）；
  续期：重新过 DomainControl TXT 闸门后更新 valid_until；已撤销不可“续活”，只能重签新锚
EmailBinding 撤销/续期与 DomainControl 撤销/续期、KeyEncryption 轮换/撤销共用统一锚操作与审计
（M3 只做手工 + 下次查询生效；链上自动传播/全局失效留 M4）
```

### 3.3 契约与版本策略

- **字节层单一来源**：所有 preimage、`Content-v1`、七行签名对象、封套、httpsig 规范形只在
  `aimail-protocol` 实现；网关只依赖它的 pinned rev，SDK 各语言消费同一批向量。
- **不改 did-sdk**：M3 不向 keyvault-core 加 X25519/KEM（会牵动 did-sdk/chain-sdk/gateway
  枚举与文件格式，且 M3 不需要）。`aimail-protocol` 新增 `x25519-dalek`、`hkdf`、
  `chacha20poly1305`（`XChaCha20Poly1305`）、`rand_core`（OsRng）依赖；网关不新增。
- **【V5】三层嵌套版本线**：M3 使用 **chain-owner `centralized-chain-service` v0.2.0（建议）**、
  **chain-sdk v0.2.0（建议）**；chain-owner 内含 chain-sdk、chain-sdk 内含 did-sdk 0.3.0。
  网关用 `SdkRole::Issuer`（chain-account sr25519 + participant-did ed25519 的服务密钥）；
  **SDK 不直接访问链**；SDK 经网关的 chain-sdk 访问接口读取锚，网关再访问独立锚服务
  chain-owner。**不把 chain-sdk 的 Chain POC 作为 M3 交付**；M4 才补链后端。
  `KeyEncryption` 在 chain-sdk 补一等变体 + `AnchorRecord.public_payload`；锚记录 wire shape 由
  aimail 边界 adapter 负责。版本矩阵与互操作在 M3.0 冻结（F18）。
- **【V6】锚源配置**：SDK 的 `Binding`/`ServiceConfig` 增加 `anchor_sources`（默认=该地址的
  网关；可为白名单中的网关，每项带 `attestation_trust_root` = chain-owner attestation
  did:key），**不默认直连 chain-owner**；`vc@origin` 指向 SDK 使用的
  网关锚源。**网关内部**配置 `[anchor] provider="chain-owner"`、`chain_owner_url` 与
  `chain_owner_attestation_trust`（经 chain-sdk 读取/验 proof；不是 SDK 配置）。网关
  `/api/v1/did/anchor/:id` 保留为 SDK 锚读入口，但后端
  改为 chain-sdk 代理、不读本地 `did_anchors`；旧锚由 chain-owner import/alias 承接。
- **版本常量（Q1 建议）**：`MAIL_PROTOCOL_VERSION`/`ANCHOR_PROTOCOL_VERSION` 保持 `0.1`；
  新增 `SEALED_PROTOCOL_VERSION = "0.1"`、`HTTPSIG_PROTOCOL_VERSION = "0.1"`；ABI minor
  1.20 → 1.21（新增可选工具参数/能力位/诊断导出，仅增量）。若评审认为 `enc=` 首行与
  `DID-Signature` 新参数算破坏性语义，再按 Q1 升 `mailproto 0.2`，但**必须在 M3.0 一次定死**。
- **能力位**：SDK `CAPABILITY_BITS` 已有 `sealed-v1`/`did-http-auth`；M3 让各语言实际报告真值，
  并让网关 `/api/v1/whoami`/`/health` 报告 `did_auth`、`sealed`（透传能力）、`did_mode`、
  `hmac_policy`（allow/reject-agent）、`domain_control`（enforce/warn/off）【V2】。
  旧网关缺字段 = false，SDK 不得据此假定能力。
- **兼容矩阵**写进 release note：老 SDK × 新网关（HMAC 可过渡、但不认 sealed/DID）、
  新 SDK × 老网关（DID 不可用则按旧 HMAC 回退并告警、sealed 因无网关能力而拒绝发送）、
  新 SDK × 新网关（DID 默认、HMAC 仅未退役地址）、**域名未验证/未续期的升级路径**、
  **HMAC 退役截止后的老 SDK 行为**（401 可归因错误）【V2】；
  **【V4】chain-owner 版本 × chain-sdk × did-sdk 矩阵**、旧锚 ID/旧 `vc` 的可读窗口（Q30）、
  chain-owner 不可用时的 `chain_unavailable` 行为。

### 3.4 三层 SDK 嵌套与 AIMail 对应【V5 新增，V6 修正读路径】

Owner 对齐的层级语义（**严格嵌套、各层只做本层的事**）：

```text
did-sdk（用户端，最小集）          ── 不访问链；钥匙/DID/VC/VP/签名/校验原语
   └── 被 chain-sdk 内含
chain-sdk（功能服务侧，链接入层）  ── 锚读写、参与方查询、DID 解析、断言签名、链抽象
   └── 被 chain-owner 内含
chain-owner（链锚侧，全集）        ── 链主/共识节点；链治理、参与方/锚类型治理、委托锚定
```

| 层 | 归属/职责 | 明确不做 | AIMail M3 的角色 |
|---|---|---|---|
| **did-sdk**（用户端最小集） | 用户侧钥匙、DID、VC/VP、签名/校验；自身不访问链；链能力通过服务侧 chain-sdk 代理 | 不读/不写链，不做链治理，不拿链账户密钥 | aimail SDK（用户端）复用其原语；**锚读取经网关的 chain-sdk 接口**，不直连链、不直接访问 chain-owner |
| **chain-sdk**（功能服务侧） | 内含 did-sdk；锚读/写、参与方/DID 查询、断言签名、链路抽象（M3 Centralized / M4 Chain） | 不做治理（注册参与者/锚类型/委托提交），不存 VC，不定义邮件/HTTP 业务字节 | **gateway** 用 Centralized Issuer 写/读锚，并由 gateway 对 SDK 提供 chain-sdk 锚读接口；**独立锚服务**（chain-owner）是后端与权威；M3.0 补 `KeyEncryption` 一等类型与锚公开载荷 |
| **chain-owner**（链锚侧） | 内含 chain-sdk；链主与共识节点；治理全集（参与者、锚类型、委托锚、链治理）；锚权威 | 不定义邮件层/HTTP 业务协议；不接触用户邮件签名/加密私钥 | M3 的锚权威 = 其 `centralized-chain-service`（目标 v0.2.0）；M4 才把其内部后端换成真实链/HA |

**AIMail 的边界规则（V6）**

- **用户侧（aimail SDK / did-sdk）**：不访问链节点，不持有 chain-account 密钥；锚读取使用
  **网关提供的 chain-sdk 锚读接口**（网关内含 chain-sdk；网关再访问独立锚服务 chain-owner），
  **经网关、不直接调用 chain-owner 治理/私有接口，不直接访问链**。
- **功能服务侧（gateway）**：是 chain-sdk 的 `Issuer` 使用方，作为 chain-owner 的 `Issuer` 参与者
  提交本域锚；不是锚权威、不能读/改别的发行方记录的内部状态。
- **链锚侧（chain-owner）**：锚权威/治理全集；M3 只启用 centralized-chain-service，M4 才换
  chain-sdk Chain 后端、HA、链上治理。`chain-owner` 的 root/ChainOwner 才是锚治理方；gateway
  不是。
- **语义不漂移**：`EmailBinding`/`DomainControl`/`KeyEncryption` 的 mail 层 preimage/摘要由
  `aimail-protocol` 唯一实现；chain-sdk/chain-owner 只按**同名锚类型**存取（M3 必须把
  `KeyEncryption` 补成 chain-sdk 一等类型）；边界只做字段适配，不在任一层重写另一层的语义。
- **互不干预**：gateway 不持有链账户的 ChainOwner 权限；SDK 不持有网关/chain-sdk 服务密钥；
  chain-owner 不持有用户签名/加密私钥。各层通过公开契约/签名证明交互。
- **读路径的 G8 约束（A）**：gateway 在 SDK 与 chain-owner 之间，所以读响应必须带 chain-owner
  attestation（nonce 绑定）；未签名 GET 只留内部/管理。M3.0b 实现前当前代码尚未满足该目标。
- **通用访问规则（V7，适用于所有类似场景）**：用户侧 SDK 的**一切链派生数据访问**——锚/证明、
  收件人 KeyEncryption 公钥、跨网关 anchor_sources、链记录 DID/参与方/权限、撤销/事件、
  `did status` 链路字段，以及未来新增的锚类型/事件——统一经**网关的 chain-sdk 接口**；SDK 配置
  不得出现 `chain_owner_url`，不得直连 chain-owner/链节点/`chain-owner-sdk` 治理接口。网关可在
  chain-sdk 之上缓存/代理但必须返回可验证证明。仅 gateway/ops/测试 fixture 可直接使用
  chain-sdk/chain-owner-sdk（setup/证据），这不构成用户 SDK 路径。

### 3.5 SDK 规范前置与已核对差距【V6 新增，V7 更新】

先做规范、再做实现；完整审计见
[`aimail-m3-sdk-layer-alignment.md`](aimail-m3-sdk-layer-alignment.md)。

**本轮已核对的代码事实**

- `did-sdk` 本地已同步到 origin/main `c2c69ce`（v0.3.0，**无 v0.3.0 tag**）；无 chain/subxt/
  anchor；但 `DidSdk<Server>` 与 Centralized DID 后端仍在库内，用户侧最小边界需要规范明确。
- `chain-sdk` HEAD `d459f90` 已依赖 did-sdk 0.3.0（tag v0.1.1 仍为 0.2.1）；契约仍写
  v0.1.1/did-sdk v0.2；`AnchorType` 无 `KeyEncryption`，`AnchorRecord` 无 `public_payload`；
  未 re-export did-sdk/keyvault；锚读无证明。
- `chain-owner` v0.1.0 直接依赖 did-sdk 0.2.1/keyvault（chain-owner-sdk 也 direct did-sdk 并
  re-export）；`create_anchor` 只校验 role/type，未用 `authorized_domains`；无
  public_payload/import/alias/anchor attestation；无 onboarding 自动化。
- `aimail` 用户侧只依赖 keyvault-core 0.3.0，没有 did-sdk 依赖；gateway 已依赖 chain-sdk
  d459f90 但仅用于 did_key/verify，尚无 chain-sdk 锚客户端，gateway 仍读本地 did_anchors。

**owner 决策（v7）**

1. **G8 = A**：网关只是代理，可拒服务、不可篡改/重放。chain-sdk/chain-owner v0.2.0 增加
   nonce 绑定的 `AttestedAnchor`（chain-owner attestation key；gateway 透传 proof；SDK 验签；
   unsigned GET 只留内部/管理）。
2. **G9 = A**：chain-sdk/chain-owner 增加 typed `AnchorSubject`（Email/Domain）与
   `authorized_domains` 校验；越域 403 `DOMAIN_NOT_AUTHORIZED`。subject 是 issuer 声明；
   chain-owner 不解析 mail preimage（该限制写入 threat model）。
3. **D4（待定）**：核对结果：aimail 只依赖 keyvault-core，不依赖 did-sdk crate：
   `rust/Cargo.toml:34` 唯一直连上游是 `keyvault-core`；`rust/Cargo.lock` 无 `name = "did-sdk"`
   包；`tssdk/packages/agent-aimail/package.json` dependencies 为空；`pyproject.toml:36`
   dependencies 为空，`pysdk` 为 FFI 包装、无 did-sdk 依赖。可选 S1/S2/S3 见对齐文档，
   需 owner 选方案后实施。
4. **D3（解释已采用）**：Client 为用户侧合同；Server 为 chain-sdk 嵌入 profile；如要物理迁移
   Server，另立 breaking change。

**规范前置顺序（M3.0 先做）**

1. 更新/冻结 did-sdk 0.3.0 契约（层契约；tag）。
2. 更新/冻结 chain-sdk v0.2.0（re-export did-sdk/keyvault、KeyEncryption、public_payload、
   anchor attestation、typed subject、版本线）。
3. 更新/冻结 chain-owner v0.2.0（依赖清理、public_payload/import、onboarding、anchor
   attestation、domain 校验、版本线）。
4. **M3.0a（新增）：按 `aimail-m3-sdk-spec-validation.md` 做跨仓验证**（依赖/版本线、API 编译、
   wire vectors、G8/G9 负例、legacy、兼容矩阵）——通过后才算规范冻结。
5. 冻结后 M3.0b 才能进入 chain-sdk/chain-owner 代码实现；而后才做 gateway 代理与 aimail SDK
   集成。

**已写入前置规范草案（未实施）**

- did-sdk `docs/DidSdk-Interface-Contract.md` §1.4；
- chain-sdk `docs/ChainSdk-Interface-Contract.md` §1.4/§14；
- chain-owner `docs/ChainOwnerSdk-Interface-Contract.md` §1.1/§10、
  `docs/CentralizedChain-Service-Contract.md` §7。

### 3.6 SDK 规范验证门（M3.0a）【V7 新增】

详细清单见 [`aimail-m3-sdk-spec-validation.md`](aimail-m3-sdk-spec-validation.md)（本门是冻结前提，
不是实现后的“补测试”）。

- **已完成基线（2026-12-15）**：did-sdk / chain-sdk / chain-owner 三个仓的
  `cargo test --locked --all-features` 均 PASS；这只证明当前 release 可用，不覆盖 M3 target。
- **V1 依赖/版本**：临时 workspace 精确 pin（did-sdk 0.3.0 → chain-sdk v0.2.0 →
  chain-owner v0.2.0）；`cargo tree -d` 无重复 did-sdk/keyvault；chain-owner-sdk/service
  无直接 did-sdk/keyvault 依赖；chain-sdk re-export 覆盖 public API 泄漏类型。
- **V2 线协议/API**：`KeyEncryption`、`public_payload`、`AnchorSubject`、`AttestedAnchor`
  golden fixtures；`get_anchor_attested`/scoped create 编译与序列化。
- **V3 安全负例**：G8 的篡改/nonce/重放/错签名/缺 proof；G9 的越域/空授权/类型错配；
  非 Issuer、错误签名、public_payload 篡改、legacy 旧锚验证。
- **V4 跨仓链路**：SDK→gateway（chain-sdk）→chain-owner 全链路；SDK 无 direct
  chain-owner/链调用、无 `chain_owner_url`；chain-owner 不可用降级；跨网关 anchor_sources。
- **V5 兼容/迁移**：M2 旧 did_anchors/旧 vc import/alias；N-1 网关/SDK 回归；M3 不跑 Chain 后端。
- **冻结判据**：G8/G9 已定 A；D4 有方案；V1–V5 有可复跑证据；三个契约版本/接口/错误码
  一致；RC 可构建；评审签字。冻结后只允许严重安全/正确性修复（owner 批准 + 回归 + 三仓复验）。

---

## 4. 结构设计细节（评审重点）

### 4.0 锚服务边界：独立 chain-owner（centralized-chain-service）【V4 新增，V6 路径修正】

**唯一锚权威**：M3 的锚记录、参与方与审计由 **chain-owner** 持有；网关的本地
`did_anchors` **不是**权威（仅 M2 迁移数据源，不参与运行时读锚）。任何新的 `EmailBinding` /
`DomainControl` / `KeyEncryption` 都必须在 chain-owner 创建；任何校验查锚都必须经网关的 chain-sdk 接口读取（网关再访问独立锚服务）。

```text
写入者：gateway（SdkRole=Issuer 的 chain-owner 参与者）
  gateway: chain-sdk Centralized Issuer（chain-account sr25519 签名；participant-did ed25519）
    → chain-owner: POST /anchors {anchor_type, payload_hash, valid_until, public_payload?, subject?}
                   POST /anchors/{id}/revoke | /anchors/{id}/renew
  返回：anchor_id = "0x"+64 hex（单调序号）、issuer_did = 参与者 controller_did、
        submitter_id、created_at、audit 记录
读取者：gateway（verified 模式，chain-sdk Verifier）与 SDK（用户侧，经网关）
  → 网关的 chain-sdk 锚读接口；gateway 调 chain-owner GET /anchors/{id}/attested?nonce=<sdk-nonce>
    得到 AttestedAnchor { anchor_json, proof }；gateway 透传 proof（不缓存无证明记录）
  → SDK 验证 attestation key + nonce + anchor_id；unsigned GET /anchors/{id} 仅内部/管理
  → adapter 映射 anchor_json 为 aimail AnchorRecord（含 public_payload、subject）
```

**边界与不变量**

- **网关不是锚权威**：网关以 `Issuer` 参与者提交本域（配置 `[issuer].did` = 参与者
  `controller_did`）的锚；不能读取别人的私有密钥，也不能自行决定别人域的锚。`chain-owner`
  运营方（`ChainOwner`/root）持有中心化信任根，可治理/撤销锚与参与者（M4 才换链）。
- **参与者权限**：创建锚必须 `Issuer`/`ChainOwner` 且请求由 chain-account 签名；撤销/续期由
  submitter 或 ChainOwner；读公开。网关不得绕过权限直接写库。未注册锚类型（409
  `ANCHOR_TYPE_NOT_REGISTERED`）不得创建。
- **锚类型（Q31 决议）**：`EmailBinding`、`DomainControl` 为 chain-sdk 已知变体；**M3 给
  chain-sdk 补 `KeyEncryption` 一等变体**（不再用 `Custom`），chain-owner 依赖升级后的
  chain-sdk；root 仍需注册锚类型后才能写。链层只存取同名锚，mail 层 preimage 不变。
- **公钥载荷（Q33 决议）**：chain-sdk `AnchorRecord` 增可选 `public_payload`（KeyEncryption
  存 `enc_pub_b64`），`create_anchor`/读接口及其 chain-owner 存储同步支持；SDK 用
  `payload_hash` 核对 `enc_pub`。**不得**把公钥载荷作为网关独占数据或无条件相信网关。
- **锚 ID/`vc`**：chain-owner 分配 `0x…` 锚 ID；`vc = chain:<anchor_id>`（可选 `@origin`
  指向网关锚源；Q30 已决：SDK 经网关的 chain-sdk 接口读取）；`DomainControl` TXT 值同样引用该锚 ID。
  旧 M2 锚 ID 是网关生成的 64 hex；**新锚不得再使用网关生成 ID**。
- **记录适配**：chain-owner/chain-sdk 的 `AnchorRecord` 形状与 aimail 不同（`anchor_type`
  为 `{"kind":…}`、额外 `submitter_id`/`delegated_by_did`/`created_at`、`valid_until`
  为 u64）。aimail 侧增加 adapter，校验时保留/核对 `issuer_did`（EmailBinding preimage 使用它）；
  不能靠“gateway 回读后改写”掩盖差异。
- **G8 读证明（owner 选 A）**：chain-owner 用专用 attestation key 签
  `AnchorAttestation-v1\n{nonce}\n{attested_at}\n{anchor_json}`；gateway 只是代理，可拒服务，
  不可改/重放；SDK 校验 proof 后按 anchor_id/字段裁决；无证明/旧 nonce/错签名拒绝。
- **G9 domain 边界（owner 选 A）**：gateway 为 EmailBinding/KeyEncryption 提交 email subject、
  为 DomainControl 提交 domain subject；chain-owner 校验 `authorized_domains`，越域返回
  `DOMAIN_NOT_AUTHORIZED`。subject 是 issuer 声明；chain-owner 不解析 preimage（限制写入
  threat model）；M3 依赖 gateway 产品面验证用户 proof。
- **网关配置**：新增 `[anchor] provider = "chain-owner"`、`[anchor] chain_owner_url`；
  网关的 chain-sdk Issuer 配置（`participant_id`、controller DID、operator chain account、
  participant-did key、keystore、centralized endpoint）作为**服务级密钥**单独管理（0600，
  与用户地址密钥隔离）。M2 升级时用 bootstrap/迁移流程注册网关参与者与三个锚类型（M3.0b）。
- **存量迁移（Q30 决议）**：新锚只写 chain-owner；**M3.0b 在 chain-owner 增加 M2 legacy
  anchor 的 import/alias**（保留旧 anchor_id 的解析或映射到新记录，root/ChainOwner 执行），
  旧邮件经网关的 chain-sdk 代理仍可验；网关的 `did_anchors` 只作一次性迁移数据源，
  **不设运行时 legacy 回退**、不因旧锚让网关重新成为锚源。M4 链迁移时保留 alias/映射或公告
  替换。
- **chain-owner 不可用**：读侧 ⇒ `chain_unavailable`（verified/trusted 模式收+标记，SDK 标记，不误判拒绝）；
  写侧（激活/轮换/续期/撤销）⇒ 明确失败，不落本地假锚。锚不可用不影响内容完整性复算（trusted）。
- **审计/安全证据**：锚记录/参与方/操作的权威证据在 chain-owner 的 DB/audit/snapshot；
  网关库不再出现“新锚权威记录”；chain-owner DB 不含用户邮件签名/加密私钥与共享 HMAC 秘密；
  网关不能以非 Issuer 身份写锚；chain-owner 运营方仍可治理（M3 集中式信任根）。
- **M4 接口**：M4 把 chain-owner 的后端从 centralized 服务升级为真实链/HA/去中心化治理；
  **gateway/SDK 与 chain-owner 的接口尽量不变**，只替换 chain-owner 内部后端与信任证明；
  具体链升级、迁移、最终性与 HA 在 §11。

### 4.1 密钥与用途

| 用途 | 存储/生成 | 允许操作 | 不允许 |
|---|---|---|---|
| `mail-signing` | 现有 Ed25519 seed（`FileKeystore`，`did:key`） | 邮件七行签名 | HTTP 签名 |
| `api-access` | 新增：独立 Ed25519 seed（同一 keystore，purpose 隔离） | 仅 `httpsig` 请求签名 | 邮件签名 |
| `key-encryption` | 新增：32B 随机 seed；`x25519_sk = HKDF-SHA256(ikm=seed, salt=0^32, info="aimail-enc-v1")` | 解封/协商、发布公钥 | 任何签名 |

要点：

- **用途隔离**：`FileKeystore::sign_for` 已校验 `meta.purpose`；M3 补 `agree`/`public` 的用途校验；
  `sign` 遇到 `key-encryption` 必须失败，`agree` 遇到非 `key-encryption` 必须失败。
- **密钥发布**：`KeyEncryption` 锚 preimage 用现有
  `KeyEncryption-v1\n{did}\n{email}\n{issuer_did}\n{enc_pub_b64}\n`；`did` = 该地址当前 primary
  的 `mail-signing` DID；`enc_pub_b64` = base64url(no padding) X25519 公钥 32B；`kid` = anchor_id。
  **不**把 X25519 写进 `did_bindings`（它是独立锚，不是 did:key）。
- **轮换**：新 seed → 新 `KeyEncryption` 锚（primary/最新）；旧锚 `revoked=true` 但**记录保留**；
  本地旧 seed 及 `kid→key` 映射保留，用于解旧信；新邮件只用最新有效公钥。
- **和 did-sdk 的关系**：keyvault-core 无 X25519/AEAD，M3 不在其上扩展；`aimail-store` 的
  `FileKeystore` 自管目录与 0600 权限，保持"私钥不出宿主进程"。
- **【V4】服务级链密钥与地址密钥分离**：gateway 的 `chain-account`（sr25519）与
  `participant-did`（ed25519）是 chain-sdk 的服务级密钥，用于向 chain-owner 写锚/断言，不是
  用户的 `KeyPurpose` 地址密钥；它不能签邮件/API 请求，也不写入用户 Binding；单独 keystore
  （0600）与配置管理，chain-owner 只存其公开 operator/controller DID。
- **端口扩展（建议）**：
  ```rust
  // aimail-host
  pub trait Keystore {
      fn generate(&self, purpose: KeyPurpose) -> Result<KeyRef, HostError>;
      fn sign(&self, key: &KeyRef, input: &[u8]) -> Result<Vec<u8>, HostError>; // Ed25519
      fn public(&self, key: &KeyRef) -> Result<PublicKey, HostError>;
      fn rotate(&self, purpose: KeyPurpose) -> Result<KeyRef, HostError>;
      fn agree(&self, key: &KeyRef, peer: &PublicKey) -> Result<[u8; 32], HostError>; // X25519
  }
  pub struct EncryptionKeyRecord { pub kid: String, pub public: PublicKey,
                                   pub revoked: bool, pub valid_until: Option<i64>,
                                   pub issuer_did: String, pub anchor_hash: String }
  pub trait RecipientKeyResolver { fn encryption_key(&self, address: &str) -> Result<EncryptionKeyRecord, HostError>; }
  ```
  `PublicKey.algorithm` 增加 `X25519`；所有 Keystore 实现与 FFI 需同步（或新增独立
  `EncryptionKeyResolver` 端口，评审选更小爆炸面的一种）。

### 4.2 `sealed-v1` 字节契约（Q3/Q12 建议）

#### 4.2.1 密级（`plain`/`restricted`/`confidential`/`secret`）与“共享/逐人”的实质差别

| 级别 | 正文密文 | 附件密文 | 槽 | 关键不变量 |
|---|---|---|---|---|
| plain | 无（明文），仅签名 | 无 | 无 | 不查收件人加密能力 |
| restricted | 1 份共享 | 每附件 1 份共享 | 每人 1 个（含自己），**所有槽解出同一 64B bundle** | 收件人之间可对照同一密文（设计语义） |
| confidential | 每收件人 1 份（独立 K_body） | 每附件 1 份共享（共享 att_seed） | 每人 1 个；body key 不同、att_seed 相同 | 正文逐人隔离，附件仍可对照 |
| secret | 每收件人 1 份 | 每附件每收件人 1 份 | 每人 1 个；bundle 逐人独立 | 正文、附件全逐人隔离 |

“收件人”= To ∪ Cc ∪ {From 自己}（去重、小写、去显示名）；Bcc 若将来存在必须并集且不参与 `rh`，
M3 发送 API 不新增 Bcc。

#### 4.2.2 明文层（AEAD 内）——内签对象

每个正文密文的明文是一个 **inner wrapper**（canonical JSON）：

```json
{"v":1,"body":"<markdown with tail>","inner_sig":"<内层 DID-Signature 头值>"}
```

- `body` 即 M2 的 `signed_body`（先拼 agent 尾部再哈希/加密，N3 不回归）。
- `inner_sig` 是完整七行 `DID-Signature` 参数串（`v=1; did=…; t=…; s=…; vc=…; bh=…; rh=…`），
  `bh = content_v1_hash(内层 Content-v1)`，内层 `Content-v1` 用**明文 body** 与**明文附件哈希**：
  ```text
  Content-v1
  {subject}
  sha256:{body_hash(plaintext)}
  {n}
  {i}\tsha256:{name_hash}\tsha256:{file_hash(plaintext)}
  ```
- **建议把内签/明文哈希放在密文内**（不放明文封套）。理由：避免向网关泄露明文内容哈希
  （离线猜测校验）；外签已经通过封套整体哈希覆盖了密文与槽。这与设计 §6.3 把 `inner_bh`
  放 Envelope 的写法不同，是 Q12 的评审点。若评审要求保留设计写法，则 `inner_bh` 进明文封套，
  但**必须在其后注明这是有意接受的信息泄露**，并仍需外层 `bh` 覆盖封套。
- 内层 `t`/`vc`/`did`/`rh` 与外层一致（同一发送时刻、同一锚、同一收件人集合）；内层头**不带**
  `enc` 参数。

#### 4.2.3 外层（网关/路径可见）——外签对象

封套是消息 body 的原始字节（UTF-8 canonical JSON，见 §4.2.5）：

```json
{
  "v": 1,
  "alg": "x25519-xchacha20poly1305",
  "level": "restricted",
  "slots": [
    {"to":"alice@example.com","kid":"<KeyEncryption anchor_id>",
     "epk":"<b64url 32B>","n":"<b64url 24B>","wk":"<b64url 80B>"}
  ],
  "bodies": [
    {"to":"*","n":"<b64url 24B>","ct":"<b64url ciphertext>"}
  ],
  "attachments": [
    {"i":1,"name":"q3.pdf",
     "bundle_hash":"sha256:<bundle 原始字节>",
     "variants":[{"to":"*","n":"<b64url 24B>",
                  "ct_hash":"sha256:<密文字节 sha256>"}]}
  ]
}
```

- `bodies` 选择：restricted 恰 1 条且 `to="*"`；confidential/secret 每收件人 1 条、`to`=小写地址（**含 From 自己**，
  保证发件人可读已发邮件）；`ct` 是 inner wrapper 的 XChaCha20-Poly1305 密文（base64url no padding）。
- `attachments`：restricted/confidential 每附件 1 个 `to="*"` 的 variant；secret 每附件每收件人一个 variant（**含 From 自己**）。
  `name` 明文可见（与产品说明的元数据边界一致）。`ct_hash` 为该 variant 密文字节 SHA-256。
  **不再使用网关本地附件 id**（`ref` 在跨网关时不可移植；该缺陷已在 v3 排除并写入本节）：
  一个逻辑附件 = **一个** MIME 附件（sealed 附件包，§4.2.7），内含该附件所有 variant 的密文；
  `bundle_hash` 覆盖包原始字节。附件数量限额仍按“逻辑附件数”计（不因 secret 的 N 个 variant
  膨胀为 N 个附件），大小限额按包字节计（secret 的体积代价仍按设计体现）。
- 外层 `Content-v1`（**建议**）：
  ```text
  Content-v1 enc=sealed-v1
  {subject}
  sha256:{sha256(封套原始字节)}      # 原文原始字节，不做 \r\n/空白规范化
  0                                  # 外层附件行数 = 0；附件密文全部由封套覆盖
  ```
  外层 `bh = content_v1_hash(外层 Content-v1)`，写进外层 `DID-Signature` 的 `bh`。
  **理由**：confidential/secret 各收件人的正文/附件密文不同，单个外签不可能覆盖 N 份不同的
  `Content-v1` 附件哈希；把“封套整体字节”作为外层 body，外签就能一次覆盖所有槽/密文/
  附件密文哈希。外签签名对象仍是七行（§3.3）：`did/from/t/vc/bh/rh`；`bh` 已含 enc 首行与封套。
- 外层 `DID-Signature` 追加参数 `enc="sealed-v1"`（解析器按 N5 容忍未知参数；渲染器按
  `v,did,t,s,vc,bh,rh,enc` 顺序输出）。`enc` 参数本身不单独进七行，但改动它会令重建的
  外层 `Content-v1`（首行 enc）与 `bh` 不一致；它是给网关的**明示 marker**。
- 网关 payload 的 `did.enc = {"v":1,"alg":"x25519-xchacha20poly1305","level":"restricted"}`；
  SDK 必须核对 `did.enc` 与外层头 `enc`/v 一致（不一致 → `signature_invalid`/`not_verifiable`）。
- 封套在 MIME 中作为 `application/vnd.aimail.sealed-v1` 的正文（网关不得做 HTML/Markdown
  加工）；传输编码必须能无损还原为同一字节序列，否则外层 `bh` 不一致（`integrity=fail`）。
- 旧实现：M3 代码在计算前先看 marker；无 `sealed-v1` 能力 ⇒ `sealed_unsupported` 且不展示。
  已发布的 M2 二进制不认识 marker，会按明文重建 `Content-v1` 得到 `bh` 不匹配
  （Enforce 下拒；Off/Record 可能展示密文）→ 由 Q13 的能力闸门兜底。

#### 4.2.4 密钥与会话算法（建议）

```text
bundle (64B)            = K_body(32B) || att_seed(32B)
slot.key               :
  eph_sk, eph_pub      = X25519 每次槽新生成（一次性）
  shared               = X25519(eph_sk, recipient_enc_pk)     # 全零则拒绝（小阶）
  wrap_key             = HKDF-SHA256(ikm=shared, salt=eph_pub||recipient_pk,
                                      info="aimail-slot-v1", L=32)
  n                    = 24B CSPRNG
  wk                   = XChaCha20-Poly1305(wrap_key, n,
                           plaintext=bundle,
                           aad="aimail-slot-v1\n"||to||"\n"||kid||"\n"||b64(epk)||"\n"||b64(n))
body:
  ct                   = XChaCha20-Poly1305(K_body, n_body, plaintext=inner_wrapper,
                           aad="aimail-body-v1\n"||level||"\n"||(to|"*"))
attachment:
  K_att_i              = HKDF-SHA256(ikm=att_seed, salt=empty, info="aimail-att-v1\n"||i)
  ct_i                 = XChaCha20-Poly1305(K_att_i, n_i, plaintext=明文字节,
                           aad="aimail-att-v1\n"||i||"\n"||name||"\n"||(to|"*"))
```

- RNG：`getrandom`/OsRng；向量用固定 seed/固定 nonce 钉死字节。
- 所有 base64url 均**无 padding**；所有哈希小写 hex；JSON 无浮点、只整数。
- 小阶点/全零共享密钥拒绝；`enc_pub` 长度必须 32B；解密前校验 slot 的 `to/kid` 与本地匹配，
  不能拿错 key 反复试（避免 oracle）。
- 体积：每槽约 32(epk)+24(n)+80(wk)+字段 ≈ 180–220B；restricted 每收件人约 +200B；正文/每附件密文
  各 +16B tag + 24B nonce；符合设计“约 +350 B/收件人”的口径（需用向量实测后写 release note）。

#### 4.2.5 封套规范序列化与严格解析

- **规范序列化**：UTF-8、对象 key 按字节字典序、紧凑分隔符（无空格）、数组保序、拒绝浮点；
  字符串只用 base64url/小写地址。
- 接收方对**收到的原始字节**做外层哈希（不做 JSON round-trip 后重序列化）；解析严格拒绝重复 key、
  非法 base64url、未知顶层字段（v1 由 `v` 定版）、超限；未知字段导致失败而不是“宽容”。
- 外层 `body_hash` 对封套原始字节取 SHA-256（**不做** M2 的 `normalize_body`，因为封套是
  JSON 字节而非 markdown）。M2 的 `body_hash` 语义只用于 plaintext/内层明文。

#### 4.2.6 失败语义（与设计 §6.1 对齐）

| 情形 | reason | 处置 |
|---|---|---|
| 老实现/不支持 `sealed-v1` | `sealed_unsupported` | 不展示正文；收 + 标记 |
| 收件人无自己的槽 | `kem_no_slot` | 只存密文、不投 LLM、不索引 |
| 收件人无加密公钥（发送侧） | `kem_no_key` | 发送失败，不静默降级，不发出任何明文 |
| 对端声明 sealed 却收到明文 | `downgrade` | 告警；严格策略可拒 |
| 解封失败（MAC/AEAD） | `not_verifiable` | 收 + 标记，不展示正文 |
| 外签失败 | `signature_invalid` | 拒（密文来源不可信） |
| 附件密文/明文哈希不符 | `body_hash_mismatch`（附件维度带 filename） | 拒/不投 |
| 附件取不回 | `attachment_fetch_failed` | 收 + 标记（严格可拒） |

**发送侧检查顺序**（必须保证“没有明文发出”）：

```text
1. 解析并校验 security_level（plain/restricted/confidential/secret；无 auto）
2. 若 restricted–secret：所有收件人（含自己）必须有可用 KeyEncryption 公钥；任一缺失立即失败 kem_no_key
   （此时不生成/不提交任何正文与附件字节；不得先上传再失败）
3. 加密正文与所有附件；生成封套；内签；外签
4. 上传附件密文（若上传失败，整体失败，不发送）
5. 发送
```

#### 4.2.7 sealed 附件包（跨网关可移植，V3 修缺陷）

**为什么需要**：曾设计把网关上传返回的附件 id 写进封套。该 id 只在发送方网关有效，
跨网关时接收方网关会生成新 id，接收方 SDK 无法把封套里的 variant 映射回收到的 MIME 附件。
功能闭环必须支持跨网关，因此附件必须**内容寻址**、自包含。

```text
一个逻辑附件 = 一个 MIME 附件 = sealed 附件包（二进制）：
  magic   = ASCII "AIMAIL-SEALED-ATT-v1\n"
  u32 BE  = header_len
  header  = canonical JSON {"v":1,"i":<附件序号>,"name":"<文件名>",
                            "variants":[{"to":"<收件人或 *>","len":<该 variant 密文字节数>}, ...]}
  payload = 各 variant 密文字节按 header.variants 顺序直接拼接
不变量：
  - header 与封套 attachments[i] 的 variants 顺序一致；封套里的 n/ct_hash 与之一一对应
  - bundle_hash = sha256(整个包原始字节)，写进封套；ct_hash = sha256(该 variant 密文字节)
  - 接收方：按 payload.attachments 的字节找包（hash 匹配 bundle_hash，不依赖网关 id/顺序/名字）；
    校验 bundle_hash → 按 header 切出自己的 variant → 校验 ct_hash → AEAD 解密 →
    用明文字节校验内签 Content-v1 的 file_hash
  - 网关：只把包当不透明附件存储/传输；附件数量按逻辑附件数、大小按包字节计
  - 网关 trusted：校验收到的 MIME 附件包与封套 `bundle_hash` **一一对应**（缺失/多余/重复均
    `integrity=fail`），不解析包、不解密；variant 级 ct_hash 由接收方 SDK 校验
  - 接收方 SDK 只解封/展示封套引用的包；未引用/多余的附件不展示、不解密、不投递
```

**对其他任务的影响**：M3.4.0 加附件包向量；M3.4.1 实现包解析；M3.4.2 上传包而不是逐个 variant；
M3.4.3 按 hash 找包并切 variant；M3.1b 的 trusted 附件完整性只校验 bundle_hash；附件限额语义见设计。

### 4.3 网关 verified 模式与结果头（Q6/Q15）

**配置**（建议）：

```toml
[did]
mode = "verified"           # transparent | verified | trusted；默认 verified
anchor_sources = []        # 跨网关锚来源 allowlist（默认=本网关的 chain-sdk 锚读接口）
clock_skew_secs = 300      # 与 SDK 同一窗口语义
[issuer]
# 新签发的锚使用的 issuer_did / gateway base url（不再用请求 Host 动态生成）
did = "did:web:<gateway-host>"
base_url = "https://<gateway-host>"
```

**算法**（`src/core/smtp/receiver.rs::process_data_end_post`，退信分支后、MIME 解析前；返回
`perm_fail` 只允许走 ⑤）：

1. **剥离**入站 `DID-Auth-Results`（无论外部写了什么一律不可信；不得转发到 payload 的 headers）。
2. 从原始 header 取 From（全部 addr-spec）与 `DID-Signature`（只允许一个；多个或解析失败 ⇒
   标记 `did_unsupported`/`signature_invalid` 类的 unknown，不 550）。
3. 离线解 `did:key`（复用 `core::did::did_key_pubkey` / `chain_sdk::resolve_did_key`，正缓存 5 分钟/
   负缓存 60 秒）+ 时钟窗 ±300s（用网关时钟/gateway_time）；失败 ⇒ 收 + 标记（unknown）。
4. 查锚：
   - `vc = chain:<anchor_id>[@origin]`；**M3 查 chain-owner（`centralized-chain-service`）的
     公开 `GET /anchors/{id}`**；`origin`/allowlist 指向 chain-owner 来源（Q30）；legacy M2 锚
     旧 M2 锚在 chain-owner import/alias 后按旧 ID/映射解析（Q30 已决），不得再回读网关。
   - `chain_unavailable`（chain-owner 不可达/超时）⇒ unknown + 收（N23 永不拒）。
   - 缺失/类型不符/重建 `payload_hash`（`EmailBinding-v1\n{did}\n{from}\n{issuer_did}\n`，
     **issuer 用 chain-owner 锚记录里的 `issuer_did`**，不是 vc/Host）不一致/`revoked`/过期 ⇒ `anchor_failed`
     + 记录具体 reason。
   - 合法 ⇒ `address=verified`，跳过 ⑤。
5. **仅当 `anchor_failed`**：用头内 `(did, from, t, vc, bh, rh)` 调
   `aimail-protocol::mail::signing_preimage`，用 ③ 解出的 Ed25519 公钥验 `s`（**不读正文**）：
   - 通过 ⇒ `address=failed`，原因取 ④；**SMTP 550**（`perm_fail`）。这是唯一 550 分支。
   - 不通过/无法验 ⇒ `address=unknown`；**永不 550**（头被改过或签名不对）。
6. 写结果：**只有带 `DID-Signature` 的记录**才加 `did` 对象并填 `results`（与 M2 contract lock 一致）；
   无签名的记录不加 `did`，SDK 走 selfcheck。`results` 是**字符串**：
   ```text
   result=<verified|failed|unknown>; integrity=delegated; address=<verified|failed|unknown>[; reason=<reason>][; did-id="<did>"]
   ```
   `result` 是入口总体结论；M3 verified 模式下等于 `address` 结论（`result` 字段是 SDK
   `parse_entry_results` 的**强制字段**，不能省）。`reason` 只在 failed/unknown 且可归因时写。
   `did.enc` 只在 sealed 时写。同时不再把任何 `DID-Auth-Results` 透传到外发邮件。
7. 多 From：只对 `DID-Signature` 声明且 `canonical_from` 匹配的那个 From 做 ④/⑤；其余记
   `did_absent`；若无法唯一匹配，整封 `address=unknown` 且**不 550**。`did_absent` 不写结果
   （无签名/无匹配不构成“地址结论”）。

审计：只记录 reason/did/anchor_id/subject（不含正文）；550 分支也要留可诊断日志。

**SDK 侧读取**：`aimail-engine::delivery` 读 `did.results` 字符串，用
`aimail_transport::parse_entry_results` 解析；解析失败当作缺失并记台账。绝不把结果头当裁决。

### 4.4 SDK 交叉校验、策略管道与 Enforce 默认（Q4）

1. **交叉校验**（`aimail-engine::delivery`/`verify`）：
   - `results.address=verified` 且本地 selfcheck 也 verified ⇒ 一致。
   - `results.address=verified` 但本地 revoked/过期/锚不符/签名无效 ⇒ **以本地为准**（该拒则拒），
     台账写 `address-conflict`（包含 message_id、gateway 结论、本地结论、reason、动作）。
   - `results.address=failed` 但本地 verified ⇒ **以本地为准**（收），同样写 `address-conflict`。
   - `results` 缺失/非法 ⇒ 只走 selfcheck。
   - `results.integrity=pass|fail|delegated` 只记录；`is_authoritative_for_integrity()` 永远 false；
     任何分支不得用它放行（trusted 仍由 SDK 自算；逐封记录 `integrity-claim` 审计）。
2. **策略管道**：`VerdictPolicy` 必须进入 `PullService`/`HttpDidVerifier`/引擎的实际交付路径
   （不是只留在 preprocess）。建议语义：
   - `Enforce`（**M3 默认**）：`Reject` 档 → ack + `did/rejected/<id>.json` + 不投递/不索引（M2 现有行为）。
   - `Record`：照常 selfcheck/记录审计，但**所有档都投递**（含 Reject），台账记 verdict/reason。
   - `Off`：不做本地 DID 校验（仅兼容逃生口；发布说明标注不推荐）。
   - 解析顺序：地址级 `Binding.trust.policy` > 域级配置（`trust.domains`）> 全局默认 `Enforce`；
     所有级别都可用环境/配置文件覆盖。切换进程内需重新加载配置。
3. **默认密级**（Q4）：地址级默认 `plain`（缺省）；发送参数显式覆盖本次；**不做 `auto`**；
   plain 不查对方能力；restricted–secret 查不到即失败 `kem_no_key`。工具面新增可选参数（建议
   `security_level: "plain"|"restricted"|"confidential"|"secret"`），`aimail_address` 工具名与参数不变；地址默认用
   `aimail security` CLI/配置文件/地址配置设置。
4. **台账**：`address-conflict`、`sealed_*`、`downgrade`、`kem_*` 等新增审计行写现有
   `agentmail.log` 台账（字段稳定、可 grep；不落明文内容）。示例格式在 M3.4 向量旁冻结。

### 4.5 `httpsig`、nonce、DID 鉴权模型与 HMAC 退役（Q7/Q11/Q22/Q23）【V2 扩界】

**规范形（建议，评审唯一版本）**——解决设计与协议规范的冲突：采用设计版的版本名与头名，
**把 address 加进签名基串**（N26），并让 nonce 覆盖所有请求（设计 §6.2 要求每请求带 nonce）：

```text
AIMail-HttpSig-v1
{METHOD}                 # 大写
{PATH_AND_QUERY}         # 线上原始 target（含 URL 编码/查询串）
{TIMESTAMP_MS}           # Unix 毫秒
{NONCE}                  # 16B CSPRNG，base64url no padding
sha256:{BODY_SHA256_HEX} # 空 body 为 sha256("")
{DID}                    # purpose=api-access 的 did:key
{ADDRESS}                # 小写地址；本请求代表的地址
```

每行含末行 `\n`。头：

```text
X-Aimail-Did: did:key:z6Mk…
X-Aimail-Address: alice@example.com
X-Aimail-Timestamp: 1765144656789
X-Aimail-Nonce: <b64url>
X-Aimail-Signature: <base64url(Ed25519 64B)>
```

保留 `X-Agent-System-Id`/`X-Aimail-Anchor`/`X-Aimail-Client`（均非秘密）。过渡期 HMAC 仍用
`X-Api-Identity/X-Api-Timestamp/X-Api-Signature`（用户作用域），DID 地址不得带这三头。
协议规范 §7.2 的 `AIMail-Request-v1`/`Authorization: AIMail-DID` 从未实装，**废弃**并同步改文档。

**网关验签顺序（建议微调设计顺序）**：

```text
① 取 did：解析 did:key 公钥（正缓存 5min，负缓存 60s）
② 时间窗：|now - t| ≤ 300s（毫秒）        ⇒ 401 timestamp_out_of_window
③ 绑定：did_bindings(did,address,purpose=api-access,active=1)
                                            ⇒ 401 did_unbound（缺/停用/用途不符）
④ 重建规范形 + 验签（不信任任何未签头）     ⇒ 401 signature_invalid（body hash 不符同）
⑤ nonce 原子插入 (did,nonce) 表，TTL=600s   ⇒ 409 replay_detected
⑥ 归属/作用域：签名里的 address 必须是本请求作用域地址；必须是该 did 绑定地址
                                            ⇒ 403 not_the_did_owner；越权地址同
⑦ 通过：合成请求主体（address-scope principal），进入原 handler
```

> 顺序说明：设计与规范把 nonce 检查放在验签前。**建议改为验签通过后再原子写入**，避免未认证
> 请求写满 nonce 表；对合法重放（签名有效但 nonce 已用）仍是 409，响应码语义不变（Q7）。
> nonce TTL = 2×时间窗 = 600s；SQLite `did_request_nonces(did, nonce, expires_at, PRIMARY KEY)`，
> 后台/请求时清理过期；SSE 建连、pending、ack 每个新请求都要新 nonce（stream 建连后不重复）。
> 重放缓存只对合法请求落库；非法签名不写。

**鉴权模型（V2 定稿建议）：DID 是正式模型，HMAC 是过渡**

```text
SDK↔网关（用户/agent 作用域）的 API 鉴权 = DID 签名模型：
- 新地址（Q23）：激活/绑定时创建 api-access DID 并绑定（purpose=api-access）；初始 auth_scheme=did。
  不以"先发 HMAC key、以后再切"作为新地址默认，不新增共享秘密。
- 存量地址：auth_scheme=hmac 作为过渡；满足四条后切 did：
    ① binding api-access 存在、active 且本地自检通过
    ② 网关能力位 did_auth = true（whoami/health 探测）
    ③ SDK capabilities() 含 did-http-auth
    ④ 该地址至少一次成功完成 "DID 拉取 + ack + 发信" 全链（SDK 记账，可审计）
  新地址的第 ④ 条由首次 DID 全链本身满足，不需要先发 HMAC。
- SDK 选路：binding.auth_scheme 优先；能力不足/旧网关时仅在 hmac 未退役的地址回退；
  `AIMAIL_AUTH=did|hmac|auto`（auto 默认：能 DID 则 DID；切换后的地址强制 DID）。
- 网关接受两种认证，但按地址 scheme 约束：
    scheme=did ⇒ 仅 DID；该地址的 HMAC 返回 401 auth_scheme_retired
    scheme=hmac ⇒ 过渡期接受 HMAC；DID 也可用于升级
- api-access DID 的创建/绑定：新激活可携带 api DID proof；存量地址走
  `POST /api/v1/did/enroll`（地址作用域认证 + `GatewayAccess-v1` 证明，或运营审批）；
  轮换 = 加新行 → 切 primary → 旧行保留验证历史。
```

**HMAC 退役条件（M3 交付“具备退役条件”，M4 做物理删除）**

```text
按地址 legacy-retirable（可对该地址拒绝 HMAC）：
  ① auth_scheme=did 且记录 switched_at；② api-access 绑定有效；
  ③ 切换后至少一次 DID 全链成功；④ 观察窗（默认 30 天，可配置压测窗口）内该地址 HMAC 调用 = 0；
  ⑤ 该地址 agent 作用域 api_key 已撤销/清除，秘密材料不可恢复。
全局（仅 agent/用户作用域）：
  所有活跃地址 auth_scheme=did + 观察窗内 agent 作用域 HMAC=0 + 无活跃 agent api_key +
  非 SDK 调用方已迁移或书面豁免；打开 `[api] hmac_policy = "reject-agent"` 开关。
  打开后任何 agent 作用域 HMAC 请求 ⇒ 401 auth_scheme_retired；SDK 全链路必须仍通过。
范围声明（Q22）：admin/operator/system/platform 作用域与 board Bearer 不在本次退役范围，
  归 M3.5c 条件触发收尾（operator DID + 删除 HMAC 构造/校验代码与 `AIMAIL_AUTH` 开关），
  不转给 M4；board Bearer 是独立鉴权面，另行迁移。
回滚：把 hmac_policy 切回 allow；对该地址重新签发新的 agent API key（不复用旧秘密）并临时置
  scheme=hmac。禁止把已清除的旧 key 恢复。
```

- 网关数据：`address_auth_scheme(address, scheme, switched_at, did_success_at, last_hmac_at,
  hmac_retired_at)`、`auth_metrics(address, scheme, day, count)`、`api_keys` 秘密清除
  （删除或清空不可恢复；证据按地址标注）；增 `GET /api/v1/admin/auth/retirement`（或等价管理面）
  输出就绪报告（不进用户面）。
- **主体映射**：现有 handler 依赖 `Extension<ApiKeyRecord>`（email/system_id/scopes）。DID 请求
  没有 API key，建议在 `auth_layer` 校验通过后合成一个**无密钥的 principal**（address 为
  email_address、system_id 从地址注册表解析、scopes 为该地址可用作用域），保持 handler 不变；
  若无法唯一映射则 403。SSE/pending/ack 仍需 `X-Agent-System-Id`/`X-Aimail-Anchor` 校验。
- **能力位**：`/api/v1/whoami` 与 `/health` 增加 `did_auth: true`、`did_mode: "b"`、`sealed: true`
  （字段名评审定）；SDK `GatewayCapabilities` 读取，缺省 false。SDK `capabilities()` 报告真值：
  DID 就绪的地址 `did-http-auth`、`sealed-v1` 按实际能力。
- **目标：网关库快照无冒充材料**：切到 DID 的地址撤销并**清除**其 `api_keys` 中可用于 HMAC 的
  秘密材料，确保证据快照对该地址无 live HMAC key。未切地址仍保留 HMAC 是过渡期的预期状态，
  证据按地址作用域标注；全局退役后 agent 作用域无任何可用共享秘密。
- **旧 SDK 边界**：已发布、只懂 HMAC 的 SDK 在地址切到 DID 后会收到 `auth_scheme_retired`
  而断信。这是退役机制要暴露的结果；切换前必须完成宿主升级（四条件）并在 release note 给出
  截止时间。M4 才真正删除兼容代码。

### 4.6 `KeyEncryption` 锚生命周期（Q5/Q14/Q33）

**网关侧（chain-owner Issuer）**

- **锚写 chain-owner**：网关以 Issuer 参与者在 chain-owner 创建 `KeyEncryption` 锚
  （`payload_hash = blake2b(KeyEncryption-v1\n{did}\n{email}\n{issuer_did}\n{enc_pub_b64}\n)`），
  `issuer_did` = 网关 controller DID；`subject = Email(address)`（G9 domain 校验）；旧锚保留/撤销；
  `did_anchors` 不再是权威（只作迁移数据源）。
- **公钥载荷（Q33 已决）**：chain-sdk `AnchorRecord` 增 `public_payload`（KeyEncryption 存
  `enc_pub_b64`），chain-owner 存储/返回；SDK 经网关的链访问接口（内含 chain-sdk）取得并用 `payload_hash`
  核对。**不走网关独占数据**，也不无条件相信网关返回的公钥；未提供/哈希不符 ⇒ 不可用。
- 产品 API（网关侧，地址作用域认证 + proof 后转发到 chain-owner；不是直接暴露 chain-owner 写）：
  ```text
  POST   /api/v1/did/key-encryption            # {did, address, enc_pub_b64, proof, ts}
  POST   /api/v1/did/key-encryption/revoke     # {anchor_id, proof, ts}
  GET    /api/v1/did/keys/:address?purpose=key-encryption
                                                # 运维/兼容检索；不作为 SDK 锚源（SDK 经网关的链访问接口（内含 chain-sdk））
  ```
- 授权（建议）：请求必须通过地址作用域认证（HMAC 或 api-access DID）**且**带
  `proof = Ed25519(primary mail-signing DID over KeyEncryptionPublish-v1 preimage)`：
  ```text
  KeyEncryptionPublish-v1\n{address}\n{enc_pub_b64}\n{ts}\n{signing_did}\n
  ```
  网关校验 `did_bindings(signing_did,address,purpose=mail-signing,active/primary)` 与时间窗。
  激活流程可**可选**携带 `enc_pub_b64`，由激活请求一并提交到 chain-owner（不破坏旧客户端）。
- 轮换事务：在 chain-owner 写新锚 + 旧锚撤销（保留记录），查询取最新有效；撤销同理。
  撤销权限仅该地址绑定的 primary/运营方（N16）；要求 chain-owner Issuer 权限。
- issuer：使用配置的网关 controller DID（与 chain-owner 参与者一致），不再从 Host 推断（Q14）。

**SDK 侧**

- 首次激活/首次 restricted–secret 发送时生成 `KeyPurpose::KeyEncryption` seed（CSPRNG），派生 X25519，
  发布 `KeyEncryption` 锚；`Binding.key_encryption_ref` 记录当前 kid；本地保留历史 kid→key。
- `RecipientKeyResolver` 实现：**按地址经 chain-sdk 锚读代理读取 KeyEncryption 锚**（来源配置），
  校验 preimage/payload_hash、issuer、类型、revoked/valid_until，取最新有效；公钥载荷从
  `AnchorRecord.public_payload` 获取（Q33 已决）
  获取并**必须用 payload_hash 核对**；无 ⇒ `kem_no_key`；缓存（短 TTL + 尊重撤销）。
- 轮换命令/流程（CLI 或内部）：新 seed → 新锚 → 切 primary → 旧锚 revoked → 旧 key 保留解旧信。
  旧邮件仍可解（槽里带旧 kid）；新邮件用新公钥。

### 4.7 本地存储、搜索、回执、`did status`

- **本地存储**：默认解密后存明文（设备即可信边界）；`AIMAIL_STORE=sealed` 只存密文 + 元数据。
  建议 **sealed 模式下禁用明文 FTS**（否则索引本身就是明文泄漏），或要求显式解锁后才建临时索引
  （Q17）。索引/DB 文件 0600（现有文件可能只有目录 0700，M3.7/M3.4 一并检查）。
- **搜索**：默认模式解密成功后建 FTS；无槽/解封失败不建索引；`kem_no_slot` 的邮件不投 LLM。
- **发送方副本**：每封 restricted–secret 必含发件人自己的槽；无自己的 KeyEncryption key 时先创建/发布再发。
- **失败回执**（Q18）：收件方检测到 `sealed_unsupported`/`kem_no_slot`/不可解封，且 From 是
  可发送的 aimail 地址时，自动发一封 plain（明文、已签名）系统回执：
  - 主题/正文含原因、原邮件标识、可执行建议（升级客户端 / 改用 plain / 换收件地址）；
  - 不引用任何原文；带 `X-Aimail-Receipt: sealed-failure` 标记；回执自身不再触发回执；
  - 限流（同一 `(from, message_id)` 一次，按发件人每小时上限）；无签名/空 From 不发；
  - 老实现本身不会触发回执（记录为已知限制，Q13 的网关侧闸门可补“只存不投”但回执仍需新端）。
- **`did status`**（Q16）：建议做成**本地 CLI/只读诊断 API**（不是第 16 个 agent 工具，避免工具面
  扩张与 M2 D-8 冲突）。输出字段（无任何私钥/seed/共享秘密）：
  ```text
  address, gateway, did_mode, anchor_source{sources:[gateway...], backend:"chain-owner@gateway"},
  capabilities{did_sign,did_verify,sealed-v1,did-http-auth}
  mail_signing: {did, primary, rotation_history:[{key_id,created_at,superseded_at}], binding_id, anchor{...}}
  api_access: {did, primary, bound, auth_scheme, last_success{did_pull,ack,send}, capability_probe}
  key_encryption: {kid, anchor_id, state, enc_pub_b64, valid_until, revoked, historical_kids}
  slots: {last_seen_level, last_decrypt_at, failures_by_reason}
  policy: {effective: Enforce|Record|Off, source: address|domain|default}
  domain_control: {domain, anchor_id, state, last_checked_at, txt_name, txt_value}   # 【V2】
  auth_retirement: {scheme, switched_at, last_hmac_at, hmac_calls_window, retirable,
                    global_hmac_policy}                                               # 【V2】
  gateway: {mode: transparent|verified|trusted, recipient_binding, last_integrity, last_result} # 【V3/V7】
  anchors: [{type, anchor_id, did, primary, active, revoked, valid_until}]            # 【V3】
  ```
  字段 contract 用向量/快照测试；输出 redaction 测试（扫描是否出现 seed/私钥/共享秘密）。
  诊断中的 anchor/participant/chain 字段只能经网关的 chain-sdk 接口获取；不得直连 chain-owner。

### 4.8 网关数据模型变更

| 变更 | 表/字段 | 迁移 |
|---|---|---|
| per-purpose 绑定 | `did_bindings` PK → `(did,address,purpose)`；`primary`、`active` 保留 | 新表重建 + 拷贝（purpose 默认 mail-signing）+ 索引；回滚保留旧表 |
| 加密锚【V4/V5】 | **链上权威在 chain-owner**（`KeyEncryption` 锚 + `public_payload`）；网关本地 `did_anchors` 仅迁移数据源，不存运行时公钥权威 | chain-owner onboarding/配置；本地迁移保留 |
| 请求 nonce | 新表 `did_request_nonces(did, nonce, expires_at)` | `CREATE TABLE` + 索引 + 清理任务 |
| 鉴权方案【V2】 | `address_auth_scheme(address, scheme, switched_at, did_success_at, last_hmac_at, hmac_retired_at)` + `auth_metrics(address, scheme, day, count)` | 新建；**新绑定默认 did**；存量按过渡为 hmac，按四条件切 did |
| HMAC 退役【V2】 | `[api] hmac_policy`（`allow` / `reject-agent`）配置；agent 作用域 `api_keys` 秘密清除 | 配置+迁移；不改表结构可先落（清理是数据操作） |
| 域控制【V2/V4】 | 新表 `domain_control_anchors(domain PK, anchor_id, state, txt_name, txt_value, verified_at, last_checked_at, last_error, valid_until)`（本地状态/TXT 指引）；**DomainControl 锚本身在 chain-owner**；EmailBinding 续期 API | 新建 + 存量域回填任务；写入前强制校验 |
| api-access 绑定【V2】 | `did_bindings` purpose=api-access 行；表结构随 per-purpose 迁移；DID 请求 principal 不落库 | 迁移 + enroll API |
| 入口模式/接收绑定【V3】 | `[did] mode`、`reject_on_integrity_fail`、`recipient_binding`；results 追加 `integrity-source`/`envelope`；`Reason` 词表追加 `EnvelopeMismatch`；SDK 记录 integrity claim | 配置 + contract/枚举迁移；无新表 |
| 绑定生命周期【V3/V4】 | `did_bindings` primary/active/approved_by/撤销理由（网关授权表）；锚 revoked/valid_until 在 **chain-owner**；本地 `did_anchors` 仅 legacy；手工操作审计 | 迁移 + 审计表/字段；操作 API 写 chain-owner |
| 锚权威/legacy【V4/V5】 | 网关 `did_anchors` 停止新写入/运行时读取（仅一次性迁移数据源）；旧锚由 chain-owner import/alias；新增 chain-owner 配置/参与者/密钥引用；SDK anchor_source 配置 | 迁移/回填；Q30 已决 |
| 能力记录（Q13） | 新表 `address_client_capabilities(address, capabilities, seen_at)`；SDK 上报真值 | **v5 已决：必做**；sealed 对能力缺失/未知地址只存不投；见 M3.4 能力闸门 |
| 迁移机制 | 版本化迁移（`schema_migrations` 或版本号逐级升级），修正 `SCHEMA_VERSION` 严格相等校验 | 启动时逐版本迁移；拒绝降级；迁移前备份 |

> `SCHEMA_VERSION=1` 当前是“不相等就拒绝启动”；M3 必须改成可前进的迁移链，否则升级即停机。
> 迁移要幂等、可重入、失败可回滚；用 M2 的真实库快照做升级测试。
> 【V4】**锚权威不随本地 schema 迁移改变**：新锚的权威记录/审计在 chain-owner
> （`centralized-chain-service` 的 SQLite/audit/snapshot）；网关库只保留绑定/授权/域控状态/
> 迁移桥等本地状态，不保存新锚权威副本。

### 4.9 `DomainControl` 锚 + DNS TXT 自动化（Q20/Q21）【V2 新增】

**锚与字节（复用，不改 preimage）**

```text
preimage = "DomainControl-v1\n{domain}\n{issuer_did}\n"      # aimail-protocol 已有
payload_hash = "blake2b:" + BLAKE2b-256(preimage)
anchor_type = DomainControl；issuer_did = 网关作为 Issuer 参与者的 controller_did（配置，不是请求 Host）；
subject = Domain(domain)（G9：chain-owner 校验 issuer authorized_domains）
anchor_id = **chain-owner 分配的 0x…**（网关 new_anchor_id() 不再使用）；引用 = chain:<anchor_id>
写锚：网关 chain-sdk Issuer → chain-owner POST /anchors；读锚：网关 chain-sdk →
chain-owner GET /anchors/{id}/attested?nonce=<nonce>（SDK 验 proof；unsigned GET 仅内部）
TXT：_email-verification.<domain>   "ev-anchor=chain:<anchor_id>"
```

- **锚是域级的，不是系统级**：同一域名被多个 system 注册时共享一条 DomainControl 锚；
  多网关/多 issuer 可各自创建自己的锚，域名所有者发布多条 TXT 分别指向各自 anchor_id。
- **生命周期**：建议 `valid_until = now + 1 年`（与 EmailBinding 对齐，Q25）；到期前需通过
  TXT 复核续期；撤销/续期写 **chain-owner**（`revoked`/`valid_until` 权威在 chain-owner），
  网关只保留状态/审计镜像。M4 再把 chain-owner 后端换链（§11）。
- **TXT 匹配语义（Q21 建议）**：
  - 域名先小写、去尾点、IDNA/ASCII 规范；查询 `_email-verification.<domain>` 的 TXT；
  - 任一条 TXT（去首尾空白/引号）**精确等于** `ev-anchor=chain:<anchor_id>` 即通过；
    不支持子串/通配符/前缀匹配；多条 TXT 允许；CNAME 由解析器跟随；
  - DNSSEC 不强制（M3 集中式信任根），但记录解析器配置；解析失败/超时与“没有记录”必须区分。
- **解析与缓存（建议）**：
  - 复用网关已有 `hickory-resolver 0.24` 与自定义 nameserver 能力（`src/core/server.rs`）；
    配置 `[did.dns]`（servers/timeout_ms=1500/attempts=2）；
  - 后台复核：每域默认 1h 一次（可配），结果写 `domain_control_anchors`；
  - **写/续 `EmailBinding` 前强制一次新鲜 TXT 查询**（不依赖陈旧缓存）；读取/展示用缓存；
  - 解析不可用：不复用旧 verified 放行，返回可重试错误（见下）。
- **写入闸门（设计 §4.3 的强制项）**：
  - 新 `EmailBinding`（激活时的绑定）、续期、任何重新签发 `EmailBinding`，在落锚之前依次满足：
    ① 域名在 `system_domains` 注册；② 存在 `DomainControl` 锚且 issuer=配置 issuer、未撤销、未过期；
    ③ TXT 精确匹配当前 anchor_id（写前新鲜查询）；④ 写操作本身通过既有鉴权。
  - 缺锚/缺 TXT/不匹配 ⇒ **拒绝写入**，错误码 `domain_control_required`（既有冻结码），
    响应带 TXT 指引（name/value）；**不得先绑后补**。
  - DNS 超时/SERVFAIL ⇒ 明确的可重试错误（建议新增 `domain_control_unavailable`，HTTP 503 语义；
    Q21 定名），同样拒绝写入（不放行）。
- **自动化流程**：
  1. 运营/系统管理员注册域（现有 `POST /api/v1/admin/systems/:sid/domains`）时，网关自动创建/
     复用该域的 `DomainControl` 锚，响应返回 `anchor_id`、`txt_name`、`txt_value`、当前状态；
  2. 后台 worker 按 1h 周期查 TXT，状态从 `unverified → verified`；提供
     `POST /api/v1/admin/domains/:domain/verify` 立即复核、`GET .../status` 查看；
  3. 域名所有者按指示发布 TXT；之后激活/续期自动通过闸门；
  4. TXT 被改/删/域名易主：下一次复核标记 `unverified`；后续写入/续期失败；
     已发出的 `EmailBinding` 仍按 `valid_until` 有效到到期（撤销传播在 M4）。
  5. 存量域回填：迁移任务为所有 `system_domains` 创建锚（若还没有）并把 TXT 指引写进状态；
     在完成前，**新增/续期**会因未验证被拒；存量地址继续可收信（Q20 定过渡窗口/是否预验证）。
- **管理面与证据**：state 表；`did status` 透出域状态；测试用可控 DNS 服务器进 L0/网关单测；
  证据记录 TXT 查询（name、解析结果、时间）、缺 TXT 的拒绝响应、域名易主后的失败。
- **明确不做**：发行方角色准入（`chain_role`）与链上锚定仍 M4；M3 只做“域名控制权 + 写入闸门”。

### 4.10 入口模式 transparent/verified/trusted 与 `recipient_binding`（Q26/Q27）【V3 新增】

**配置（建议）**

```toml
[did]
mode = "verified"                 # transparent | verified | trusted；默认 verified
reject_on_integrity_fail = false # 仅 mode=trusted 有效；默认 false（合法中转可能改写内容）
recipient_binding = "off"        # off | signal | strict；默认 off；独立于 mode
```

**三模式语义**

| mode 值 | 地址维度（锚/归因） | 完整性（外签复算） | `DID-Auth-Results` | 550 条件 |
|---|---|---|---|---|
| `transparent` | 不做 | 不做 | 不写；外部结果头仍剥 | 无 |
| `verified` | 做 | 不做（`integrity=delegated`） | 做 | 锚定失败 + 归因通过（唯一） |
| `trusted` | 做 | 做（`pass`/`fail`/`delegated`） | 做，带 `integrity-source=gateway` | 锚定失败+归因通过；或 **完整性失败+归因通过+`reject_on_integrity_fail=true`** |

**plain 与 sealed 的复算规则（trusted）**

```text
位置：verified 地址流程之后、MIME 解析之后、存储/bodyproc/日志预览之前（必须用原始内容）
输入：subject、实际正文、实际附件字节、DID-Signature 头、原始 MIME 字节
  - 只用实际收到的内容；**不得**用 x-aimail-body-signed（发送方附加明文副本）作为复算源
  - 不使用 gateway 自己的 results；外部 DID-Auth-Results 已剥
  - 不需要私钥；不解密、不验内签
plain（enc 缺省）：
  由 subject + 规范化正文 + 附件（明文 name_hash/file_hash）重建 Content-v1；
  比对 header.bh = content_v1_hash；并用 did:key 验七行签名
sealed（trusted 只验外层）：
  必须带 enc=sealed-v1 marker；重建外层 Content-v1 = enc=sealed-v1 + subject +
  sha256(封套原始字节) + 附件行数 0；比对 header.bh 并验签
  另校验每个封套附件 bundle_hash 与收到的 MIME 附件包字节的 SHA-256 一致（§4.2.7）
  附件包集合必须一一对应（缺失/多余/重复）⇒ integrity=fail；
  外层包不匹配/无法解析 ⇒ integrity=fail（不得静默为 pass）
不可计算（头损坏/did 不支持/无 enc marker/plaintext 内容结构不可解析）：
  integrity=delegated（绝不冒充 pass）；address 维度照旧
判定：
  签名有效 + 内容/包哈希一致 ⇒ integrity=pass
  内容/包哈希不一致 或 签名无效 ⇒ integrity=fail
```

**归因与拒收（trusted）**

- 归因 = 七行 `signing_preimage` + 头内 `s` 的 Ed25519 验签（复用 address 实现），不读正文。
- `integrity=fail` 且归因通过且 `reject_on_integrity_fail=true` ⇒ SMTP 550；
  归因不通过（头被改/签名不对）⇒ 只标记、不拒收（与 address 同一防“任意拒信开关”的原则）。
- 地址维度的 550 条件与 address 相同；完整性拒收**默认关闭**（合法中转/转发可能改写正文）。
- `integrity=pass` **不等于** SDK 可免验；N24 仍由 SDK 自算（§4.4）。

**结果组合与语法（Q26）**

```text
result 计算：
  integrity=delegated ⇒ result = address（降级为 address 语义）
  否则：result=verified 当且仅当 address=verified 且 integrity=pass
        result=failed   当 address=failed 或 (integrity=fail 且归因通过)
        其余 result=unknown
语法（DID-Auth-Results 头值/载荷 results 字符串；在现有语法上追加，未知参数按 N5 容忍）：
  address: result=…; integrity=delegated; address=…; [reason=…]; [envelope=mismatch]; [did-id="…"]
  trusted: result=…; integrity=pass|fail|delegated; integrity-source=gateway; address=…;
          [reason=…]; [envelope=mismatch]; [did-id="…"]
  transparent: 无
reason 仍用现有协议词表（signature_invalid/body_hash_mismatch/rcpt_hash_mismatch/
  attachment_fetch_failed/anchor_*/…）；接收绑定用 envelope_mismatch（新词，见下）。
```

**`recipient_binding`（Q27）**

```text
比较对象：规范化后的 SMTP 信封 RCPT TO 集合  vs  头 To∪Cc 的 addr-spec 集合
  （去显示名/去空白/小写；Bcc 不参与比较；不做别名展开）
off    ：不检查
signal ：不一致时记录审计行 envelope_mismatch，并在有 results 时附加 envelope=mismatch；
         正常投递；SDK 记录（建议按 AcceptFlag 处理，不改变判决）
strict ：不一致时 550（仅封闭域运营显式开启）；已知会误伤 Bcc/转发/别名：
         文档与 release note 必须写明，且不得作为默认
独立于 mode：即使 mode=transparent 也可配置 strict（运营自担透明转发语义变化）
无 DID-Signature：signal 只记审计（没有 did 对象/results）；strict 仍按信封-头不一致拒绝
```

**不变量**：transparent/verified/trusted 不改变 SDK 判决；SDK 永远 selfcheck；网关结果永远不是权威；
`integrity=pass` 不是“免检通行证”；模式可在运营侧切换，SDK 不假设、不依赖当前模式。

### 4.11 绑定/锚的最小轮换与手工撤销（Q28）【V3 新增】

| 对象 | 轮换 | 撤销 | 续期 | 生效 |
|---|---|---|---|---|
| `did_bindings`（mail-signing，网关授权表） | 加新 DID 行 → 在 chain-owner 建新 EmailBinding 锚（过 TXT 闸门）→ 切 primary；旧行/旧锚保留验旧信 | `active=0`（绑定授权）；EmailBinding 锚另行在 chain-owner `revoked`（邮件验证） | 无（DID 本身不续期） | 邮件验证以 chain-owner 锚查询为准；下次查询生效 |
| `did_bindings`（api-access） | 加新 DID 行 → 切 primary → 旧行保留过渡 | `active=0` 立即失去 API 授权 | 无 | 下一次 HTTP 请求 |
| `EmailBinding` 锚（chain-owner） | 通常随 mail-signing DID 轮换在 chain-owner 新建锚 | issuer/运营经 gateway Issuer 在 chain-owner `revoked`；地址所有者可凭主钥证明申请撤销 | 重新过 DomainControl TXT 闸门后在 chain-owner 更新 `valid_until`；已撤销不可续活，只能新建锚 | chain-owner 锚查询下次生效（M3 无全局传播） |
| `DomainControl` 锚（chain-owner） | TXT 仍指向更早锚时在 chain-owner 新建 | issuer/运营在 chain-owner 撤销；域名易主由复核标记 | 重新 TXT 校验后在 chain-owner 更新有效期 | 下次查询/下次写入 |
| `KeyEncryption` 锚（chain-owner） | 新 seed → 在 chain-owner 新建锚 → 切 primary → 旧锚 `revoked`；旧 seed 留本地解旧信 | issuer/运营/所有者证明后在 chain-owner 撤销 | 新锚即轮换 | 下次查询 |

**规则**

- **只加不替换**：轮换先新增，再切 primary；旧记录不删除（验证历史/双解旧信），到期或手工撤销后
  才可清理；同一 (address,purpose) 恰一个 primary。
- **权限（N16）**：锚操作经 gateway 转发到 chain-owner，必须同时过 gateway 账户/地址证明与
  chain-owner `Issuer` 参与者签名（撤销/续期由 submitter 或 ChainOwner）；地址所有者可撤销/
  轮换自己的 `did_bindings`，但不能把 issuer 已撤销的锚“续活”；全部操作写 chain-owner 审计
  与 gateway 审计（who/why）。
- **EmailBinding 撤销不等于 DomainControl 撤销**；撤销 DomainControl 会使后续写入/续期失败，
  但既有 EmailBinding 依 `valid_until` 仍可验证到到期（M4 链上传播才做立即全局失效）。
- **M3 不做**：自动传播、全局即时失效、跨网关广播、真实链上撤销交易（全部 M4；M3 中撤销
  立即写 chain-owner，下一次查询生效）。
- **SDK**：新邮件取 primary；验证历史邮件仍用旧锚；`did status` 展示 primary/历史/撤销状态；
  撤销后不自动重签旧邮件。
- **接口（建议，管理面/所有者面）**：
  ```text
  POST /api/v1/did/bindings               # 加新 DID（proof + purpose + address）
  POST /api/v1/did/bindings/primary       # 切 primary（仅当前 primary/运营）
  POST /api/v1/did/bindings/revoke        # active=0（带原因）
  POST /api/v1/did/anchors/revoke         # EmailBinding/DomainControl/KeyEncryption 撤销（issuer/owner）
  POST /api/v1/did/anchors/renew          # 续期（EmailBinding/DomainControl；走 TXT 闸门）
  ```
  这些是 gateway 产品面，内部必须转发 chain-owner（不得在网关本地伪造锚）。具体路径可在
  M3.0 定稿，但**操作语义与权限边界**必须按上表冻结。

---

## 5. 详细任务（WBS）

> 每项写“产出 / 改动面 / 实现要点 / 验收 / 证据 / 依赖 / 估算”。**先写向量再写实现**；
> 向量变更视为设计错误。所有任务遵守“直接在 main 小步提交、不建 M3 长期分支”。

### M3.0 评审裁决、SDK 规范前置、契约冻结与版本/迁移基础（3 人日）

- **产出**：`docs/adr/0001-m3-decisions.md`（Q1–Q33 裁决）；`docs/aimail-m3-contract-lock.md`
  （封套/结果/httpsig/配置/迁移的最终契约）；更新 `docs/aimail-protocol-spec.md` 的冲突段落
  （httpsig 规范形、sealed 细节、results 字段）；**修订 `aimail-m3-functional-closure.md` §1.2/§4.4/
  §5/§6 与 `aimail-m4-governance-chain.md` §1.1/§2.3/§4 的过时边界，并同步 handoff**【V2】；
  协议版本常量与冻结检查更新；**【V6】三 SDK 规范对齐**：did-sdk 0.3.0 契约（含 §1.4 层契约）、
  chain-sdk v0.2.0（含 `KeyEncryption`/`public_payload`/re-export/锚读证明决策）、
  chain-owner v0.2.0（含依赖清理/import/onboarding/domain 决策）——先冻结规范，再进 M3.0b。
- **改动面**：
  - `rust/crates/aimail-contract/src/lib.rs`：新增 `SEALED_PROTOCOL_VERSION`、`HTTPSIG_PROTOCOL_VERSION`、
    能力位/错误码（如需 `auth_scheme_mismatch`、`domain_control_unavailable`）、ABI minor；
    **TXT 契约常量**（`_email-verification.` 前缀、`ev-anchor=chain:` 值前缀）与 auth_scheme/
    `hmac_policy` 线值；
  - `rust/xtask/src/freeze.rs` 的 `VECTOR_FILES`/记录；`rust/crates/aimail-conformance/vectors/` 骨架；
  - 网关 `src/core/storage.rs`：版本化迁移框架；`config.toml.example` 增 `[did]`/`[did.dns]`/`[issuer]`/
    `[api] hmac_policy`/**`[anchor]`（chain-owner 后端）**；SDK 侧 `anchor_sources`；域控/鉴权迁移的表结构（§4.8）；
  - **【V4】chain-owner/chain-sdk 版本矩阵、锚记录/`vc`/TXT 契约**（§4.0/§3.3）；
  - `docs/adr/` 新建（当前不存在）。
- **实现要点**：裁决一条不落 ADR；协议规范与设计文档的冲突必须指向唯一结论；冻结向量清单；
  迁移框架支持 v1 库升级与幂等重入；issuer 配置可信来源（Q14）；**Q20–Q23 的域控/鉴权决策
  必须在本步定死**，否则 M3.5/M3.6 会返工；**Q30/Q31/Q33 的锚源/版本/公钥载荷必须定死**；
  **G8/G9 已选 A；D4（aimail 是否直接依赖 did-sdk）仍需 owner 选方案**。
- **验收**：`cd rust && cargo xtask freeze` PASS 且包含新向量；M2 库快照可迁到 M3 版；
  **did-sdk/chain-sdk/chain-owner 三份规范草案已对齐、版本线已定**；正式冻结以 M3.0a 通过为准；
  评审签字齐全。
- **证据**：ADR、contract-lock、三 SDK 契约/版本矩阵、冻结检查输出、迁移前后 schema diff。
- **依赖**：无。**阻塞**：所有实现任务。

### M3.0a SDK 规范跨仓验证与冻结（3 人日）【V7 新增】

- **产出**：按 [`aimail-m3-sdk-spec-validation.md`](aimail-m3-sdk-spec-validation.md) 完成
  V1–V5 验证；golden fixtures；依赖/版本树报告；G8/G9 安全负例；legacy/兼容矩阵；三份契约冻结签字。
- **验证面**：
  - V1：临时 workspace 精确 pin did-sdk 0.3.0 / chain-sdk v0.2.0 / chain-owner v0.2.0；
    `cargo tree -d` 无重复 did-sdk/keyvault；chain-owner 无 direct did-sdk/keyvault；re-export 覆盖。
  - V2：`KeyEncryption`、`public_payload`、`AnchorSubject`、`AttestedAnchor`、legacy alias 的
    wire/API fixtures 与编译测试。
  - V3：G8 篡改/重放/nonce/错签名；G9 越域/空授权/类型错配；权限/载荷/旧锚负例。
  - V4：SDK→gateway(chain-sdk)→chain-owner 全链路；SDK 无 direct chain-owner/链调用。
  - V5：旧 M2 did_anchors/vc、N-1 网关/SDK、版本矩阵。
- **验收**：V1–V5 证据可复跑；三仓契约/版本/错误码一致；D4 有 owner 方案；评审签字。
- **证据**：`tests/evidence/l3/m3-sdk-spec-<date>/`（baseline/dependency/wire/security/legacy/release）。
- **依赖**：M3.0；G8/G9=A；D4 方案。**阻塞**：M3.0b（未通过不得实现 target 契约）。

### M3.0b chain-owner/chain-sdk 锚服务接入、嵌套版本线、网关参与者、SDK 经网关读锚与旧锚迁移（18 人日）【V4/V5/V6/V7】

- **产出**：
  - chain-sdk 新版本（建议 `v0.2.0`）：`KeyEncryption` 一等锚类型 + `AnchorRecord.public_payload`；
  - chain-owner 新版本（建议 `v0.2.0`）：钉同一 chain-sdk；存储/返回 `public_payload`；M2 旧锚
    import/alias；root/Issuer onboarding 与锚类型注册；仍只用 centralized 后端；
  - gateway anchor-client（chain-sdk Centralized Issuer）与服务级链密钥/参与者配置；
  - SDK 经 **网关的 chain-sdk 锚读接口**读取锚（网关再访问独立锚服务；SDK 不直接访问链）；记录 adapter；
  - 嵌套版本线 `did-sdk 0.3.0 → chain-sdk v0.2.0 → chain-owner v0.2.0` 与互操作测试；
  - **G8/G9 规范决策落地（owner 已选 A）**：chain-sdk/chain-owner 增加锚读证明与 domain 校验；
  - **§3.4 三层嵌套落地**：did-sdk 用户侧最小集（不访问链）、chain-sdk 服务侧链接入（内含
    did-sdk）、chain-owner 链锚侧全集（内含 chain-sdk）；各层不重写别层语义。
- **改动面（`chain-sdk`）**：
  - `AnchorType` 增 `KeyEncryption`（不再依赖 `Custom`）；`AnchorRecord` 增可选
    `public_payload`（KeyEncryption 存 `enc_pub_b64`）；`create_anchor`/读接口支持 payload；
  - **re-export did-sdk/keyvault-core**（T1）；向下游提供唯一 Nesting facade；
  - G8：增加 `AttestedAnchor`/`get_anchor_attested(anchor_id, nonce)` 与 attestation 验证；
  - G9：增加 `AnchorSubject`/scoped create，与 chain-owner 同步；两者均为已冻结规范驱动；
  - 依赖升至 did-sdk 0.3.0（统一嵌套版本线）；新增单测/兼容向量；打新 tag（建议 `v0.2.0`）；
  - **不做**治理接口/VC 存储/邮件层（保持层边界）。
- **改动面（`chain-owner`）**：
  - 升级 `chain-sdk` 依赖到同一新版本；存储并返回锚 `public_payload`；
  - **依赖清理**：chain-owner-sdk/service 不再直接依赖 did-sdk/keyvault，改为通过 chain-sdk
    re-export（O-G1）；
  - **M2 legacy import/alias**（root/ChainOwner）：承接旧网关 64-hex anchor ID（保留原 ID 解析或
    映射到新记录，payload_hash/issuer/valid_until 保持），旧邮件经网关的 chain-sdk 代理可验；
  - onboarding：root 注册 `EmailBinding`/`DomainControl`/`KeyEncryption` 锚类型；注册 gateway 为
    `Issuer` 参与者（controller DID = gateway issuer DID，operator = gateway chain account SS58）；
    提供可复跑 bootstrap/测试 genesis（生产走 root 治理 API）；
  - G8：增加专用 attestation key 与 `AttestedAnchor` 读接口（nonce 绑定；unsigned GET 仅内部）；
  - G9：持久化 subject，校验 `authorized_domains`，越域返回 `DOMAIN_NOT_AUTHORIZED`；
  - 服务配置/健康/审计/快照/测试；版本 bump；**不改 chain 后端**（M4）。
- **改动面（`aimail-gateway`）**：
  - 新增 anchor-client：用 chain-sdk Centralized Issuer（chain-account sr25519 + participant-did
    ed25519 服务密钥）调 `create_anchor_scoped/get_anchor_attested/revoke_anchor/renew_anchor`；新增
    `[anchor] provider="chain-owner"`、来源 URL、服务级 keyvault/participant 配置；
  - `api/activation.rs`/锚相关 API：新 `EmailBinding`/`DomainControl`/`KeyEncryption` 锚一律经
    chain-owner 创建/撤销/续期；**不把新锚写进 `did_anchors`**（本地表只作迁移数据源/缓存）；
  - verified/trusted 读锚用 chain-sdk Verifier；网关 `/api/v1/did/anchor/:id` **保留为
    SDK 锚读入口**，后端改为 chain-sdk 代理（不读本地 `did_anchors`；运行时不作本地旧锚回退，
    旧锚由 chain-owner import/alias）；
  - G8：网关透传 chain-owner 锚读证明（不缓存无证明记录）；G9：网关提交 typed subject（邮件/域）
    供 chain-owner 校验；
  - 服务链密钥 0600、与用户地址密钥隔离；日志不泄密钥。
- **改动面（`aimail` 用户侧）**：
  - `AnchorResolver`/`HttpDidVerifier`/`RecipientKeyResolver` 改为消费 **chain-sdk 锚读契约**
    的服务代理（M3 代理 = 网关的 chain-sdk 接口；后端是 chain-owner，不是网关本地 did_anchors）；
  - adapter 映射 chain-sdk `AnchorRecord`（`anchor_type` 对象→字符串、`issuer_did`、`valid_until`、
    `revoked`、`public_payload`）；配置 `anchor_sources`（默认=网关）与 `vc@origin`；`chain_unavailable`；
  - **不添加 chain-sdk 链后端依赖、不直接访问链节点、不直接调用 chain-owner 治理/私有接口**；
  - Q13 能力闸门的基础（SDK 能力真值上报）在 M3.4/M3.5 消费。
- **改动面（`did-sdk`/keyvault）**：
  - 不改代码，给 0.3.0 补 tag/冻结 rev；用户侧仍无链/网络访问；chain-sdk/chain-owner 升级到同一
    did-sdk 0.3.0；跨版本语义/字节互操作测试。
- **验收**：
  1. chain-sdk 单测：`KeyEncryption` 锚类型 + `public_payload` 的写/读/序列化；chain-owner 存储/
     返回、root 注册类型、gateway Issuer 参与者可写/读/撤销；非 Issuer/错误签名 403/401；
  2. 新锚只在 chain-owner（DB/audit）；gateway `did_anchors` 无新权威记录；
  3. SDK 用户侧不直连链、经网关的 chain-sdk 接口读锚；校验 `public_payload`/
     payload_hash 通过；chain-owner 停机 ⇒ `chain_unavailable`（不 550），写锚失败不放宽；
  4. M2 旧锚 import/alias 后，旧邮件经网关的 chain-sdk 接口仍可验；新邮件只用 chain-owner；
     网关无本地运行时旧锚回退；无证明/篡改/重放响应被拒；
  5. 嵌套版本线互操作测试通过；三仓版本/依赖无混用（chain-owner 无 direct did-sdk/keyvault）；
     L2/L3 能拉起 chain-owner 复现；
  6. 审计/证据：chain-owner DB/audit/snapshot、gateway 无新锚记录、权限负例、停机降级；
     domain 拒绝与锚读证明验证。
- **证据**：chain-sdk/chain-owner 新版本测试、chain-owner DB/snapshot/audit、gateway DB 对比、
  SDK 锚解析台账（来源/代理）、旧锚迁移样例、版本矩阵报告、非 Issuer 拒绝、停机降级。
- **依赖**：M3.0a；chain-owner v0.1.0 基线。**阻塞**：M3.1、M3.3、M3.4、M3.6、M3.3b。

### M3.1 网关 verified 模式 + 结果头（6 人日）

- **产出**：入站地址维度检查、七行归因（仅锚失败时）、`DID-Auth-Results` 语义、`results` 字符串、
  550 唯一分支、transparent/verified 配置、能力位 `did_auth`/`did_mode`。
- **改动面**（`aimail-gateway`）：
  - `src/core/smtp/receiver.rs`：在 `process_data_end_post` 退信分支后、MIME 解析前插入 hook；
    `perm_fail` 仅 ⑤ 使用；多 From；剥离外部 `DID-Auth-Results`；
  - `src/core/did.rs`：复用 `did_key_pubkey`/`verify_bind_proof`，新增邮件头解析/归因（调
    `aimail_protocol::mail::{parse_header,signing_preimage}`、`anchor::{email_binding_preimage,payload_hash}`、
    `chain_sdk::verify_ed25519`）；
  - `src/core/email/records.rs`：`to_webhook_payload` 填 `results` 字符串、`did.enc` 预留给 M3.4；
  - `src/core/config.rs`：`[did] mode/anchor_sources/clock_skew_secs`；`[issuer]`；
    【V4】锚查询经网关的 chain-sdk 锚读接口（M3.0b anchor-client；网关再访问独立锚服务），本地不作运行时锚读；
  - `src/core/api/whoami.rs`、`src/core/api/monitor.rs`：能力位；
  - `src/core/api/did.rs`：旧 `/api/v1/did/anchor/:id` 仅 legacy/兼容代理；SDK 不再依赖它。
- **实现要点**：results 语法用 SDK `parse_entry_results` 反向校验（包含 `reason`）；不读正文；
  不因 `did_unsupported`/时钟/源不可用拒收；`integrity=delegated`；issuer 用锚记录；
  `did` 对象只在有签名时输出。
- **验收（测试用例）**：
  1. 伪造 `vc`（锚定查无/哈希不符）但头签名有效 ⇒ ⑤ 归因通过 ⇒ 550（仅此场景）；
  2. 伪造 `vc` 且头签名无效 ⇒ 收 + `address=unknown`，不 550；
  3. 合法锚 + 头签名无效/缺失 ⇒ 收，`address=verified`（address 不验签名，SDK 自验）；
  4. 锚源超时 ⇒ 收 + `unknown/chain_unavailable`；
  5. `mode=transparent` 行为与 M2 完全一致；`mode=trusted` 的完整语义由 M3.1b 验证；
  6. 外部 `DID-Auth-Results` 被剥除，不出现在 payload headers；
  7. 多 From 不误拒。
- **证据**：网关单测（目标 ≥ 新增 15 例）、抓包/库快照（入站/出站 header 无伪造结果）、
  `results` 样例（被 SDK parser 接受）；`cargo test` 全绿。
- **依赖**：M3.0、M3.0b（锚查询改 chain-owner）。**注意**：网关当前无邮件验签代码（F1），
  不要按“复用现成”估算。

### M3.1b 入口完整性 trusted + `recipient_binding`（6 人日）【V3 新增】

- **产出**：trusted 外签复算（plain 明文 + sealed 外层，不解密）、`integrity=pass|fail|delegated`
  与 `integrity-source=gateway`；`recipient_binding` 三档；结果组合与拒收开关；模式能力位。
- **改动面**（`aimail-gateway`）：
  - `src/core/smtp/receiver.rs`：trusted 的 hook 放在 MIME 解析之后、存储/bodyproc/日志预览之前；
    复用原始内容；plain 用实际正文/附件、sealed 用原始封套字节；不得使用 `x-aimail-body-signed`；
  - 内容复算模块（建议 `src/core/integrity.rs` 或 `core/did.rs` 内）：调 `aimail-protocol`
    的 `Content-v1 enc=sealed-v1`/`content_v1_hash`/`signing_preimage`/Ed25519；附件包 hash 校验；
    归因复用 M3.1；
  - 结果构造：`results` 组合、`integrity-source`、`envelope=mismatch`；外部结果头仍剥；
  - `config.rs`：`[did] mode`（transparent/verified/trusted）、`reject_on_integrity_fail`、`recipient_binding`；
  - `recipient_binding`：规范化信封 RCPT vs 头 To∪Cc；signal 审计/结果、strict 550；
  - `api/whoami.rs`/`monitor.rs`：`did_mode`；M3.5 的能力位。
  - `aimail` 侧：`aimail-types`/`aimail-contract` 增 `Reason::EnvelopeMismatch`（建议
    AcceptFlag）与结果字段常量；`EntryResults`/`parse_entry_results` 兼容 `integrity-source`/
    `envelope`；SDK 台账记录 `integrity-claim`/`envelope_mismatch`（只记录、不改裁决）。
- **实现要点**：完整性复算与地址维度解耦（查不到锚不改变 integrity）；拒收必须过归因；
  完整性拒收默认关；不读/不解密正文内容；哈希流式，设超时/指标；transparent 不写结果头；
  外部 trusted 跨网关仍能复算（只需 did:key 与内容）；结果组合按 §4.10。
- **验收（§7.1 E6–E12）**：
  1. plain 与 sealed 各一例：网关复算与 SDK 自算一致（`integrity=pass`）；
  2. 改正文/改封套/改附件包 ⇒ `integrity=fail`；
  3. 改头（签名/bh）⇒ `integrity=fail` 且归因失败 ⇒ 只标记不 550；
  4. `reject_on_integrity_fail=false` 时 fail 仍投递；开启后仅“归因通过”才 550；
  5. 头损坏/did 不支持 ⇒ `integrity=delegated`，绝不当 pass；
  6. transparent 无 results；外部结果头被剥；SDK 不依赖 mode；
  7. recipient_binding 三档；strict 只在封闭域开启；signal 记 audit/results；
  8. 跨网关/远端锚：地址维度 unknown 不影响完整性结论。
- **证据**：网关单测、同一封在三种模式下的结果矩阵、篡改矩阵、抓包/载荷快照、性能记录。
- **依赖**：M3.0、M3.0b（verified 模式锚查询）、M3.4.0（sealed 外层向量/字节冻结）。**与 M3.4.2 可并行**。

### M3.2 SDK 交叉校验 + Enforce 默认/覆盖（4 人日）

- **产出**：`results` 解析与交叉校验、`address-conflict` 台账、`VerdictPolicy` 接入交付路径、
  默认 `Enforce`、地址/域覆盖、配置 API。
- **改动面**（`aimail`）：
  - `rust/crates/aimail-engine/src/{delivery.rs,verify.rs}`：读取 `did.results`、解析、记录冲突、
    策略应用；`PullService` 取配置；
  - `rust/crates/aimail-store/src/{binding.rs,ledger.rs}`：`trust.policy`/domain 配置读取与台账；
  - `rust/crates/aimail-transport/src/service.rs`：`PullService` 构造参数/刷新配置；
  - 绑定/配置模型（`aimail-types`/`aimail-store`）与 CLIs；两 SDK 透传。
- **实现要点**：结果永不替代 selfcheck；`integrity` 永不权威；损坏 results 降级为缺失；
  策略读取顺序；Record 档不 drop 但仍审计；Off 档显式测试；迁移默认从 Off→Enforce 的影响评估。
- **验收**：
  1. `results.verified` + 本地 revoked ⇒ 拒 + `address-conflict`；
  2. `results.failed` + 本地 verified ⇒ 收 + `address-conflict`；
  3. results 缺失/损坏 ⇒ selfcheck；
  4. `integrity=pass` 时仍以本地 selfcheck 为准（网关 pass + 本地 fail ⇒ 本地拒；记录
     `integrity-claim`，不得记为通过）；
  5. 地址/域覆盖优先级正确；默认 Enforce；切换后行为可观测。
- **证据**：两种冲突样例、台账行、策略覆盖矩阵测试、M2 行为回归。
- **依赖**：M3.1（results 契约）。

### M3.3 `KeyEncryption` 锚 + 最小轮换（6 人日，多仓可并行）

- **产出**：X25519 密钥端口与存储、`RecipientKeyResolver` 实装、网关 `KeyEncryption` 锚
  签发/查询/轮换/撤销、迁移。
- **改动面（aimail）**：
  - `aimail-host/src/lib.rs`：`Keystore::agree`/`PublicKey` X25519、`EncryptionKeyRecord`、
    `RecipientKeyResolver` 新返回类型；
  - `aimail-store/src/keystore.rs`：`key-encryption` seed 生成/派生/权限/元数据、`agree`、
    `public`；`Binding` 历史 kid；`aimail-store` 的 nonce/ledger 相关；
  - `aimail-engine`：recipient resolver 实现（**chain-owner 锚 + Q33 公钥载荷** + 本地缓存）；
  - `aimail-tools`：发布/轮换/撤销命令（CLI）；
  - bindings/pysdk/tssdk 暴露（`agree`、状态、错误）。
- **改动面（gateway）**：
  - `storage.rs`：per-purpose `did_bindings` + 本地 legacy/载荷缓存（**不再把新锚写进
    `did_anchors`**）；与 M3.5 共用迁移；
  - `api/activation.rs`：可选 `enc_pub_b64`；**经 M3.0b anchor-client 在 chain-owner 签发
    KeyEncryption 锚**；issuer = controller DID；
  - `api/did.rs`：新增发布/撤销/按地址查询端点与 proof 校验；
  - `core/did.rs`：`KeyEncryption` preimage/payload_hash/key_algorithm 校验（32B）；
  - 【V4】chain-owner 记录的 `anchor_type`/`public_payload` 适配（Q31/Q33 已决）。
- **实现要点**：私钥不出设备；锚 preimage 用 `KeyEncryption-v1` 且逐字节与协议向量一致；
  `enc_pub_b64` 无 padding；轮换事务；老锚保留；签发权限（Q5）；issuer 可信；
  迁移可重入（含 M2 库升级）。
- **验收**：
  1. 轮换前后两封（旧邮件仍可解、新邮件用新公钥）；
  2. 无锚/锚 revoked/过期 ⇒ 发送 `kem_no_key`（不降级）；
  3. 查询按地址返回最新有效 + 历史；未知地址 404；
  4. 未授权/错误 issuer/错误 did 的发布被拒；旧锚验证历史仍可查；
  5. `did_bindings` 可同时存在 mail-signing 与 api-access 两行；
  6. **新锚只在 chain-owner**（网关本地无新权威锚）；SDK 经网关的链访问接口（内含 chain-sdk）读取 chain-owner 并核对 payload_hash；
     chain-owner 不可用 ⇒ `kem_no_key`/`chain_unavailable`（按场景，不伪造公钥）。
- **证据**：轮换前后邮件与锚记录、失败响应、迁移快照、权限拒绝用例。
- **依赖**：M3.0、M3.0b（锚写入 chain-owner）。**并行**：与 M3.1 不冲突。

### M3.3b 绑定/锚的最小轮换与手工撤销（4 人日）【V3 新增】

- **产出**：`did_bindings` 1:N（purpose 独立）的加新/切 primary/撤销；mail-signing 轮换联动
  EmailBinding 锚；EmailBinding 手工撤销与续期（过 DomainControl 闸门）；**最小审批/审计**
  （审批人≠申请者，运营策略可配）；统一审计与权限。
- **改动面（`aimail-gateway`）**：
  - `storage.rs`：`did_bindings` 轮换相关字段/唯一 primary 约束/审计；锚 `revoked`/`valid_until`
    操作**经 M3.0b anchor-client 转发 chain-owner**（本地仅迁移数据源）；与 M3.5 的
    api-access enroll 共用；
  - 新/扩 API（建议路径见 §4.11）：加新绑定、切 primary、撤销绑定、锚撤销/续期；
    权限校验：issuer/运营或所有者持钥证明；N16；写审计；
  - `api/activation.rs` / `api/did.rs`：mail-signing 轮换时新 EmailBinding 锚走 M3.6 闸门；
    撤销/续期写 chain-owner（Issuer 签名 + chain-owner audit）；
  - 与 M3.6.2 共用 EmailBinding 续期实现（避免两套校验）。
- **改动面（`aimail`）**：
  - 绑定/密钥命令（CLI 或 SDK 内部）：生成新 DID → 绑定/切换 → 旧记录保留；`did status` 展示；
  - 验证路径：旧锚/旧绑定仍可验旧邮件；`api-access` 旧绑定过渡后失效；
  - 不做自动传播（M4）。
- **实现要点**：只加不替换；同一 (address,purpose) 恰一 primary；撤销立即写库、下次查询生效；
  已撤销锚不可续活（续期只对未撤销锚有效）；所有操作审计 (who/why/at)；
  EmailBinding 撤销与 DomainControl 撤销互不替代。
- **验收（§7.1 I11–I13）**：
  1. mail-signing DID 轮换：新邮件用新 DID/新锚验证，旧邮件仍 verified；旧绑定/旧锚保留；
  2. api-access 轮换：新请求用新 DID，旧 DID 过渡期/撤销后失效；
  3. EmailBinding 手工撤销后下次查询 `anchor_revoked`；续期需 TXT 闸门；已撤销不可续活；
  4. 权限/审批：非 issuer/非所有者被拒；绑定变更按配置需审批（审批人≠申请者）；审计有记录；
     同一时刻仅一个 primary；
  5. M3 手工撤销不依赖链；不声称全局即时失效（M4）。
  6. 【V4】锚操作在 chain-owner 留下 audit；gateway 本地无新权威锚记录。
- **证据**：轮换前后两封邮件/两组请求、绑定与锚记录、撤销/续期响应、权限拒绝与审计日志。
- **依赖**：M3.0、M3.0b、M3.3；网关侧可与 M3.5 并行，SDK 侧等 M3.5.1 的绑定路径。

### M3.4 `sealed-v1`：向量 → 协议 → 四级 → 附件 → 收件 → 回执（18 人日）

分 4 个可独立合并的子步：

#### M3.4.0 向量与字节（3 人日，先做）

- 产出：`rust/crates/aimail-conformance/vectors/sealed_v1.json`（至少 2 个正向量：restricted 纯文本、
  restricted 带附件；加 confidential/secret 固定密钥样例与全部负例：槽篡改、密文改 1 字节、错 key、无槽、MAC 失败、
  降级、内签篡改、附件密文/明文不符、跨级别替换）；四级（`plain`/`restricted`/`confidential`/`secret`） 四级各一例；**sealed 附件包**
  （§4.2.7）正/负向量（bundle_hash、variant 切分、缺包/多包/截断、跨网关换 id/顺序仍可按
  hash 定位）。固定 seed/nonce 与 `bytes_hex` 期望。
- 注册 5 处：conformance vectors、`xtask` executor、`freeze.rs::VECTOR_FILES`、
  `tests/L0/pysdk/test_conformance_vectors.py`、`tssdk/.../conformance-vectors.test.ts`。
- 验收：`cargo xtask vectors && cargo xtask freeze` PASS；Rust/TS/Python 消费同一向量（三个
  语言的加密实现至少能校验固定向量）。**向量变更必须回到设计评审**。

#### M3.4.1 协议 crate（5 人日）

- `aimail-protocol::sealed`：封套类型、canonical JSON、`SealedLevel`、slot 封装/解包、body/
  attachment AEAD、**sealed 附件包编解码**（§4.2.7）、内/外 Content-v1（`enc=` 支持）、
  内签构建/验证、严格解析、错误到 `Reason` 映射；`x25519-dalek`/`hkdf`/`chacha20poly1305`/
  `rand_core` 依赖。
- `aimail-protocol::mail`：`content_v1_bytes` 支持 `ContentEncoding`（首行 `enc=`）；新增
  “原始字节哈希”入口（外层封套不做 `normalize_body`）；保持缺省字节与 M2 完全一致（N2）。
- `aimail-types`：`SecurityLevel`（四级（`plain`/`restricted`/`confidential`/`secret`））、`KemSlot`/封套契约字段与 serde 对齐、`did.enc`
  类型（如需要）；`BodyForm::Sealed` 运行时启用。
- 验收：单测覆盖 §4.2 全部字节与错误码；旧解析器遇 sealed 返回 `SealedUnsupported`；
  两个向量固定签名/密文字节。
- 证据：向量 PASS、内容投影字节 diff、加密/解密往返。

#### M3.4.2 发送管线（3 人日）

- `aimail-tools/src/send.rs`：`security_level` 参数、地址默认、plain 短路、recipient key 预检
  （任一失败 → `kem_no_key`，不上传任何附件）、先加密后上传（替换当前明文上传循环）、
  **每逻辑附件打成一个 sealed 附件包上传**（secret 的 N 个 variant 仍在包内，不增加网关附件数）、
  构造封套/内签/外签、外层 `DID-Signature` 带 `enc`、MIME/载荷标记；不得把网关本地附件 id
  写进封套（§4.2.3/§4.2.7）。
- `aimail-contract/tool-spec.json` 与生成的 Python/TS 工具 schema（仅增可选参数）；
  bindings/两 SDK 透传参数；地址默认配置面（CLI/绑定）。
- 验收：四级各发一封；restricted/confidential/secret 的密文数量与共享/逐人关系正确（confidential 两收件人正文密文不同、
  附件同；secret 附件密文不同）；无加密公钥时零上传/零发送；自身槽可读；`security_level` 不被
  静默忽略；老网关（无 sealed 能力）时给出明确失败而非发坏信（Q13）。
- 证据：发送日志/抓包（只见密文）、上传对象哈希、四级样例。

#### M3.4.3 收件管线与网关透传（4 人日）

- `aimail-engine`：sealed 收件编排（外签验 → 选槽 → 解包 → AEAD → 内签 → **按 payload 附件字节
  的 SHA-256 定位 sealed 附件包** → 校验 bundle_hash → 切自己的 variant → 解密/校验 →
  走原 verify/策略）；`sealed_unsupported`/`kem_no_slot`/`not_verifiable`/
  `downgrade` 语义；不展示密文为正文；不索引无槽/失败；`AIMAIL_STORE=sealed` 存储模式。
- `aimail-transport`/`aimail-store`：附件下载密文、哈希、本地存储/搜索边界、台账。
- `aimail-engine` 失败回执触发（M3.4.4 可独立）。
- 【Q13 能力闸门】**SDK 上报能力真值**（至少 `sealed-v1`）；网关记录
  `address_client_capabilities(address, capabilities, seen_at)`；sealed 邮件对能力缺失/未知的地址
  **只存不投**（不展示/不索引，回执照常触发），直到客户端上报能力；旧 M2 客户端视为不具备
  `sealed-v1`（不把密文当正文）；能力上报走原有激活/whoami/请求头，不新增长期共享秘密。
- 网关：`factory.rs`/`receiver.rs` 识别 `application/vnd.aimail.sealed-v1`（或 load 标记）、
  跳过 bodyproc/HTML 转换、保持字节；`records.rs` 输出 `did.enc`；入站不让
  `x-aimail-body-signed` 与 sealed 同用；日志预览对 sealed 禁用（避免 debug 预览密文/潜在明文）；
  JSON 导出/检索路径不吐 body 明文（按设计，网关对 sealed body 不解密，日志仅长度）。
- 验收：§4.2.6 全表；旧实现（feature off/未支持）`sealed_unsupported` 不展示；**能力缺失/未知
  地址的 sealed 只存不投**；MAC 改字节
  ⇒ `not_verifiable`；外签改字节 ⇒ `signature_invalid`；无槽只存不投不索引；收件后内签
  verified；附件替换失败；降级告警；网关上 bodyproc 不改写密文。
- 证据：两向量 + 四级样例 + 抓库/抓日志/抓包三处 canary 搜索（见 §7.5）+ 解封内签 verified。

#### M3.4.4 失败回执（1 人日）

- 实现 §4.7 的回执格式/限流/防环；测试（回执不引用原文、不回执回执、跨地址/无签名边界）。
- 验收：对端解不开（模拟无槽/旧实现）时发件人收到带原因与建议的回执；无环。

**依赖**：M3.0、M3.0b、M3.3、M3.4.0（KeyEncryption 锚/公钥载荷经 chain-sdk 锚读代理读取）。
**M3.4.2 依赖 M3.4.1**；
可先做协议与向量。

### M3.5 `httpsig` + 网关验签/nonce + DID 默认鉴权与 HMAC 退役条件（12 人日）【V2 扩界】

分 3 个子步：

#### M3.5.0 向量（1 人日）

- `httpsig_v1.json`：规范形字节（含空 body、带 query、raw path、大小写、特殊字符）、头解析/
  序列化、签名向量（固定 seed）、nonce 校验、重放/时间窗用例；与 sealed 一样注册 5 处。
- 验收：`cargo xtask vectors` PASS；Rust/TS/Python 消费一致。**规范形与 Q11 裁决一致**。

#### M3.5.1 SDK 请求身份与 DID 默认模型（5 人日）

- `aimail-protocol::httpsig`：规范形、头解析/渲染、nonce 生成、body hash、time 校验工具。
- `aimail-transport`：`signed_headers` 按 `auth_scheme` 选 DID/HMAC；**DID 为默认模型**：
  新地址绑定即生成/绑定 api-access DID 并直接走 DID；存量地址按四条件切换；
  `AIMAIL_AUTH=did|hmac|auto`（auto 默认优先 DID，能力不足才按地址回退）；每个请求生成 nonce/时间戳；
  `X-Aimail-Address`；DID 通道对所有端点（send/pending/ack/upload/attachments/SSE 建连）生效；
  能力探测（whoami/health 的 `did_auth`、`did_mode`、`sealed`）；`api-access` DID 生成/绑定；
  四条切换条件状态机与 `auth_scheme` 持久化；切换后停止发送 HMAC 头；**不再为切换后的地址保存/使用
  api_key**；上次成功记录（pull/ack/send）与退役就绪本地视图。
- `aimail-store`/`aimail-client`：`api-access` key 生成与 binding；SDK 拒绝用错用途钥匙签请求/
  邮件（`auth_scheme_mismatch` 或既有语义）；DID 请求不使用 API key。
- bindings/两 SDK 暴露状态与错误；不改变 `aimail_address` 参数。
- 验收：**新地址默认 DID 且不发 X-Api-\***；每请求 nonce 且通过；mail-signing DID 签 HTTP →
  网关 401；api-access 签邮件 → SDK 本地拒；存量未切地址 HMAC 仍可用；切换后 SDK 只发 DID、
  网关拒绝该地址 HMAC；`api_key` 撤销后 DID 可用；`AIMAIL_AUTH=did` 时全链路不出现 HMAC 头；
  SSE/pending/ack/upload 全部通过 DID 通道。
- 证据：请求抓包/头样例（DID 请求无 X-Api-*）、网关验签日志、用途/撤销/切换/新地址默认用例。

#### M3.5.2 网关验签/nonce/DID 默认/HMAC 退役/能力位（6 人日）

- `api/auth.rs`：在 `auth_layer` 识别 DID 头；按 §4.5 六步验签；错误码；合成 principal；
  不误用 HMAC；时间窗/用途/归属；HMAC 与 DID 按地址 scheme 共存；**切到 DID 的地址拒 HMAC
  （401 `auth_scheme_retired`）**；`[api] hmac_policy = "allow"|"reject-agent"` 全局开关
  （仅 agent/用户作用域；admin/operator/board 不受影响并明确记录）。
- `storage.rs`：`did_request_nonces` + 过期清理；`address_auth_scheme`（含 `switched_at`/
  `did_success_at`/`last_hmac_at`/`hmac_retired_at`）；`auth_metrics`；`did_bindings`
  per-purpose 迁移；agent 作用域 `api_keys` 撤销/秘密清除；`GET /api/v1/admin/auth/retirement`
  退役就绪报告（按地址条件、HMAC 计数、全局可退役判定）。
- `api/whoami.rs`/`monitor.rs`：能力位；`api/http.rs`：SSE/pending/ack/upload/send 的 DID 主体
  兼容；`api/activation.rs`：**新地址同时绑定 api-access DID（Q23）**、初始 scheme=did；
  `POST /api/v1/did/enroll`：存量地址的 api-access 绑定（地址作用域认证 + `GatewayAccess-v1`
  证明，或运营审批）；`api/http.rs` 路由与 admin 项目。
- 验收（§6.2 全项 + §7.1 I7–I10）：每请求 nonce；重放 409；mail-signing 签 HTTP 401；
  purpose 不符 401；旧 api_key 撤销后 DID 不受影响；**新地址默认 DID、网关库无该地址 HMAC 密钥**；
  存量未切地址 HMAC 可用；切后 HMAC 被拒（`auth_scheme_retired`）；归属 403；时间窗外 401；
  `reject-agent` 下 agent 作用域 HMAC 全拒、admin key 仍可用；退役报告字段正确。
- 证据：抓包、验签日志、重放/用途/撤销/切换用例、新地址无 HMAC 用例、**关掉 agent HMAC 的
  全链证据**、数据库快照扫描（§7.5）。

**依赖**：M3.0；schema 与 M3.3/M3.6 合并迁移。
**注意**：SSE 长连接、pending/ack 的主体映射是最容易回归的部分，需单列 L2/L3 用例。

### M3.5c 退役执行与运维作用域 DID（4 人日，条件触发）【V3 新增】

- **触发条件（Q22）**：所有活跃 agent 地址 `auth_scheme=did`；观察窗内 agent 作用域 HMAC=0；
  非 SDK 调用方已迁移或书面豁免；gateway 能返回 `auth_scheme_retired`；operator DID 可用。
- **产出**：operator DID 用于 admin/CLI/运维；**M3 采用 `did:web`（DNS 控制，不依赖链）**，
  链上 `DidDocument` 若要采用留 M4（ADR）；
  admin/operator 作用域迁移到 DID；删除 SDK 用户作用域 HMAC 请求构造、网关用户作用域
  `key_hash` 读取路径与 `AIMAIL_AUTH` 开关；`did status`/文档同步删旧表述。
- **改动面（`aimail`）**：`aimail-transport`/`aimail-auth` 删除用户作用域 HMAC 构造（保留
  `aimail-auth` 仅作隔离的算子/或删除）；CLI/运维接入 operator DID；bindings/两 SDK 删除
  HMAC 路径；契约删除旧开关说明。
- **改动面（`aimail-gateway`）**：admin/operator 认证改 DID；`api_keys` 用户作用域读取路径清除
  （表仅留审计/兼容行）；`AIMAIL_AUTH` 相关配置删除；board Bearer 是独立鉴权面，**不在本项内**
  （另行运维迁移，不算 M4 锚定）。
- **验收**：admin/CLI 用 operator DID 完成运维；agent 作用域无 HMAC 代码/路径；CI 全绿；
  旧 HMAC 请求（若仍发）401 `auth_scheme_retired`；退役报告全部满足。
- **不阻塞 M3 功能闭环代码出口**：若 30 天观察窗未结束，本项作为 **M3 后维护发布**（仍属 M3
  退役执行），**不得转移成 M4 任务**；功能验收仍要求 M3.5 的条件机制 + 演练通过。
- **依赖**：M3.5；operator DID 方案 ADR；观察窗。

### M3.6 `DomainControl` 锚 + DNS TXT 自动化（7 人日）【V2 新增】

分 4 个子步（均可独立合并）：

#### M3.6.0 域控锚与数据/API（2 人日）

- 改动面（`aimail-gateway`）：
  - `storage.rs`：`domain_control_anchors` 本地状态/TXT 指引表 + 迁移；**DomainControl 锚本身
    经 M3.0b anchor-client 写 chain-owner**（不在本地 `did_anchors` 建权威记录）；存量
    `system_domains` 回填任务；`EmailBinding` 续期 API 所需字段/方法；
  - 新模块（建议 `src/core/domain_control.rs`）：锚创建/复用、TXT 指引生成、状态机；
  - `api/http.rs` + 域管理 handler：域注册后自动在 chain-owner 建锚并返回
    `anchor_id/txt_name/txt_value`；
    `POST /api/v1/admin/domains/:domain/verify`；`GET /api/v1/admin/domains/:domain/status`；
  - `core/did.rs` / anchor 写入统一入口：使用 `domain_control_preimage`/`payload_hash`（不改字节），
    issuer = 网关 controller DID（与 chain-owner 参与者一致）；
  - `config.rs`：`[did] domain_control`（enforce/warn/off 仅过渡用）、`[did.dns]` servers/timeout。
- 实现要点：域级共享锚（不按 system 重复）；幂等创建（chain-owner 侧）；锚到期/撤销状态；
  不改 preimage；`revoked`/`valid_until` 以 chain-owner 锚记录为准（本地存镜像/状态）。
- 验收：域注册返回可用的 TXT 指引；同域多 system 共享 anchor_id；重复注册不重复建锚；
  迁移可重入；issuer 不由 Host 推导。

#### M3.6.1 DNS TXT 查询与复核（2 人日）

- 改动面：复用/封装 `hickory-resolver`（`src/core/server.rs` 的 resolver 构造；支持自定义 nameserver）；
  后台复核 worker（周期 1h 可配）；`last_checked_at/last_error/state` 落库；查询函数的可注入测试接口。
- 实现要点（§4.9）：`_email-verification.<domain>` TXT 精确匹配 `ev-anchor=chain:<anchor_id>`；
  多条 TXT/CNAME 语义；域名规范化；超时 1.5s、重试、负缓存；DNS 失败与“无记录”分开；
  写前新鲜查询；后台刷新；不下发/不泄露内部错误细节（管理面可见）。
- 验收：mock/本地 DNS 服务器可返回正确/错误/超时；状态机 `unverified→verified→unverified`；
  域名易主（改 TXT）后下一次复核失败；不误把 NXDOMAIN 当通过。

#### M3.6.2 写入闸门、续期与存量迁移（2 人日）

- 改动面：`api/activation.rs` 激活前校验；`EmailBinding` **在 chain-owner 写/续期**统一入口校验（Q20）；
  续期端点/流程（复用现有锚更新能力或新增 `renew`）；存量域回填与运营告警；错误码透传。
- 实现要点：缺锚/缺 TXT/不匹配 ⇒ 拒绝写入 `domain_control_required`（带 TXT 指引）；
  DNS 不可用 ⇒ 明确可重试错误（建议 `domain_control_unavailable`，Q21）；**不得先绑后补**；
  写前新鲜查询；续期需重新验证；旧 EmailBinding 在 `valid_until` 内继续有效（M3 不做自动撤销）。
- 验收（D 矩阵见 §7.1）：新地址激活缺 TXT 被拒且无新锚行；正确 TXT 后成功；错 anchor_id 被拒；
  DNS 超时被拒且不静默放行；存量域无 TXT 时旧地址继续收信、新地址/续期被拒；
  域名 TXT 变更后续期被拒且旧锚按 valid_until 仍有效；续期成功需新鲜 TXT。
- 证据：TXT 查询日志、拒绝响应（含错误码/指引）、DB 状态、迁移前后快照。

#### M3.6.3 通道/状态与测试收口（1 人日）

- 改动面：`did status` 域控字段（随 M3.7）、错误码 contract、SDK/两语言错误文案；文档。
- 验收：SDK 激活遇 `domain_control_required` 给出可执行提示（不要静默重试）；
  管理面状态与锚记录一致；错误码进 contract 测试。
- **依赖**：M3.0、M3.0b（DomainControl 锚写 chain-owner）；可与 M3.3/M3.4 并行。**阻塞**
  “新地址上线”的验收。

### M3.7 `did status` 扩展（3 人日）

- 产出：本地只读诊断（CLI + FFI 导出；**不是**新 agent 工具，待 Q16）；JSON 字段 contract；
  含域控状态、auth_scheme/HMAC 退役就绪字段、**`gateway.mode`/`recipient_binding`/
  `last_integrity` 与 chain-owner anchor_source**。
- 改动面：`aimail-tools`（新子命令/诊断实现）、`aimail-store`/`aimail-engine`（状态汇总）、
  bindings/pysdk/tssdk 导出；`docs` 字段说明。
- 验收：字段与 `auth_scheme`/域控/锚记录一致；无 seed/私钥/共享秘密（自动 redaction 测试）；
  不可用/离线时明确报错而非伪造状态。
- 证据：脱敏输出样例、contract 测试、秘密扫描 0 命中。
- **依赖**：M3.3–M3.6。

### M3.8 证据、L2/L3、发布（9 人日）

- **L0**：全部向量（sealed/httpsig/四级/**附件包**）、Rust/TS/Python 单测、DNS mock/网关域控单测、
  网关 transparent/verified/trusted 与 `recipient_binding` 单测、**chain-owner 接入/锚记录适配/权限单测**、
  boundary ratchet 只减不增、gateway `cargo test` 全绿、协议版本 freeze。
- **L2**：五宿主 + PI-Desktop；quick 必过；full 含 s9；openclaw 按 Q10 单跑/serial；
  新增 M3 阶段（建议 s10 sealed restricted+附件、s11 DID 默认鉴权、**s12 关闭 agent HMAC 后重跑**、
  **s13 trusted/`recipient_binding` 下 SDK 判决一致**）
  在 full 中验证，稳定后进 quick；域控闸门用网关集成/激活用例覆盖；**L2 fixture 必须拉起
  chain-owner 服务并完成 gateway 参与者/锚类型 bootstrap**。
- **L3（Q8 已决：至少一条最小矩阵）**：至少覆盖加密跨语言、DID 请求鉴权、**DID-only/HMAC-off 的跨进程流程**、
  **trusted 跨网关复算/篡改**、verified 归因、无槽/降级、附件包；证据不得只看网关日志
  （要有 SDK 台账与接收方状态）。
- **安全证据**：三处无明文（§7.5）、库快照无冒充材料、重放/用途/伪造 vc、降级/无槽、
  **TXT 缺/错被拒与域名易主**、**HMAC 退役就绪报告与拒绝码**、**transparent/verified/trusted 篡改/结果矩阵**、
  **轮换/手工撤销前后验证**、**chain-owner 为锚权威（gateway 本地无新锚记录、非 Issuer 被拒、
  chain-owner audit/快照、停机不误拒）**。
- **发布**：**chain-owner `v0.2.0`（v5 目标；centralized 后端 + import/alias/public_payload；
  不把 M4 chain 后端算入）**、chain-sdk `v0.2.0`、gateway `v1.2.0`、npm `0.8.0`、PyPI `0.6.0`、
  PI-Desktop 同步；更新
  `tests/env/pins.env`（`GATEWAY_VERSION` 与 sha256，**并记录 chain-owner/chain-sdk 版本/commit**）；
  release note 写兼容矩阵、**域名 TXT
  上线步骤、DID 默认/HMAC 退役截止时间、chain-owner onboarding 步骤**与“集中式锚定/锚在
  chain-owner”声明；各仓分别打 `M3` tag（与发布 tag 分开）。
- **验收**：CI 门禁全绿；证据目录 `tests/evidence/l2/m3-YYYYMMDD/` 完整可复跑；发布资产与
  pins 一致；M2 回归无红。
- **依赖**：全部。

---

## 6. 执行步骤（按阶段，含检查点）

| 阶段 | 周 | 内容 | 退出检查点（必须过） |
|---|---|---|---|
| P0 评审与冻结 | W0 | 评审会拍板 **Q1–Q33**；ADR；contract-lock；协议规范同步；**原 M3/M4 设计边界修订**；向量骨架；迁移框架；版本 pin 决策 | Q 表签字；`cargo xtask freeze` 含新向量；M2 库可迁移；接口契约（results/sealed/httpsig/DomainControl/HMAC 退役/trusted/附件包/chain-owner 锚源）冻结 |
| **P0a SDK 规范验证与冻结** | W0–W1 | **M3.0a：三 SDK 契约 V1–V5 验证、golden fixtures、G8/G9 安全负例、版本/依赖矩阵；通过才冻结** | **`aimail-m3-sdk-spec-validation.md` V1–V5 证据齐全；三仓契约/版本一致；冻结签字** |
| **P0b 锚服务接入** | W1–W2 | **M3.0b chain-owner/chain-sdk 接入（含 G8/G9 A）、参与者/链客户端、SDK 经网关读锚、旧锚 import/alias** | **gateway Issuer 能在 chain-owner 建/读/撤销三类锚；attested 读通过；domain 负例通过；SDK 经网关的 chain-sdk 接口读取 chain-owner；新锚不在网关；M2 旧锚有迁移路径** |
| P1 入口闭环 | W2–W3 | M3.1 网关 verified；M3.2 SDK 交叉校验/Enforce 默认（锚查询经网关 chain-sdk 读 chain-owner） | verified 不回归；伪造 vc 只标记不拒；冲突以 SDK 为准；results 被 SDK 正确解析 |
| P1b 入口完整性 | W4–W5 | **M3.1b trusted + recipient_binding**（依赖 M3.4.0 向量） | **transparent/verified/trusted 结果矩阵通过；integrity=pass/fail/delegated 正确；完整性拒收默认关且过归因；recipient_binding 三档** |
| P2 密钥与私密起点 | W3–W4 | M3.3 锚/轮换；**M3.3b 绑定/锚轮换与撤销（网关侧）**；M3.4.0 向量；M3.4.1 协议；**M3.6 DomainControl/DNS 并行** | 轮换前后旧信可解；向量三方通过（含附件包）；协议单测覆盖 §4.2；**缺 TXT 被拒、正确 TXT 放行** |
| P3 私密闭环 | W4–W5 | M3.4.2 发送、M3.4.3 收件/网关、M3.4.4 回执 | 四级各一例；无槽/降级/无公钥/失败回执；三处无明文；老实现拒收 |
| P4 身份闭环 | W4–W6 | M3.5.0 向量、M3.5.1 SDK、M3.5.2 网关；**新地址默认 DID、存量切换、HMAC 退役开关**；M3.3b SDK 侧完成轮换 | 重放/用途/归属/撤销；能力探测；SSE 全通道；**新地址无 HMAC key、关掉 agent HMAC 后全链通过、退役报告正确；轮换后旧信可验** |
| P4b 退役执行 | W6–W8 | **M3.5c（条件触发）**：operator DID、admin/operator 迁移、HMAC 代码删除 | 条件报告全真；非 SDK 调用方迁移/豁免；删除后 CI 全绿；观察窗未结束则转 M3 后维护（不进 M4） |
| P5 诊断与收口 | W6–W7 | M3.7 did status；安全演练；**域控存量回填/域名易主演练** | 快照/抓包/日志扫描；redaction；DB 迁移回滚演练；**TXT 闸门不放行例外** |
| P6 证据与发布 | W9–W10 | L0/L2（/L3）、证据包、发布、tag | 出口判据 §7 全绿；pins 更新；release note（含 TXT 步骤/HMAC 截止日/mode 配置/附件包）；`M3` tag |

**执行纪律**

- 每个 M3.x 独立小 PR/提交；不建 M3 长期分支；`M3` tag 不覆盖 `M2`。
- 向量先于实现；向量改动需重新评审（不是“为了绿改判据”）。
- 默认切换（Enforce、verified、sealed 能力、DID 默认、HMAC 拒绝、DomainControl 强制）放最后，
  带 feature flag/地址级灰度；M3.1 只加字段不切默认；M3.1b 的 trusted **不是默认**，
  `reject_on_integrity_fail=false`、`recipient_binding=off`；M3.5/M3.6 的强制开关在各自最后 PR 才切；
  **域控强制只作用于新写入/续期**，存量 `EmailBinding` 在 `valid_until` 内自然过渡（Q20）。
- 每周检查点：向量 PASS、单测数、L2 quick、未决 Q；未决项不阻塞的建议值写入 ADR 并标记“临时裁决”。

---

## 7. 验收标准与证据

### 7.1 出口判据 → 任务 → 测试 → 证据

**锚服务（V4，chain-owner 独立锚权威）**

| # | 判据 | 任务 | 测试/证据 |
|---|---|---|---|
| A1 | **锚记录只在 chain-owner**：新 `EmailBinding`/`DomainControl`/`KeyEncryption` 记录出现在 chain-owner DB/audit；网关 `did_anchors` 无新权威记录 | M3.0b | chain-owner DB/snapshot + gateway DB 对比 |
| A2 | **网关以 Issuer 参与者提交**：能创建/读取/撤销三类锚（`KeyEncryption` 一等变体）；非 Issuer/错误签名被 403/401；不暴露用户私钥 | M3.0b/M3.3/M3.6 | 权限负例 + chain-owner audit + 配置检查 |
| A3 | **SDK 经网关的链访问接口（内含 chain-sdk）读取（网关再访问独立锚服务）**：`AnchorResolver`/`RecipientKeyResolver` 经网关的 chain-sdk 接口读取、不直接访问链；记录 adapter 正确映射 `anchor_type`/`issuer_did`/`valid_until`/`public_payload`；来源/allowlist 校验；旧 M2 锚由 chain-owner import/alias | M3.0b/M3.1/M3.3/M3.4 | SDK 台账、锚来源抓包、旧/新锚混合用例 |
| A4 | **chain-owner 不可用**：verified/trusted 读侧 `chain_unavailable`（收+标记，不 550）；SDK 标记；锚写入/轮换/续期失败不放宽 | M3.0b/M3.1 | 停机/超时用例 + 响应记录 |
| A5 | **旧锚迁移**：旧锚由 chain-owner import/alias 后旧邮件仍可验；新邮件/新锚不再引用网关生成 ID；不设网关运行时回退 | M3.0b（Q30 已决） | 迁移前后验证、旧 `vc` 用例、alias 审计 |
| A6 | **信任边界**：chain-owner DB/审计不含用户签名/加密私钥或共享 HMAC 秘密；chain-owner 运营方集中治理；网关无锚权威；对外材料符合 §1.4 | M3.0b/M3.8 | DB 扫描 + 权限演练 + 发布说明核对 |
| A7 | **chain-owner 版本/类型/handshake**：锚类型注册成功；版本矩阵（chain-owner/chain-sdk/did-sdk）互操作测试通过；onboarding 可复跑 | M3.0/M3.0b | 版本矩阵测试、bootstrap 记录、失败用例 |
| A8 | **KeyEncryption 公钥载荷（Q33 已决）**：chain-sdk `AnchorRecord.public_payload` 经 chain-sdk 读代理提供；chain-owner 存储/返回；SDK 用 payload_hash 核对，负例（篡改/缺失）失败，不走网关独占数据 | M3.0b/M3.3 | 载荷获取/校验用例 + 伪造 payload 失败 |
| A9【V7，G8=A】 | 网关代理的锚读带 chain-owner attestation；SDK 验证证明；无证明/篡改/重放的响应被拒；网关无法伪造锚记录 | M3.0b | 证明验证/篡改/重放负例 |
| A10【V7，G9=A】 | chain-owner 对 EmailBinding/DomainControl/KeyEncryption 的 typed subject 校验 `authorized_domains`；越域提交被拒 | M3.0b | 越域负例 + chain-owner audit |
| A11【V7】 | **通用访问规则**：用户侧 SDK 对锚/证明/KeyEncryption 公钥/链 DID/参与方/撤销/事件/跨网关/`did status` 链路字段均只经网关 chain-sdk 接口；SDK 无 `chain_owner_url`、无直接 chain-owner/链调用 | M3.0b/M3.2/M3.7 | 依赖/配置扫描 + 路径抓包/台账 + 负例 |

**私密（设计 §6.1）**

| # | 判据 | 任务 | 测试/证据 |
|---|---|---|---|
| P1 | A→B sealed：网关库/日志/抓包（以及 chain-owner 库/日志）无正文与附件明文 | M3.4.2/3/M3.0b | canary 扫描（§7.5）；DB/日志/pcap |
| P2 | B 解封后内签 verified；替换一个密文字节 ⇒ 解封或外签失败，不得投递为“通过” | M3.4.1/3 | 向量负例；篡改单测 |
| P3 | 附件加密上传、解密后哈希匹配；替换任一段失败 | M3.4.2/3 | 附件向量/集成 |
| P4 | 收件人无槽 ⇒ `kem_no_slot`、不投 LLM、不索引 | M3.4.3 | 台账 + 搜索索引检查 |
| P5 | 老实现遇 sealed-v1 ⇒ `sealed_unsupported` 且不展示正文 | M3.4.1/3（+Q13） | 旧解析器/能力闸门用例 |
| P6 | 发件人可读自己发过的 sealed（self slot） | M3.4.2 | 发送方拉回/解封 |
| P7 | 对端声明 sealed 却收明文 ⇒ 降级告警（严格拒） | M3.4.3 | downgrade 用例 |
| P8 | 四级各一例：plain 明文；restricted 共享；confidential 正文逐人不同；secret 附件也逐人 | M3.4.2 | 四级样例（密文数量/字节 diff） |
| P9 | 选密级但无加密公钥 ⇒ `kem_no_key`，且没有任何明文发出 | M3.3/4.2 | 失败响应 + 上传/发送抓包为空 |
| P10 | 对端解不开 ⇒ 发件人收到自动回执（含原因与建议） | M3.4.4 | 回执样例 + 防环 |
| P11 | 两向量 + 解封后内签 verified；本地存储/搜索边界；外签失败拒绝 | M3.4.0/1/3 | L0 向量；AIMAIL_STORE 用例 |
| P12【V5】 | **Q13 能力闸门**：SDK 上报能力真值；能力缺失/未知地址的 sealed 只存不投、不展示；旧 M2 客户端不会把密文当正文 | M3.4.3 | 能力上报/闸门用例 + 旧客户端行为 |

**身份（设计 §6.2）**

| # | 判据 | 任务 | 测试/证据 |
|---|---|---|---|
| I1 | 每个 DID 请求带 nonce；重放 ⇒ 409 `replay_detected` | M3.5.1/2 | 抓包 + 重放用例 |
| I2 | 用 mail-signing 钥匙签 HTTP ⇒ 401（purpose 不匹配） | M3.5.1/2 | 负例 |
| I3 | 用 api-access 钥匙签邮件 ⇒ SDK 侧拒签 | M3.5.1 | 本地拒签用例 |
| I4 | 网关 DB 快照无可冒充该地址的材料 | M3.5.2 | 快照扫描 + 渗透演练 |
| I5 | 旧 api_key 撤销后 DID 通道不受影响 | M3.5.1/2 | 撤销次序用例 |
| I6 | 过渡期：未切地址 HMAC 仍可用；切后该地址 HMAC 被拒 | M3.5.1/2 | 迁移矩阵 |
| I7 | 归属/时间窗/用途/未绑定错误码可归因 | M3.5.2 | 401/403 用例 |
| I8【V2】 | **新地址默认 DID**：绑定 api-access DID，网关/库中无 agent HMAC key；SDK 不发 `X-Api-*` | M3.5.1/2 | 新地址端到端 + 库快照 |
| I9【V2】 | **HMAC 退役条件可执行**：按地址 `auth_scheme_retired`、全局 `reject-agent` 生效；admin/operator 不受影响；就绪报告正确 | M3.5.2 | 开关/报告/负例 |
| I10【V2】 | **关掉 agent HMAC 后**五宿主（+PI）发信/拉取/ack/上传/SSE 全通；旧 SDK 收到可归因 401 | M3.5/7/M3.8 | HMAC-off L2/L3 运行 |
| I11【V3】 | **mail-signing 轮换**：新邮件用新 DID/锚，旧邮件仍 verified；旧绑定/旧锚保留验证历史 | M3.3b | 轮换前后两封 + 锚记录 |
| I12【V3】 | **api-access 轮换/撤销**：旧 DID 过渡后失效；非授权撤销被拒；仅一个 primary | M3.5/M3.3b | 请求矩阵 + 审计 |
| I13【V3】 | **手工撤销/续期**：EmailBinding 撤销下次查询生效；续期过 TXT 闸门；已撤销不可续活；M3 不声称全局即时 | M3.3b/M3.6 | 撤销/续期/失败样例 |
| I14【V3】 | **退役执行条件化**：条件满足后 M3.5c 完成 operator DID/admin 迁移/HMAC 删除；不转 M4；条件未满足有明确未决项 | M3.5c | 条件报告 + 删除后 CI + 维护发布记录 |

**信任入口（设计 §6.3）**

| # | 判据 | 任务 | 测试/证据 |
|---|---|---|---|
| E1 | verified 只在“锚定失败 + 归因通过”时 550；其余放行 | M3.1 | 归因矩阵；SMTP 抓包 |
| E2 | SDK 与网关结论冲突以 SDK 为准，台账有 `address-conflict` | M3.2 | 正反两冲突 |
| E3 | `results.integrity=delegated` 不被任何代码路径读作通过 | M3.1/2 | 静态检查 + 单测（`is_authoritative_for_integrity`） |
| E4 | 伪造 `vc` 的邮件不被拒收只标记 | M3.1 | 用例/抓包 |
| E5 | results 缺失/坏格式走 selfcheck | M3.2 | 负例 |
| E6【V3】 | **trusted 复算准确**：plain 明文与 sealed 外层各一例，网关复算结果与 SDK 自算一致；篡改正文/封套/附件包 ⇒ `integrity=fail` | M3.1b | 同一封在三种模式下的结果矩阵 + 篡改矩阵 |
| E7【V3】 | **trusted 拒收门禁**：完整性 fail 默认投递；开启开关后只有归因通过才 550；头被改 ⇒ 只标记 | M3.1b | 配置两态用例 + SMTP 响应 |
| E8【V3】 | **不可计算不冒充通过**：头损坏/did 不支持 ⇒ `integrity=delegated`；锚不可用只影响 address 结果 | M3.1b | 负例 + 结果样例 |
| E9【V3】 | **transparent 语义**：无结果头、不拒收、外部结果头仍剥、sealed 仍不透明透传 | M3.1/M3.1b | transparent 回归用例 |
| E10【V3】 | **SDK 不采信 `integrity=pass`**：网关 pass + 本地 selfcheck fail ⇒ 本地拒；无 `integrity` 免检路径 | M3.2/M3.1b | 冲突用例 + 台账 |
| E11【V3】 | **trusted 跨网关**：远端锚不可用时内容复算仍正确；地址 unknown 不改变 integrity | M3.1b | 跨网关/远端锚用例 |
| E12【V3】 | **`recipient_binding` 三档**：off 不检查；signal 记 `envelope_mismatch`、不拒；strict 仅封闭域开启并 550；Bcc/转发边界文档化 | M3.1b | 三档用例 + 文档 |
| E13【V3】 | **sealed 附件可移植**：跨网关/id 重排仍按 `bundle_hash` 定位；secret 逻辑附件数不膨胀；附件包正负例 | M3.4.0/1/2/3 | 附件包向量 + 跨网关用例 |

**域控（V2 新增，源自原 M4 §6.1 的“缺 DomainControl TXT 时绑定被拒”）**

| # | 判据 | 任务 | 测试/证据 |
|---|---|---|---|
| D1 | 缺 TXT 时**新写/续 `EmailBinding` 被拒**（`domain_control_required`），无新锚行 | M3.6.2 | 激活/续期拒绝响应 + DB |
| D2 | TXT 指向错误 anchor_id/域名被改 ⇒ 同样被拒 | M3.6.2 | 负例 |
| D3 | DNS 超时/SERVFAIL ⇒ 明确可重试错误且**不放行**，不误判为通过 | M3.6.1/2 | mock DNS 用例 |
| D4 | 正确 TXT ⇒ 写/续成功；**写前新鲜查询**（不靠陈旧缓存） | M3.6.1/2 | 查询日志时间戳 |
| D5 | 存量域无 TXT：旧 EmailBinding 在 `valid_until` 内继续可验证/收信；新地址/续期被拒 | M3.6.2（Q20） | 存量回填用例 |
| D6 | 域名易主/TXT 变更 ⇒ 后台标记未验证、后续续期失败；旧锚按 `valid_until` 仍有效（不自动撤销，M4 做） | M3.6.1/2 | 状态机 + 用例 |
| D7 | 同域多 system 共享锚；多网关可各发一条 TXT（各自 anchor_id 精确匹配） | M3.6.0/1 | 集成用例 |
| D8【V4】 | **DomainControl 锚在 chain-owner**（不在网关）；TXT 指向 chain-owner 的 `0x…` 锚 ID；网关以 Issuer 写入，非 Issuer 被拒 | M3.0b/M3.6 | chain-owner DB/audit + 权限负例 |

### 7.2 L0（每次 PR/CI 必过）

- `cargo test`（rust 全 crate）、`cargo xtask vectors`、`cargo xtask freeze`、`xtask gen --check`；
- TS（vitest）与 Python（pytest）全部，含新向量的三方消费；L0 增新向量注册 5 处；
- gateway `cargo test`（lib+bin）、fmt/clippy；CI 矩阵不变；
- 【V6】命名契约：配置/API/协议/诊断只接受 `transparent`/`verified`/`trusted` 与
  `plain`/`restricted`/`confidential`/`secret`；输入 a/b/c 或 C0–C3 必须拒绝
  或由显式迁移层转换并告警，不能静默通过；输出不得再出现旧代号。
- 【V2】域控：DNS mock/本地 DNS 服务器测试（正确/错误/超时/易主/多 TXT）、写入闸门与续期单测；
- 【V3】网关：transparent/verified/trusted 结果矩阵（同一封 plain/sealed 三模式）、篡改矩阵、`integrity-source`、
  `recipient_binding` 三档、`envelope_mismatch`、trusted 不解密/不读内签的断言；
- 【V4】chain-owner 接入：wiremock/真实服务测试锚记录适配、参与者/Issuer 权限、锚类型注册、
  chain-owner 超时/404/403/409、旧锚 import/alias；chain-owner 仓自身 `cargo test`（若改）；
  **G8 attestation 验证/nonce/篡改/重放与 G9 domain 负例**。
- 边界：`check-core-boundary.py` 只减不增；`check-contract-single-source.py` 等既有脚本；
- 新增：secret-scan 测试（`did status`/日志/台账不含 seed/私钥）；M2 回归用例全绿。

### 7.3 L2（宿主矩阵）

- 五宿主 + PI-Desktop；quick（s1–s4+neg）必过；full（含 s9）按发布节奏；
- openclaw 按 **Q10**：四宿主矩阵 + openclaw 单跑（或 `--serial`）；不得用固定 sleep 换绿；
- M3 新增（建议）：`s10` sealed restricted + 1 附件 + 内签验证；`s11` **新地址默认 DID + 存量切换**；
  `s12` **`hmac_policy=reject-agent` 下重跑宿主链路**（证明退役就绪）；
  `s13` **trusted / recipient_binding 配置下的入站结果与 SDK 判决一致**（同一封在三种模式下
  SDK 结论不变）；
  附件/无槽/降级可放 full；阶段加入前先在评审定资源预算；
- 【V4】**L2 fixture 必须启动 chain-owner（集中式服务）并完成 gateway 参与者/锚类型 bootstrap**；
  宿主链路经 chain-owner 读写锚；chain-owner 停机/重启场景在证据中单列。
- PI-Desktop：gate 重跑，版本随 SDK；证据含 `.piplug` 哈希。

### 7.4 L3（Q8 已决：M3 至少一条最小矩阵）

- 真机/跨进程覆盖：加密跨语言（Rust↔Python↔Node 互发互解）、DID 请求鉴权（重放/用途/撤销）、
  **DID-only/HMAC-off 全链**、verified 归因（真实 SMTP）、无槽/降级/失败回执；
- 【V3】trusted 真实 SMTP 篡改/跨网关复算、`recipient_binding` 边界、附件包跨网关、手工轮换/撤销；
- 【V4】**chain-owner 跨进程锚读写/迁移**：gateway Issuer 写锚、SDK 经网关的链访问接口（内含 chain-sdk）读取、chain-owner 审计；
  M2 旧锚 import/alias 后仍可验；chain-owner 重启/不可用降级；非 Issuer 拒绝；
- 断言不能只看网关日志：必须读 SDK 台账、接收方解封结果、附件哈希；
- 证据目录与 L2 同结构；不把“L3 未跑”写成“通过”。

### 7.5 安全证据做法（必须可复跑）

1. **唯一 canary**：正文里放随机 canary A，附件里放随机 canary B（不要放 Subject，避免与
   明文元数据口径混淆）。发送后：
   - 网关 SQLite（含 WAL/journal）全文 grep A/B = 0；
   - 网关日志（含 debug 级别重新打开后的本地复跑）grep = 0（注意 `records.rs` 的 80 字符
     preview 与 `factory.rs` 的 decoded_preview 是已知泄漏面，必须修）；
   - 抓包：本地环回/非 TLS 测试网关抓客户端↔网关字节，grep A/B = 0；TLS 环境记录“未解密，
     以网关进程内导出代替”并说明；
   - 网关附件目录与 `pending_deliveries` payload grep = 0。
   - 【V4】**chain-owner 的 DB/snapshot/audit/日志** grep A/B = 0（它只应看到锚 hash/元数据，
     不应收到正文或附件密文之外的明文；若实现把附件/正文转给它，视为越界）。
2. **库快照无冒充材料**：切到 DID 的地址，导出 DB + 配置（**不含**外部 seal/admin 密钥）后：
   - 不能还原该地址的 HMAC 共享密钥、不能签出被网关接受为 HMAC 的请求；
   - `api_keys` 中该地址无活跃 secret 材料；私钥/seed 不在库内；
   - 渗透演练：以快照为起点尝试冒充（记录尝试与结果），并展示未切地址时 HMAC 仍是预期可用
     （证明是过渡态而非“忘了改”）。
   - 【V2】**退役就绪证据**：切到 DID 的地址/新地址的 agent 作用域 `api_keys` 无活跃 secret；
     `reject-agent` 下 HMAC 请求一律 401 `auth_scheme_retired`；admin/operator 作用域行为不受
     影响（单独记录）；就绪报告与真实库状态一致。
3. **重放/用途/伪造 vc**：见 §7.1 I1/I2/I5、E4；证据含请求抓包与网关响应码。
4. **降级/无槽**：构造对端声明 sealed 的明文信与无槽密文信，展示告警/不投递/不索引。
5. **本地搜索/存储**：`AIMAIL_STORE=sealed` 下 index 不含明文（或禁用）；默认模式含 FTS 正常；
   索引文件权限 0600。
6. **域控【V2】**：记录 TXT 查询 name/value/时间与结果（mock DNS 可重放）；缺/错/超时三种拒绝
   响应；域名易主后的状态与旧锚有效期；避免把“TXT 未解析”记成“已验证”。
7. **入口模式/完整性【V3】**：同一封在三种模式下的结果矩阵；plain/sealed 篡改（正文/封套/附件包/
   头）；`integrity=delegated` 的触发路径；`recipient_binding` 三档；证明 trusted 不调用解密/
   不读内签；transparent 无结果头；SDK 不依赖 mode。
8. **生命周期【V3】**：轮换前后两封/两组请求的验证结果；手工撤销/续期的权限与生效时间；
   `did status`/审计里的 primary/旧记录；附件包按 hash 跨网关定位。
9. **锚权威【V4/V7】**：chain-owner DB/snapshot/audit 中的锚记录 vs gateway DB（新锚不得在网关）；
   网关 Issuer 权限负例（非 Issuer/错误签名）；chain-owner 库不含用户私钥/共享秘密；
   chain-owner 不可用时 `chain_unavailable`/写入失败；旧锚 import/alias；**G8 attestation
   验证/nonce/篡改/重放、G9 越域/空授权负例**。

### 7.6 发布门禁

- **chain-owner 先发版/打 tag**（或冻结已发布版本），gateway 再出 staging tag 联调，再正式
  `v1.2.0`；aimail SDK 与 gateway 分别发版；
- `tests/env/pins.env` 更新 `GATEWAY_VERSION` 与四个资产 sha256；`check-version-consistency.sh`；
- release note 必含：新能力位/字段兼容矩阵、四级（`plain`/`restricted`/`confidential`/`secret`） 语义与无前向保密声明、集中式锚定声明、
  **锚记录在独立 chain-owner（不在网关）的信任说明、chain-owner onboarding/参与者/锚类型步骤、
  chain-owner 版本矩阵**、
  **域名 TXT 上线步骤与角色责任**、**DID 默认与 HMAC 退役时间表/回滚方式**、
  **transparent/verified/trusted 的运营配置与 trusted 默认不拒收**、**recipient_binding=strict 的 Bcc/转发边界**、
  **sealed 附件包格式与限额口径、轮换/撤销步骤**、
  已知限制（老客户端、M2 Off 客户端、L3 范围、admin/operator HMAC 归 M3.5c 条件触发）；
- 打 `M3` tag（不覆盖 `M2`），发布 tag 另记。

---

## 8. 风险与回滚

| 风险 | 触发/影响 | 缓解/回滚 |
|---|---|---|
| 旧已发布客户端把封套当正文显示 | 网关升级了但客户端未更新；Off/Record 模式 | Q13 能力闸门（SDK 报能力，网关对缺能力地址只存不投）；feature flag；发布说明强提示升级 |
| 【V4】chain-owner 未注册锚类型/网关参与者权限错 | anchor 写入 409/403，激活/轮换全失败 | M3.0b onboarding 脚本 + 启动自检（health/权限/类型）；预发环境验证；失败时显式错误，不落本地假锚 |
| 【V4】chain-owner 单实例 SQLite/无 HA | M3 服务停机/单点故障；M4 才做 HA | M3 运维部署/备份/健康检查/告警；读侧降级 `chain_unavailable`，写侧显式失败；不宣称高可用；M4 HA |
| 【V4】旧 M2 锚/旧 vc 迁移断裂 | 新锚 ID/记录形状与旧网关不同；旧邮件不可验 | Q30 已决 chain-owner import/alias；迁移前后回归；alias 审计；新邮件/新锚只写 chain-owner |
| 【V4】chain-owner 记录/接口版本漂移 | chain-owner v0.1.0 用 chain-sdk v0.1.1/did-sdk v0.2.1；本仓/网关版本不同 | M3.0 冻结矩阵 + 互操作测试；wire adapter 独立；发布前确认兼容；不把 ABI 当等价 |
| 【V7】网关锚读被篡改/重放（G8） | SDK→网关→chain-owner 路径中，当前读响应未签名；网关可改结果 | owner 已选 A：chain-owner attestation（nonce）+ gateway 透传 + SDK 验签；无证明/篡改/重放拒绝；M3.0a 负例验证 |
| 【V7】Issuer 越域提交锚（G9） | chain-owner create_anchor 只用 role/type，authorized_domains 未参与 | owner 已选 A：typed subject + domain 校验；越域 403；M3.0a 负例验证；记录 issuer 声明限制 |
| 【V6】aimail SDK 未含 did-sdk（D4） | SDK 目标层级与当前 keyvault-only 依赖不一致 | M3.0 先定依赖策略；若选升级，做一次依赖/接口迁移并跑互操作测试 |
| 【V4】KeyEncryption 公钥载荷无权威存储 | chain-owner AnchorRecord 只有 payload_hash；SDK 加密需要 enc_pub | **Q33 已决**：chain-sdk `AnchorRecord.public_payload` + chain-owner 存储/返回；SDK 用 payload_hash 核对；不走网关独占数据 |
| 【V4】把 chain-owner 信任根说成网关或已去中心化 | 对外口径错，责任边界模糊 | §1.4 口径；发布说明列明 gateway=Issuer 提交方、chain-owner=中心化锚权威；M4 才更新链口径 |
| confidential/secret 外签语义回归 | 外签覆盖封套而非逐密文，若实现成逐人签名会破坏统一校验 | 向量先冻结（§4.2.3）；代码评审检查 `bh` 计算；L0 向量锁字节 |
| Enforce 默认误伤 | 现有 M2 在 Off/Record 配置下突然拒信 | 先接策略管道、再灰度按地址/域切；保留 `Off`；发版前 dry-run |
| 【V3】trusted 复算误判/被绕过 | 网关 MIME 解析改写换行/编码导致误 fail；或只看网关日志未验内容；或 SDK 误信 integrity=pass | 用原始字节、同一 `aimail-protocol`；篡改矩阵；默认不拒收；mode=transparent 回滚；SDK 永远 selfcheck；证据同时有网关结果与 SDK 自算 |
| 【V3】`recipient_binding=strict` 误伤/拒绝服务面 | Bcc、转发、别名、头被改导致 550 | 默认 off；仅封闭域显式开启；比较集合/边界文档化；signal 先观察；不要求归因的取舍写入评审（Q27）；可回退 signal/off |
| 【V3】sealed 附件包兼容/限额 | 旧版本不解包；secret 包体积膨胀；网关附件数/大小限额 | 包格式版本化并进向量；逻辑附件数不膨胀；大小限额语义不变；跨网关按 bundle_hash；超限显式失败而非截断 |
| 【V3】轮换/撤销误操作 | 一次切错 primary/撤错锚导致旧信不可验或通道中断 | 只加不替换；先切新 primary 再撤旧；权限与审计；Q28；演练；回滚=重新签发（旧锚若已撤不可续活） |
| 【V3】trusted 性能 | 大附件/高并发哈希与签名验证拖慢入站 | 流式哈希、不解析正文、不解密；设超时/指标；压测；必要时只对 sealed/可配开关 |
| DB 迁移失败 | v1 库启动拒绝或数据丢失 | 迁移框架+备份+可重入+回滚脚本；用 M2 真实快照演练 |
| nonce 表膨胀/写放大 | SSE 每连接 + pending/ack 每请求 | TTL 600s 清理；索引；先验签后写；压测；必要时分库/内存窗口（设计 §4.5 可选优化） |
| 主体映射回归 | DID 请求无 ApiKeyRecord，handler 行为变化 | 合成 principal 单列测试；L2/L3 全链路（send/pending/ack/SSE/upload） |
| 远端锚查询 SSRF/慢 | vc 指向任意 origin | 只允许 allowlist；HTTPS；超时/大小/负缓存；不可用 → chain_unavailable 不拒 |
| issuer 变更破坏历史锚 | 改用配置 issuer 后历史 preimage 失配 | 历史锚保留存储 issuer；新签发才用新 issuer；迁移前审计已有锚 |
| 【V2】DNS 不可用/投毒导致域控误判 | 解析器超时、劫持、缓存陈旧；误把未验证当已验证 | 写入前强制新鲜查询；失败拒绝写入且不缓存为 verified；独立 nameserver 配置；记录原始解析结果；可选 DNSSEC；监控失败率；Q21 |
| 【V2】存量域迁移卡住新地址 | 现有域没有 DomainControl 锚/TXT，启用强制后新增/续期全被拒 | Q20 的过渡策略：新写入/续期强制、旧 `EmailBinding` 自然到期；回填任务自动建锚并输出 TXT 指引；运营提前公告；必要时仅对明确域名白名单延后（有截止日） |
| 【V2】域名易主/TXT 变更窗口 | 旧锚在 `valid_until` 内仍有效；M3 不自动撤销 | 缩短 DomainControl/EmailBinding 有效期需评审；后台复核 + 告警；撤销传播与全局即时失效在 M4（§11） |
| 【V2】HMAC 退役断掉老客户端 | 只懂 HMAC 的已发布 SDK/脚本在切 DID 或全局拒绝后失败 | 四条件切换；先升级宿主；旧地址保留过渡；按地址灰度；`auth_scheme_retired` 可归因；回滚=重新签发新 key（不复用旧秘密）；release note 截止日 |
| 【V2】API key 清除后无法回滚 | 为满足“快照无材料”清掉秘密，切回 HMAC 需新 key | 回滚流程明确为“重新签发”；提前演练；不允许从备份恢复旧 key；把回滚成本写进运营手册 |
| 【V2】新地址默认 DID 的首跳依赖 | 网关能力位/API-access 绑定/网络异常导致新地址无法首次连接 | 能力探测 + 明确错误（`did_unavailable`/`did_unbound`）；激活时一次性绑定；仍保留受控的 HMAC 引导开关（Q23） |
| 【V7】范围扩张压缩 M3 质量 | 103 人日 + M3.0a 规范验证 + G8/G9 A + 域控/DNS/迁移/信任/生命周期/能力闸门/L3，测试资源不足 | 关键路径优先（M3.0a 验证→M3.0b chain-owner/chain-sdk、M3.4 私密、M3.5 身份、M3.6 域控、M3.1b 完整性）；L3 取最小矩阵；若资源不足优先砍额外 L3 覆盖而非安全证据；里程碑估算见 §0.4 |
| keyvault 无 X25519 导致错误选型 | 尝试改 did-sdk，牵连三仓 | 明确在 aimail-protocol 自持（Q2）；不 fork keyvault-core |
| 封套/附件放大量超预算 | secret 大附件 × 人数 | 发送前体积/耗时提示并需确认；沿用附件上限；惰性解密（设计 §7 回滚） |
| 回执循环/垃圾 | 多路径触发 | 回执标记防环、按 (from,msg) 限流、仅对可发送地址、无签名不发 |
| L2 openclaw 资源 | 五宿主并发 full 已知拖慢（M2 限制） | 维持 M2 拆分证据；单跑/serial；不把 LLM 402/超时当链路缺陷 |
| 文档/代码漂移（results 字符串 vs 对象等） | 联调时炸 | M3.0 contract-lock 正名；向量与脚本强制 |

**回滚开关**（设计 §7）：sealed 开关关闭（新邮件回明文+内签，旧密文仍可解）；附件惰性解密；
DID 鉴权延迟时该地址回退 `hmac`；verified/trusted 误伤切 `mode=transparent`（或关闭
`reject_on_integrity_fail`、`recipient_binding` 回 off/signal）；密钥发布错误撤销该
`KeyEncryption` 锚并重发（期间该地址发不了密文）；轮换误操作按 §4.11 重新签发，旧锚已撤销不可续活。
【V4】**chain-owner 故障不退回“网关持有锚”**：读侧 `chain_unavailable`（收+标记），写侧显式
失败；恢复用 chain-owner 的备份/snapshot（不是 gateway 本地表）；旧 M2 锚由 chain-owner import/alias 承接，
不得变成新的锚权威。

---

## 9. 评审确认清单

> v7 已对 U1–U13（§2.6）及 Q1–Q33 给出规划侧答案；G8/G9 已选 A；D4 待选方案。
> 本表用于评审签字确认与变更追踪；规范冻结按 M3.0a 验证门。
> Q1–Q10 对应交接文档原编号；Q11 起为本次核对新增。ADR 文件放 `docs/adr/`（M3.0 新建）。
> 表中与 §2.6 冲突的旧“建议”文字，以 §2.6/v7 及 §3.5 决议为准。

| # | 决定 | 建议 | 影响/阻塞 |
|---|---|---|---|
| Q1 | 协议版本是否 0.1→0.2 | **保持 mailproto/anchorproto 0.1**；新增 sealed 0.1、httpsig 0.1；ABI 1.20→1.21；破坏性语义出现才升 0.2 | 冻结、兼容矩阵、发版 |
| Q2 | sealed 原语归属与版本化 | **在 `aimail-protocol` 自实现**（x25519-dalek/hkdf/chacha20poly1305），不改 keyvault-core；网关不解密不新增依赖 | 依赖/向量/跨语言 |
| Q3 | 四级（`plain`/`restricted`/`confidential`/`secret`） 字节布局与共享/逐人定义 | 采用 §4.2（bundle=K_body‖att_seed；restricted/confidential/secret 共享规则；规范 JSON；raw 字节哈希） | 封套、附件、槽、体积 |
| Q4 | 地址默认密级与逐封覆盖 API | 默认 plain；`send_mail` 增可选 `security_level`；地址配置/CLI 设默认；无 auto；plain 不查能力；restricted–secret 无钥即失败 | 工具面、兼容 |
| Q5 | KeyEncryption 锚签发/轮换/撤销权限与端点 | 地址作用域认证 + primary mail-signing DID proof；激活可选带 enc_pub；公开只读查询；轮换=新锚+旧 revoked+保留历史；issuer 用配置 | 网关 schema/发行流程 |
| Q6 | verified 归因边界与拒收码 | 仅锚失败且归因通过 550；其余收+标记；source 不可用/不可归因/多 From 不拒；issuer 用锚记录；跨网关锚用 allowlist | MTA 行为/结果契约 |
| Q7 | DID 鉴权存储与 TTL；过渡/退役 | nonce 全请求、TTL 600s、SQLite 表、**验签后原子入表**；鉴权方案按地址表；HMAC 仅过渡；新地址默认 DID；切后默认拒 HMAC；度量按日聚合 | 网关 DB/性能/迁移 |
| Q8 | 是否跑 L3 | **v5 已决：至少一条最小矩阵**（加密跨语言、DID 鉴权、verified 模式、无槽/降级，含 chain-owner 锚路径），不要求全量 | 出口证据/时间 |
| Q9 | 宿主覆盖 | 五宿主 + PI-Desktop 全量；quick 每 PR、full 按节奏；新增 s10/s11 | L2 矩阵 |
| Q10 | openclaw 并发 full | 维持“四宿主矩阵 + openclaw 单跑/serial”；不在产品代码修 | 证据口径 |
| Q11 | httpsig 规范形与头 | 采用 §4.5：`AIMail-HttpSig-v1` + address 行进签名；头 `X-Aimail-Did/Address/Timestamp/Nonce/Signature`；废弃协议规范 §7.2 的 `AIMail-Request-v1`；同步文档 | 阻塞 M3.5 向量/实现 |
| Q12 | 外签覆盖对象与封套字段；inner 签名是否密文内 | **外签覆盖整份封套原始字节**；外层 `Content-v1` 附件行 0；内签/明文哈希放密文内；封套字段 §4.2.3；`KemSlot`/`AuthScheme` serde 对齐 | 阻塞 M3.4/M3.3 契约 |
| Q13 | 已发布 M2 客户端的 sealed 兼容闸门 | **v5 已决：纳入 M3**：SDK 报能力、网关记录 `address_client_capabilities`；sealed 对能力缺失/未知地址**只存不投、不展示**；已计 M3.4 能力闸门 | 安全出口/范围 |
| Q14 | issuer 可信来源与远端锚查询 | issuer 用配置 `[issuer]`（= chain-owner 参与者 controller DID，不再 Host 动态）；历史锚保留存储 issuer；锚源为网关的 chain-sdk 接口（网关再访问 chain-owner；allowlist/超时/缓存；SDK 不直接访问链）；旧锚由 chain-owner import/alias | M3.0b/M3.1/M3.3/审计 |
| Q15 | `results` 载荷契约 | 字符串（`DID-Auth-Results` 头值语法）且必须含 `result/integrity/address`；只对有签名记录；`result` 在 verified 模式下=address；SDK 用 `parse_entry_results` | 阻塞 M3.1/M3.2 |
| Q16 | `did status` 表面 | 本地 CLI + FFI 只读诊断，不新增 agent 工具；M2 D-8 的“取消”重新评估 | 用户面/工具 spec |
| Q17 | `AIMAIL_STORE=sealed` 下的搜索 | 禁用明文 FTS（或显式解锁后临时建）；默认模式明文 FTS 不变；索引权限 0600 | 隐私边界 |
| Q18 | 失败回执的协议/防环 | SDK 发起 plain 已签名系统回执（标记头、限流、不回执回执）；老实现不触发（已知限制） | 用户面/范围 |
| Q19 | 类型字段与 serde 命名 | `KemSlot` 用 v1 字段（`to/kid/epk/n/wk`）或兼容别名；`AuthScheme` 线格式 `hmac`/`did`（保留 `did-signature` 别名）；`AuthScheme` 进 binding | 契约/迁移 |
| **Q20**【V2】 | DomainControl 强制时点与存量迁移 | **新写/续 EmailBinding 从启用日强制 TXT**；存量 `EmailBinding` 在 `valid_until` 内自然过渡；回填任务自动建锚并输出 TXT 指引；M3.6 增最小续期 API；给运营提前公告期。若要求存量立即强制，需另定公告/补录窗口 | 阻塞 M3.6 验收/上线节奏 |
| **Q21**【V2】 | DNS TXT 语义与不可用处理 | TXT 精确匹配 `ev-anchor=chain:<anchor_id>`（多种/多网关可并存）；写前**新鲜**查询，展示用 1h 缓存；解析失败新增 `domain_control_unavailable` 且**拒绝写入**（不静默放行）；DNSSEC 不强制、记录 resolver 配置 | 阻塞 M3.6 实现 |
| **Q22**【V2/V3】 | HMAC 退役范围/时点/30 天观察 | M3 交 **SDK/agent 用户作用域**的 DID 正式模型、新地址默认 DID、四条件切换、按地址+全局 `[api] hmac_policy`；30 天观察窗是生产放量门槛（M3 必交机制+演练+可配置窗口；若要求真实 30 天计入 M3 出口，则 M3 顺延）；**admin/operator 迁移、operator DID、代码物理删除归 M3.5c 条件触发（M3 后维护也属 M3），不转 M4**；board Bearer 独立迁移 | 阻塞 M3.5/M3.5c 范围与出口定义 |
| **Q23**【V2】 | 新地址/新网关的鉴权默认与回退 | 新网关+新 SDK：激活即绑 api-access DID，`auth_scheme=did`，**不新发 agent HMAC key**；旧网关（无 `did_auth`）时 SDK 按旧机制回退并告警；DID 可用时不得再生成长期 HMAC key | 阻塞 M3.5 兼容矩阵 |
| **Q24**【V2】 | M4 锚定范围（§11 清单）确认 | 以三核心锚（EmailBinding/DomainControl/KeyEncryption）上链 + 迁移 + 撤销传播 + 发行方准入为主；`IssuedVc`/`GatewayAccess`/`DidDocument`/`Delegation`/`OrgMembership`/`Warrant` 按需立项（需 ADR），不默认扩 M4 | 影响 M4 排期，不阻塞 M3 代码 |
| **Q25**【V2】 | DomainControl 锚有效期与续期 | `DomainControl` 与 `EmailBinding` 默认 1 年有效；续期必须重新通过 TXT 与闸门；到期前/到期后行为与撤销权限（运营）定稿 | 影响 M3.6 续期与 M4 迁移 |
| **Q26**【V3】 | trusted 的结果/归因/拒收 | `result` 组合规则按 §4.10；`integrity-source=gateway`；不可计算用 `delegated`；完整性拒收默认关、开启也必须过归因；SDK 永不采信 `integrity=pass`；锚不可用不影响 integrity | 阻塞 M3.1b/M3.2 |
| **Q27**【V3】 | `recipient_binding` 三档语义 | 比较信封 RCPT 与头 To∪Cc（Bcc 不参与）；strict 仅封闭域显式开启并接受 Bcc/转发误伤；signal 记 `envelope_mismatch`（建议 AcceptFlag）；独立于 mode | 阻塞 M3.1b |
| **Q28**【V3】 | 最小轮换/手工撤销范围与权限 | `did_bindings` 1:N + purpose、mail-signing/api-access 轮换、EmailBinding 撤销/续期、DomainControl/KeyEncryption 撤销；issuer/运营或所有者证明；只加不替换、下次查询生效；自动/全局传播留 M4 | 阻塞 M3.3b/M3.6 |
| **Q29**【V3】 | sealed 附件包与限额 | 采用 §4.2.7 附件包（内容寻址、一个逻辑附件一个 MIME 附件）；bundle_hash/ct_hash；附件数量按逻辑附件、大小按包字节；跨网关不依赖附件 id | 阻塞 M3.4 向量/实现（替代 v2 的 `ref` 设计） |
| **Q30**【V4/V5/V7】 | 锚源/读路径与 M2 存量锚迁移 | **v7**：chain-owner 为唯一锚权威；网关只以 Issuer 参与写锚；SDK 经网关的 chain-sdk 访问接口读取，网关再访问 chain-owner；SDK 不直接访问链；`vc@origin` 指网关锚源；旧锚由 chain-owner import/alias 承接，网关无本地运行时回退。**G8 读证明已选 A**（attestation + nonce） | M3.0b/M3.1/M3.3/M3.4/M3.6 |
| **Q31**【V4/V5】 | chain-owner 锚类型/参与者 onboarding/版本 | **v5 已决**：chain-sdk 补 `KeyEncryption` 一等变体；root 注册三类锚类型；注册 gateway 为 Issuer 参与者；冻结版本线 did-sdk 0.3.0→chain-sdk v0.2.0→chain-owner v0.2.0；bootstrap 可复跑 | M3.0b/M3.3 |
| **Q32**【V4/V5】 | M4 chain-owner 链升级的信任路径 | **v5 已决**：M4 把 chain-owner 后端换真实链/HA/去中心化治理；链读必须可验证（chain-sdk Chain/读证明/直连）；gateway/SDK 接口优先不变；额外锚类型逐项 ADR | 影响 M4 设计与排期 |
| **Q33**【V4/V5】 | `KeyEncryption` 公钥载荷的存放/读取 | **v5 已决**：chain-sdk 增 `AnchorRecord.public_payload`，chain-owner 存储/返回，KeyEncryption 存 `enc_pub_b64`；SDK 用 payload_hash 核对；不走网关独占数据 | M3.0b/M3.3/M3.4 |

**V7 开放/确认项**：

- **G8 锚读证明（已选 A）**：网关可拒服务、不可篡改/重放；chain-owner attestation + nonce；
  M3.0b 实现，M3.0a 必须通过篡改/重放负例。
- **G9 domain 校验（已选 A）**：typed subject + `authorized_domains`；subject 为 issuer 声明；
  M3.0b 实现，M3.0a 必须通过越域负例。
- **D4 did-sdk 依赖（待选）**：aimail 目前只依赖 keyvault-core，未含 did-sdk crate；证据见
  §3.5 与对齐文档，S1/S2/S3 待 owner 方案。

**评审动作**：会前各自读 §2/§4；会上逐项过 Q 表并指定负责人；决议写入 ADR（含“为什么”
与回退）；未决项设截止日与默认建议；评审通过后把本文状态改为“已批准”，作为 M3 唯一执行
基线（与 handoff/设计冲突时以本计划 + ADR 为准，并回头修订 handoff）。

---

## 10. 附录

### A. 改动面文件索引（按改动概率）

**aimail**

| 路径 | M3 关注 |
|---|---|
| `docs/aimail-m3-sdk-layer-alignment.md` + `docs/aimail-m3-sdk-spec-validation.md` | 【V7】三 SDK 分层审计、版本线、G8/G9=A、D4 证据与规范冻结验证门 |
| `rust/crates/aimail-protocol/src/lib.rs` | ContentEncoding/parse/render；enc 首行 |
| `rust/crates/aimail-protocol/src/mail.rs` | content_v1 编码参数/raw hash、七行、header extra、base64url |
| `rust/crates/aimail-protocol/src/{sealed.rs,httpsig.rs}`（新） | 封套/KEM/内外签/httpsig 规范形、**sealed 附件包编解码** |
| `rust/crates/aimail-protocol/src/anchor.rs` | KeyEncryption preimage（已有，勿改字节） |
| `rust/crates/aimail-types/src/lib.rs` | SecurityLevel、KemSlot/serde、AuthScheme、CapabilitySet、Reason（含 EnvelopeMismatch）、VerdictPolicy、Binding |
| `rust/crates/aimail-host/src/lib.rs` | Keystore agree/public、RecipientKeyResolver、EncryptionKeyRecord |
| `rust/crates/aimail-store/src/{keystore.rs,binding.rs,ledger.rs,search.rs}` | X25519 seed、轮换历史、策略/记录、搜索边界 |
| `rust/crates/aimail-transport/src/{service.rs,lib.rs,http.rs}` | signed_headers、httpsig、capability、PullService、EntryResults；`chain_owner_url`/anchor_sources |
| `rust/crates/aimail-engine/src/{verify.rs,delivery.rs}` + 新 anchor adapter | results 地址冲突 + integrity 只记录、sealed 收件/附件包编排、策略、**网关的 chain-sdk 锚读接口（再访问独立锚服务）与记录适配** |
| `rust/crates/aimail-tools/src/{send.rs,lifecycle.rs,address.rs}` + 新诊断 | 密级、预检、先加密上传（附件包）、内/外签、回执、轮换/撤销、did status |
| `rust/crates/aimail-contract/src/lib.rs`、`tool-spec.json` | 版本常量、错误码、能力位、工具可选参数 |
| `rust/bindings/aimail-py`、`aimail-node` | 新能力/字段/诊断导出 |
| `tssdk/packages/agent-aimail/src/{com,tools,hosts}`、`pysdk/aimail/{com,tools}` | 透传参数/能力/状态/错误 |
| `tests/L0`、`tests/L2`、`tests/L3`、`tests/evidence/l2/m3-*` | 门禁与证据 |
| `rust/crates/aimail-conformance/vectors/`、`rust/xtask/src/{main.rs,freeze.rs}` | 向量注册/冻结 |

**aimail-gateway**

| 路径 | M3 关注 |
|---|---|
| `src/core/smtp/receiver.rs` | address hook、strip results、550 唯一分支 |
| `src/core/email/{records.rs,factory.rs,bodyproc.rs}` | results、did.enc、sealed 不透传 bodyproc、日志预览 |
| `src/core/did.rs` | 邮件头解析/归因、KeyEncryption preimage/hash、**DomainControl 锚创建/校验** |
| `src/core/integrity.rs`（新） | **trusted 外签复算（plain/sealed 外层）、附件包 hash、结果组合、`recipient_binding`** |
| `src/core/api/{activation.rs,did.rs,auth.rs,files.rs,http.rs,whoami.rs,monitor.rs}` | 锚/绑定/nonce/httpsig/能力/上传下载/payload、**api-access enroll、HMAC 退役报告** |
| `src/core/domain_control.rs`（新）、`src/core/scheduler/*` | **DomainControl 状态机、TXT 复核 worker、写入闸门** |
| `src/core/storage.rs` | 迁移框架、did_bindings/did_anchors、nonces、auth_scheme、metrics、**domain_control_anchors** |
| `src/core/config.rs`、`config.toml.example` | `[did]`（含 mode/reject_on_integrity_fail/recipient_binding）/`[did.dns]`/`[issuer]`/`[api] hmac_policy` |
| `src/core/api/http.rs` 域管理路由 | **域注册自动建锚 + TXT 指引/verify/status + EmailBinding 续期** |
| `src/core/email/records.rs` 的 `to_webhook_payload` | 新结果与 enc 一处覆盖 push/pull/SSE |
| **【V4】`src/core/anchor_client.rs`（新）** | **chain-sdk Centralized Issuer 写锚/读锚、锚记录适配、chain-owner 错误/降级** |
| **【V4】服务级 chain-account/participant-did 配置与密钥管理** | gateway 参与者身份、keyvault/0600、bootstrap 检查 |

**chain-owner【V4】**

| 路径 | M3 关注 |
|---|---|
| `services/centralized-chain/src/{api.rs,state.rs,auth.rs}` | 锚 API（已有）与三类锚类型注册/权限；无协议改动；参与方 onboarding |
| `services/centralized-chain/src/{config.rs,db.rs}` | genesis/参与者配置、SQLite/审计/快照；M3 单实例可用 |
| `scripts/`、`configs/` | **M3：gateway Issuer 参与者 + 锚类型 bootstrap 脚本/样例**（Q31） |
| `crates/chain-owner-sdk` | root 治理接口复用（注册参与者/锚类型）；不新增业务协议 |

**chain-sdk / did-sdk**

- **did-sdk/keyvault-core**：M3 不改代码；补 tag/冻结 rev；chain-owner 的 did-sdk v0.2.1 与
  aimail 0.3.0 做互操作测试（F18）。
- **chain-sdk**：M3 网关使用 `CentralizedChainSdk` Issuer；chain-owner v0.2.0 用同一 chain-sdk v0.2.0；
  Q31 已决：补 `KeyEncryption` 一等变体 + `public_payload`、版本/测试/pin 一并更新；**M4 才补 Chain 后端**。

### B. 命令速查（工作目录约定）

```bash
# aimail 根
cd rust && cargo test && cargo xtask vectors && cargo xtask freeze
cd rust && cargo xtask gen --check           # 工具/命名生成物
bash tests/L0/run.sh                          # 本地 L0
# L2（docker/bash5）与 L3 按 tests/L2、tests/L3/GATE.md 的既有入口
# 网关
cd ../aimail-gateway && cargo test && cargo fmt --check && cargo clippy --all-targets
# chain-owner（M3 独立服务；启动/健康/测试）
cd ../chain-owner && cargo test --locked --workspace --all-features
# 启动 centralized-state-service 并按 bootstrap 注册 gateway 参与者与三类锚类型
# 发版后
#   更新 tests/env/pins.env 的 GATEWAY_VERSION 与四个 sha256
#   运行 ./check-version-consistency.sh
```

### C. 证据目录约定

```text
tests/evidence/l2/m3-YYYYMMDD/
  l0/                 # 向量/单测/边界结果摘要
  mode-b/             # 归因矩阵、SMTP 抓包/拒绝码、results 样例
  sealed/             # 两向量、四级样例、抓库/抓日志/抓包 canary 扫描、附件、无槽/降级/回执
  httpsig/            # 抓包、验签日志、重放/用途/撤销/DID 默认与迁移、库快照扫描
  domain-control/     # TXT 查询日志、缺/错/超时拒绝、域名易主、存量回填
  auth-retirement/    # 新地址默认 DID、HMAC-off 全链、退役就绪报告、旧 SDK 401
  entrance-modes/     # 三种入口模式结果矩阵、plain/sealed 篡改、recipient_binding 三档
  lifecycle/          # 轮换/撤销/续期前后验证、附件包跨网关
  chain-owner/        # 锚权威 DB/snapshot/audit、Issuer 权限、类型注册、停机降级、旧锚迁移
  l2/                 # 五宿主 + PI-Desktop、quick/full 计数与 openclaw 口径
  l3/                 # 若 Q8=是
  release/            # 版本、资产 sha256、release note 快照
```

### D. 定义（避免评审歧义）

- **“外签”**：`DID-Signature` 头 + 外层 `Content-v1 enc=sealed-v1` 的七行签名；覆盖封套字节。
- **“内签”**：嵌在密文内层 wrapper 的 `DID-Signature`；覆盖明文 `Content-v1`。
- **“槽”**：`sealed-v1` 封套里每收件人一个 KEM 槽（含发件人自己），`kid` 指向 `KeyEncryption` 锚。
- **“归因”**：address 中仅用头字段重建七行并验签，证明发件人真的声称过该锚；不读正文。
- **“结果头”**：`DID-Auth-Results`；载荷中以字符串 `results` 出现，`integrity=delegated` 永不权威。
- **“共享/逐人”**：restricted 全部共享；confidential 正文逐人、附件共享；secret 正文与附件均逐人；均无前向保密。
- **“集中式”【V4 修正】**：锚记录由**独立 chain-owner 的 centralized-chain-service** 持有；
  网关只是 `Issuer` 提交方；M3 的信任根仍是 chain-owner 运营方，不提供去信任服务商的保证。
- **“chain-owner”**：`chain-owner` 仓（`centralized-chain-service` + `chain-owner-sdk`），M3 的
  锚/参与者/审计权威服务；M4 才把其后端换成真实链。**“gateway 锚权威”是错误说法**。
- **“Issuer 参与者”**：chain-owner 中注册的参与者（`controller_did` ↔ `operator` SS58 ↔
  `chain_role`），网关以自己的 Issuer 参与者身份提交 `EmailBinding`/`DomainControl`/`KeyEncryption` 锚。

---

## 11. M4 锚定反向清单（按扩界后的 M3 反推）【V2/V3/V4】

> 口径：M4 只做“把信任根从 chain-owner 中心化服务换成真实链 + 链上治理/HA”，
> **不改字节契约/数据布局**。M3 已经把锚权威放进独立 chain-owner 的
> `centralized-chain-service`；M4 不是“让网关直接读链”，而是**把 chain-owner 的后端从
> centralized 服务升级为链后端（chain-sdk Chain/chain-owner-sdk Chain），并补链上治理/HA**；
> gateway/SDK 与 chain-owner 的接口尽量稳定。本节扣除 M3 已交付项后列出 M4 剩余项。

### 11.1 原 M4 与扩界后的归属对照

| 原 M4 项 | 现归属 | M4 还剩什么 |
|---|---|---|
| **锚记录归属/链访问点**（原假设：网关持有锚；M4 网关直连链节点） | **M3：独立 chain-owner centralized-chain-service 持有锚**；网关是 Issuer 提交方；SDK 经网关的链访问接口（内含 chain-sdk）读取 chain-owner | **M4：把 chain-owner 后端换成真实链**（chain-sdk Chain/chain-owner-sdk Chain；不再以 centralized 进程为信任根）、补最终性/读证明/HA；gateway/SDK 的锚接口优先不变 |
| `DomainControl` + DNS TXT 自动化 | **M3.6**：锚签发、TXT 解析、写入闸门、续期 | **把 DomainControl 锚读写迁到链上**、链上 issuer 准入、链上撤销/续期、存量锚迁移；DNS 验证逻辑仍复用 M3 |
| HMAC 全量退役（含 operator DID） | **M3.5**：DID 默认、按地址/全局退役条件、`reject-agent`、就绪报告；**M3.5c**：operator DID、admin/operator 迁移、代码物理删除（条件触发，M3 后维护也属 M3） | **M4 不做**；board Bearer 是独立鉴权面，另行运维迁移 |
| chain-owner 链后端/去中心化锚定/撤销传播/发行方准入 | 未变，仍在 M4（由 chain-owner 后端实现） | 见 §11.2（核心） |
| trusted 完整性、`recipient_binding` | **已前移 M3（M3.1b）**；功能闭环不留给链里程碑 | **M4 不重做**；链源切换后只做回归，结果语义/配置不变 |
| 前向保密棘轮 / 群组重新封装 | 排除（未设计） | 明确报 `sealed_unsupported`，不纳入 M4 必做 |

### 11.2 M4 必须实现的锚定（核心清单）

| # | 锚定/能力 | 为什么必须等 M4 | M4 要做什么 | 依赖的 M3 产物 | M4 出口证据 |
|---|---|---|---|---|---|
| A1 | **chain-owner 链后端与信任根切换（核心）** | M3 的锚源是 chain-owner `centralized-chain-service`；M4 要把 chain-owner 后端换成真实链并补最终性/读证明/HA；gateway/SDK 与 chain-owner 接口保持稳定（Q32） | 完成 chain-sdk Chain/链节点/轻客户端、chain-owner-sdk Chain 与 chain-owner 的链后端；最终性处理、300s 正缓存/60s 负缓存、撤销绕过缓存、1.5s 硬超时、读证明或直连校验；不可用 ⇒ `chain_unavailable`（收+标记，不拒）；chain-owner 多实例/HA；镜像是链索引不是唯一信任源 | M3 的 chain-owner 服务/接口、锚记录契约、gateway/SDK anchor client、版本矩阵 | **chain-owner 的 centralized DB 不再被当信任根**时仍能验（链/证明）；链停摆不中断投递；恢复自动接上；HA/缓存/超时指标 |
| A2 | **`EmailBinding` 上链** | M3 已把 EmailBinding 写在 chain-owner centralized；M4 要让该锚由真实链背书/可验证 | 经 chain-owner 链后端在链上 create/read/renew/revoke `EmailBinding`；写前仍由 gateway 执行 M3 的 DomainControl TXT 闸门；`issuer_did` 语义不变（进 preimage）；`chain_role`/`Issuer` 准入；撤销即时全球生效；存量 chain-owner 锚迁移与 `anchor_id` 兼容 | M3 的 EmailBinding 签发/续期（chain-owner）、TXT 闸门、payload_hash | `anchor-revoke` 后首次查询即失效；非 Issuer 提交被拒；缺 TXT 仍拒写；旧地址可验证 |
| A3 | **`DomainControl` 上链** | DNS 自动化已在 M3；DomainControl 锚已在 chain-owner centralized；M4 让锚由链背书 | 经 chain-owner 链后端在链上创建/续期/撤销；`chain_role` 发行准入；TXT 值指向**链上** anchor_id（M3 的 TXT 校验逻辑复用；若 ID 变化需迁移公告）；域名易主后的链上失效/迁移；存量 DomainControl 锚迁移 | M3.6 锚创建/验证/状态机；M3.0b chain-owner 接入 | 链上 DomainControl 锚被 TXT 精确引用；缺 TXT 的绑定仍被拒；撤销传播即时 |
| A4 | **`KeyEncryption` 上链** | M3 已在 chain-sdk 补一等 `KeyEncryption` 类型与 `public_payload`，锚/载荷在 chain-owner centralized；M4 让公钥锚由链背书 | chain-owner 链后端 create/read/rotate/revoke；公钥载荷与锚的链上存储/证明（Q32）；轮换后旧锚保留、新邮用新钥、旧邮仍可解；SDK RecipientKeyResolver 继续经 chain-sdk 读代理（或链验证）；存量迁移 | M3.3/M3.0b 的密钥轮换/锚/载荷、chain-owner 服务 | 轮换/撤销在链上生效；旧邮件可解、新邮件用新公钥；无锚 `kem_no_key`；`anchor_id` 迁移可查 |
| A5 | **撤销传播与生命周期** | M3 只做“chain-owner 手工撤销 + 下次查询生效”；M4 要链上全局即时 | 撤销在链上生效即全局有效；chain-owner 读侧负缓存失效；SDK `anchor_revoked` 立即生效；续期/到期任务与链上最终性；撤销权限归 issuer（N16） | M3 的 chain-owner 撤销/续期、撤销码/`anchor::check` | 撤销后首次查询即 `anchor_revoked`；缓存不返回旧结论；到期/续期测试 |
| A6 | **chain-owner 存量锚迁移与双写/回滚** | M3 已产生 chain-owner centralized 锚（EmailBinding/DomainControl/KeyEncryption），链上不能凭空出现；M4 不能破坏在途地址/邮件 | 迁移策略（尽量保持 `anchor_id` 可解析；不可保持时重新签发并说明 VC/引用影响）；双写/灰度期；`anchor_id → 链` 映射表；回滚到 chain-owner centralized 镜像；公告 | M3 的锚/VC 引用格式 `chain:<anchor_id>`、chain-owner DB/snapshot | 迁移前后地址/邮件验证无回归；回滚演练；映射/引用审计 |
| A7 | **发行方准入与链上治理** | M3 的 chain-owner 参与者/链账户由 root/运营管理；M4 要由链治理授权 | `chain_role` 授予/校验 `Issuer` 角色；提交代理 `DelegationAuthorization`；`issuer_did` 仍为根、`submitter_id` 只审计（不进 preimage）；轮换/吊销审批流程；审计记录；chain-owner 参与者/role 同步链状态 | M3 的 chain-owner 参与者/root/Issuer 配置、审批/绑定记录 | 无 Issuer 角色提交被拒；delegated submit 不改变 preimage；治理演练 |
| A9 | **跨网关/跨域锚发现** | M3 跨网关靠 chain-owner allowlist + 公开锚端点；M4 链成为唯一/主查询源 | 以链为准解析 `vc=chain:<anchor_id>`（是否仍需 `@origin`/chain-owner 来源需 ADR）；跨域查询、缓存、限流；M3 的 allowlist 降级为兼容路径/移除 | M3 的 chain-owner anchor source、`vc` 解析 | 两网关不同锚源仍可互验；链不可用不误拒；origin 兼容策略 |
| A10 | **锚类型扩充的治理** | M3 在 chain-owner root 注册（含 `KeyEncryption` 一等类型）；M4 要到链注册表 | 链上锚类型注册、类型演进/版本、`KeyEncryption` 一等化、`OrgMembership`/`Warrant`/`Delegation` 等（若采用）的语义与权限；**不做**未设计类型的隐式放行 | M3 的 chain-owner 锚类型注册与三类锚字节 | 未注册类型拒绝；类型迁移 ADR；回归 |

> 原 M4 的身份收尾（operator DID、HMAC 代码删除、admin/operator 迁移）已在 v3 移入 **M3.5c**，
> 不属于 M4 锚定；M4 不再保留任何非链交付项。board Bearer 是独立鉴权面，另行运维迁移。

### 11.3 锚类型 → M4 立项判断

| `chain-sdk::AnchorType` | M3 使用 | M4 必须？ | 结论/说明 |
|---|---|---|---|
| `EmailBinding` | ✅（chain-owner centralized） | **是** | M4 核心（A2） |
| `DomainControl` | ✅（chain-owner centralized + M3.6 DNS 自动化） | **是** | M4 核心（A3） |
| `KeyEncryption` | ✅（chain-owner centralized；M3 已补一等类型 + public_payload） | **是** | M3 已补 chain-sdk 一等类型/注册/测试；M4 做链上迁移（A4） |
| `IssuedVc` | ❌ 无真实 VC 发放（只有 `vc=chain:<anchor_id>` 引用） | **条件项** | 只有当 M4 真的签发/引用 VC（尤其选择性披露）时才需要；若做，锚先于 VC、`credentialStatus.anchorId` 在 VC 哈希内（N15） |
| `GatewayAccess` | ❌ | **条件项（建议评估）** | M3 的 api-access 绑定仍在网关 DB；链上 `GatewayAccess` 可把“谁能代表地址”也钉到链上，缩小运营方改绑定的空间。不在原 M4 设计文档的必做清单，需 ADR 与威胁模型确认后再纳入 |
| `DidDocument` | ❌ | **条件项** | M3.5c 的 operator DID 采用 `did:web`（DNS 控制）；仅当 M4 需要把文档/轮换迁到链上时才评估 `DidDocument`，不得反推成 M3 依赖 |
| `Delegation` | ❌ | **条件项** | 若 M4 使用 `DelegationAuthorization` 的链上委托记录，才需要；`issuer_did`/`submitter_id` 语义不变 |
| `OrgMembership` / `Warrant` | ❌ | **条件项** | 供给链侧治理/组织授权；aimail M4 出口不依赖则不纳入 |
| `Custom` | ❌ | 否 | 仅链主显式注册的自定义类型；aimail 不用 `Custom` 规避版本化/注册治理 |

**M4 开始前要补的跨仓工作**：`chain-sdk` Chain 后端、`chain-owner-sdk` Chain、chain-owner 服务链
后端与 HA；`KeyEncryption` 一等变体；链上读证明/直连验证（Q32）；`did-sdk`/chain 的
VC/Delegation 仅在条件项立项时接。**M3 已完成**的 gateway/SDK 与 chain-owner 接口/适配器应尽量复用。

### 11.4 M4 的非锚定收尾（防止把两件事混在一起）

- ~~trusted 完整性 / recipient_binding=strict~~：**已在 M3.1b 完成**，M4 不得再列；M4 只在链源下回归；
- **治理面**：`chain_role` / 链上委托与发行方准入、链治理演练、链运维指标看板；
  本地 `did_bindings` 审批/审计最小集已在 **M3.3b**，M4 只把它接到链上角色治理；
- **身份收尾**：已移入 **M3.5c**（operator DID、admin/operator 迁移、HMAC 删除）；M4 不做；
  board Bearer 另行运维迁移；
- **排除项**：前向保密棘轮、群组/列表重新封装、托管/escrow（仍不做）。

### 11.5 M4 出口中与锚定直接相关的判据（反推）

```text
[ ] chain-owner 的 centralized 状态不再被当信任根；链后端起证明/直连验证后系统仍能验（M4 §6.1）
[ ] 撤销上链后首次查询即失效（不依赖集中式广播）
[ ] chain-owner 链后端起不来时：全部 chain_unavailable，投递不中断，恢复后自动接上
[ ] 缺 DomainControl TXT 时绑定仍被拒（M3 已做，M4 在链路径上保持）
[ ] 发行方无 Issuer 角色时提交被拒
[ ] EmailBinding / DomainControl / KeyEncryption 三类锚由 chain-owner 链后端在链上可创建/读取/
    续期/撤销；KeyEncryption 有 chain-sdk 类型与轮换；旧邮件可解、新邮件用新钥
[ ] chain-owner centralized 存量锚迁移后地址/邮件验证无回归，回滚镜像可用
[ ] 撤销传播、负缓存失效、最终性、链停摆降级全通过演练
[ ] M4 不承担非链收尾：operator DID/HMAC 删除已在 M3.5c 完成或按 M3 后维护发布跟踪
[ ] M4 不改 M3 已交付的 gateway/SDK 锚接口与结果语义（只换 chain-owner 后端/证明）
```

### 11.6 M3 必须为 M4 留下的接缝（反向要求，影响 M3 实现）

1. **锚解析抽象**：M3 的 address/SDK/did status 不得把“chain-owner centralized 的内部表/进程”
   写死在业务路径；**SDK 经网关的 chain-sdk 读接口、gateway 经 chain-sdk Verifier/Issuer**，
   统一经 chain-owner 锚接口/`AnchorResolver`（以及 RecipientKeyResolver），M4 才能把
   chain-owner 后端换链。
2. **锚类型与字节冻结**：`EmailBinding`/`DomainControl`/`KeyEncryption` 的 preimage、payload_hash、
   `anchor_id` 引用格式在 M3 定死；M4 不改字节，只换读写与治理。
3. **issuer 可信配置**：M3 用 `[issuer]` 并让历史记录保留 `issuer_did`，M4 加 `chain_role` 时不必改历史。
4. **TXT 自动化与链解耦**：M3.6 的 DNS 解析/缓存/闸门独立于锚存储；M4 只换 chain-owner
   后端，不在 M3.6 里绑定“物理 SQLite 行”。
5. **HMAC 退役可观测**：M3 的 `auth_scheme`/`auth_metrics`/退役报告要能作为 M3.5c 删除实现的依据
   （不再是 M4 任务）。
6. **迁移元数据**：M3 的 chain-owner 锚记录要可枚举（域、地址、issuer、payload_hash、
   valid_until），供 M4 从 centralized 状态迁到链。
7. **入口功能与锚源解耦**：trusted 的内容复算不依赖锚（锚不可用不改 integrity）；`recipient_binding`
   只依赖信封/头；M4 换链源时这两项**零改动**（只做回归），不得把它们重新设计成链功能。
8. **chain-owner 后端可替换**：M3 的 gateway/SDK 只依赖 chain-owner 的锚服务接口/版本与记录契约；
   M4 在 chain-owner 内部替换后端（centralized→chain）、补链证明/HA，不要求 gateway/SDK 重写。
9. **锚读证明可替换**：M3 的 `AttestedAnchor`（chain-owner Ed25519 attestation + nonce）在 M4 换成
   chain proof（最终性/轻客户端/读证明）时，SDK 的验证入口与接口形状不变；gateway 仍透传 proof。
   不得把 M3 的 attestation 公钥/格式写死在 SDK 业务层。

---

> **评审结论栏（待填）**：通过 / 修订后通过 / 退回；裁决 Q 表签字；负责人；日期。
