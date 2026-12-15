# AIMail M3 决策登记（Q1–Q33 / G8 / G9 / D4）

> 从 v7 执行计划§9迁出；供评审签字和变更追踪。**执行计划正文不再重复此表**。
> 当前判定以本表与 [M3 执行计划](aimail-m3-execution-plan.md) 的架构/任务为准。
> **M3 为全新安装**：不兼容 M1/M2 的锚、vc、密钥、HMAC、客户端、数据库或迁移别名；相关旧状态直接丢弃。
> 表中的 `§x` 引用保留为 [归档 v7 计划](archive/aimail-m3-execution-plan-v7.md) 的章节；
> 字节/线协议以 [协议规范](aimail-protocol-spec.md) 和三份 SDK 契约为准。

| # | 决定 | 建议/结论 | 影响/阻塞 |
|---|---|---|---|
| Q1 | 协议版本是否 0.1→0.2 | **保持 mailproto/anchorproto 0.1**；新增 sealed 0.1、httpsig 0.1；ABI 1.20→1.21；破坏性语义出现才升 0.2 | 冻结、兼容矩阵、发版 |
| Q2 | sealed 原语归属与版本化 | **在 `aimail-protocol` 自实现**（x25519-dalek/hkdf/chacha20poly1305），不改 keyvault-core；网关不解密不新增依赖 | 依赖/向量/跨语言 |
| Q3 | 四级（`plain`/`restricted`/`confidential`/`secret`） 字节布局与共享/逐人定义 | 采用 §4.2（bundle=K_body‖att_seed；restricted/confidential/secret 共享规则；规范 JSON；raw 字节哈希） | 封套、附件、槽、体积 |
| Q4 | 地址默认密级与逐封覆盖 API | 默认 plain；`send_mail` 增可选 `security_level`；地址配置/CLI 设默认；无 auto；plain 不查能力；restricted–secret 无钥即失败 | 工具面、兼容 |
| Q5 | KeyEncryption 锚签发/轮换/撤销权限与端点 | 地址作用域认证 + primary mail-signing DID proof；激活可选带 enc_pub；公开只读查询；轮换=新锚+旧 revoked+保留历史；issuer 用配置 | 网关 schema/发行流程 |
| Q6 | verified 归因边界与拒收码 | 仅锚失败且归因通过 550；其余收+标记；source 不可用/不可归因/多 From 不拒；issuer 用锚记录；跨网关锚用 allowlist | MTA 行为/结果契约 |
| Q7 | DID 鉴权存储与 TTL | nonce 全请求、TTL 600s、SQLite 表、**验签后原子入表**；用户/agent 只有 DID 路径，无 HMAC 过渡/退役；度量按日聚合 | 网关 DB/性能 |
| Q8 | 是否跑 L3 | **v5 已决：至少一条最小矩阵**（加密跨语言、DID 鉴权、verified 模式、无槽/降级，含 chain-owner 锚路径），不要求全量 | 出口证据/时间 |
| Q9 | 宿主覆盖 | 五宿主 + PI-Desktop 全量；quick 每 PR、full 按节奏；新增 s10/s11 | L2 矩阵 |
| Q10 | openclaw 并发 full | 维持“四宿主矩阵 + openclaw 单跑/serial”；不在产品代码修 | 证据口径 |
| Q11 | httpsig 规范形与头 | 采用 §4.5：`AIMail-HttpSig-v1` + address 行进签名；头 `X-Aimail-Did/Address/Timestamp/Nonce/Signature`；废弃协议规范 §7.2 的 `AIMail-Request-v1`；同步文档 | 阻塞 M3.5 向量/实现 |
| Q12 | 外签覆盖对象与封套字段；inner 签名是否密文内 | **外签覆盖整份封套原始字节**；外层 `Content-v1` 附件行 0；内签/明文哈希放密文内；封套字段 §4.2.3；`KemSlot` serde 对齐 | 阻塞 M3.4/M3.3 契约 |
| Q13 | M2 客户端的 sealed 兼容闸门 | **取消**：M1/M2 无生产用户；M3 全新客户端，不做旧客户端能力位/只存不投兼容 | 不影响 M3.4 |
| Q14 | issuer 可信来源与远端锚查询 | issuer 用配置 `[issuer]`（= chain-owner 参与者 controller DID，不再 Host 动态）；锚记录保留 issuer；锚源为网关的 chain-sdk 接口；SDK 不直接访问链；不做旧锚 import/alias | M3.0b/M3.1/M3.3/审计 |
| Q15 | `results` 载荷契约 | 字符串（`DID-Auth-Results` 头值语法）且必须含 `result/integrity/address`；只对有签名记录；`result` 在 verified 模式下=address；SDK 用 `parse_entry_results` | 阻塞 M3.1/M3.2 |
| Q16 | `did status` 表面 | 本地 CLI + FFI 只读诊断，不新增 agent 工具；M2 D-8 的“取消”重新评估 | 用户面/工具 spec |
| Q17 | `AIMAIL_STORE=sealed` 下的搜索 | 禁用明文 FTS（或显式解锁后临时建）；默认模式明文 FTS 不变；索引权限 0600 | 隐私边界 |
| Q18 | 失败回执的协议/防环 | SDK 发起 plain 已签名系统回执（标记头、限流、不回执回执） | 用户面/范围 |
| Q19 | 类型字段与 serde 命名 | `KemSlot` 用 v1 字段（`to/kid/epk/n/wk`）；M3 不保留 `AuthScheme` 的 HMAC/`did-signature` 值；若保留字段，只允许 `did` | 契约/迁移 |
| **Q20** | DomainControl 强制时点 | M3 全新写入/续期从启用日强制 TXT；**不做存量迁移/回填**；M3.6 增最小续期 API | 阻塞 M3.6 验收/上线节奏 |
| **Q21** | DNS TXT 语义与不可用处理 | TXT 精确匹配 `ev-anchor=chain:<anchor_id>`（多种/多网关可并存）；写前**新鲜**查询，展示用 1h 缓存；解析失败新增 `domain_control_unavailable` 且**拒绝写入**（不静默放行）；DNSSEC 不强制、记录 resolver 配置 | 阻塞 M3.6 实现 |
| **Q22** | HMAC 退役 | **取消**：M1/M2 无生产用户；M3 从第一版使用 DID，不保留 HMAC/API key 或退役阶段 | 缩小 M3.5 |
| **Q23** | 鉴权默认与回退 | 新网关+新 SDK：激活即绑 api-access DID，**不新发 agent HMAC key**；无旧网关兼容/回退路径 | 阻塞 M3.5 范围 |
| **Q24** | M4 锚定范围（§11 清单）确认 | 以三核心锚（EmailBinding/DomainControl/KeyEncryption）上链 + 迁移 + 撤销传播 + 发行方准入为主；`IssuedVc`/`GatewayAccess`/`DidDocument`/`Delegation`/`OrgMembership`/`Warrant` 按需立项（需 ADR），不默认扩 M4 | 影响 M4 排期，不阻塞 M3 代码 |
| **Q25** | DomainControl 锚有效期与续期 | `DomainControl` 与 `EmailBinding` 默认 1 年有效；续期必须重新通过 TXT 与闸门；到期前/到期后行为与撤销权限（运营）定稿 | 影响 M3.6 续期与 M4 迁移 |
| **Q26** | trusted 的结果/归因/拒收 | `result` 组合规则按 §4.10；`integrity-source=gateway`；不可计算用 `delegated`；完整性拒收默认关、开启也必须过归因；SDK 永不采信 `integrity=pass`；锚不可用不影响 integrity | 阻塞 M3.1b/M3.2 |
| **Q27** | `recipient_binding` 三档语义 | 比较信封 RCPT 与头 To∪Cc（Bcc 不参与）；strict 仅封闭域显式开启并接受 Bcc/转发误伤；signal 记 `envelope_mismatch`（建议 AcceptFlag）；独立于 mode | 阻塞 M3.1b |
| **Q28** | 最小轮换/手工撤销范围与权限 | `did_bindings` 1:N + purpose、mail-signing/api-access 轮换、EmailBinding 撤销/续期、DomainControl/KeyEncryption 撤销；issuer/运营或所有者证明；只加不替换、下次查询生效；自动/全局传播留 M4 | 阻塞 M3.3b/M3.6 |
| **Q29** | sealed 附件包与限额 | 采用 §4.2.7 附件包（内容寻址、一个逻辑附件一个 MIME 附件）；bundle_hash/ct_hash；附件数量按逻辑附件、大小按包字节；跨网关不依赖附件 id | 阻塞 M3.4 向量/实现（替代 v2 的 `ref` 设计） |
| **Q30** | 锚源/读路径 | chain-owner 为唯一锚权威；网关只以 Issuer 参与写锚；SDK 经网关的 chain-sdk 访问接口读取，网关再访问 chain-owner；SDK 不直接访问链；`vc@origin` 指网关锚源；**不做 M2 旧锚 import/alias/本地回退**。**G8 读证明已选 A** | M3.0b/M3.1/M3.3/M3.4/M3.6 |
| **Q31** | chain-owner 锚类型/参与者 onboarding/版本 | **v5 已决**：chain-sdk 补 `KeyEncryption` 一等变体；root 注册三类锚类型；注册 gateway 为 Issuer 参与者；冻结版本线 did-sdk 0.3.0→chain-sdk v0.2.0→chain-owner v0.2.0；bootstrap 可复跑 | M3.0b/M3.3 |
| **Q32** | M4 chain-owner 链升级的信任路径 | **v5 已决**：M4 把 chain-owner 后端换真实链/HA/去中心化治理；链读必须可验证（chain-sdk Chain/读证明/直连）；gateway/SDK 接口优先不变；额外锚类型逐项 ADR | 影响 M4 设计与排期 |
| **Q33** | `KeyEncryption` 公钥载荷的存放/读取 | **v5 已决**：chain-sdk 增 `AnchorRecord.public_payload`，chain-owner 存储/返回，KeyEncryption 存 `enc_pub_b64`；SDK 用 payload_hash 核对；不走网关独占数据 | M3.0b/M3.3/M3.4 |

## 新增确认项

| # | 决定 | 结论 |
|---|---|---|
| G8 | 网关读路径的锚证明 | owner 已选 A：网关可拒服务、不可篡改/重放；chain-owner attestation + nonce；M3.0b 实现 |
| G9 | chain-owner domain 边界 | owner 已选 A：typed AnchorSubject + `authorized_domains`；subject 是 issuer 声明，不解析 mail preimage |
| D3 | did-sdk 与 chain-sdk 的定位 | did-sdk = 面向 SDK/client 的单一基础 SDK（无 Client/Server、无 did:web）；chain-sdk = 服务侧超集（did:web、参与方/发行方签名、服务 VC 组装、链访问）；VC holding/verification 在 did-sdk |
| D4 | AIMail SDK 与 did-sdk 的分层 | owner 已选 S3：DID/签名/密钥接口归位 did-sdk 单一基础 SDK；SDK-first 场景完善核心契约；详见 S3 需求文档 |
