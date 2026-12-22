# M3 执行交接（功能闭环：信任入口 / 端到端私密 / SDK 身份）
> 本 handoff 的 M3 范围以 [`aimail-m3-execution-plan.md`](aimail-m3-execution-plan.md) v8 为准；
> v8 已扩入 transparent/verified/trusted、DomainControl/DNS、chain-owner 锚服务、D3/D4=S3；
> **M3 全新安装，DID 直接鉴权；不保留 M1/M2 旧锚/旧 key/旧客户端/HMAC 兼容或退役阶段**（本文旧 HMAC 段落仅作历史）。
> 命名已同步（gateway modes: transparent/verified/trusted；levels: plain/restricted/confidential/secret）。


> 设计规范：[`aimail-m3-functional-closure.md`](aimail-m3-functional-closure.md)（**以它为准**）。
> 上位文档：[`aimail-core-master-plan.md`](aimail-core-master-plan.md)。
> 前序：[`aimail-m2-summary.md`](aimail-m2-summary.md)（M2 完成口径、证据与已知限制）。
> 本文只做执行交接：**现在有什么 → M3 还缺什么 → 先做什么 → 怎么证明做对了**。
>
> 状态：待启动。M2 已在两个仓的主分支打 `M2` tag（2026-12-14）。**M3 直接在 `main` 上迭代，不建 M3 分支。**

---

## 0. 一句话交接

M3 把 M2 的“能验真”补成“功能无缺口”：**入口地址维度（verified）+ 正文/附件加密（`sealed-v1`）+ DID 请求签名（`httpsig`）**，
同时把 `Enforce` 变成默认、把 `did_bindings` 做到最小轮换。**锚定仍是集中式**，去中心化与治理在 M4；
对外材料不得写成“无需信任服务商”。

M2 的结论是基线，不是 M3 的设计输入：M3 不重做签名/验签/锚定查询，只在其上增加入口、加密封套、请求身份。

## 0.1 M2 交付基线（直接复用）

| 组件 | 版本/位置 |
|---|---|
| gateway | **v1.1.0**（`M2` tag 在 `aimail-gateway` 主分支） |
| SDK | npm `agent-aimail 0.7.0` / PyPI `agent-aimail 0.5.0` |
| 协议 / ABI | `mailproto/anchorproto 0.1` / ABI **1.20** |
| PI-Desktop | `aimail.pi-desktop 0.2.9`（`.piplug` gate PASS） |
| M2 证据 | `tests/evidence/l2/m2-20261214/`；M2 总结见 `aimail-m2-summary.md` |

M2 已知限制（M3 不要误记为产品回归）：
- 五宿主同 gateway 并发 full 时 openclaw 的激活/agent turn 会因同一 LLM key 与宿主 runner 资源互相拖慢；
  M2 的 full 证据按“四宿主矩阵 + openclaw 单跑”拆分，openclaw 单跑 full 为 `16/0/0`（含 C15）。
- **M2 不包含 L3**（owner 决定）。M3 是否重新把 L3 纳入出口，是启动会要拍的第一件事。
- openclaw fixture 的 S3/S9 修复在本仓 `6a16f248` 及后续提交；不要在 M3 用固定 sleep 换绿。

## 0.2 M3 验收出口（先读这一节）

M3 不是“多几个字段”，而是三条闭环同时成立，并且**关闭后仍能验证**：

1. **入口（verified）**：网关在“锚定失败 + 归因通过”时才 550；其余放行并写
   `DID-Auth-Results`；SDK 与网关冲突时以 SDK 为准并留 `address-conflict` 台账。
2. **私密（`sealed-v1`）**：plain/restricted/confidential/secret 四级由发件人选择；密文、附件、槽位、内外两层签名、
   无槽/降级/`kem_no_key`/失败回执都有可执行用例；网关侧三处（库/日志/抓包）看不到正文与附件明文。
3. **身份（`httpsig`）**：每个 DID 请求带 nonce 与时间戳；重放 409；用途不匹配 401；
   地址级 DID/HMAC 双轨可切换并能度量；网关库快照中不存在可冒充地址的共享秘密材料。

**不算完成**：
- 只在 plain 明文上通过，或用“自动”替发件人选密级；
- 加密只做正文、不做附件，或解封后不验内签；
- 把 `results.integrity=delegated` 当成完整性通过；
- 用网关结论头代替 SDK 自己的复算；
- 为了绿放宽鉴权/跳过归因（例如伪造 `vc` 直接拒收）。

## 1. 代码现状（启动前已核对）

### 1.1 已有可复用地基（不要重写）

| 资产 | 位置 | M3 用法 |
|---|---|---|
| `KeyPurpose::{MailSigning,ApiAccess,KeyEncryption}` | `rust/crates/aimail-types` | 三种钥匙；`KeyEncryption` 是 M3 新增生命周期的入口 |
| `Keystore` / `MemoryKeystore` / `FileKeystore` | `rust/crates/aimail-host` | 轮换语义已有“旧键保留、新键 primary”端口；补 `api-access` 与 `key-encryption` 的真实使用 |
| `AnchorResolver` / `RecipientKeyResolver` | `rust/crates/aimail-host` | M2 已接锚定查询；M3 需要把 `RecipientKeyResolver` 接到 `KeyEncryption` 锚 |
| `AnchorRecord`、`KemSlot`、`CapabilitySet` | `rust/crates/aimail-types` | `sealed-v1` 槽、能力位和锚定记录已有形状 |
| `ContentEncoding::SealedV1` / `ContentV1Error::SealedUnsupported` | `rust/crates/aimail-protocol` | 老实现遇到 sealed 必须拒（M3 不要改成“宽容解析”） |
| `EmailBinding` / VC 签发与查询 | `aimail-protocol::anchor`、gateway anchor | verified 归因、`KeyEncryption` 锚发布/查询的基础 |
| M2 `did` payload / `body_signed` / `DID-Signature` / 七行验签 | `aimail-protocol`、`aimail-tools`、gateway | M3 的封套内签/外签要复用同一 `Content-v1` 与签名原语 |
| SSE/lease/ack 路径 | `aimail-transport`、gateway、SDK | DID HTTP 鉴权与 HMAC 双轨的接入点 |

### 1.2 M3 必须新增（当前代码基本不存在的）

| 缺口 | 说明 |
|---|---|
| `aimail-protocol::httpsig` | 规范形、请求头解析/序列化、nonce/时间戳向量；目前仓库没有该模块 |
| 网关 verified | 入站地址维度检查、归因、`DID-Auth-Results`、`results` 载荷；gateway 当前没有 |
| `sealed-v1` 封套 | X25519/KEM 槽、HKDF、XChaCha20-Poly1305、内外两层签名、封套 JSON/字节契约 |
| 加密锚发布/查询 | `KeyEncryption` 的 preimage 已有函数，但签发、轮换、撤销、查询端点没有端到端接线 |
| 附件密文上传/下载 | 目前附件是明文字节 + M2 refs；M3 需要“先加密再上传、下载后解密验哈希” |
| 收件降级/无槽 | `kem_no_slot`、`sealed_unsupported`、`downgrade`、`kem_no_key`、失败回执；类型层有 reason，路径没有 |
| DID 请求鉴权 | purpose=`api-access` 的 DID 头、网关验签、nonce 存储与 TTL、能力探测、地址级双轨 |
| `Enforce` 默认与覆盖 | M2 是 Record 默认；M3 要切默认，并按地址/域覆盖、可灰度 |
| `did status` 扩展 | 密钥用途/轮换状态/加密槽位/鉴权方案；无秘密、可诊断 |
| 测试 | `sealed-v1` 两向量、四级各一例、verified 归因、httpsig 重放/用途、密文抓库/抓包 |

## 2. 边界（照抄设计 §1，不得越界）

**做**：verified（R12–R18）、`sealed-v1` 四级密级、附件加密、`httpsig`、nonce、地址级 DID/HMAC 双轨、
`Enforce` 默认与覆盖、`KeyEncryption` 锚最小轮换、`did status` 扩展。

**不做（M4 或明确排除）**：链节点/去中心化锚定、`DomainControl`+DNS 自动化、撤销自动传播/全局失效、
trusted 完整性复算、`recipient_binding=strict`、HMAC 全量退役、前向保密棘轮、群组/列表重封装。

**用户可见面**：申请页/激活流程、`aimail_address` 工具名与参数、welcome/身份卡链路不变；
新增的是**发送级别选择**、**DID 请求身份**、**可诊断状态**和失败语义。

## 3. 启动前必须拍板（不要带着歧义写代码）

| # | 决定 | 建议 | 影响 |
|---|---|---|---|
| Q1 | M3 是否升级协议版本（0.1 → 0.2）？ | 若新增 `sealed-v1`/`httpsig`/结果头属于兼容扩展，可先保持 0.1 + 能力位；破坏性语义才升 0.2 | 冻结点、兼容矩阵、发布说明 |
| Q2 | `sealed-v1` 的密码原语与版本化 | 方案已指定 X25519/HKDF/XChaCha20-Poly1305（`sealed-v1`）；明确哪些原语来自 `keyvault-core`，哪些由 protocol 自实现 | 协议向量、依赖版本、跨语言一致性 |
| Q3 | plain/restricted/confidential/secret 的字节布局与“共享/逐人”定义 | 按设计 §3.6；先写向量再写实现 | 封套、附件、槽位、体积预算 |
| Q4 | 地址级默认密级与逐封覆盖的 API | 建议：地址配置默认 `plain`，发送参数显式覆盖；不做 `auto`；`plain` 不查对方能力 | SDK 工具面/参数面、兼容 |
| Q5 | `KeyEncryption` 锚的签发/轮换/撤销权限与端点 | 复用 gateway 锚定/issuer；旧锚保留验证历史，轮换只新增+切 primary | 网关 schema、发行流程、M4 对接 |
| Q6 | verified 的归因边界与拒收码 | 只在“锚定失败且归因通过”550；其余收+标记；SDK 冲突以自己为准 | gateway MTA、`DID-Auth-Results` 契约 |
| Q7 | DID 请求鉴权的存储与 TTL | nonce TTL=2×时间窗；purpose 强制匹配；HMAC 仅在未切地址可用 | 网关 DB/缓存、迁移、性能 |
| Q8 | 是否允许 M3 跑 L3 | M2 不跑；M3 若涉及跨进程/加密/抓包，建议至少真机 L3；owner 决定 | 出口证据、时间 |
| Q9 | 宿主覆盖范围 | 五宿主 + PI-Desktop 全量；openclaw 并发限制是否按 `--serial` 计 | L2/L3 矩阵 |
| Q10 | openclaw 并发 full 的处置 | 单跑/serial 作为门禁，或为 openclaw 分配独立 LLM key；不在 M3 产品代码里修 | M3 证据口径 |

## 4. 任务分解（按依赖排序）

### M3.1 网关 verified + 结果头（先做）
- 产出：入站地址维度检查、归因（七行重建只碰头）、`DID-Auth-Results`、载荷 `results`、550 只在归因通过时发生。
- 判据：伪造 `vc` 的邮件不被拒收只标记；伪造/缺失 `DID-Auth-Results` 不影响 SDK；transparent/verified 两模式都可跑。
- 证据：归因用例矩阵、`results` 落盘、抓包/库快照。

### M3.2 SDK 交叉校验 + Enforce 默认
- 产出：SDK 读 `results.address` 与本地 selfcheck，冲突留 `address-conflict`；默认 Enforce，可按地址/域覆盖。
- 判据：`results.verified` 但本地 revoked ⇒ 拒；`results.failed` 但本地有效 ⇒ 收；结果头缺失走 selfcheck。
- 证据：两种冲突 + 覆盖配置 + 台账。

### M3.3 `KeyEncryption` 锚 + 最小轮换
- 产出：加密锚签发/查询/轮换；`RecipientKeyResolver` 实装。
- 判据：轮换后旧邮件仍可解、新邮件用新公钥；无锚时发送 `kem_no_key`。
- 证据：轮换前后两封邮件 + 锚记录 + 失败响应。

### M3.4 `sealed-v1` + plain–secret + 附件加密 + 失败回执
- 产出：封套、内签/外签、KEM 槽（含自己）、附件密文上传/下载、无槽/降级/`kem_no_slot`/
  `sealed_unsupported`/失败回执。
- 判据：设计 §6.1 全部；四级各一例；替换密文字节失败；网关库/日志/抓包不见明文；老实现不展示正文。
- 证据：两向量 + 四级样例 + 抓库/抓包记录 + 解封后内签 verified。

### M3.5 `httpsig` + 网关验签 + nonce + 双轨
- 产出：规范形、四个请求头、网关六步验签（did_unbound、timestamp、replay、signature、purpose、owner）、
  能力探测、地址级 hmac→did 切换与度量。
- 判据：每请求 nonce；重放 409；mail-signing 签 HTTP 401；api-access 签邮件拒签；旧 api_key 撤销后 DID 可用；
  未切地址 HMAC 仍可用。
- 证据：请求抓包、网关验签日志、重放/用途/撤销用例。

### M3.6 `did status` 扩展
- 产出：密钥用途/轮换状态/加密槽位/鉴权方案的只读诊断；无秘密。
- 判据：无秘密泄漏；与 `auth_scheme`/锚记录一致。
- 证据：输出样例（脱敏）+ 字段 contract 测试。

## 5. 测试与门禁

- **L0**：协议向量（`sealed-v1` 两向量、httpsig 规范形、四级密级）、Rust/TS/Python 单测、boundary 只减不增。
- **L2**：五宿主 + PI-Desktop；quick 与 full（含 s9）分开；openclaw 按 Q10 的单跑/serial 口径。
- **L3**：若 Q8=是，至少覆盖加密跨语言、DID 请求鉴权、verified 归因、无槽/降级；不得只看网关日志。
- **安全证据**：网关库/日志/抓包三处搜明文；网关库快照无可冒充地址的材料；重放/用途/伪造 vc。
- **发布**：gateway 与 SDK 分别发版；新能力位/协议字段的兼容矩阵写进 release note。

## 6. 启动动作（建议第一周）

1. 评审会拍板 Q1–Q10，形成 ADR（放 `docs/adr/`，不把决定只留在聊天）。
2. M3 直接在 `aimail`/`aimail-gateway` 的 `main` 上迭代，每个 M3.x 独立小 PR/提交；不建 M3 长期分支。
3. 先写协议向量（sealed/httpsig）并冻结，再写实现；向量变更视为设计错误。
4. M3.1 先落地 verified + 结果头（只加字段、不切默认），用 M2 基线确保不回归。
5. M3.2/M3.5 的默认切换放最后，带 feature flag/地址级灰度。
6. CI：M3 的 L0 必过；L2 quick 必过；full 与 L3 按 Q8/Q10 排期。
7. 版本策略：建议 gateway 下一版 `v1.2.0`、SDK 下一版 `0.8.0/0.6.0`，但以 Q1 与发布评审为准。

## 7. 仓库与当前标签

```text
aimail (main):           M2 tag 已推；M2 总结 0c71675f / 实际 tag 见 git show M2
aimail-gateway (main):   M2 tag 已推；v1.1.0 已发布
证据：                   tests/evidence/l2/m2-20261214/
```

M3 开始时不要覆盖 `M2` tag；新里程碑另打 `M3`，发布 tag（`v1.2.0` 等）与里程碑 tag 分开记。

## 8. 退出判据（一句话）

> 只有当“入口只在归因通过时拒收、SDK 冲突以自己为准、plain–secret 与附件都能加解密并验两层签名、
> 无槽/降级/无公钥都有明确失败与回执、DID 请求带 nonce 且重放/用途不匹配被拒、双轨可切换并度量，
> 且这些都由 SDK 自己算出、网关库与抓包中看不到明文/共享秘密”同时成立，M3 才算完成。
