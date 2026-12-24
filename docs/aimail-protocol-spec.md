# AIMail 协议规范（一体化）

状态：规范 v1（2026-11-30）。本文**只写规范**：字节、判据、职责、错误码、不变量。
跨仓可信模型与 Principal/Key/Role/Credential 语义看
[`Trusted-Service-Environment.md`](https://github.com/metercai/chain-owner/blob/main/docs/guides/Trusted-Service-Environment.md)；
AIMail 分层与产品/内核目标看 [`aimail-core-master-plan.md`](aimail-core-master-plan.md)；当前客户端身份、
激活与宿主投递契约分别看
[`aimail-host-identity-address-binding-client.md`](aimail-host-identity-address-binding-client.md) 与
[`aimail-host-sse-contract-v2.md`](aimail-host-sse-contract-v2.md)。历史内核设计、M1–M4 与旧验收文档已归档到
[`docs/archive/`](archive/README.md)。

> 合入说明：本文由 `did` 分支的两份方案文档合并、去重、改写而成（`did-vc-email-authenticity-plan.md` +
> `did-http-auth-plan.md`）。原文档中属于"概念/威胁/分期/决策/风险/组件映射"的内容已分别归入总纲、设计、
> 里程碑与验收；两份原文档与 `did` 分支已删除。修订记录见 §0.4。

---

## 0. 权威边界与术语对齐

### 0.1 权威边界（避免多套口径）

| 主题 | 权威 |
|---|---|
| 字节布局（`Content-v1`、`DID-Signature`、`rh`、preimage、封套）、判据与 reason、职责 R1–R42、错误码、不变量 N1–N33、入口模式 a/b/c、HTTP 认证规范形 | **本文** |
| 四个目标（G0–G3）、原理（A1–A5）、三条闭环、威胁模型、里程碑总览、术语 | [`aimail-core-master-plan.md`](aimail-core-master-plan.md) |
| crate 归属（L0–L3）、端口、FFI、数据布局、分发与施工顺序 | 以本仓源码与 Cargo 结构为准；历史设计见 [`archive/aimail-core-rust-design.md`](archive/aimail-core-rust-design.md) |
| 阶段步骤、原子交付、回滚 | 历史记录见 [`archive/`](archive/README.md)（M1–M4） |
| 门禁、实测、不能做清单 | 当前为 `tests/L0`、`tests/L2`、`tests/L3`；历史验收见 [`archive/aimail-core-acceptance.md`](archive/aimail-core-acceptance.md) |

**冲突时**：字节与判据以本文为准；跨仓可信语义以 `Trusted-Service-Environment.md` 为准；AIMail 产品/内核
规划以 `aimail-core-master-plan.md` 为准；发生冲突先改上级文档再改本文（不允许两处并存）。

### 0.2 术语对齐（本文只用总纲的编号体系）

| 本文使用 | 含义 | 不使用 |
|---|---|---|
| `G1` / `G2` / `G3` | 端到端可信 / 端到端私密 / 身份不可替代 | "三层增强""三特性" |
| `M1`–`M4` | 四个里程碑（总纲 §8） | `P0–P9`、`K0–K7`、`S0–S9`、`H0–H4` |
| `L0`–`L3` | 四层归属（总纲 §4.1） | "邮件层/锚点层/接线层"（仅在解释历史时提） |
| 密级（四级） | 机密性四级（§6.2）：**`plain` / `restricted` / `confidential` / `secret`** | `L0/L1/L2/L3`、`C0–C3` |
| `A1`–`A5` | 总纲的五条原理 | "公理一/二" |
| `N1`–`N28` | 本文不变量（§9） | — |

> 密级改名说明：旧文档用 `L1/L2/L3` 表示密级，与四层归属的 `L0–L3` 撞名；M2/M3 一度改用
> `C0–C3`（C = confidentiality），但名称过写实、无等级阶梯。v7 统一为
> **`plain` / `restricted` / `confidential` / `secret`**（等级递增），总纲与 M3 同步。

### 0.3 与上游 did-sdk 的关系（当前 v0.3.0；v0.2.1 为历史对照）

**裁决（owner 2026-12-01）**：did-sdk 不承接邮件层字节，且**必须退出邮件层**——删除它已经实现过的另一套
（`DID-Signature-v1.` JSON 头、六字段无尾随 `\n` 的对象、无 `Content-v1`），只保留通用原语
（Ed25519 / `did:key` / VC / VP / keystore）。这是 M1 的**前置步 M1.0'**，判据见 M1 §4.2（代码文件里 `DID-Signature-v1.` 与 `did_signature` **0 命中**，
只在文档的历史说明里出现）。上游已按此执行（2026-12-01，did-sdk `main`：17 文件 +4/−459）。

**v0.3.0（commit `c2c69ce`）已删除邮件层**：`did_signature`/`DID-Signature-v1.` 在代码中 0 命中，
但仍无 v0.3.0 tag；AIMail M3 钉该 commit。下表保留为 **v0.2.1 的历史依据**（差异在哪、为什么
不能沿用），不再是"待对齐"清单。

| 项 | did-sdk v0.2.1 历史现状 | 本文要求 |
|---|---|---|
| `DID-Signature` 头 | `DID-Signature-v1.<base64url(JSON)>` | 参数化头 `v=1; did=…; t=…; s=…; vc=…; bh=…; rh=…`（§3.4） |
| 签名对象 | 末行**无** `\n` | 七行**每行含末行都尾随** `\n`（N1） |
| `Content-v1` | 不存在 | §3.1 |
| 可用面 | Ed25519、`did:key`、keystore、VC 钱包、`GatewayAccess-v1` 待签名构造 | 仅作**原语**使用（L0），不承接本文字节 |

### 0.4 修订记录（本版做了哪些判断）

| # | 决定 | 影响 |
|---|---|---|
| 1 | 邮件层字节归**本仓 `aimail-protocol`**，不归 did-sdk；did-sdk 侧删掉它自己的邮件面 | 协议版本不被 did-sdk semver 绑架；同一对象不留两份实现（A3）；上游不必知道邮件信封（N21 要求收件方自行重建 payload） |
| 2 | 锚点层收敛为 `aimail-protocol::anchor` | 收件方 SDK 要重建 `payload_hash`，第二份实现会违反 N21 |
| 3 | 密级由 `L0–L3` / `C0–C3` 改为 `plain`/`restricted`/`confidential`/`secret` | 与四层归属 `L0–L3` 解耦，并表达等级阶梯（§0.2） |
| 4 | 不实现指令类邮件的 `aud`/`nonce` | 属产品层，不在协议层扩字段（§12） |
| 5 | `DeliverOutcome` 保持三态 | 降级走 `Delivered` + 标记，不引入第四态（§5.5） |

---

## 1. 角色与职责（R1–R42）

四组职责，每组只列"谁做、输入、产出/失败"。

### 1.1 发送链路 R1–R8（SDK 内核）

| # | 职责 | 产出 / 失败语义 |
|---|---|---|
| R1 | 持有该地址的 `mail-signing` 私钥（seed 不出设备） | 缺失 ⇒ 不签名，邮件仍可发（降级，`did_unavailable`） |
| R2 | 持有效 `EmailBindingVC` | 过期/撤销 ⇒ 不签名（降级）并告警 |
| R3 | 持有 agent 署名文本（由指令邮件写入本地配置） | 为空 ⇒ 正文无尾部，不阻塞 |
| R4 | 组装正文 = markdown + `"\n\n-- \n"` + 尾部 | 顺序写死；**先拼尾、再哈希**（N3） |
| R5 | 计算 `Content-v1`（正文 + 逐附件 `name_hash`/`file_hash`） | 只对**自己手里的字节**求哈希（A2） |
| R6 | 计算 `rh` | 取提交的 To∪Cc |
| R7 | 组七行签名对象并签名 | 失败 ⇒ 不签名 |
| R8 | 产出 `DID-Signature` 头随提交 | — |

### 1.2 入口（网关 MTA）R9–R18

| # | 职责 | 说明 |
|---|---|---|
| R9 | 收件人白名单/board 过滤 | **不改写头**；被过滤地址拒绝投递并回报（`did_rcpt_filtered`） |
| R10 | 透传 `DID-Signature` | 出站头白名单；不剥不改不重签 |
| R11 | DKIM 只加头不改正文 | 改正文 ⇒ `error!` 日志 |
| R12 | 剥离邮件里已有的 `DID-Auth-Results` | 外部结论一律不可信 |
| R13 | 解析 `From` 与头；多 `From` 逐个处理 | 无头 ⇒ `did_absent`（**照收**） |
| R14 | 离线解 `did:key` + 时钟窗 | `did_unsupported` / `timestamp_out_of_window` ⇒ 收 + 标记 |
| R15 | 查锚定 + 用 `(did, from, issuer_did)` 重建 `payload_hash` | 五种 address reason（§8） |
| R16 | **失败路径归因**：仅在 R15 失败时用头重建七行做一次验签（不碰正文） | 通过 ⇒ 真声称 ⇒ 拒收；不通过 ⇒ 头被改 ⇒ 收 + 标记 |
| R17 | 写 `DID-Auth-Results`（按 mode 决定写什么） | §5.4 |
| R18 | 载荷构造：`body_signed` / `rcpt_*_raw` / 附件引用 / `results` / `gateway_time` | §3.6；**不含任何 hash** |

### 1.3 收件 agent（SDK 内核）R19–R31

| # | 职责 | 失败 reason |
|---|---|---|
| R19 | 系统邮件识别并分派（先于裁决） | 命中 ⇒ 处理并吞掉（豁免裁决） |
| R20 | ping/pong 拦截 | 命中 ⇒ 吞掉 |
| R21 | 解析头 + 时间窗（以 `gateway_time` 为基准） | `timestamp_out_of_window` |
| R22 | 用 `body_signed` 重算 `body_hash` | — |
| R23 | 下载附件字节并本地算 `name_hash`/`file_hash` | `attachment_fetch_failed` |
| R24 | 组 `Content-v1` 比 `bh` | `body_hash_mismatch` |
| R25 | 用 `rcpt_*_raw` 重算 `rh` | `rcpt_hash_mismatch` |
| R26 | 验签 | `signature_invalid` |
| R27 | 地址维度：复用 `results` 或自查锚定 | 五种 address reason |
| R28 | 地址维度交叉校验（冲突以自己为准，记 `address-conflict`） | — |
| R29 | 裁决：五档（§5.2） | — |
| R30 | 拒收：审计副本 + 台账 + 吞掉 | — |
| R31 | 放行：常规富化 → Session | — |

### 1.4 绑定、发行与运维 R32–R42

| # | 职责 | 执行方 |
|---|---|---|
| R32/R33 | 绑定：地址码/审批 + DID 挑战自证 → 写 `did_bindings` | 网关发行端 |
| R34/R35 | `DomainControl` 锚 + DNS TXT 核对（写/续 `EmailBinding` 前必做） | 网关 |
| R36/R37 | `create_anchor(EmailBinding)` → 签发 `EmailBindingVC`（含 `credentialStatus.anchorId`） | 网关 |
| R38 | 推送指令邮件（VC + agent 署名文本） | 网关 |
| R39 | 续期/撤销 + 推送 + 更新 `did_bindings` | 网关 |
| R40 | 指标（七类计数） | 网关 |
| R41 | `did status`（本地 VC/密钥/锚定有效性/鉴权方案，不在发信路径） | SDK |
| R42 | 审计（拒收副本、地址结论冲突事件） | SDK / 网关 |

---

## 2. 身份与密钥

### 2.1 一个地址一个 key

| 密钥 | 谁持有 | 用途 |
|---|---|---|
| 地址 Ed25519 key（一个 `did:key` DID） | 宿主进程（设备侧） | `DID-Signature` 邮件签名与 HTTP 请求签名（§7）共用这一把钥匙 |
| 地址 X25519 child | did-ddk KeyVault（从同一 Ed25519 seed 派生） | `sealed-v1` 加密协商；不可签名 |

X25519 child 只在 KeyVault 内派生：`x25519_sk = HKDF-SHA-256(address_ed25519_seed,
info="did-ddk/address-key-agreement/v1")`，通过 `derive_x25519` / `public_key` / `x25519_agree`
使用，seed 不出 vault。`did_api`、独立 `api-access` key、`key-encryption` key 与独立的
`KeyEncryption` anchor 均已删除。邮件签名和 API 认证共用同一个地址 DID。

### 2.2 绑定：`did_bindings` 是 1:N（轮换用）

```text
did_bindings(did PK, address, purpose, primary, active, approved_by, approved_at)
                   索引: (address, purpose, primary)
```

- 一个地址同一时刻只有一个 active address key（一个 did:key DID）；**只有一个
  `primary=1 AND purpose='mail-signing'` 的地址 DID**；
- 邮件签名与 HTTP 认证共用该 DID；不再有 `api-access` purpose；
- 轮换 = 用新地址 key 创建新的 EmailBinding anchor v2（含新的 `keyAgreementPublicKey`）并切
  primary，旧 row 保留用于验历史；`active=0` 立即失去该用途授权。

### 2.3 轮换与撤销

```text
轮换：加新地址 DID（purpose=mail-signing）→ 新 EmailBinding anchor v2 / keyAgreementPublicKey
      → 切 primary → 旧行保留（验历史）→ 旧锚 revoke；旧 X25519 child 保留以解旧邮件
撤销：置 active=0 / 撤销 EmailBinding 锚定
```

`did:key` 不可轮换 ⇒ 靠 1:N + `primary` 补偿；**不得**要求换邮箱地址。

### 2.4 授权来源必须分开

| 问题 | 谁回答 | 数据源 |
|---|---|---|
| 这个 DID 能否以这个地址发 HTTP 请求 | `did_bindings.active` | 网关本地库 |
| 这个 DID 能否签邮件 | `EmailBinding` 的 `revoked` / `valid_until` | 锚定 |

锚定到期**不得**导致 API 不可用（收信是拉取模型，吊销 API 等于失联）；只有显式撤销绑定才关 API。

---

## 3. 邮件层字节

### 3.1 `Content-v1` 投影

```text
Content-v1（UTF-8，每行以 \n 结尾，含最后一行）

  Content-v1[ enc=<none|sealed-v1>]
  {subject}
  sha256:<body_hash>
  {attachment_count}
  {i}\tsha256:<name_hash>\tsha256:<file_hash>
```

| 值 | 定义 |
|---|---|
| `body_hash` | `SHA-256(规范化 body)`：`\r\n`/`\r` → `\n`、每行去行尾空白、去末尾空行、末尾补一个 `\n` |
| `name_hash` | `SHA-256(UTF-8 文件名)`（先哈希以消除分隔符歧义） |
| `file_hash` | `SHA-256(附件原始字节)`——**由持有字节的一方各自算**（A2） |

- `body` **已含 agent 尾部**（R4 先拼、再哈希，N3）；
- 附件行按提交顺序，`{i}` 从 1 连续（N4）；
- `enc=` **缺省不写**（与无密级时代的字节一致）；出现 `sealed-v1` 时 `body_hash` 指向密文（§6）；
  老实现必须报 `sealed_unsupported`，**不得**把密文当正文展示。

### 3.2 收件人哈希 `rh`

提交的 To ∪ Cc → 去显示名/注释、取 addr-spec、小写、去空 → 字典序排序 → `\n` 拼接 → SHA-256。
`Bcc` **不参与**。

由此确定两条硬事实（不是缺陷，是语义）：

1. **签名不绑定信封收件人**（客户端发送时不知道最终信封，转发/别名还会改它）；
2. 因此"收件人能否验证自己是否被授权"在密码学上**没有答案**（总纲 §7 的备注）。
   一封邮件 = 一份签名对象；多份信封/多条投递共享同一份签名，详见设计文档 §6。

### 3.3 签名对象（七行）

```text
DID-Signature-v1
{did}
{from}
{t}
{vc}
{bh}
{rh}
```

**每行尾随 `\n`，含末行**（N1）。`vc` = `chain:<anchor_id>`；`bh`/`rh` = `sha256:<64hex>`。

### 3.4 `DID-Signature` 头

```text
DID-Signature: v=1; did="did:key:z6Mk…"; t=1765144656; s=<base64url(64B)>;
  vc="chain:<anchor_id>"; bh="sha256:<64hex>"; rh="sha256:<64hex>"
```

解析规则（N5）：先 unfold；unfold 后 > 998 octets 拒绝；拒绝重复参数；**容忍未知参数**（前向兼容）。

`bh`/`rh` **必须回显**：接收方拿自己算的值与会话头比对；头里没有声称值 ⇒ `signature_invalid`。
**先比对回显做归因，再验签确认**——验签始终权威（N8）。实测约 353 字节（折 5 行）。

### 3.5 `DID-Auth-Results`

```text
DID-Auth-Results: result=unknown; integrity=delegated; address=verified; did-id="did:key:z6Mk…"
DID-Auth-Results: result=failed; integrity=pass; address=failed; reason=anchor_revoked
```

| 字段 | 取值 | 语义 |
|---|---|---|
| `result` | `verified` / `failed` / `unknown` | 入口侧结论（**非权威**） |
| `integrity` | `pass` / `fail` / **`delegated`** | `delegated` = "MTA 未验完整性，收件方必须自验"，**不得读作通过** |
| `address` | `verified` / `failed` / `unknown` | 地址维度 |
| `reason` | §8 词表 | 失败归因（仅 `failed` 时可能带） |

### 3.6 端到端载荷（网关 → SDK）

只对带 `DID-Signature` 的记录追加：

```json
{ "signature": "<头原文>", "body_signed": "<record.body 原文>",
  "rcpt_to_raw": "…", "rcpt_cc_raw": "",
  "attachments": [{ "id": "att_1", "filename": "q3.pdf" }],
  "gateway_time": 1765144656,
  "results": "result=unknown; integrity=delegated; address=verified; …" }
```

- **刻意不含任何 hash**（A2）；附件哈希由 SDK 下载字节自己算；
- `body_signed` 上限 **1 MiB**，超限 ⇒ 置 `not_verifiable`（不得改成"下发哈希"）；
- `gameway_time` 是 SDK 的时钟基准（避免主机漂移导致"网关过、SDK 拒"）。

### 3.7 附件

| 环节 | 规则 |
|---|---|
| 哈希 | 明文字节哈希进 `Content-v1`（`file_hash`）；由收件方下载后自己算 |
| 取不回 | `attachment_fetch_failed` ⇒ 收 + 标记 |
| 改名/重排/替换 | 视为篡改 ⇒ `body_hash_mismatch`（reason 带附件维度便于归因） |
| 上限 | 沿用现有附件限额；密封时密文比明文长约 16 B/附件 |

---

## 4. 锚定层

### 4.1 `AnchorRecord` 与 `anchor_type`

```text
AnchorRecord { anchor_id, anchor_type, submitter_id, issuer_did,
               delegated_by_did, payload_hash, revoked, created_at, valid_until }
```

`anchor_type` 是**扁平枚举**（无继承）：只决定 `payload_hash` 承诺的对象。AIMail 数据锚只使用
`EmailBinding`、`DomainControl`（Host 证据由 did-sdk 的 HostIdentityAnchor 等表达）。

### 4.2 `EmailBinding` anchor v2 preimage

```text
payload_hash = "blake2b:" + BLAKE2b-256(
  "EmailBinding-v2\n{did}\n{email}\n{issuer_did}\n{keyAgreementPublicKey}\n" )
```

五行、每行尾随 `\n`；任一字段含 `\n`/`\r` 必须拒绝；`email` 去空白后小写。
`keyAgreementPublicKey` 是 32 字节 X25519 公钥的 canonical unpadded base64url。
`public_payload` 固定为 `{"did": "...", "keyAgreementPublicKey": "..."}`；anchor profile 为
`anchor.email-binding/v2`。Claim context 是
`AnchorClaimContext::EmailBinding { did, email, key_agreement_public_key }`。

**复用结构，不复用构造**：与其它 `anchor_type` 共用 `AnchorRecord`，但 preimage 是类型特定的明文。

### 4.3 `DomainControl` 与 DNS TXT

```text
payload_hash = "blake2b:" + BLAKE2b-256( "DomainControl-v1\n{domain}\n{issuer_did}\n" )
```

引导顺序（不能反）：

```text
1. 发行方创建 DomainControl 锚定 → anchor_id
2. 域名所有者发布 TXT: _email-verification.<domain>  "ev-anchor=chain:<anchor_id>"
3. 每次写/续 EmailBinding 前，重做第 2 步解析与锚定核对
```

缺 TXT ⇒ **明确失败**（`domain_control_required`）；域名易主 ⇒ TXT 变更 ⇒ 后续校验失败。

### 4.4 地址 X25519 child：并入 EmailBinding anchor v2

EmailBinding anchor v2 的 `public_payload` 携带 `{did, keyAgreementPublicKey}`，preimage 承诺同一字段。
不存在独立的 `KeyEncryption` anchor、key list 或 `api-access` key。发送方按 email 解析 active
EmailBinding anchor v2（`GET /api/v1/did/anchor/email/{email}?nonce=...`），一次得到 DID、email、
keyAgreementPublicKey 并验证 AnchorProof 与 claim；`kid` = 该 EmailBinding anchor id。

验证方不重算 Ed25519→X25519 派生关系；归属由 EmailBinding anchor v2 的 issuer / AnchorProof / Host
evidence 签名覆盖。

AnchorProof 的信任根只来自验证方 Host 的已签名 `host-trust-roots` 文档
（did-sdk `HostRuntime::trust_roots()`）。首次初始化时由 Host bootstrap 选择显式 trust-roots
file 源或发布编译 bundle，此后只读 Host store 文档；后续变更只能走
`replace_trust_roots`。AIMail 不再有 `AIMAIL_ATTESTATION_TRUST_ROOT`、来源 trust-root 配置或
产品内编译默认根；验证统一经过 did-sdk `AnchorVerifier` 的 AnchorProof-v1 与冻结的 claim
registry（EmailBinding v2 / DomainControl v1 / HostIdentityAnchor v1），生命周期与 claim 的
固定顺序由 did-sdk 执行。

### 4.5 `issuer` 语义

| 字段 | 含义 | 进 preimage |
|---|---|---|
| `issuer_did` | 语义发行方 = **信任链根**：对这 binding 负责的一方 | **是** |
| `submitter_id` | 实际提交者（治理审计） | 否 |
| `delegated_by_did` | 代理方（自我提交为 None） | 否 |

理由具体：若用 `submitter_id`，同一条绑定在"自提交"与"代理提交"两条路径上哈希会跳变 ⇒ 续期后所有
已发出的 VC 的 `anchor_id → payload_hash` 全部失配。推论：**先查锚定、再重建哈希**；发行方轮换
`controller_did` 不影响已创建的锚定（记录冻结创建时的值）。

### 4.6 生命周期

| 规则 | 说明 |
|---|---|
| 有效期权威 | 锚定的 `valid_until`；VC 的 `expirationDate` 仅客户端约束（冲突以锚定为准，N13） |
| 撤销 | **即时生效**，不受 `valid_until` 约束（N14） |
| 事实锚不可替换 | `credentialStatus.anchorId` 在 VC 哈希内（N15）：换锚 = 撤销 + 新建 + 重签 VC |
| 撤销权限 | 服务端拒绝非本发行方撤销（N16） |

### 4.7 原语分层

| 层 | 原语 | 理由 |
|---|---|---|
| 锚定承诺（`payload_hash`） | **BLAKE2b-256**（`blake2b:`） | 与链侧一致（同层两算法才是真不一致） |
| 邮件内摘要（`bh`/`rh`/`name_hash`/`file_hash`） | **SHA-256**（`sha256:`） | 永不落链，与 DKIM/TLS 同族，第三方零额外依赖 |

注意 `BLAKE2b-256` 不是 512 截断、不是 BLAKE2s-256：摘要长度是参数。

---

## 5. 判定

### 5.1 `verified` 的定义（收件方）

> `verified` = 收件方**自己**完成下列七项且全部通过，且锚定当时有效。任何一项没做，最高只能到 `not_verifiable`。

| 维度 | 检查 | 失败 reason |
|---|---|---|
| ① 内容未改 | `Content-v1` 重算 == 头里 `bh` | `body_hash_mismatch` |
| ② 收件人未改 | `To ∪ Cc` 重算 == 头里 `rh` | `rcpt_hash_mismatch` |
| ③ 附件未改 | 下载字节算 `name_hash`/`file_hash` | `attachment_fetch_failed` / `body_hash_mismatch` |
| ④ 签名有效 | 七行 + `did:key` 公钥 | `signature_invalid` |
| ⑤ 时效 | `t` 与 `gateway_time` 差 ≤ ±300s | `timestamp_out_of_window` |
| ⑥ 地址归属 | 锚定存在 / 类型对 / `payload_hash` 重建相等 | `anchor_not_found` / `_type_mismatch` / `_hash_mismatch` |
| ⑦ 生命周期 | 未撤销、未过期 | `anchor_revoked` / `anchor_expired` |

### 5.2 reason 词表与五档判定

| reason | 判定档 | 处置 |
|---|---|---|
| `did_absent` | absent | **照常收**（混态兼容） |
| `did_unsupported` | degrade | 收 + 告警 |
| `not_verifiable`（缺字段/超 1 MiB） | degrade | 收 + 告警，**永不等价 `verified`** |
| `signature_invalid` / `body_hash_mismatch` / `rcpt_hash_mismatch` / `timestamp_out_of_window` | reject | 拒（审计副本） |
| `anchor_not_found` / `_type_mismatch` / `_hash_mismatch` / `anchor_revoked` / `anchor_expired` | reject | 拒 |
| `chain_unavailable` / `attachment_fetch_failed` | degrade | 收 + 标记（**不拒**） |
| `sealed_unsupported` / `kem_no_slot` / `kem_no_key` / `downgrade` | reject / degrade | §6.7 |
| `verified` | accept | 收 |

**拒 = 不进 LLM、不写常规索引、写审计副本**；因为已落地，**必须 ack**（总纲 A4）。

### 5.3 降级

| 情形 | 处置 |
|---|---|
| 载荷缺字段（旧网关） | `not_verifiable`：收 + 告警 |
| `body_signed` 超长（>1 MiB） | 同上——**不能改成下发哈希**（那又变成让对方出题） |
| 附件取不回 | `attachment_fetch_failed`：收 + 标记（严格模式可拒） |
| 锚定源不可用 | `chain_unavailable`：收 + 标记 |

`not_verifiable` 永不等于 `verified`（N11）。

### 5.4 入口模式 transparent / verified / trusted（网关侧）

| | **transparent 透明转发** | **verified 只验地址**（默认） | **trusted 地址 + 完整性** |
|---|---|---|---|
| 网关做什么 | 完全不验：不解析、不查锚定、不写结论 | R12–R18 的地址维度 | verified ＋ 用**同一份**规范复算外签（不解密） |
| 网关写什么 | 不写 `DID-Auth-Results` | `address=…`、`integrity=delegated` | 同上，`integrity=pass\|fail`（标注来源） |
| 入口能拒收吗 | 否 | 仅"锚定失败 + 归因通过" | 同上 ＋ 可选"完整性失败且归因通过"（`enforce`） |
| 对下游要求 | **必须自验身份**（自查锚定）＋ 自算完整性 | 自算完整性即可 | 无需自算也能用结论，但**能自算仍必须自算**（N24） |

三条边界：①`transparent` 不是"更安全"是"更省"（选它必须在启动日志与指标里告警）；②`trusted` 不违反"一份实现"（同一份规范执行两次）；
③任何模式下结论**都不是担保**，SDK 必须自算。

### 5.5 与"落地/ack"的关系

判定 → 处置（`Delivered` / `Dropped` / `Refused`）与 ack 语义属**交付语义**，由内核引擎实现
（设计文档 §6）；本文只约束"什么结论对应什么处置"（§5.2）。三态定义见 M2 §2.2。

---

## 6. 内容密封 `sealed-v1`

### 6.1 两层签名，一个封套

```text
明文层  Content-v1(明文) ── 内签 ──→ 收件方验"内容是谁写的"（解封后）
                              │
                        sealed-v1 封套（AEAD）
                              │
密文层  Content-v1(sealed) ── 外签 ──→ 路径上任一方验"这段密文是谁发的、没被换过"（不解密）
```

**为什么必须两层**（缺一层会坏在哪）：

| 只签明文 | 后果 |
|---|---|
| 外层无签名覆盖密文 | 中间人可整块替换密文、或把 `sealed-v1` 降级成明文；收件方只能靠解密失败察觉，且**无法归因** |

| 只签密文 | 后果 |
|---|---|
| 解封后无来源背书 | 只证明"这段密文是某人发的"，证明不了"明文是他写的"——任何持密文者可解封后用自己的密钥重封再签 |

### 6.2 机密性四级（`plain`–`secret`，由发件人选择）

| 级 | 形态 | 强度 | 体积代价 |
|---|---|---|---|
| **`plain` 明文（默认）** | 只签名 | 无机密性（只有真实性与完整性） | 0 |
| **`restricted` 共享内容密钥** | 1 份密文 + 每收件人 1 个 KEM 槽 | 抗服务商；**收件人之间可对照正文** | +约 350 B/收件人 |
| **`confidential` 逐收件人独立内容密钥** | 正文逐人独立密文；附件仍共享 | 正文逐人隔离 | 正文 ×收件人数 |
| **`secret` 逐人独立 + 附件独立** | 正文与每个附件都逐人独立 | 正文与附件全部逐人隔离 | （正文+附件）×收件人数 |

四级都不提供**前向保密**（静态 X25519）；`kem` 槽位可日后换棘轮，本期不承诺。
不变式：**无自己的槽 ⇒ 不得读到明文**（N28）。

### 6.3 封套与 KEM 槽

```text
Envelope {
  v: 1, alg: "x25519-xchacha20poly1305",
  ciphertext_hash: "sha256:<hex>",     # 外签覆盖
  inner_bh: "sha256:<hex>",            # 明文 Content-v1 的 body_hash（外签覆盖，便于对齐）
  slots: [ KemSlot { recipient_did, eph_pub, wrapped_key } ]   # 每收件人一条，含发件人自己
}
```

- 内容密钥 K（32 B 随机）；XChaCha20-Poly1305；正文与附件各自独立 nonce（由 K 派生）；
- X25519 child 由 KeyVault 从地址 Ed25519 seed 域分离派生：`HKDF-SHA-256(ed25519_seed,
  info="did-ddk/address-key-agreement/v1")`；seed 不出 vault；解封用 KeyVault `x25519_agree`；
- 槽位用收件人 EmailBinding anchor v2 的 `keyAgreementPublicKey` 封装，`kid` = 该 EmailBinding
  anchor id；发件人自己也留一槽（发件箱可读）。

### 6.4 附件

| 环节 | 规则 |
|---|---|
| 上传 | 客户端**先加密再上传**；网关只存不透明字节（可见大小与时间） |
| 哈希 | 明文哈希进内签（`Content-v1` 的 `file_hash`）；密文哈希进外签 |
| 下载 | 收件方取密文 → 解密 → 用明文字节校验内签里的 `file_hash` |
| 失败 | 明文字节不符 ⇒ `body_hash_mismatch`（带 `filename`） |

### 6.5 密钥发布与轮换

```text
发布：随 EmailBinding anchor v2 的 public_payload 发布（§4.2/§4.4）；没有独立 KeyEncryption 锚
查询：发送方按 email 解析 active EmailBinding anchor v2，一次得到 DID、email、keyAgreementPublicKey
      并验证；**不接受"网关说这是他的公钥"**
轮换：地址 DID 轮换时创建新 EmailBinding anchor v2（新 keyAgreementPublicKey）并 revoke 旧锚；
      旧 X25519 child 保留以解旧邮件
```

### 6.6 版本位与地基（M1 铺，M3 实现）

| # | 地基 | 位置 |
|---|---|---|
| 1 | `DID-Signature` 已有 `v=1`；v2 预留 `enc=`/`kem=` 参数 | §3.4（解析器已容忍未知参数，N5） |
| 2 | `Content-v1` 首行的 `enc=` 可选位（缺省与今天字节一致） | §3.1 |
| 3 | 载荷 `did` 对象预留 `enc` 子对象 | §3.6 |
| 4 | 错误码 `sealed_unsupported` / `kem_no_slot` / `kem_no_key` | §8 |
| 5 | 配置位（密封开关、默认密级） | M3 §3.6（语义）+ 设计文档 §4（类型） |
| 6 | `EmailBinding` v2 preimage（含 keyAgreementPublicKey） | §4.2/§4.4 |
| 7 | 老实现遇 `sealed-v1`：**必须明确拒绝**并报 `sealed_unsupported`，不得当正文展示 | §6.7 |

### 6.7 拒绝与降级

| 情形 | reason | 处置 |
|---|---|---|
| 老实现遇 `sealed-v1` | `sealed_unsupported` | 不展示正文；收 + 标记 |
| 不是收件人（无槽） | `kem_no_slot` | 存密文、不投递、不索引 |
| 发件选了密级但收件人无加密公钥 | `kem_no_key` | **发送失败**，不静默降级为明文 |
| 对端声明 sealed 却收到明文 | `downgrade` | 告警（严格策略可拒） |
| 解封失败（MAC 不符） | `not_verifiable` | 收 + 标记，不展示正文 |
| 外签失败 | `signature_invalid` | 拒（密文来源不可信） |

### 6.8 边界（必须写进产品说明）

| 项 | 结论 |
|---|---|
| 元数据 | From/To/Subject/时间/大小仍明文 |
| 服务端能力 | 正文不可读 ⇒ 服务端正文分析失效（本体系的分析本就在客户端，故不受影响） |
| 前向保密 | 无（静态 X25519） |
| 私钥丢失 | 历史密文不可读；托管（escrow）与"服务商不可读"互斥，本期不做托管 |
| 群组/列表/转发 | 需重新封装；本期不支持，明确报 `sealed_unsupported` |
| 本地存储 | 默认存**明文**（设备即信任边界）＋0600；可选只存密文 |

---

## 7. HTTP 认证（DID 签名请求）

### 7.1 注册：挑战一次

```text
1. SDK 使用该地址的 Ed25519 did:key（与邮件签名同一个 DID）
2. POST /api/v1/did/enroll {did, address}        → 200 {challenge, expires_at}
3. SDK 签 "GatewayAccess-v1\n{did}\n{address}\n{challenge}"
4. POST /api/v1/did/enroll {…, s}                → 校验地址码/审批 + 验签
5. 写 did_bindings(did, address, purpose=mail-signing) → 200 {binding_id}
```

`GatewayAccess-v1` 是 did-sdk 已有、此前未被生产使用的签名对象；两端绑定都已导出，不新造格式。

### 7.2 稳态：每请求签一次

```text
AIMail-Request-v1
{METHOD}            # 大写
{PATH_AND_QUERY}    # 线路上的原始 target，含查询串，保持 URL 编码
{T}                 # Unix 毫秒
{BODY_SHA256}       # body 的小写 hex；空 body 用 sha256("")
{DID}
{ADDRESS}           # 本请求代表的地址，小写
```

头：

```text
Authorization: AIMail-DID v=1; did="did:key:z6Mk…"; addr="alice@example.com"; t=1765144656789; s=<base64url>
```

`did` 与 `addr` **必须进签名基串**（否则把签名搬到另一地址就成立，N26）。

### 7.3 时间窗与重放

- 时间窗：`now-300s ≤ t ≤ now+5s`（与 `DID-Signature` 同一套窗口语义）；
- 重放：v1 协议本身无 nonce，**不是回归**；加固做法＝写操作带 `X-Aimail-Nonce`，服务端对 `(did, nonce)`
  做有界去重；读操作天然幂等，可不带（N27）。

### 7.4 验签顺序（失败码要能归因）

```text
① 解 did → 公钥（正向缓存 5 分钟，负缓存 60 秒）
② did_bindings 查 (did, address)：未绑定 ⇒ 401 did_unbound
③ 时间窗 ⇒ 401 timestamp_out_of_window
④ nonce 未使用（TTL = 窗 2 倍）⇒ 409 replay_detected
⑤ 规范形重建 + 验签 ⇒ 401 signature_invalid
⑥ 归属校验：请求作用域内的地址必须由该 did 绑定 ⇒ 403 not_the_did_owner
⑦ 通过 → 正常处理
```

### 7.5 与邮件锚定的关系

见 §2.4：**锚定到期不关 API**；显式撤销绑定才关。两条授权线互不影响。

### 7.6 M3 鉴权（全新安装）

M3 用户/agent 请求只使用 DID 鉴权；**没有 HMAC 双轨、`auth_scheme` 切换或退役阶段**。
M1/M2 的共享秘密、旧 key 和旧客户端不进入 M3。

### 7.7 算力与可选项（实测参考）

| 项 | 数值 |
|---|---|
| Ed25519 验签 | 128 µs（Python+OpenSSL 实测；Rust 预期 50–70 µs） |
| 每请求增量 | 约 +126 µs ⇒ 100 rps 占单核约 1.3% |
| 负载分布 | 收信走 SSE，鉴权落在**建连**与 pending/ack，不按信计费 |
| 可选 | 挑战换 15 分钟会话令牌（仍是 DID 派生物；库里无共享秘密） |

---

## 8. 错误码总表

| 类别 | 码 | 侧 | 判定 |
|---|---|---|---|
| 缺签名 | `did_absent` | 收件 | absent（照收） |
| 不支持 | `did_unsupported` | 收件 | degrade |
| 签名 | `signature_invalid` | 收件 | reject |
| 内容 | `body_hash_mismatch` / `rcpt_hash_mismatch` | 收件 | reject |
| 时效 | `timestamp_out_of_window` | 收件 | reject |
| 锚定 | `anchor_not_found` / `anchor_type_mismatch` / `anchor_hash_mismatch` | 收件 | reject |
| 生命周期 | `anchor_revoked` / `anchor_expired` | 收件 | reject |
| 锚定源 | `chain_unavailable` | 收件 | degrade（不拒） |
| 附件 | `attachment_fetch_failed` | 收件 | degrade |
| 不可验 | `not_verifiable` | 收件 | degrade（≠ verified） |
| 发送侧 | `did_unavailable` / `did_rcpt_filtered` / `domain_control_required` | 发送 | 发送失败 |
| 密封 | `sealed_unsupported` / `kem_no_slot` / `kem_no_key` / `downgrade` | 收/发 | §6.7 |
| HTTP 认证 | `did_unbound` / `timestamp_out_of_window` / `replay_detected` / `signature_invalid` / `not_the_did_owner` | 网关 | 401/403/409 |

---

## 9. 不变量（评审与测试的唯一打勾清单）

### 9.1 字节层

| ID | 不变量 |
|---|---|
| **N1** | 签名对象七行，每行（含末行）以 `\n` 结尾（向量 `bytes_hex` 以 `0a` 结尾；`len == Σline+7`） |
| **N2** | `Content-v1` 首行恒以 `Content-v1` 开头（`enc=` 缺省时逐字节等于旧实现） |
| **N3** | `body` 已含 agent 尾部；顺序是**先拼尾、再哈希**（向量含"含/不含尾部"两例） |
| **N4** | 附件条目数 == `attachment_count`，`{i}` 从 1 连续（向量 0/1/2 附件） |
| **N5** | 头解析：先 unfold；≤998 octets；拒绝重复参数；容忍未知参数 |
| **N6** | `bh`/`rh` 回显与签名对象第 6/7 行**逐字节同源**（不许二次计算） |
| **N7** | `rh` 大小写不敏感 |
| **N8** | 改任一头字段 ⇒ 验签失败；改回显 ⇒ 归因为 `*_hash_mismatch` |

### 9.2 信任边界

| ID | 不变量 |
|---|---|
| **N9** | 进入比对环节的 hash 一律验证方本地计算；**载荷里不出现 hash** |
| **N10** | 收件方不采信 MTA 结论里的任何完整性含义；地址维度只作交叉校验 |
| **N11** | 缺字段/附件取不回/超长 ⇒ `not_verifiable`，**永不等于 `verified`** |
| **N12** | 系统邮件只接受来自本地配置的网关地址 |

### 9.3 生命周期

| ID | 不变量 |
|---|---|
| **N13** | 锚定 `valid_until` 是有效期权威；VC 的 `expirationDate` 仅客户端约束 |
| **N14** | 撤销即时生效，不受 `valid_until` 约束 |
| **N15** | 事实锚不可替换（`credentialStatus.anchorId` 在 VC 哈希内） |
| **N16** | 服务端拒绝非本发行方的撤销 |

### 9.4 投递、路由与入口

| ID | 不变量 |
|---|---|
| **N17** | To/Cc 头不改写；被过滤地址拒绝投递并双通道回报 |
| **N18** | `DID-Signature` 不剥不改；入口必剥外部 `DID-Auth-Results` |
| **N19** | 多 `From` 逐地址判定，缺头者 `did_absent`，整封不得 `verified` |
| **N20** | DSN / `MAIL FROM:<>` 不参与验证 |
| **N21** | 完整性**只有一份实现**（`aimail-protocol`）；MTA 是否计算由 mode 决定，但结论永不是权威 |
| **N22** | 入口只在"锚定失败 + 归因通过"时拒收；其余一律放行 |

### 9.5 身份、密钥与投递收尾

| ID | 不变量 |
|---|---|
| **N26** | HTTP 规范形必须含 `did` 与 `addr`（否则签名可搬到别的地址） |
| **N27** | 写操作可带 `X-Aimail-Nonce`；重复 nonce 必须被拒（读操作可不带） |
| **N28** | 密封邮件：无自己的 KEM 槽 ⇒ 不得读到明文，也不得把密文当正文投递给模型 |
| **N29** | 私钥与 seed **不出设备、不出内核边界**；任何"把私钥或 seed 传出去签名"的接口都不合规 |
| **N30** | 密钥用途不匹配 ⇒ **拒签**（地址 Ed25519 key 用于邮件签名与 HTTP 请求签名；X25519 child 只用于协商，不能签名；网关同样校验请求/签名用途） |
| **N31** | X25519 child 公钥只随 EmailBinding anchor v2 的 `public_payload.keyAgreementPublicKey` 发布，与地址 DID 在同一 claim；不再有独立 KeyEncryption 锚或 key list |
| **N32** | 能力位缺失或为 false ⇒ 显式报 `*_unsupported`，**不得静默走替代路径**；四前端对同一能力位必须给出一致结论 |
| **N33** | 拒收（`Refused`）与落地式丢弃（`Dropped`）必须先落审计副本再 ack（A4）；用"不 ack"表达拒收属于缺陷 |
| **N23** | 锚定查询有负缓存、限流与硬超时；超时按 `chain_unavailable` 放行 |
| **N24** | `integrity=pass` 只能由 trusted 且由 MTA 计算得出并标注来源；任何模式下 SDK 都必须自算 |
| **N25** | 多收件人共享同一份签名对象：不得假定"逐副本不同签名"；需逐人不同内容时必须发多封 |

---

## 10. 向量要求（规范级）

| 向量文件 | 必须覆盖 | 消费方 |
|---|---|---|
| `content_v1.json` | 0/1/2 附件；含/不含尾部；`enc=none` 与缺省逐字节一致 | 三语言 + 网关 |
| `did_signature.json` | 七行字节（`bytes_hex`）、头编解码、353 字节样例、未知参数容忍 | 三语言 + 网关 |
| `results.json` | `DID-Auth-Results` 编解码与四字段取值 | 网关 + SDK |
| `reason_verdict.json` | §5.2 每个 reason → 五档判定 | 三语言 |
| `anchor_preimage.json` | `EmailBinding` v2 / `DomainControl` 的 preimage 与 `payload_hash` | 网关 + SDK |
| `sealed.json` | 封套结构、槽位、`sealed_unsupported` / `kem_no_slot` / `kem_no_key` | 三语言 |
| `http_auth.json` | 规范形、头、错签/越窗/重放用例 | 网关 + SDK |

规则：向量是**规范的一部分**（改字节必须改向量）；三语言与网关跑同一批文件；向量与本文冲突时以本文为准并立刻改向量。

---

## 11. 对外部规范的修订请求

本文依赖两份外部权威（DID 邮件签名规范、邮件事务协议），实施中发现下列不一致，需要规范方确认：

| # | 外部规范 | 现状 | 需改成 | 依据 |
|---|---|---|---|---|
| 1 | 字段表 | 只有 `v/did/t/s/vc` | 增 `bh`、`rh` | §3.4 |
| 2 | 正文哈希 | DKIM 规范化 MIME | `Content-v1` 的 `body_hash` | §3.1 |
| 3 | 附件 | 未覆盖 | 各字段先求哈希再入投影 | §3.1 |
| 4 | 收件人哈希 | 取自 SMTP `RCPT TO` | 取自客户端提交的可见 To∪Cc | §3.2 |
| 5 | 签名对象 | 七行，尾随 `\n` | **不变**（由本仓适配） | §3.3 |
| 6 | 判定顺序 | 先验签再比对第 6/7 行 | 先比对回显做归因，再验签确认 | §3.4 |
| 7 | 摘要算法 | 锚点层 SHA-256 明文行 | 锚点层 BLAKE2b-256；邮件层 SHA-256 | §4.7 |
| 8 | `issuer_id` | 未指明对应链上字段 | ≡ `AnchorRecord.issuer_did`，先查记录再重建 | §4.5 |
| 9 | 接收方能力 | 只要求 MTA 验证并注入 | 增：**最终消费者应能独立复验** | §5.1 |
| 10 | 结论取值 | 只有 verified/failed | 增 `not_verifiable` 与 `integrity=delegated` | §3.5、§5.3 |
| 11 | 服务商约束 | 只约束"不得代签" | 增：**也不得代拼正文尾部** | §1.1 R4 |
| 12 | `IssuedVc` preimage | 五行明文 | 与代码不一致（实为 BLAKE2b over VC JSON），启用前须二选一 | §4.2 |

---

## 12. 明确不纳入本规范

| 议题 | 归属 |
|---|---|
| 指令类邮件的受众绑定与幂等（`aud`/`nonce`） | **产品层**，不在本规范与本次改造范围内 |
| Bcc 的处理 | 默认**不处理**（出站无 `bcc`；入站不展开、不特意拒绝），开启需改配置并重启；与本规范的字节无关 |
| 封套的前向保密、群组/列表重新封装 | 未设计；遇到即报 `sealed_unsupported` |
| 托管/escrow 解密密钥 | 与"服务商不可读"互斥，本期不做 |
