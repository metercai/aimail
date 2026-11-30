# M4：可信性与治理完善（链节点接入为核心）

状态：里程碑设计 v1（2026-11-30）。上位文档：[`aimail-core-master-plan.md`](aimail-core-master-plan.md)（总纲）。
前置：[`aimail-m3-functional-closure.md`](aimail-m3-functional-closure.md) 已验收（功能闭环成立，锚定为集中式）。

> M4 只做一件事的主题词：**把信任根从"运营方"换成"链"**，并补齐由此衍生的治理与运维。
> 功能面（签/验/封/鉴权）在 M3 已经闭环；M4 不改字节契约（地基冻结），只换"锚定从哪来、谁有权写、怎么撤"。

---

## 1. 边界

### 1.1 做

| 域 | 内容 |
|---|---|
| **链节点接入**（核心） | 网关直连链节点 / 轻客户端读锚定；替换集中式查询为链查询；缓存与最终性处理 |
| 去中心化锚定 | `EmailBinding` / `DomainControl` / `KeyEncryption` 的写入与读取以链为准；集中式服务降级为缓存/镜像 |
| 撤销传播 | 撤销一经上链即全局生效；负缓存失效策略；SDK 侧 `anchor_revoked` 立即生效 |
| 治理 | 发行方准入（`chain_role`）、`DomainControl` + DNS TXT 自动化、`did_bindings` 审批流、密钥轮换/吊销流程 |
| 入口完整性 | mode C（MTA 复算外签）+ `recipient_binding=strict` 可选 |
| 身份收尾 | HMAC 全量退役（按地址 + 截止日）；operator DID（CLI/运维侧） |
| 运维 | 指标、看板、演练（撤销/轮换/洪泛/链停摆）、应急预案 |

### 1.2 不做

| 不做 | 理由 |
|---|---|
| 改字节契约 / 数据布局 / 端口形状 | 地基冻结（总纲 §5.5）；如确需，ADR + abi major |
| 链上治理的协议设计（投票、参数治理） | 属链侧产品，本里程碑只消费 |
| 前向保密棘轮、群组重新封装 | 未设计，保持 `sealed_unsupported` 明确报错 |
| 托管/escrow 解密密钥 | 与"服务商不可读"互斥，属产品决策，本期不做 |

---

## 2. 链节点接入（核心设计）

### 2.1 读路径

```text
SDK selfcheck ──→ 网关锚定接口 ──→ 链读层 ──→ 节点/轻客户端
                                    │
                                    ├─ 缓存（TTL 300s；命中即返回）
                                    ├─ 负缓存（不存在/失败，TTL 60s，防洪泛）
                                    └─ 撤销标记（一旦为 revoked，永不走缓存直读）
```

| 设计点 | 规则 |
|---|---|
| 最终性 | 只把"已最终确认"的锚定视为有效；未最终 ⇒ 按 `chain_unavailable` 处理（收 + 标记，**不拒**） |
| 缓存 | 正向 TTL 300s；剩余有效期 < 24h 时穿透（避免"过期了还在缓存里"） |
| 负缓存 | 60s；随机 anchor_id 洪泛不放大 |
| 硬超时 | 每次链读 ≤1.5s；超时按 `chain_unavailable` |
| 降级 | 节点不可用 ⇒ 全部 `chain_unavailable`（**不拒收**、不阻断投递），台账 + 指标告警 |
| 一致性 | 网关内的"集中式 DB"在 M4 只保留为**写侧审计镜像**，读侧以链为准；镜像与链不一致时以链为准并告警 |

### 2.2 写路径（发行侧）

```text
① 校验：地址归属 + DomainControl（DNS TXT）+ chain_role（发行方准入）
② 算 preimage → payload_hash（blake2b）
③ 提交 create_anchor(anchor_type, payload_hash, valid_until) → anchor_id（链上最终确认后返回）
④ 用 anchor_id 签发 VC（`credentialStatus.anchorId` 钉在 VC 哈希里 ⇒ 事实锚不可替换）
⑤ 撤销：revoke_anchor(anchor_id) → 上链 → 读侧下一次查询即失效
```

**顺序不可反**：锚先创建、`anchor_id` 后签进 VC；否则"VC 承诺了尚未存在的锚定"。

### 2.3 `DomainControl` 与 DNS 自动化

```text
1. 发行方创建 DomainControl 锚 → anchor_id
2. 域名所有者发布 TXT：_email-verification.<domain>  "ev-anchor=chain:<anchor_id>"
3. 每次写/续 EmailBinding 前，重做解析与锚定核对（缓存 1h，失败即拒写）
```

缺 TXT ⇒ **明确失败**（不得"先绑上、以后再补"）；域名易主 ⇒ TXT 变更 ⇒ 后续校验失败，旧锚定受 `valid_until` 有界窗口约束。

### 2.4 治理面（谁有权写）

| 事项 | 规则 |
|---|---|
| 发行方准入 | `chain_role` 由链治理授予；网关只接受具备 `Issuer` 角色的提交方 |
| 提交代理 | `DelegationAuthorization`（did-sdk 已有）；`issuer_did` 仍是信任链根，`submitter_id` 仅审计（**不得进 preimage**） |
| 绑定审批 | `did_bindings(did, address, purpose, primary, approved_by, approved_at)`；审批人与申请者不得同一人（运营策略） |
| 轮换 | 加新行 → 切 `primary` → 旧行保留至双轨结束；`did:key` 不再生成新私钥后旧行只用于验旧邮件 |
| 撤销 | 地址解绑/密钥泄露 ⇒ 撤销锚定 + 撤销 `did_bindings` + 通知（系统邮件） |

---

## 3. 入口完整性：mode C 与 `recipient_binding`

| 项 | 规则 |
|---|---|
| mode C | 网关用**同一份** `aimail-protocol` 复算 `sealed` 外签（不解密）；`integrity=pass|fail` 并**标注来源** |
| 归因 | mode C 的拒收也必须过归因（头被改时不拒收，只标记） |
| `enforce` | mode C 的拒收默认关闭；开启需运营显式配置（合法中间件改写正文会误伤） |
| `recipient_binding`（运营配置，与 Bcc 无关） | `off` / `signal`（记 `envelope_mismatch`）/ `strict`（不一致即拒收；会破 Bcc 与转发，仅封闭域） |
| N24 | 即使 `integrity=pass`，SDK **仍必须自算**；结论不因网关而免检 |

---

## 4. HMAC 全量退役

```text
前置：全量地址 auth_scheme=did 且 30 天 0 次 HMAC；非 SDK 调用方已迁移或书面豁免；
      operator DID 可用于 CLI/运维；网关拒绝码就绪（401 auth_scheme_retired）。
执行：按地址 → 按网关 → 按部署，逐级收紧；每次收紧公布截止时间与回退窗口。
收尾：删除 SDK 侧 HMAC 请求构造（用户作用域）、删除网关用户作用域的 key_hash 列读取路径、
      `api_keys` 表仅保留审计/兼容行；`AIMAIL_AUTH` 开关删除。
不可退役（保留）：激活码路径、`X-Agent-System-Id`、`X-Aimail-Anchor`、board Bearer（待独立迁移）。
```

---

## 5. 运维与演练（M4 的另一半）

| 指标 | 含义 | 告警阈值（建议） |
|---|---|---|
| `did_verified` / `did_failed_integrity` / `did_failed_address` | 三类结论计数 | 失败率突增 > 5% |
| `did_absent` | 未签名比例 | 决定何时能收紧策略 |
| `anchor_chain_error` | 链读失败 | > 0.5% 或持续 5 分钟 |
| `anchor_cache_hit` | 缓存命中率 | < 80% 需排查洪泛 |
| `auth_scheme{hmac,did}` | 鉴权分布 | 退役进度看板 |
| `sealed_no_slot` | 无槽位比例 | 突增 ⇒ 密钥发布异常 |

| 演练 | 频率 | 通过标准 |
|---|---|---|
| 撤销传播 | 每月 | 撤销后首次查询即 `anchor_revoked`；缓存不留旧结论 |
| 密钥轮换 | 每月 | 轮换后旧邮件仍可验/可解，新邮件用新钥 |
| 锚定查询洪泛 | 每季 | 负缓存 + 限流生效，P99 不劣化 |
| 链停摆 | 每季 | 全部降级为 `chain_unavailable`（不拒收），恢复后自动接上 |
| 数据库泄露演练 | 每季 | 用快照无法构造合法请求（§6 判据） |

---

## 6. 里程碑检验（M4 出口）

### 6.1 去中心化与治理

```text
[ ] 锚定读路径以链为准；把集中式 DB 指向"空"后系统仍能验（证明依赖已切断）
[ ] 撤销上链后首次查询即失效（不依赖集中式广播）
[ ] 网关无链连接时：全部 chain_unavailable，投递不中断，恢复后自动接上
[ ] 缺 DomainControl TXT 时绑定被拒（明确错误，不静默通过）
[ ] 发行方无 Issuer 角色时提交被拒
```

### 6.2 入口完整性

```text
[ ] mode C：sealed 邮件的外签在入口可验（不解密）；篡改密文 ⇒ integrity=fail
[ ] mode C 拒收需归因通过 + 运营开启 enforce；头被改的邮件不被拒收
[ ] recipient_binding=strict 时，信封与头不一致即拒收（仅在封闭域开启）
```

### 6.3 身份收尾（总纲 §6.3 五条判据）

```text
[ ] 网关数据库/备份中，对该地址不存在可用于冒充的材料（无 key_hash、无共享秘密）
[ ] 拿到全量快照无法构造通过鉴权的请求（渗透演练出证据）
[ ] 网关进程内存不含用户私钥/种子
[ ] SDK 侧 binding 无 api_key 也能完成 拉取 + ack + 发信
[ ] 旧凭据撤销后 DID 通道不受影响；轮换演练通过
```

---

## 7. 回滚

| 触发 | 回滚 | 代价 |
|---|---|---|
| 链节点不稳定 | 读侧临时回退"集中式镜像"（保留一个版本） | 信任根暂时回到运营方，须公告 |
| mode C 误伤 | 关闭 mode C 的 enforce（保留 `pass/fail` 结论） | 入口不再复核完整性 |
| `recipient_binding=strict` 误伤转发 | 回 `signal` | 只剩信号 |
| HMAC 退役引发老客户端断信 | 对该地址恢复 HMAC（有截止日的例外） | 该地址暂时保留共享秘密 |
| 治理误操作（错误撤销） | 重新发行锚 + 新 VC + 公告 | 受影响地址需重新绑定 |

**红线**：M4 的任何改动都不得触碰字节契约与数据布局（地基冻结）；发现必须改，先写 ADR、抬 abi major，再排期。
