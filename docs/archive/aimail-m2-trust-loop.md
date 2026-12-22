# M2：SDK 中心的端到端可信最小闭环（详细设计 / 规范）

状态：里程碑设计 v1（2026-11-30）。上位文档：[`aimail-core-master-plan.md`](aimail-core-master-plan.md)（总纲）。
依赖：[`aimail-m1-carrier-migration.md`](aimail-m1-carrier-migration.md) 必须已验收（地基冻结）。

> M2 的目标不是"上一个功能"，而是**把可信语义完整地立起来**：地址真实性、内容完整性、时效、撤销、
> 全部有判据、有处置、有证据、有 ack 语义。网关只做"透传 + 载荷补齐 + 只读锚定代理 + 最小发行"。
> 信任根仍是集中式（网关/运营方持有锚定记录）——这一点必须写进所有对外说明。

---

## 1. 边界

### 1.1 做

| 类别 | 内容 |
|---|---|
| 协议 | `aimail-protocol::mail`（Content-v1、头、结论、reason、verdict）+ `::anchor`（三种 preimage、生命周期） |
| 密钥 | 本地 DID 生成、`did/<addr>/keys/`、`binding.did_*` 落盘 |
| 出站 | 客户端拼尾部 → 组 `Content-v1` → 七行 → 签名 → `DID-Signature` 头 |
| 入站 | 独立复算 → 验签 → 锚定（`selfcheck`）→ 裁决 → 收 / 拒（落审计副本）→ **ack** |
| 发行（最小） | DID 挑战绑定 + `EmailBinding` 锚（集中式）+ VC 走系统邮件 + 落盘 + `did status` |
| 网关 | ① 头白名单透传 ② 载荷补 `did` 对象 ③ 只读锚定代理 ④ 最小发行端点 |
| 策略 | `Off` / `Record`（默认）/ `Enforce`（可开） |

### 1.2 不做（留给 M3/M4）

| 不做 | 归属 |
|---|---|
| 网关 MTA 侧地址检查（mode B）、`DID-Auth-Results` | M3 |
| 正文/附件加密（`sealed-v1`） | M3 |
| DID HTTP 鉴权 | M3 |
| `DomainControl` + DNS TXT 自动化、自动撤销/续期、`did_bindings` 1:N 治理 | M4（M2 只做一次性最小发行，见 §3） |
| 链节点接入、去中心化锚定 | M4 |
| mode C（入口完整性复核）、`recipient_binding` 的任何非默认档位 | M4 |

---

### 1.3 对现有用户流程的影响

**新地址：用户手工步骤完全不变**（申请页 → 激活 prompt 邮件 → 粘贴进对话 → 工具调用）。
改变的只是**接口字段**与**失败路径**，用户看不到新步骤、新弹窗、新审批。

| 触点 | M2 之后 | 是否用户可见 |
|---|---|---|
| 申请页 → 激活 prompt 邮件 | 不变（契约附 A 原文不动，邮件里不出现 DID） | 否 |
| `aimail_address(action=bind, email, code, gateway_url)` | 工具名与参数**不变**（§3.1 参数面棘轮不动） | 否 |
| 激活 HTTP 请求 | 体里**多两个字段**：`did` + 对"code+email+ts+did"的**自签证明**（不是两段式挑战：激活码本身一次性，足以防重放）⇒ **仍 1 次请求** | 否 |
| 激活 HTTP 响应 | 多 `anchor_id` / `did_state`（可选内联 VC）⇒ 不需要额外系统邮件（异步发行才用系统邮件，M3 起） | 否 |
| 工具返回给模型 | 只增可选字段（如 `did_bound`、`expires_at`） | 否 |
| 后续 `role_calibrator()` / welcome 链路 | 不变 | 否 |

**唯一有用户可见影响的三种情形**：

| 情形 | 行为 | 为什么 |
|---|---|---|
| 网关声称支持 DID 但登记失败 | **绑定整体失败**，返回明确错误码（fail-closed） | 否则会出现"绑定成功但永远不签名"的静默状态，比失败更难诊断 |
| 网关不支持 DID | 绑定成功，`did status` 显示"网关不支持" | 不能让新 SDK 卡在旧网关上 |
| **存量已绑定地址** | 没有 `did_*` 字段 ⇒ **必须重新激活一次**（拿新激活码走同一流程）；没有补绑/不消耗激活码的旁路 | 存量地址在重新激活前发出的邮件只能得到 `did_absent`（照收但不 verified）；这个不对称要有产品口径 |

**契约含义**：binding 只能由激活码产生（契约 §3.1），所以存量地址的 DID 化与新增地址走同一条路——重新激活一次。M2.5 的审批环节只服务于新绑定，不承担其他旁路。

---
## 2. 可信语义的完整定义（本里程碑的核心交付）

### 2.1 "verified" 到底是什么

> `verified` = **本 SDK 自己**完成了下列全部检查且全部通过，且锚定记录当时有效。
> 它不是"网关说通过"，也不是"有签名头"。任何一个环节没做，最高只能到 `not_verifiable`。

| 维度 | 检查 | 判据来源 | 失败 reason |
|---|---|---|---|
| ① 内容未改 | `Content-v1` 重算 == 头里 `bh` | 本地字节（A2） | `body_hash_mismatch` |
| ② 收件人未改 | `To ∪ Cc` 重算 == 头里 `rh` | 载荷给的原始头（`rcpt_*_raw`） | `rcpt_hash_mismatch` |
| ③ 附件未改 | 逐个下载字节算 `name_hash`/`file_hash` | 本地下载字节 | `attachment_fetch_failed` / `body_hash_mismatch` |
| ④ 签名有效 | 七行对象 + `did:key` 公钥 | 本地验签（A1） | `signature_invalid` |
| ⑤ 时效 | `t` 与 `gateway_time` 差 ≤ ±300s | 载荷 `gateway_time` | `timestamp_out_of_window` |
| ⑥ 地址归属 | `anchor` 存在 / 类型对 / `payload_hash` 重建相等 | 锚定记录（集中式） | `anchor_not_found` / `_type_mismatch` / `_hash_mismatch` |
| ⑦ 生命周期 | 未撤销、未过期 | 锚定记录 | `anchor_revoked` / `anchor_expired` |

上表只列**可信性维度**（①–⑦）。网关的 at-least-once 重投由 `message_id` 幂等吸收（内核既有能力），
不进可信判定；指令类邮件的受众/幂等属产品层，不在本方案内。

### 2.2 三态与 ack（M1 已铺，M2 启用）

| 判定 | 落地 | 进 Session | ack | 证据 |
|---|---|---|---|---|
| `Delivered` | 是 | 是 | 是 | 常规 inbound 索引 |
| `Dropped{reason}` | 是（审计副本） | 否 | **是** | `did/rejected/<mail_id>.json` |
| `Refused{reason}` | 否 | 否 | 否 | 台账行（宿主拒绝/建不出会话） |

**降级不是第四种状态**：`chain_unavailable` / `attachment_fetch_failed` / `not_verifiable` 一律走 `Delivered`，
只是**带标记**（台账记 reason、载荷标 `did_verdict=degraded`）。这样 M1 冻结的 `DeliverOutcome` 三态保持不变。

**为什么 `Dropped` 必须 ack**：V2 是 at-least-once 拉取；不 ack ⇒ 网关保留 pending ⇒ 下一轮重投 ⇒ 同一封被无限拒收。
拒收的语义是"我收到了、我判定不可信、我留了证据、不要再发"，不是"我没收到"。

### 2.3 三档策略的精确语义

| 策略 | 收件行为 | 适用 |
|---|---|---|
| `Off` | 不解析、不验、不记录（等价 M1） | 灰度前、故障兜底 |
| `Record`（**M2 默认**） | 全流程照做 + 写台账与 `did status`，但**一律投递**（含验签失败件，带 `did_verdict=failed` 标记） | 建立统计基线、避免误伤 |
| `Enforce` | 按 §2.2 三态处置（`Dropped` 即拒收；降级仍投递） | 统计稳定后按地址/域开启 |

`Record` 不得被读作"已验证"：台账里必须能区分 `verified` / `failed` / `not_verifiable` / `absent`。

---

## 3. 最小发行（M2 必须含，否则闭环不成立）

> 为什么必须：锚定代理要查得到东西。没有发行，只能验签不能验**地址归属**，"端到端可信"缺一半语义。

### 3.1 流程（低频、一次）

```text
① SDK 生成 mail-signing 密钥（本地，seed 不出设备）
② 绑定与激活合并成一次请求：体里带 { address, did, proof_signature }，
   proof 是对 "code + email + ts + did" 的自签证明（**不预取 challenge**：激活码一次性，天然防重放）
③ 网关校验：地址码（或既有授权）+ 自签证明 → 写 did_bindings(did, address, purpose=mail-signing, approved_by)
④ 网关算 EmailBinding preimage 的 payload_hash（blake2b）→ 写锚定记录（M2：集中式存储）→ 得 anchor_id
⑤ 网关在同一响应里内联返回 EmailBindingVC（含 credentialStatus.anchorId）——**不依赖系统邮件**
   （只有异步发行场景——M3 的续期/轮换——才用系统邮件下发，且不进 LLM）
⑥ SDK 落盘：did/<addr>/vc/<hash>.json + binding.did_mail/did_binding_id；回写 vc="chain:<anchor_id>"
⑦ 发信时头里带 vc；收件方据 vc 查锚定（selfcheck）
```

### 3.2 M2 的"语义完整 / 信任根集中"边界（必须写清）

| 项 | M2 状态 | 说明 |
|---|---|---|
| 地址↔DID 绑定的**表达力** | 完整（preimage 字节与最终链上形态一致） | 迁移到链只需换存储，不改字节 |
| 撤销 / 过期 | **过期**支持（`valid_until`）；**撤销**需运营手工操作 | 自动撤销与传播留 M4 |
| `DomainControl`（域控制权） | **人工**（运维签署并记录），不做 DNS TXT 自动化 | M4 自动化 |
| 信任根 | **运营方/网关**（集中式锚定服务） | 不得宣传为"无需信任服务商" |
| 多地址 | 一地址一把 `mail-signing` 密钥；`did_bindings` 1:N 语义务必保留（M4 用它做轮换） | 轮换流程 M4 |

### 3.3 网关四件事的规格

| # | 事项 | 规格 | 失败语义 |
|---|---|---|---|
| 1 | 出站头白名单 | `DID-Signature` 原样透传，**不剥不改不重签** | 缺失即照发（`did_absent`），不得拒发 |
| 2 | 入站载荷 | 仅对带 `did-signature` 的记录追加 `did` 对象：`signature` / `body_signed`（≤1 MiB，超限置 `not_verifiable`）/ `rcpt_to_raw` / `rcpt_cc_raw` / `attachments[{id,filename}]` / `gateway_time` / `results`（M2 为空） | 缺字段 ⇒ SDK `not_verifiable`，**不得**伪造哈希 |
| 3 | 只读锚定代理 | `GET /anchor/{anchor_id}` → `{anchor_type, payload_hash, revoked, created_at, valid_until, issuer_did}`；负缓存 + 限流 + 硬超时（≤1.5s） | 超时/不可用 ⇒ `chain_unavailable`（收 + 标记，**不拒**） |
| 4 | 最小发行端点 | 见 §3.1 ②；含挑战 nonce 防重放；幂等（同 did+address 重复提交返回既有记录） | 失败返回结构化错误码，不得静默成功 |

**载荷里绝不出现任何哈希**（A2）：附件只有 `id` 与 `filename`，哈希由 SDK 下载字节自己算。

---

## 4. SDK 实施步骤

| 步 | 内容 | 判据 |
|---|---|---|
| **M2.1** | `aimail-protocol`（mail + anchor）落地 + 向量 + 与 did-sdk 的一致性门禁 | 协议规范 N1–N8 向量绿；网关 CI 跑同一批向量 |
| **M2.2** | Keystore（File 实现）+ DID 生成 + 密钥目录 + `binding.did_*`（**不参与发信**） | `did status` 可见；两地址互不覆盖；字节零变化 |
| **M2.3** | 出站签名：尾部归客户端 → `Content-v1` → 七行 → 头；失败即不签（降级但不伪装） | 与向量逐字节一致；`bh`/`rh` 回显与签名对象同源（N6） |
| **M2.4** | 入站：解析 → 复算 → 验签 → `selfcheck` 锚定 → 裁决 → 三态（+降级标记）→ 审计副本 | 篡改矩阵全绿（§5） |
| **M2.5** | `Confirm` 端口接入绑定审批（一次审批，发信不逐封确认） | 未审批 ⇒ 拒绝签名并提示 |
| **M2.6** | `did status`（独立 skill/toolset 名由 `aimail-contract` 命名面决定）<!-- contract-allowed: 说明命名面来源，字面值不落文档 -->：密钥/VC/锚定有效性/最近验签/策略 | 输出可诊断、无秘密 |
| **M2.7** | 审计行与证据：`did sign` / `did verify` / `did dropped` / `anchor` | 行字节与常量表一致 |

---

## 5. 里程碑检验（M2 出口）

### 5.1 正向闭环

```text
[ ] A 端签名 → 网关纯转发（mode=a，不写任何结论头）→ B 端 SDK 独立算出 verified
[ ] A 与 B 在不同机器、不同宿主（至少跨一个语言侧，如 dsh→hermes）也成立
[ ] 附件：0 / 1 / 2 个三种情形都 verified；附件被替换一个字节 ⇒ body_hash_mismatch
[ ] 锚定：撤销（手工）后新邮件 ⇒ anchor_revoked；过期 ⇒ anchor_expired
```

### 5.2 反向矩阵（篡改 / 伪造 / 降级）

| 用例 | 期望 |
|---|---|
| 改正文一个字节 | `body_hash_mismatch` → 拒（Enforce） |
| 改头 `To` | `rcpt_hash_mismatch` |
| 只改 `bh` 回显 | `body_hash_mismatch`（归因） |
| 改 `did` | `signature_invalid` |
| 换签名 | `signature_invalid` |
| 改 `t` 超出窗口 | `timestamp_out_of_window` |
| 伪造 `vc` | `anchor_not_found` |
| 把别人的签名搬到自己邮件 | `signature_invalid` |
| 未签名（旧客户端） | `did_absent` → **照常收**（Record/Enforce 都一样） |
| 载荷缺 `body_signed` | `not_verifiable` → 收 + 告警，**不得**当 verified |
| 伪造 `DID-Auth-Results` | 不影响 SDK 判定（只记录） |

### 5.3 语义门禁

```text
[ ] Enforce 下每次拒收：did/rejected/<mail_id>.json 存在（含 reason 与关键字段）+ 该 mail_id 已 ack
[ ] 拒收后该地址 pending 在下一轮归零（不无限重投）
[ ] Record 下：全部投递，且台账能区分 verified/failed/not_verifiable/absent
[ ] 策略从 Enforce 切回 Record 后，行为立即恢复（无需重启）
[ ] 六宿主 L2 全绿；未配置 DID 的宿主（AIMAIL_DID=off）行为与 M1 完全一致
```

---

## 6. 回滚

| 触发 | 回滚 | 代价 |
|---|---|---|
| 误判导致合法邮件被拒 | `AIMAIL_DID=record`（或 `off`）；网关侧无需改 | 只影响本实例 |
| 锚定代理不可用 | 自动降级为 `chain_unavailable`（收 + 标记） | 地址维度暂时不可判 |
| 签名导致发送失败 | 发送侧"不签也发"（留 `did_absent`），并在 `did status` 高亮 | 该地址暂时失去可信性 |
| 发行流程阻塞 | 保持既有绑定在新地址上不启用 DID（`binding.did_*` 为空） | 该地址停留在"未签名"态 |

**红线**：不允许用"关掉校验"来掩盖误判；先切 `Record` 收集证据，再定位判据。
