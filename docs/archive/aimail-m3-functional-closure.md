> **历史版本 / 已废弃为 M3 验收依据**
>
> 本文是 2026-11-30 的 M3 功能闭环设计 v1，已被
> [`aimail-m3-execution-plan.md`](aimail-m3-execution-plan.md)（v8）取代。
> 后续 M3.3–M3.7 的范围、验收与门禁**以 execution plan v8 为准**；本文中把
> DomainControl、HMAC 退役、trusted 完整性等划入 M4 的旧表述不再适用。本文仅保留作历史追溯。

# M3：功能闭环（集中式锚定）—— 信任入口 / 端到端私密 / SDK 身份

状态：历史版本（原里程碑设计 v1，2026-11-30；已被 execution plan v8 取代）。上位文档：[`aimail-core-master-plan.md`](aimail-core-master-plan.md)（总纲）。
前置：[`aimail-m2-trust-loop.md`](aimail-m2-trust-loop.md) 已验收（SDK 自验闭环通）。

> M3 把三条闭环补成"功能上无缺口"：①入口地址维度（verified）；②正文与附件加密；③DID 请求签名。
> **锚定仍用集中式**（chain-owner 持有锚记录；网关是 Issuer 参与者并代理 chain-sdk；SDK 经网关查询）。
> 真实链后端、链上治理/HA 留给 M4。**范围以 [`aimail-m3-execution-plan.md`](aimail-m3-execution-plan.md) v8 为准**：
> v8 已将 transparent/verified/trusted、DomainControl/DNS、chain-owner 接入、D3/D4=S3 纳入 M3；
> **M3 全新安装，DID 直接鉴权；不保留 M1/M2 旧锚/旧 key/旧客户端/HMAC 兼容或退役阶段**（本文旧 HMAC 段落仅作历史）。
> 本里程碑结束时，四个目标在"功能语义"上全部成立，但"信任根"仍是运营方——对外表述必须如实。

---

## 1. 边界

### 1.1 做

| 域 | 内容 |
|---|---|
| 入口（G1 补强） | 网关 verified：地址维度检查 + 失败归因 + `DID-Auth-Results`；SDK 交叉校验 |
| 私密（G2） | `sealed-v1` 四级密级（`plain` 明文默认 / `restricted` / `confidential` / `secret`，**由发件人选择**，见 §3.6）：`KeyEncryption` 锚发布密钥 → 封装（含自己）→ 附件加密上传 → 内签 + 外签 → 收件解封验内签 |
| 身份（G3） | DID 请求签名（`aimail-protocol::httpsig`）+ 网关验签 + nonce + 按地址双轨 + 切换条件；入口模式（transparent/verified/trusted）由网关运营方配置，SDK 不假设 |
| 裁决 | `Enforce` 成为默认；三档策略可按地址/域覆盖 |
| 发行 | `did_bindings` 1:N + purpose 的**最小轮换**（加新 → 切 primary → 旧键保留验证历史） |

### 1.2 不做（M4）

| 不做 | 理由 |
|---|---|
| 链节点接入 / 去中心化锚定 | M4 |
| `DomainControl` + DNS TXT 自动化、发行方准入治理 | M4 |
| 撤销的自动传播与全局失效 | M3 只支持"手工撤销 + 下次查询生效" |
| trusted（入口复算完整性）、`recipient_binding=strict` | M4 |
| HMAC 全量退役 | M3 只做按地址切换与度量；退役在 M4 |
| 前向保密的棘轮、群组/列表重新封装 | 本期不设计（明确报错） |

---

## 2. 信任入口：verified

### 2.1 网关做什么（R12–R18）

```text
入站 data_end（退信分支之后、MIME 解析之前）
  ① 剥离邮件里已有的 DID-Auth-Results（外部结论一律不可信）
  ② 解析 From 与 DID-Signature；多 From 逐个处理（缺头者 did_absent）
  ③ 离线解 did:key + 时钟窗；失败 ⇒ 收 + 标记
  ④ 查锚定 + 用 (did, from, issuer_did) 重建 payload_hash 比对
  ⑤ 仅在"④ 失败"时做归因：用头里 did/from/t/vc/bh/rh 重建七行做一次验签（不碰正文）
      归因通过 ⇒ 这是发件人真声称 ⇒ SMTP 拒收（550）
      归因不通过 ⇒ 头被改过 ⇒ 收 + 标记（永不拒收）
  ⑥ 写 DID-Auth-Results：address=verified|failed|unknown；integrity=delegated（M3 不算完整性）
  ⑦ 载荷构造：body_signed / rcpt_*_raw / attachments / gateway_time / results
```

**为什么拒收必须过归因**：不归因就无法区分"发件人真的用了失效锚定"与"中转方改掉了 `vc`"；
不归因就拒收 ⇒ 中间人获得"让任意合法邮件被拒"的开关。

### 2.2 SDK 侧交叉校验（N10/N24）

| 情形 | SDK 处置 |
|---|---|
| `results.address=verified` 且自己 `selfcheck` 也 verified | 一致，正常 |
| `results.address=verified` 但自己查出 revoked | **以自己为准** ⇒ 拒 + 台账记 `address-conflict` |
| `results.address=failed` 但自己查出有效 | 以自己为准 ⇒ 收；台账记 `address-conflict`（可能是网关缓存过期） |
| `results` 缺失（mode=a 或旧网关） | 走 SDK 自己的 `selfcheck` |
| `results.integrity=pass`（M4 的 trusted） | 记录但不采信完整性；SDK 仍自算（N24） |

---

## 3. 端到端私密：`sealed-v1`

### 3.1 密钥发布（可信前提）

```text
锚定类型：KeyEncryption（与 EmailBinding 分开锚定，因为生命周期不同）
preimage：  "KeyEncryption-v1\n{did}\n{email}\n{issuer_did}\n{enc_pub_b64}\n"
写入：      发行侧（网关/运营）在地址绑定时可同时发布；轮换时新增一条、旧的置 revoked
查询：      SDK 经 gateway 代理（M3）→ 得到 {enc_pub, revoked, valid_until}
不接受：    "网关口头说这是他的公钥"（必须由锚定记录 + issuer 背书）
```

**为什么必须与签名密钥分开锚**：`did:key` 不可轮换（签名密钥一生一把），而加密密钥**必须**可轮换
（设备丢失、成员变更、算法升级）。写进不可替换的事实锚，等于把两个生命周期绑死。

### 3.2 封套与两层签名

```text
内容密钥 K（32B 随机）
每个收件人（含发件人自己）一个槽：
  ephemeral X25519（一次性）→ 与收件人 X25519 公钥 → HKDF → wrap(K) → KemSlot{recipient_did, eph_pub, wrapped}
正文：XChaCha20-Poly1305(K, nonce=HKDF(K, "aimail-body")) → ciphertext
附件：同样加密（逐附件独立 nonce）→ 上传密文

内签：明文 Content-v1（subject / body_hash / 附件明文字节哈希）→ 证明"内容是谁写的"
外签：sealed 投影（ciphertext_hash / slot 表 / enc 版本）→ 证明"这段密文是谁发的、没被换过"
```

**为什么两层缺一不可**

| 只有内签 | 后果 |
|---|---|
| 外层无签名覆盖密文 | 中间人可整块替换密文或把 `sealed-v1` 降级成明文；收件方只能靠解密失败察觉，且**无法归因** |

| 只有外签 | 后果 |
|---|---|
| 解封后无来源背书 | 只能证明"这段密文是某人发的"，证明不了"明文是他写的"——任何持有密文者可解封后用自己的密钥重封再签 |

### 3.3 附件（最容易漏的一环）

| 环节 | 规则 |
|---|---|
| 上传 | 客户端**先加密再上传**；网关只存不透明字节（可见大小与时间） |
| 哈希 | 明文哈希进内签（`Content-v1` 的 `file_hash`）；密文哈希进外签 |
| 下载 | 收件方取密文 → 解密 → 用明文字节校验内签里的 `file_hash` |
| 不一致 | 明文字节不符 ⇒ `body_hash_mismatch`（附件维度带 `filename` 便于归因） |
| 取不回 | `attachment_fetch_failed` ⇒ 收 + 标记（严格模式可拒） |
| 大小上限 | 保持现有附件限额；加密不改变限额语义（密文比明文长约 16B/附件 + 头） |

### 3.4 收件与降级

| 情形 | 处置 |
|---|---|
| 找到自己的槽 | 解封 → 验内签 → 走 M2 的 §2.1 全维度裁决 |
| 无自己的槽（`kem_no_slot`） | 存密文、**不投递给 LLM**、不索引、标记；`did status` 可见 |
| 老实现（不认 `sealed-v1`） | 必须报 `sealed_unsupported` 并**不展示正文** |
| 对端声明 sealed 却收到明文 | `downgrade` 告警；按策略（严格 ⇒ 拒；默认 ⇒ 收 + 标记） |
| 解封失败（MAC 不符） | `not_verifiable`（密文损坏或被改）⇒ 收 + 标记，不展示正文 |
| 外签失败 | 拒（`signature_invalid`），因为密文来源不可信 |

### 3.5 本地存储、搜索与其它边界

| 项 | 决定 |
|---|---|
| 本地存储 | 默认存**明文**（设备即信任边界）；可选 `AIMAIL_STORE=sealed` 只存密文 |
| 本地搜索 | 解密后建 FTS；无槽位不索引；索引文件 0600 |
| 发送方副本 | 用"自己"的槽位，发件人始终能读自己发过的信 |
| 前向保密 | 无（静态 X25519）；`kem` 槽位可日后换棘轮 |
| 群组/列表/转发 | 本期不支持（需重新封装）；明确报 `sealed_unsupported` |
| 元数据 | From/To/Subject/时间/大小仍明文 |

### 3.6 发送侧密级：四级，由发件人决定（无 `auto`）

**定位**：机密性由**发件人**决定，不是系统自动判断。默认 `plain`（明文，仍签名）；发件人可在地址级设默认密级，
并**逐封覆盖本次密级**。系统不做"自动选级"，也不做"发不出去就悄悄降级"。

| 级别 | 形态 | 加密强度 | 体积代价 | 谁能读 | 适用 |
|---|---|---|---|---|---|
| **`plain` 明文**（默认） | 只签名，不加密 | 无机密性；只有真实性与完整性 | 0 | 网关、任何中转、服务商 | 日常沟通、对方不支持密文 |
| **`restricted` 共享内容密钥** | 1 份密文 + 每收件人 1 个 KEM 槽（同一内容密钥 K，逐人封装） | 抗服务商读取；但收件人之间**共享同一密文**（可互相对照"收到同一份内容"） | 最小（约 +350 B/收件人；附件各 +16 B） | 仅持有槽的人 | 常规多人邮件（**推荐默认密文档**） |
| **`confidential` 逐收件人独立内容密钥** | 每收件人 1 份**独立密文**（各自 K_i）；附件仍 1 份共享密文，但用独立密钥封装给每人 | 正文逐人隔离（任两人无法对照正文）；附件仍共享（可对照"同一附件"） | 正文 ×收件人数；附件 ×1 | 各自的槽 | 正文敏感、附件不敏感 |
| **`secret` 逐收件人独立 + 附件独立** | 正文与每个附件都逐收件人独立密文（各自 K_i 与附件子密钥） | 正文与附件全部逐人隔离；最接近"每人一封"的效果 | **（正文 + 附件 Σ）× 收件人数**（10 人 × 10 MB 附件 ≈ 100 MB 上行） | 各自的槽 | 高敏/法务/多方竞标 |

**四个级别的实质差别只有两件事**：①内容密钥是"一份共享"还是"逐人独立"（决定收件人之间能否对照）；
②附件是否也独立（决定隔离是否覆盖附件）。**四级都不提供前向保密**（静态 X25519），这一点必须写在产品说明里。

**选级与失败语义**（用户/agent 可改本次级别，默认来自地址级配置）：

| 情形 | 行为 |
|---|---|
| 发件人选 `plain` | 只签名；不查询对方加密能力 |
| 发件人选 `restricted`/`confidential`/`secret` | 发送前查收件人 `KeyEncryption` 锚：查不到 ⇒ **发送失败**（`kem_no_key`，写明"该收件人不支持密文"），**不静默降级为 `plain`** |
| 查得到但仍失败/对端声明不支持 | 同上，失败并给出可执行提示（升级对端 / 改用 `plain`） |
| 发件后对端无法解封（老实现 / 槽损坏） | 收件方报 `sealed_unsupported` 或 `kem_no_slot`；**同时自动回执邮件给发件人**（"本封未能送达：对端不支持密文"） |
| 收件人数量 × 级别超预算 | 发送前提示体积与耗时（`secret` 特别明显），由发件人确认 |

**为什么去掉"自动"**：自动选级会把"发件人对机密性的决定权"交给系统策略，且必然出现"以为加密了其实是明文"的
认知风险；而回执机制已经能覆盖"对端不支持"的情况。系统只提供：**默认级 + 一次性显式选择 + 失败即报错 + 失败回执**。

### 3.7 网关模式的运营选择（transparent / b / c）

**入口模式由网关运营方配置，SDK 不假设、不依赖**：

| 网关模式 | SDK 侧影响 |
|---|---|
| `transparent` 透明转发 | 无 `DID-Auth-Results` ⇒ SDK 全部走 `selfcheck`（或本地缓存） |
| `verified` 只验地址（默认） | 有 `address=…` 结论；SDK 用作交叉校验，冲突以自己为准 |
| `trusted` 地址 + 完整性 | 有 `integrity=pass\|fail`；SDK **仍自算**（N24），该字段只记录 |

因此 SDK 的发布不依赖网关处于哪个模式；验收矩阵里三模式各跑一遍（M3.1b 起三种全落地）。
---

## 4. SDK 身份不可替代：DID 请求签名

### 4.1 规范形与头

```text
规范形（UTF-8，每行以 \n 结尾含末行）：
  AIMail-HttpSig-v1
  {method}                (大写)
  {path_and_query}        (与线上完全一致，含 URL 编码)
  {timestamp}             (毫秒)
  {nonce}                 (128bit base64url，一次性)
  sha256:{body_hash_hex}  (空体为 sha256:e3b0c442...)
  {did}                   (purpose=api-access 的 DID)

头：X-Aimail-Did / X-Aimail-Timestamp / X-Aimail-Nonce / X-Aimail-Signature
保留：X-Agent-System-Id / X-Aimail-Anchor / X-Aimail-Client（都不是秘密）
退役：X-Api-Identity / X-Api-Timestamp / X-Api-Signature（HMAC 三头，用户作用域）
```

### 4.2 网关验签顺序（失败码要能归因）

```text
① 解 did → 公钥（缓存 5 分钟，负缓存 60 秒）
② did_bindings 查 (did, address, purpose=api-access)：未绑定 ⇒ 401 did_unbound
③ 时间窗 ±300s ⇒ 401 timestamp_out_of_window
④ nonce 未使用（TTL = 窗 2 倍） ⇒ 409 replay_detected
⑤ 规范形重建 + 验签 ⇒ 401 signature_invalid
⑥ 归属校验：请求作用域内的地址必须由该 did 绑定 ⇒ 403 not_the_did_owner
⑦ 通过 ⇒ 正常处理（后续流程与今天一致）
```

### 4.3 密钥用途与轮换

| 用途 | 谁持有 | 可签什么 | 不可签什么 |
|---|---|---|---|
| `mail-signing` | 宿主进程 | `DID-Signature` 头 | HTTP 请求 |
| `api-access` | 宿主进程 | HTTP 请求 | 邮件 |
| `key-encryption` | 宿主进程 | 无（只用于解封） | 任何签名 |

两侧都强制：网关校验 `purpose` 与请求类型匹配；SDK 拒绝用错钥匙（规范 N30 的扩展）。

**轮换**（`did:key` 不可变）：加新 `did_bindings` 行 → 切 `primary` → 旧行保留（继续验证历史 + 双轨期）→ 过期后删。

### 4.4 双轨与切换（按地址，不按包）

```text
每个地址 auth_scheme = hmac | did，切换需四条同时成立：
  ① binding.did_api 存在且本地自检通过
  ② 网关能力位 did_auth = true（探测结果）
  ③ SDK capabilities() 含 did-http-auth
  ④ 该地址至少一次成功完成 "DID 拉取 + ack + 发信" 全链
切换后观察 30 天：该地址 HMAC 调用 = 0 ⇒ 标记 legacy-retirable（退役在 M4）
```

### 4.5 成本与可选优化

| 项 | 实测/估算 |
|---|---|
| Ed25519 验签 | 50–130 µs/请求（Rust 预期 50–70 µs） |
| 现状 HMAC-SHA256 | ~1.8 µs |
| 负载分布 | SSE 鉴权落在**建连**与 pending/ack，不是每封信 |
| 可选 | 挑战换 15 分钟会话令牌（仍是 DID 派生物，库里无共享秘密）——仅在压测显示瓶颈时启用 |

---

## 5. 实施步骤

| 步 | 内容 | 判据 |
|---|---|---|
| **M3.1** | 网关 verified（R12–R18）+ 结论头 + 载荷 `results` | 归因用例：伪造 `vc` 的邮件**不被拒收**只标记 |
| **M3.2** | SDK 交叉校验 + `Enforce` 默认 + 按地址/域策略覆盖 | 地址冲突时以自己为准并留台账 |
| **M3.3** | `KeyEncryption` 锚 + 发布/查询 + 轮换（最小） | 轮换后旧邮件仍可解、新邮件用新公钥 |
| **M3.4** | 封套与两层签名 + **四级密级（`plain`/`restricted`/`confidential`/`secret`）** + 附件加密 + 无槽位/降级/发送失败（`kem_no_key`）/失败回执 | 两向量 + 解封后内签可验；四级各一例 |
| **M3.5** | `httpsig` + 网关验签 + nonce + 能力探测 + 双轨切换 + 度量 | 每请求带 nonce；重复被拒；HMAC 回退可用 |
| **M3.6** | `did status` 扩展（密钥用途/轮换状态/加密槽位/鉴权方案） | 无秘密、可诊断 |

---

## 6. 里程碑检验（M3 出口）

### 6.1 私密

```text
[ ] A 发信给 B（sealed）：网关侧看不到正文与附件明文（抓库/日志/抓包三处验证）
[ ] B 解封后内签 verified；被替换一个密文字节 ⇒ 解封失败或外签失败，均不得投递为"通过"
[ ] 附件：加密上传、收件方解密后哈希匹配；替换密文任一段 ⇒ 失败
[ ] 收件人不是自己（无槽）⇒ kem_no_slot、不投递给 LLM、不索引
[ ] 老实现遇 sealed-v1 ⇒ sealed_unsupported 且不展示正文
[ ] 发件人自己可读自己发过的 sealed 邮件（self slot）
[ ] 降级：对端声明 sealed 却收明文 ⇒ 告警（严格模式拒收）
[ ] 四级密级各一例：`plain` 可读明文；`restricted` 共享密钥；`confidential` 正文逐人独立（两个收件人的密文不同）；`secret` 附件也逐人独立
[ ] 选密级但收件人无加密公钥 ⇒ 发送失败（kem_no_key），且**没有**任何明文发出
[ ] 对端解不开 ⇒ 发件人收到自动回执（含原因与建议）
```

### 6.2 身份

```text
[ ] 每个 DID 请求带 nonce；重放同一请求 ⇒ 409 replay_detected
[ ] 用 mail-signing 钥匙签 HTTP ⇒ 401（purpose 不匹配）
[ ] 用 api-access 钥匙签邮件 ⇒ 拒签（SDK 侧）
[ ] 网关数据库快照中无任何可用于冒充该地址的材料（渗透演练出证据）
[ ] 旧 api_key 撤销后，DID 通道不受影响
[ ] 双轨期：未切换地址的 HMAC 仍可用；切换地址拒绝 HMAC（若已配置）
```

### 6.3 信任入口

```text
[ ] verified 只在"锚定失败 + 归因通过"时 550；其余一律放行
[ ] SDK 与网关结论冲突时以 SDK 为准，且台账有 address-conflict
[ ] results.integrity=delegated 不得被任何代码路径读作"完整性通过"
```

---

## 7. 回滚

| 触发 | 回滚 | 代价 |
|---|---|---|
| sealed 引起大面积不可读 | 关闭 `sealed` 特性开关（新邮件回到明文 + 内签） | 已发出的密文仍可用旧版本解 |
| 解封性能不达标 | 附件改为惰性解密（正文优先） | 附件晚到 |
| DID 鉴权放大延迟 | 启用会话令牌，或该地址回退 `hmac` | 该地址暂时保留共享秘密 |
| verified 误伤 | 网关 `mode=transparent`（回 M2 形态） | 入口不再把关，SDK 仍自验 |
| 密钥发布错误 | 撤销该 `KeyEncryption` 锚并重发 | 期间该地址发不了密文 |
