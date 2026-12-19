# AIMail 内核与可信体系：总体规划（总）

状态：总体规划 v1.1（2026-12-19：补齐事实、VC、锚定的责任边界与 EmailBindingVC 落地口径）。本文件是**唯一的总纲**：概念、原理、目标、契约、基础构件、逻辑闭环。
实施细节在各里程碑文档，验收口径在验收文档。

---

## 0. 文档地图（总 — 分 — 总）

| # | 文档 | 职责 | 什么时候读 |
|---|---|---|---|
| 0 | **本文件**（总纲） | 概念 / 原理 / 四目标 / 契约分层 / 基础构件 / 三条闭环 / 里程碑总览 / Bcc 备注 | 先读；分层与目标是本文件的权威 |
| 规 | [`aimail-protocol-spec.md`](aimail-protocol-spec.md) | **协议规范（一体化，唯一一份）**：字节（`Content-v1`、`DID-Signature`、`rh`、preimage、封套）、判据与 reason、职责 R1–R42、错误码、**不变量 N1–N33**、入口 mode a/b/c、HTTP 认证规范形 | 讨论字节/判据时先读 |
| 1 | [`aimail-m1-carrier-migration.md`](aimail-m1-carrier-migration.md) | **M1**：只换载体 + 铺地基（地基冻结） | 开工前、每个 PR |
| 2 | [`aimail-m2-trust-loop.md`](aimail-m2-trust-loop.md) | **M2**：SDK 中心的端到端可信最小闭环（含最小发行） | M1 验收后 |
| 3 | [`aimail-m3-functional-closure.md`](aimail-m3-functional-closure.md) | **M3**：功能闭环（集中式锚定、私密、SDK 身份） | M2 验收后 |
| 4 | [`aimail-m4-governance-chain.md`](aimail-m4-governance-chain.md) | **M4**：可信性与治理完善（链节点接入为核心） | M3 验收后 |
| 5 | [`aimail-core-acceptance.md`](aimail-core-acceptance.md) | **验收**：功能门禁 / 质量门禁 / 不能做清单 / 发布检查表 | 每个里程碑收尾 |
| 附 | [`aimail-core-rust-design.md`](aimail-core-rust-design.md) | 内核结构与规范（crate 布局、端口、FFI、门禁细则）——**基础构件的唯一详规** | 写代码时 |
| 附 | [`aimail-core-rust-inventory.md`](aimail-core-rust-inventory.md) | 现状调研（哪些代码下沉、哪些不下沉）+ 证据 | 需要“为什么”时 |

**冲突裁决顺序**：**协议规范（字节/不变量/判据）** → 本文件（分层/目标/原理） → 里程碑文档（步骤） → 验收文档（判据） → 附件（设计/调研）。
即：**字节问题看协议规范，其余看总纲**；附件与本文件冲突时，附件是历史证据。

---

## 1. 概念模型

### 1.1 三种东西不要混

| 概念 | 是什么 | 谁产生 | 例子 |
|---|---|---|---|
| **事实** | "某物归谁"的声明 | 发行方 | 某地址归某个 `did:key` |
| **凭证（VC）** | 可交付、带签名、可出示的 JSON 文档 | 发行方签发 | `EmailBindingVC` |
| **锚定** | 一条公开可查、带生命周期的承诺记录（承诺一个哈希） | 发行方或其授权代理 | `AnchorRecord` |

签名证明"是这把钥匙签的"；**锚定**证明"这次声称当时真是这样、现在还算数"（时效 / 撤销 / 不可否认 / 离线可验）。

### 1.1.1 事实、VC、锚定的落地边界（2026-12-19 共识）

三者不是同义词，具体落地关系如下：

- **事实**是领域声明，本身不是交付物；例如"地址 A 归 DID D"。
- **事实锚**是事实 preimage 的公开承诺（`EmailBinding` / `DomainControl` / `KeyEncryption`）。它不证明"某张 VC 存在"，只证明该事实在链上 registry 中的承诺及生命周期。
- **凭证（VC）** 是发行方签发、可交付、可出示的 W3C VC。`EmailBindingVC` 是"地址↔DID"事实的凭证形态，含 `credentialStatus.anchorId` 指向该事实锚。**gateway 承担 issuer authority，使用 did-sdk 的凭证机制（issuer key/签名经 host provider）签发并交付 SDK；EmailBindingVC 本体保存在 SDK 的 did-sdk 本地凭证存储。chain-owner 只保存事实锚，不生成 VC 本体。**
- **凭证锚**是另一类 anchor：`IssuedVc` 记录某张 VC 的哈希（用于凭证状态、选择性披露等）。`IssuedVc` 是锚定类型，不是 VC 本体。
- **邮件 `vc` 字段是锚定引用**：`vc=chain:<anchor_id>` 指向 `EmailBinding` **事实锚**，不是 `EmailBindingVC` 本体。收件方通过该引用查询事实锚；`EmailBindingVC` 不进入邮件头，而是通过绑定/续期流程交付并留在 SDK 本地。

因此邮箱路径包含两条并行但不同的链路：

```text
事实（地址↔DID）
  ├─ gateway 创建 EmailBinding anchor ──► chain-owner 保存事实锚（公开、带生命周期）
  └─ gateway 签发 EmailBindingVC ──► SDK 本地 did/vc 存储
                                      └─ credentialStatus.anchorId 指向上面的 EmailBinding anchor

邮件 DID-Signature.vc ──► chain:<EmailBinding anchor_id>（事实锚引用）
```

**当前实现状态（2026-12-20）**：AIMail 已具备 EmailBindingVC 的本地 did/vc 存储、proof/有效期校验和 R2 拒绝路径（见 `aimail-did-sdk-0.5-migration.md`）；gateway 签发与绑定响应交付仍属阶段 5，`vc` 字段仍只作为事实锚引用。本轮升级继续把 EmailBindingVC 做实，不得把 anchor 引用当作最终凭证形态。

#### 1.1.1.1 与 did-sdk / chain-sdk / chain-owner 的职责边界

- **did-sdk**：负责凭证机制——W3C VC 模型、签发/验证、VC 钱包、VP/选择性披露、consent，以及可注入的 credential store、status resolver、credential profile/provider 扩展。所有 SD/服务签发 VC 的构造、SD 哈希与 issuer proof 机制也归 did-sdk（chain-sdk 只编排 issuer signer/anchor/status）。did-sdk 只提供本地加密文件存储；不提供 chain/DB 存储，不做 anchor 查询。
- **chain-sdk**：负责 anchor/链状态、DID resolution、service identity、issuer 签名与 anchor 状态查询；向 did-sdk 提供可注入的 status/anchor resolver。
- **chain-owner**：负责 anchor registry、生命周期和治理。`IssuedVc` 是凭证锚，不是 VC 本体；除非另有 ADR，chain-owner 不签发 VC。
- **gateway / aimail**：负责事实定义、issuer authority、EmailBindingVC 的签发/交付/本地校验策略；`EmailBindingVC` 的签发方是 gateway，chain-owner 只锚定。aimail 自有地址 FileKeystore 的 seed 目前为 0600 明文，本轮接受本地文件信任边界；`AimailKeyVault` 继续通过 host `KeyVault` 扩展，保留未来替换为加密 keystore 而不改 did-sdk/chain-sdk 接口的能力。
- **非 W3C 定制凭证**（如 `SelfIdentityBinding-v1`）：继续走 provider 扩展（类似 `SelfIdentityBindingProvider`），不强塞进 W3C VC 钱包；W3C VC 与非 W3C credential 都可由 did-sdk 提供统一接口，但验证语义分别由基础层和 host provider 负责。

> 详细接口与实施顺序见 `did-sdk` 契约中的 credential-layer 相关章节，以及跨仓升级实施方案（`chains/plans/2026-12-19-did-sdk-0.5-emailbindingvc-upgrade-plan.md`）。两者是本节的实现口径。

### 1.2 四个身份层，不可混用

| 层 | 标识 | 归属 | 用途 | 线上位置 |
|---|---|---|---|---|
| 地址 | `email` | 网关系统 | 收件人 | 头 / binding |
| 网关系统 | `GatewaySystemId`（`system_id`） | 网关 | 目录分组、域策略 | binding 字段 |
| 实例 | `AgentSystemId`（`asid_`） | 本地实例 | 聚合投递身份 | `X-Agent-System-Id` |
| **密钥身份** | `did:key`（`mail-signing` / `api-access` / `key-encryption` 三用途） | 本地（私钥不出设备） | 签邮件 / 签请求 / 收加密 | `DID-Signature`、鉴权头、`KeyEncryption` |

前三个是"路由与归属"，第四个是"密码学身份"。**只有第四个能证明"这是谁"，前三个都不能。**

### 1.3 三层信任与各自边界

| 层 | 机制 | 证明了什么 | **不证明什么** |
|---|---|---|---|
| 传输 | TLS | 链路对端是它声称的服务器 | 服务器内部、运营者是谁 |
| 域 | SPF/DKIM/DMARC | 某个**域**授权了发信 | 具体**地址**是否真实、归谁 |
| 接口 | 共享密钥 HMAC（现状）→ DID 签名（M3 起） | 请求方持有凭据 | 现状：凭据是否只有用户知道（服务商也持有） |

本体系补的是后两行的"不证明"，且**不替代**它们（DID 是叠加层，不是豁免层）。

---

## 2. 五条原理（全体系的公理，评审时逐条对照）

| # | 原理 | 推论 | 违反的典型症状 |
|---|---|---|---|
| **A1** | **签名者必须是内容控制者** | 服务商 / 中转 / KMS 不得参与签名，连"决定签什么"也不行 | 服务端"算好摘要给客户端签"= 假端到端 |
| **A2** | **哈希只能由验证方自己算** | 对方递来的任何摘要都不可采信；被签的声称（头里的 `bh`/`rh`）安全，未签的摘要不安全 | 载荷里带附件哈希 = fail-open |
| **A3** | **一份实现** | 契约字节与判定只在一处（Rust 内核 + L1 协议 crate），四个前端只调用 | 两侧各写一遍、靠跨语言测试比对 |
| **A4** | **落地即 ack，未落地不 ack** | 进 Session 或落审计副本 ⇒ ack；拒绝写 / 建不出会话 ⇒ 不 ack | 用"不 ack"表达"拒收"⇒ 无限重投 |
| **A5** | **地基冻结** | M1 之后不再改基础构件（数据布局、ABI、端口、枚举、证据模板）；要改必须 ADR + ABI major | 每个里程碑都动一次 `Binding`/`DeliverOutcome` |

A1/A2 来自可信性，A3 来自工程，A4 来自拉取模型，A5 是这次重构能收敛的根本原因。

---

## 3. 四个目标与三条闭环（四目标全程并行考虑）

| 目标 | 一句话 | 闭环（从输入到结论） | 主要落点 |
|---|---|---|---|
| **G0 契约不漂移** | 同一份契约只写一次 | 单源常量 → 生成物/向量 → 四前端 + 网关跑同一批 → 门禁 | `aimail-contract`、`aimail-protocol`、`aimail-conformance` |
| **G1 端到端可信** | 收件方自己判断"这封是不是这个地址发的、内容有没有被改" | 客户端签 → 网关只转发 → 收件 SDK 自行复算 → 查锚定 → 裁决 →（落地/拒收）→ ack | `aimail-crypto`、`aimail-protocol`、`preprocess`、`engine` |
| **G2 端到端私密** | 正文与附件对服务商不可读 | 收件人加密公钥经**锚定**发布 → 发件方封装 + 内签 + 外签 → 服务商只搬密文 → 收件方解封 + 验内签 | `aimail-protocol::sealed`、`aimail-crypto` |
| **G3 身份不可替代** | 服务商库里没有能冒充用户的秘密 | 绑定审批 → 每请求 DID 签名（nonce+ts）→ 网关只存公钥 → 按地址退役共享密钥 | `aimail-protocol::httpsig`、`aimail-transport`、`aimail-store` |

**透传矩阵**（每个里程碑对四个目标各做什么；空 = 明确不做）：

| 目标 | M1 | M2 | M3 | M4 |
|---|---|---|---|---|
| G0 契约 | 全部收敛 + 向量 + 门禁 | 协议 crate 入向量 | 扩展向量（裁决/封套/规范形） | 版本矩阵与跨仓锁定完成 |
| G1 可信 | 只落类型与端口（不签不验） | **签 + 独立验 + selfcheck + 裁决（集中式锚定）** | 入口地址维度（mode B）+ enforce 默认 | 去中心化锚定 + mode C + 完整性入口复核 |
| G2 私密 | 版本位与类型占位 | 不做 | **封套 + 附件加密 + 密钥发布（锚定）** | 轮换/撤销与治理配套 |
| G3 身份 | 能力位占位（全 false） | 不做 | **DID 请求签名 + 双轨 + 按地址切换** | HMAC 全量退役 + operator DID |

---

## 4. 契约分层与单一事实源

### 4.1 四层归属（判据：网关与 SDK 是否必须产出完全相同的字节）

| 层 | 产物 | 归属 | 谁嵌入 | 版本线 |
|---|---|---|---|---|
| **L0 原语** | `did-sdk-client`、`keyvault-core` | did-sdk 仓 | 网关 / SDK / CLI | did-sdk semver |
| **L1 协议** | **`aimail-protocol`**（`mail`/`anchor`/`httpsig`/`sealed`/`consts`/`vectors`） | 本仓，可独立发布 | **网关 + SDK** | `mailproto`/`anchorproto`/`httpsigproto` |
| **L2 内核** | `aimail-*` 全套 + bindings | 本仓 | 只有四前端 | `abi`（major.minor） |
| **L3 前端** | wheel / napi / PI-Desktop / CLI | 各自 | 宿主 | 产品单版本线 |

- L1 与 did-sdk 是**平行两个 crate**（不内嵌）：网关同时依赖两者，构建期 Cargo 解析；`aimail-protocol` 默认不依赖 did-sdk（便利层走默认关闭的 feature）。
- 网关**只依赖** `aimail-protocol`（+ did-sdk），不依赖 L2；L2 是 SDK 专用。
- 详规见 [`aimail-core-rust-design.md`](aimail-core-rust-design.md) §2（crate 与依赖面）与 [`aimail-protocol-spec.md`](aimail-protocol-spec.md) §0（权威边界与分层归属的规范侧表述）。

### 4.2 单一事实源与命名词表

| 事实 | 唯一源 | 生成物 |
|---|---|---|
| 命名面（skill/toolset 名、绑定/指针文件名） | `aimail-contract` | py/ts shim（生成） |
| 端点、头名、常量数值、审计行模板、错误码 | `aimail-contract`（协议部分再导出 `aimail-protocol::consts`） | 同上 |
| 邮件/锚点/HTTP/封套字节 | `aimail-protocol` | 向量（三语言 + 网关同跑） |
| 工具语义（15 工具） | `aimail-contract`（`tool-spec.json` 编译内嵌） | py/ts 运行时读取 |

### 4.3 三条版本线与兼容规则

```text
产品版本   X.Y.Z            四前端同一版本号（现有 check-version-consistency.sh）
abi        major.minor      L2 FFI 面；major 变 ⇒ 四前端必须同版本发；minor 可只加字段
协议版本   mailproto/anchorproto/httpsigproto/sealed 各 0.x
                            L1 字节；网关与 SDK 允许的区间写进 COMPATIBILITY.md
```

铁律：**跨 major 不兼容的字节改动必须同时抬协议版本与 abi**，不允许"只改一边还能跑"。

---

## 5. 基础构件（M1 铺完即冻结）

只列清单与归属；crate 布局与端口定义见设计文档 §2、§5。

### 5.1 crate

```text
L1  aimail-protocol            mail / anchor / httpsig / sealed / consts / vectors
L2  aimail-contract            常量 + tool-spec + 证据模板（再导出 protocol 的协议常量）
    aimail-types               跨 FFI 数据模型（Binding/Delivery/Envelope/Verdict/CapabilitySet）
    aimail-ident               AgentSystemId / 锚点标识 / thread root / 确定性 id
    aimail-auth                v1 HMAC（过渡期）
    aimail-store               ~/.aimail 布局 + FTS + 台账 + 密钥目录 + 拒收副本 + nonce 索引
    aimail-transport           客户端 / SSE / pull 状态机 / ack / 错误分类 / AuthScheme
    aimail-preprocess          富化管线（阶段枚举）
    aimail-route               E1/E2/E3 + C16/C17
    aimail-tools               15 工具语义
    aimail-crypto              协议字节适配 + 裁决 + 封套编解
    aimail-anchor              锚点层门面（实现收敛到 aimail-protocol::anchor）
    aimail-host                端口 trait（含 Keystore/AnchorResolver/RecipientKeyResolver/Confirm）
    aimail-engine              编排（reconcile/stream/deliver/ack/status）
    aimail-conformance         向量执行器 + 假宿主
```

### 5.2 端口（宿主差异的唯一落点）

`HostPort`（descriptor/capabilities/agent_home/anchor）、`SessionPort`（allocate/write/exists/anchor_of/current_in）、
`ContextPort`（soul/skills/toolset/personas）、`Clock`、`LedgerSink`、
**`Keystore`**、**`AnchorResolver`**、**`RecipientKeyResolver`**、**`Confirm`**。

纪律：端口 MUST NOT 自行读写 `~/.aimail/**`；MUST NOT 自行判断契约优先级；能力缺失用 `Unsupported`/`None` 表达。

### 5.3 数据布局（M1 定死，之后只加不改）

```text
~/.aimail/
├── systems/<GatewaySystemId>/
│   ├── aimail_gateway.json                  # 系统级事实（只读，CLI 写）
│   └── <clean_addr>/
│       ├── agentmail.json                   # 绑定（字段集见契约 §7.1 + DID 可选字段）<!-- contract-allowed: 目录布局图必须写出真实文件名，值以命名面常量为准 -->
│       ├── agentmail.log                    # 审计台账（一行一 JSON）<!-- contract-allowed: 同上，账本文件名按现状引用 -->
│       ├── outbound-aliases.json            # 出站 message-id → thread root
│       ├── board_creds.json
│       ├── did/<addr>/                      # 密钥目录（0600）
│       │   ├── keys/<keyid>/{seed,meta.json} # 一地址多密钥，primary 指针；本轮 seed 为 0600 明文（接受本地文件边界，未来可替换）
│       │   ├── vc/<vc_hash>.json            # EmailBindingVC 等凭据（did-sdk 本地 credential store；见 §1.1.1）
│       │   └── rejected/<mail_id>.json      # 拒收审计副本（M2 起）
│       ├── nonce-index.json                 # 业务层幂等键（预留槽位，本期不承载语义）
│       └── anchor/<xx>/<root>.json          # thread→session→锚点台账
└── mail/<clean_addr>/{YYYYMM,meta,threads,.search}   # 邮件、快照、线程、FTS
```

### 5.4 证据面（判决只认这些）

| 证据 | 形式 | 断言方 |
|---|---|---|
| 审计台账行 | 字节稳定的 `[aimail-*]` 行（reconcile/group/skip/ack/auth fatal/anchor-moved/session-gone/did-*/anchor/sealed） | L2/L3 |
| 拒收副本 | `did/rejected/<mail_id>.json` | M2 起拒绝用例 |
| 状态面 | §8.4 JSON + `capabilities()` 位 | 诊断 |
| 向量 | `aimail-protocol/vectors/*.json` | 三语言 + 网关 |
| 能力位 | `did-sign`/`did-verify`/`sealed-v1`/`did-http-auth` | 四前端一致性 |

### 5.5 **地基冻结规则（A5 的操作化）**

```text
冻结对象：数据布局（§5.3）、端口 trait 形状、FFI 用例集与 JSON 键名、
          枚举（BodyForm/DeliverOutcome/Reason/CapabilitySet/AuthScheme）、审计行模板、
          版本三线（§4.3）、向量文件命名。
冻结时点：M1 验收通过之日。
解冻条件（任一）：
  · 新增（只加不改、默认关闭、旧端可忽略）—— 允许，走 minor
  · 修改/删除 —— 必须：ADR 记录 + 抬 abi major + 协议版本同步 + 四前端同版本发 + 数据迁移脚本
禁止：为了"这个里程碑方便"而临时改基础构件形状。
```

---

## 6. 三条闭环的逻辑完备性

### 6.1 可信闭环（G1）

```text
① 输入（由网关原样给，SDK 不采信任何结论）
   body_signed / 头原文 / rcpt_to_raw / rcpt_cc_raw / attachments[{id,filename}] / gateway_time
② 自行计算
   body_hash(Content-v1) / rcpt_hash(To∪Cc) / 附件的 name_hash、file_hash（下载字节自己算）
③ 比对（A2）
   头里的 bh/rh 与自己算的逐字节相同；不同 ⇒ *_hash_mismatch
④ 验签
   用 did:key 解析出的公钥验七行对象；失败 ⇒ signature_invalid
⑤ 锚定（地址维度）
   anchor_id → AnchorRecord：存在 / 类型对 / payload_hash 重建相等 / 未撤销 / 未过期
⑥ 时钟
   以 gateway_time 为基准 ±300s（避免主机漂移导致"网关过、SDK 拒"）
⑦ 裁决（纯函数，见下表）
⑧ 落地与 ack（A4）
```

**裁决表（唯一口径；`verdict_of(reason)` 在 L1 实现，网关与 SDK 共用）**

| reason | 语义 | 处置 | ack |
|---|---|---|---|
| `did_absent` | 没有签名头 | **照常收**（兼容混态） | ack |
| `did_unsupported` | 非 `did:key` 或格式非法 | 收 + 告警 | ack |
| `not_verifiable` | 载荷缺字段 / `body_signed` 超 1 MiB | 收 + 告警，**永不等价 `verified`** | ack |
| `signature_invalid` | 验签失败 | 拒（审计副本） | **ack** |
| `body_hash_mismatch` / `rcpt_hash_mismatch` | 内容被改 | 拒 | **ack** |
| `timestamp_out_of_window` | 超时钟窗 | 拒 | **ack** |
| `anchor_not_found` / `_type_mismatch` / `_hash_mismatch` | 锚定不成立 | 拒 | **ack** |
| `anchor_revoked` / `anchor_expired` | 已撤销 / 过期 | 拒 | **ack** |
| `chain_unavailable`（各阶段均可能出现） | 锚定源不可用 | 收 + 标记（**不拒**） | ack |
| `attachment_fetch_failed` | 附件取不回 | 收 + 标记（严格模式可拒） | ack |
| `verified` | 全通过 | 收 | ack |

"拒"= 不进 LLM、不写常规索引、写审计副本 —— 因为**已落地**，所以必须 ack（A4）。

### 6.2 私密闭环（G2）

```text
① 密钥发布（可信前提）
   收件人的加密公钥经 `KeyEncryption` 锚发布（独立于不可轮换的事实锚）；
   SDK 通过 gateway 代理查询（M3）或链节点（M4），不接受"网关说这是他的公钥"
② 封装（以默认密级 `C1` 为例；`C2`/`C3` 的差异见下表）
   内容密钥 K 随机；每个收件人（含发件人自己）一个 KEM 槽：
   ephemeral X25519 → HKDF → wrap(K)；正文 + 附件用 XChaCha20-Poly1305 加密
③ 双签
   内签：明文 Content-v1（含附件明文字节哈希）→ 证明"内容是谁写的"
   外签：密文投影 + 槽位表 → 证明"这段密文是谁发的、没被换过"
④ 传输
   网关只见密文与元数据（From/To/Subject/时间仍明文）
⑤ 解封
   找到自己的槽 → 解 K → 解密 → 验内签 → 走 6.1 的裁决
⑥ 降级检测
   外签覆盖"是否密封"这一事实；对端声明 sealed 却收到明文 ⇒ downgrade 告警/拒收（按策略）
```

**机密性由发件人决定，分四级**（不是全局替换，也没有"自动选级"）：

| 级别 | 形态 | 强度 | 体积代价 |
|---|---|---|---|
| **`C0` 明文**（默认） | 只签名 | 无机密性 | 0 |
| **`C1` 共享内容密钥** | 1 份密文 + 每人 1 个 KEM 槽 | 抗服务商；收件人之间可对照正文 | +350 B/人 |
| **`C2` 逐人独立内容密钥** | 正文逐人独立密文；附件仍共享 | 正文逐人隔离 | 正文 ×人数 |
| **`C3` 逐人独立 + 附件独立** | 正文与附件都逐人独立 | 正文与附件全部逐人隔离 | （正文+附件）×人数 |

地址级默认 + 逐封覆盖；选密文而收件人无加密公钥 ⇒ **发送失败**（不静默降级）；发后对端解不开 ⇒ **自动回执给发件人**。
四级均**不提供前向保密**；密级编号 `C0`–`C3`（规范 §6.2）全程沿用，不再用 `L1/L2/L3` 表示密级（详见 M3 §3.6）。

**入口模式（mode a/b/c）由网关运营方配置**，SDK 不假设、不依赖：三模式下 SDK 的判定结果必须一致（自算为准）。详见同文 §3.7。

**边界与代价（必须写进产品说明）**

| 项 | 结论 |
|---|---|
| 元数据 | From/To/Subject/时间/大小仍明文；本层只封正文与附件字节 |
| 服务端能力 | 正文不可读 ⇒ 服务端正文分析（反垃圾、预览、服务端搜索）失效；本体系的分析本来就在客户端，故不受影响 |
| 前向保密 | 静态 X25519 无 PFS；`kem` 槽位可日后换棘轮，本期不承诺 |
| 私钥丢失 | 历史密文不可读；托管（escrow）与"服务商不可读"互斥，本期不做托管 |
| 多收件人 | `C1`：N 份密钥封装；`C2`：正文 N 份密文；`C3`：正文与附件均 N 份——体积按级别线性增长 |
| 群组 / 转发 | 需列表侧或收件方重新封装；本期不设计，明确报 `sealed_unsupported`（转发场景） |
| 附件 | 客户端加密后上传，网关存不透明字节；可见的是大小与时间 |
| 本地存储 | 默认存**明文**（设备即信任边界）+ 0600；可选"只存密文"配置 |
| 搜索 | 解密后本地索引；无槽位（`kem_no_slot`）时存密文、不索引、不投递给 LLM |

### 6.3 身份闭环（G3）

```text
① 绑定（低频，人工审批一次）
   DID 挑战签名 + 地址码/审批 → 网关写 `did_bindings(did, address, purpose, primary, approved_by)`
   purpose = mail-signing | api-access（两把钥匙，互不代签）
② 每请求签名
   规范形 = method \n path_and_query \n ts \n nonce \n sha256(body) \n did
   头：did / ts / nonce / sig（HMAC 三头此时不出现）
③ 网关验签
   did → 公钥（缓存）→ 验签 → 校验 did 与地址/purpose 的绑定 → nonce 未用过 → 时间窗
④ 重放防护
   nonce 表（按 did+nonce，TTL = 窗口 2 倍）；重复 ⇒ 401 replay
⑤ 双轨与切换
   按地址 auth_scheme：hmac | did；四条切换条件同时成立才切（见 M3 文档）
⑥ 退役
   切满 30 天 0 次 HMAC ⇒ 标记 retirable ⇒ 按产品版本 N + 契约截止日对该地址拒绝 HMAC
```

**残余威胁（不粉饰）**

| 威胁 | 是否解决 |
|---|---|
| 库/备份泄露导致全面冒充 | **解决**（库里只有公钥） |
| 服务商内部人冒充用户 | **解决**（没有可签材料） |
| 网关进程内存被读 | **解决**（只有公钥与缓存） |
| 拒绝服务 / 限流 / 投递抑制 | 不解决（治理与运维问题） |
| 流量分析、元数据推断 | 不解决（私密层只封正文） |
| 端点被攻破（宿主进程被读） | 不解决（密钥在本机内存，属端点安全） |
| `did:key` 不可轮换 | 用 1:N + `primary` 补偿（加新→切→删旧） |

**完成判据（"身份不可替代"五条，全方案唯一出处）**

```text
[ ] 网关数据库/备份中，对该地址不存在任何可用于冒充的材料（无 key_hash、无共享秘密）
[ ] 拿到全量库/备份，构造不出一个通过鉴权的请求（渗透演练出证据）
[ ] 网关进程内存中不含用户私钥/种子（只有公钥与缓存）
[ ] SDK 侧 binding 里没有 api_key 也能完成 拉取 + ack + 发信
[ ] 旧凭据撤销后 DID 通道不受影响（轮换演练）
```

---

## 7. Bcc（一条备注）

**owner 决定（2026-11-30）**：出站 `send_mail` API 不含 `bcc` 字段；入站 SMTP **默认不处理 Bcc**
（不展开、不特意拒绝、不额外记录，邮件按常规投递）；如需开启"Bcc 处理支持"，由系统管理员改配置**并重启**。
因此 Bcc 在本方案里**不构成设计约束、不设专项**；`rh` 仍只覆盖 To∪Cc，SDK 侧不做任何 Bcc 判定。
（唯一客观关联：加密形态下没有 KEM 槽的收件人解不开内容，这是 M3 的既有能力。）

## 8. 里程碑总览

| 阶段 | 一句话边界 | 锚定来源 | 出口条件（摘要） | 回滚 |
|---|---|---|---|---|
| **M1** | 只换载体 + **铺完地基并冻结**；对外协议零变化 | 无 | 六宿主可用、L2 零 assertion 改动全绿、可发含原生库的 SDK、24 项地基落地 | `AIMAIL_CORE` |
| **M2** | SDK 中心的端到端可信最小闭环（`mode=a` + 锚定代理 + **最小发行**） | 集中式（网关 DB/服务） | 两端 SDK 互发验出 `verified`；篡改矩阵；拒收落副本并 ack；未签名照收 | `AIMAIL_DID=off\|record\|enforce` |
| **M3** | 功能闭环：入口地址维度（mode B）、私密（sealed-v1）、身份（DID 请求签名）、enforce 默认 | 集中式（可加缓存/限流） | 协议规范 N1–N33 覆盖；三条闭环全通；HMAC 双轨可用 | 各自开关 |
| **M4** | 可信性与治理完善：**链节点接入**为核心，去中心化锚定/撤销、治理、mode C、HMAC 退役 | 链（网关直连节点/轻客户端） | 治理演练（撤销/轮换/链停摆）；HMAC 按地址退役完成；§6.3 五条判据 | 配置回退 + 旧路径 |

**为什么是这个顺序（依赖关系，不可调换）**

1. **M1 必须先完**：M1 只换载体、不签不验，却要把数据布局、ABI、端口、枚举、证据模板一次冻结（A5）。
   M2–M4 全部长在这些地基上；地基不冻，后面每加一个能力都要动一次 `Binding`/`DeliverOutcome`，成本指数上升。
2. **M2 是 G1 的最小可证伪点，也是 G2/G3 的前提**：没有"收件方自己复算 + 查锚定 + 裁决 + ack"这条路，
   私密（G2）就没有可解封后复验的落点，身份（G3）也没有可绑定的锚定记录。先证 G1 闭合，再谈加密与鉴权。
3. **M3 才是功能闭环**：`mode b` 入口、`sealed-v1`、DID 请求签名都依赖 M2 的锚定与裁决；顺序颠倒会得到
   "能加密但无法判定真伪"的半成品。
4. **M4 只换信任根，不换语义**：去中心化锚定把"网关说有记录"换成"链上可查"，判断逻辑（N22/N23）不变，
   因此可以放在最后；反过来若先做链，会在地基未冻时被链的参数牵着改字节。
5. **G0 全程并行**：契约单源与向量不是某个阶段的任务，每个里程碑都必须满足 G0，M4 收口做版本矩阵与跨仓锁定。
**信任根的真实性声明（重要）**：M2/M3 的锚定是**集中式**（网关/运营方持有记录），语义完整但**信任根仍是服务商**——
它解决"能不能验证、验证什么"，不解决"必须相信谁"。去中心化（链）是 **M4** 的事。
任何文档与宣传不得把 M2/M3 描述为"无需信任服务商"。

---

## 9. 威胁模型与残余风险总表

| 威胁 | 现状 | M2 | M3 | M4 |
|---|---|---|---|---|
| 外部伪造 `From`（地址级） | 无法区分 | 部分（SDK 自验 + 集中式锚定） | 强 + 入口把关 | 强 + 去中心化 |
| 服务商代签 / 代改内容 | 可行 | **不可行**（私钥在客户端） | 同 | 同 |
| 服务商代算摘要使其"看起来通过" | 可行 | 不可行（A2） | 同 | 同 |
| 服务商读正文 | 可行 | 可行 | **不可行**（sealed） | 同 |
| 服务商冒充用户调 API | 可行（库里有 key_hash） | 可行 | **不可行**（DID 鉴权） | 同 + 旧密退役 |
| 网关私自增加收件人（Bcc 滥用） | 可行 | 可行 | **加密后不可读**（无槽） | 默认不处理 Bcc（开关 + 审计） |
| 服务商拒绝服务 / 抑制投递 | 可行 | 可行 | 可行 | 可行（治理可缓解，不消除） |
| 元数据推断 | 可行 | 可行 | 可行（正文已封，元数据仍明） | 同 |
| 端点被攻破 | 可行 | 可行 | 可行 | 可行（端点安全独立） |

---

## 10. 里程碑验收总索引

每份里程碑文档都以"检验"章结尾，验收文档把它们汇总成可执行清单。四条硬规则：

1. **未实现的能力必须显式报错**（`sealed_unsupported` / `kem_no_slot` / `did_unavailable` / `not_verifiable`），
   不允许"静默降级成看起来通过"；
2. **每个里程碑结束都要重跑六个宿主**（dsh/openclaw/pi/PI-Desktop/hermes/deer-flow）的 L2，
   任何"只在我这侧过了"的结论一律不算；
3. **地基解冻需 ADR**（§5.5），任何 PR 若改 §5.3/§5.4/§5.5 的冻结对象，先写 ADR 再改代码；
4. **判定对着基线**：开工前的 L0/L2/L3 实测数字钉在 [`aimail-core-acceptance.md`](aimail-core-acceptance.md) §0.1
   与 `tests/evidence/baseline/2026-11-30/`；"没有回归"只能相对它而言。

---

## 11. 术语表

> **四种 L/C 编号不要混**：`L0`–`L3` = 四层归属（§4.1）；`C0`–`C3` = 密级（§6.2）；
> 契约 §11.1 的 `L1/L2/L3` = 锚定能力三层（契约自身的历史用法，仅在该文内使用）；
> `tests/L0`、`tests/L2`、`tests/L3` = 测试层级（目录名）。本文与规范中**密级一律写 `C`**。

| 术语 | 含义 |
|---|---|
| 事实锚 | 声明"地址↔DID"的记录（本体系只做 `EmailBinding` 与 `DomainControl`） |
| 凭证锚 | 声明"某张 VC"的锚定记录（`IssuedVc`，本期只在需要选择性披露时用）；它是锚定类型，不是 VC 本体 |
| `EmailBindingVC` | gateway 签发的邮箱绑定 W3C VC；`credentialStatus.anchorId` 指向 EmailBinding 事实锚；本体保存在 SDK 的 did-sdk 本地 credential store |
| 邮件 `vc` 字段 | `chain:<anchor_id>` 事实锚引用，不是 EmailBindingVC 本体 |
| VC 本体 | 发行方签发的 W3C VC JSON；与 anchor/status 引用分离。`EmailBindingVC` 本体在 SDK，`IssuedVc` 仅是它的凭证锚 |
| `Content-v1` | 邮件内容的规范化投影（subject / body_hash / 附件逐项哈希） |
| `DID-Signature` | 发件人产出的签名头（**不可信声称**，中转不得改） |
| `DID-Auth-Results` | 网关产出的地址结论（SDK 只记录，**不采信完整性**） |
| `anchor-moved` | 记的会话属于别的锚点 ⇒ 放弃该边并在当前锚点重排 |
| `session-gone` | 记的会话已不存在 ⇒ 新建并重挂 thread |
| 落地式丢弃 | 已写审计副本但不投递，**必须 ack**（`DeliverOutcome::Dropped`） |
| 最小发行 | M2 里"够用的"绑定/锚定/VC 流程（DomainControl 可人工，撤销留 M4） |
| 集中式锚定 | 锚定记录由网关/运营方持有并查询（M2/M3） |
| 链节点接入 | 网关直连链节点/轻客户端读锚定（M4） |
