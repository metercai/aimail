# M2 执行交接（SDK 中心的端到端可信最小闭环）

> 设计规范：[`aimail-m2-trust-loop.md`](aimail-m2-trust-loop.md)（**以它为准**，本文只做执行交接，不重复其条文）。
> 执行排期与事实核对：[`aimail-m2-execution-plan.md`](aimail-m2-execution-plan.md)（**先读它的 §2**：本文有 9 处与代码现状不一致，已逐条登记）。
> 上游结论：[`aimail-m1-completion-report.md`](aimail-m1-completion-report.md)（M1 已冻结地基、L3 16/16 全绿）。
> 本文回答四个问题：**现在有什么 → 还缺什么 → 先做什么 → 怎么证明做对了**。

> **2026-12-14 裁决修订（覆盖本文与设计文档中的下列旧口径）**
> - D-1：`body_signed` 由发送方显式给出并随邮件走（内部直投直接把 SDK 给的值放进载荷，外部投递写 MIME 部件）；不再有"同网关捷径"。
> - D-2：载荷键名与 `from` **必须规范化**（规范 §3.6 线名 + 小写裸 addr-spec），无"可选"。
> - D-3：agent 签名**只在 SDK 内存**，唯一来源是 `GET /api/v1/whoami`；收到 `[AIMail] Persona applied` 即失效重取；成功但 NULL/空按空签名（不重试），失败保持未取、下次重拉；不落盘、无写入口，send 在 SDK 侧拼尾后再哈希；网关删除追加。
> - D-4：DID anchor 换新名（`did_anchors` / `/api/v1/did/anchor/{id}` / `did_anchor_id`），不复用地址锚定的 `anchor_id`。
> - D-5：**取消 `AIMAIL_DID` 与 `Off` 档**；M2 SDK 100% 签名，无 key/VC 即发送失败；入站永远验，`did_absent` 照收。
> - D-6：Ed25519/`did:key`/BLAKE2b 用 did-sdk **0.3.0** 的 `keyvault-core` 原语；邮件/锚定字节仍归 `aimail-protocol`。
> - D-7/D-8：`did sign` 与 `did status` **不进 M2**（没有收件方→发件方的验证失败反馈通道，无消费者）。
> - 因此 C4/C5 被改写/取消。详见 [`aimail-m2-execution-plan.md`](aimail-m2-execution-plan.md) §4。

---

## 0. 一句话交接

M2 = 让"收件方自己复算 + 查锚定 + 裁决 + ack"这条路真正跑通：
**签名在客户端、验签在客户端、网关只做透传与锚定代理**，并用一条可证伪的检验清单（§6）证明它，
而不是证明"网关说通过了"。

**信任根口径（必须写进任何对外材料）**：M2 的锚定是**集中式**（网关/运营方持有记录），
解决"能不能验证、验证什么"，**不解决"必须相信谁"**。不得表述为"无需信任服务商"。

---

## 0.1 M2 验收标准（先读这一节：满足这些才算 M2 完成）

M2 不是"加了签名"，而是**一条可证伪的信任闭环**。验收分三组，缺一组不算完成；每一条都要有**可执行的检查与证据**，
不接受"看起来通过"。

### A. 正向闭环（语义成立）

| # | 验收项 | 通过标准 | 证据 |
|---|---|---|---|
| A1 | 端到端验真 | A 端签名 → 网关**纯转发**（mode=a，不写任何结论头）→ B 端 SDK 独立算出 `verified` | B 端台账行（含 7 项检查的中间值）+ A 端签名头 dump |
| A2 | 跨机跨宿主 | 不同机器、不同宿主（至少跨语言侧，如 dsh→hermes）同样成立 | 两侧宿主的台账 + 运行 ID |
| A3 | 附件 | 0 / 1 / 2 个附件都 `verified`；替换任一字节 ⇒ `body_hash_mismatch` | 每种情形的台账 + 哈希中间值 |
| A4 | 锚定生命周期 | 手工撤销后新邮件 ⇒ `anchor_revoked`；过期 ⇒ `anchor_expired` | 锚定记录 + 台账 reason |

### B. 反向矩阵（不可伪造）

| # | 用例 | 期望结论 |
|---|---|---|
| B1 | 改正文一字节 | `body_hash_mismatch` |
| B2 | 改头 `To` | `rcpt_hash_mismatch` |
| B3 | 只改 `bh` 回显 | `body_hash_mismatch`（归因到回显） |
| B4 | 改 `did` / 换签名 / 搬别人的签名 | `signature_invalid` |
| B5 | 改 `t` 超出 ±300s | `timestamp_out_of_window` |
| B6 | 伪造 `vc` | `anchor_not_found` |
| B7 | 旧客户端（未签名） | `did_absent` → **照收**（Record/Enforce 一致） |
| B8 | 载荷缺 `body_signed` | `not_verifiable` → 收 + 告警（不得当 verified） |
| B9 | 伪造 `DID-Auth-Results` | 不影响 SDK 判定（只记录） |
| B10 | 锚定代理超时 | `chain_unavailable` → 收 + 标记（**不拒**） |

### C. 语义门禁（不可静默降级）

| # | 验收项 | 通过标准 | 证据 |
|---|---|---|---|
| C1 | 拒收留证 | Enforce 每次拒收都有 `did/rejected/<mail_id>.json`（含 reason 与关键字段） | 文件清单 + 内容 |
| C2 | 拒收必 ack | 该 mail_id 已 ack，且下一轮 pending 归零（不无限重投） | 台账 + pending 查询 |
| C3 | Record 可区分 | 全部投递，台账能区分 `verified/failed/not_verifiable/absent` | 四种结论各一条 |
| C4 | ~~策略可回退~~ **已取消（D-5）** | 无运行时策略开关；回退 = 回退版本 | 回退演练日志 |
| C5 | **已改写（D-5）** | 新 SDK 无未签名发送路径；未签名入站按 `did_absent` 照收 | 发送失败用例 + 台账 |
| C6 | 旧宿主不回归 | 六宿主 L2 全绿 | L2 运行 ID + 证据目录 |

### D. 退出判据（一句话）

> **只有当"篡改必然被特定的 reason 拒掉、未签名必然照收、拒收必然 ack 且不重投、策略切换立即生效、
> 且这一切都由收件方 SDK 自己算出（不采信网关结论）"同时成立，M2 才算完成。**

**不算完成的情形**（常见误判）：

- 只在"两边都是本 SDK、同一台机器、同一进程"下通过 → 不满足 A2；
- 用网关写出的结论头当作 `verified` 的依据 → 违反 A2（A2 是 M1 的"载荷不出现哈希"同一条原则）；
- 拒收后不 ack（下一轮又收到同一封）→ 不满足 C2；
- 把 `chain_unavailable` 当成拒收 → 违反 B10；
- 为了绿而放宽判据（例如把 `not_verifiable` 记为 verified）→ **红线**。

---

## 0.2 最终的 M2 与当前 M1 有哪些不同

> 读到这一节应当能回答："M2 上线后，用户看到什么变化、线上字节变什么、网关多什么、存储多什么、测试多什么。"

### 0.2.1 一句话差异

**M1 = 邮件能可靠送达**（载体迁移完成、地基冻结，但"谁发的"不可判定）。
**M2 = 收件方能自己判断"这封是不是这个地址发的、内容有没有被改"**，判据来自本地复算 + 集中式锚定，
网关不再是被信任的裁判，只是透传者与锚定代理。

### 0.2.2 逐维差异表

| 维度 | M1（当前，已验证） | M2（目标） | 用户可见？ |
|---|---|---|---|
| 信任语义 | 无签名、无锚定；收到即事实 | 收件方 SDK 自算 `verified`（7 项检查：内容/收件人/附件/签名/时效/锚定/生命周期） | 否（`did status` 可见） |
| 线上字节 | `Content-v1` 首行 + `rh` 已就绪，但**不发**签名头 | 新增 `DID-Signature` 头（`v/did/t/s/vc/bh/rh` 七行对象）；正文尾部归客户端 | 否 |
| 密钥 | 无（只有 `Keystore` 端口 + `MemoryKeystore`） | 本地 `did:key` + **File Keystore**；`did/<addr>/keys/`（seed 不出设备） | 否 |
| 绑定 | `binding{email,api_key}`；`did_binding_id` 恒为 `None` | 绑定请求带 `did` + 对 `code+email+ts+did` 的自签证明（**仍 1 次请求**）；落 `did_binding_id` / `did_mail` / VC | 否（工具参数不变） |
| 网关 | 无 DID 端点 | 四件事：① 头白名单透传 ② 载荷补 `did` 对象 ③ `GET /anchor/{id}` 只读代理（≤1.5s）④ 最小发行端点（幂等） | 否 |
| 存储 | 无锚定表 | `did_bindings`（1:N 语义保留）+ 锚定记录（**集中式**） | 否 |
| 入站处置 | 一律 `Delivered` | `Delivered` / `Dropped{reason}`（审证副本 + **ack**）/ `Refused`；降级走 `Delivered` + 标记（**不新增第 4 态**） | 拒收件用户看不到 |
| 策略 | 无开关 | `Off` / `Record`（**默认**）/ `Enforce`，可即时切换 | 否 |
| 可观测 | 无 | `did status`（密钥/VC/锚定有效性/最近验签/策略）+ 四类审计行（`did sign`/`did verify`/`did dropped`/`anchor`） | 是（诊断命令） |
| 失效面 | — | 网关不支持 DID ⇒ 绑定仍成功但 `did status` 显示"不支持"；网关声称支持却登记失败 ⇒ **绑定整体失败（fail-closed）** | 是（错误码） |
| 测试 | L3 C0–C13（激活链路 14 点）；L2 宿主功能套件 | L3 新增 **C14–C18**（签名/自验/反向/拒收+ack/未签名照收）；L2 增加签名与验签 stage | 否 |

### 0.2.3 唯一新增的用户可见口径（必须产品确认）

存量已绑定地址**没有 `did_*` 字段**，M2 之后它发出的邮件最高只能到 `not_verifiable`。
设计文档 §1.3 的口径是：**必须重新激活一次**（走同一个激活码流程，没有补绑旁路）。
这条要在对外文档里写清楚，否则会被读成"升级后我的邮件突然不可信了"。

### 0.2.4 明确**不变**的东西（M2 不得动）

- 申请页 → 激活 prompt 邮件 → 粘贴进对话的**用户流程**；
- `aimail_address(action=bind, email, code, gateway_url)` 的工具名与**参数面**；
- `role_calibrator()` / welcome / 身份卡审批链路；
- M1 冻结面：`Binding` / `DeliverOutcome` / 数据布局 / ABI / 枚举 / 审计模板（改则先写 ADR）。

---

## 1. 现状盘点（代码级，已核对）

### 1.1 M1 已经铺好的地基（**直接复用，不要重写**）

| 资产 | 位置 | 说明 |
|---|---|---|
| 签名字段与 reason 常量 | `rust/crates/aimail-contract/src/lib.rs` | `DID_SIGNATURE_HEADER="DID-Signature"`、`DID_SIGNATURE_PARAMS=["v","did","t","s","vc","bh"]`、`DID_SIGNATURE_PARAM_RCPT="rh"`；reason：`did_absent` / `did_unsupported` / `signature_invalid` / `body_hash_mismatch` |
| 内容投影版本位 | `rust/crates/aimail-protocol/src/lib.rs` | `CONTENT_V1_FIRST_LINE="Content-v1"`；`enc=` 缺省与 `enc=none` 字节相同；`sealed-v1` 必须 `sealed_unsupported` |
| 收件人哈希 | 同上 `recipient_hash()` | `To ∪ Cc`、大小写不敏感、去重保序，已有单测（N2 相关） |
| 锚定记录与密钥类型 | `rust/crates/aimail-types` | `AnchorRecord`、`KeyPurpose::{MailSigning,ApiAccess,…}`、`KeyRef`、`PublicKey` |
| Keystore 端口 | `rust/crates/aimail-host/src/lib.rs:178` | `trait Keystore` + `MemoryKeystore`；`purposes_separated` 已有测试 |
| 锚定查询端口 | 同上 `:204` | `trait AnchorLookup { fn lookup(&self, anchor: &str) -> Result<AnchorRecord, HostError> }`（M2 由网关 HTTP 实现） |
| 三态与 ack | `aimail-types` / 内核 | `DeliverOutcome::{Delivered,Dropped,Refused}` 已冻结；`Dropped` 必须 ack |
| 绑定字段 | `aimail-types:278` | `did_binding_id: Option<String>`（M2 填值） |

### 1.2 M2 需要新增的（当前**不存在**，已用 grep 确认）

| 缺口 | 证据 |
|---|---|
| `aimail-protocol::mail` / `::anchor` 模块 | 该 crate 只有 `lib.rs`，没有 `pub mod mail` / `pub mod anchor`；文件头注释明确写着"七行签名对象与向量**留给 M2**" |
| 七行签名对象 + `bh`（正文哈希） | 同上，未实现 |
| `FileKeystore` + DID 生成 + `did/<addr>/keys/` 落盘 | 只有 `MemoryKeystore` |
| 出站拼装（尾部归客户端 → Content-v1 → 七行 → 头） | 无 |
| 入站复算 / 验签 / `selfcheck` 裁决 / 审计副本 / ack 编排 | `AnchorLookup` 只有端口，无实现与裁决逻辑 |
| 网关四件事（头白名单、载荷 `did` 对象、锚定代理、最小发行） | 网关仓库里 `anchor` / `did_bindings` **零命中** |
| `did status`（诊断输出） | 无 |
| 审计行（`did sign` / `did verify` / `did dropped` / `anchor`） | 常量表与模板待接 |
| SDK 侧（TS / Python）的签名与验签 | 两个 SDK 只有 contract-generated 的类型，无实现 |

> 结论：**M2 是新增，不是改旧**。除 `aimail-protocol` 的两个模块外，其余都应"新增文件 + 在既有端口上实现"，避免触碰冻结面。

---

## 2. 边界（照抄设计文档 §1，执行时不得越界）

**做**：`aimail-protocol::{mail,anchor}`、本地 DID 与密钥目录、出站签名、入站复算+验签+锚定+裁决+ack、最小发行（DID 挑战绑定 + `EmailBinding` + VC 走系统邮件 + 落盘 + `did status`）、网关四件事、三档策略 `Off/Record/Enforce`（**默认 Record**）。

**不做（越界就是错）**：网关 MTA 侧地址检查（mode B）、`DID-Auth-Results`、正文/附件加密（`sealed-v1`）、DID HTTP 鉴权、`DomainControl` 自动化与撤销传播、链节点、mode C、`recipient_binding` 非默认档。

**用户可见面不变**：申请页、激活 prompt 邮件、`aimail_address(action=bind, …)` 的工具名与参数、`role_calibrator()` 与 welcome 链路，全部不动。变化只在**接口字段**与**失败路径**。

---

## 3. 任务分解（按依赖排序，可直接排期）

> 每项都写清：**产出 / 判据 / 证据 / 依赖**。"判据"必须是可执行的检查，不是描述。

### M2.1 协议层：`mail` + `anchor` + 向量（**先做，其他都依赖它**）

- **产出**：`aimail-protocol::mail`（Content-v1 完整投影、七行签名对象、`bh`/`rh`、参数化头解析与序列化）、`aimail-protocol::anchor`（三种 preimage、生命周期字段）。
- **判据**：协议规范 N1–N8 的向量逐字节绿；向量文件命名遵循 M1 冻结的命名与结构（`aimail-m1-freeze.md` §7）。
- **证据**：`cargo test -p aimail-protocol` 的向量用例 + 向量文件 diff；网关 CI 跑**同一批**向量（同源，不允许各写一份）。
- **依赖**：无（M1 已给 `rh` 与版本位）。
- **注意**：**先写向量再写实现**；实现写完后如果向量要改，说明理解错了，回到规范。

### M2.2 Keystore（File 实现）+ DID 生成 + 落盘（**不参与发信**）

- **产出**：`FileKeystore`（目录权限 600/700，seed 不出设备）、`did:key` 生成、`did/<addr>/keys/`、`binding.did_mail` / `did_binding_id` 写入；两地址互不覆盖。
- **判据**：同一实例内两个地址各有独立密钥；`KeyPurpose` 分离（已有测试扩展）；删除/重装后密钥可恢复（seed 文件在位）；`did status` 能看到密钥指纹。
- **证据**：单测 + 一个"生成→落盘→重读→签名验签"的往返用例；`ls -l` 权限截图/日志。
- **依赖**：M2.1（`did:key` 编码要与协议层一致）。
- **红线**：此步**不得改变发信行为**（M1 字节零变化）。

### M2.3 出站签名

- **产出**：尾部归客户端 → 组 `Content-v1` → 七行 → 签名 → `DID-Signature` 头；失败即不签（`did_absent`），**不伪装**。
- **判据**：与 M2.1 向量逐字节一致；`bh`/`rh` 的回显值与被签名对象**同源**（N6：不允许两处各算一次）；未配置密钥时发信行为与 M1 完全一致。
- **证据**：向量对照 + 一封真实邮件的头 dump；"无密钥时 M1 字节相同"的 diff。
- **依赖**：M2.2。

### M2.4 入站：复算 → 验签 → 锚定 → 裁决 → 三态（+降级标记）

- **产出**：独立复算（不使用网关给的任何哈希）、验签、`AnchorLookup` 的 HTTP 实现（1.5s 硬超时）、裁决、`Delivered/Dropped/Refused` 编排、`did/rejected/<mail_id>.json` 审计副本、**Dropped 必须 ack**。
- **判据**：§6.2 的 12 条反向矩阵全绿；`chain_unavailable` / `attachment_fetch_failed` 走 `Delivered` + 标记（**不是第 4 种状态**）；`Record` 下全部投递且台账能区分 `verified/failed/not_verifiable/absent`。
- **证据**：每条用例的台账行 + 审计副本文件 + pending 归零的日志。
- **依赖**：M2.3（需要有签名件可验）、M2.5（网关载荷要带 `did` 对象）。

### M2.5 网关四件事

| # | 事项 | 判据 | 证据 |
|---|---|---|---|
| 1 | 头白名单透传 `DID-Signature` | 字节不变（含大小写与参数顺序）；缺失照发 | 网关侧单测 + 收件方 dump 对比 |
| 2 | 载荷 `did` 对象（`signature`/`body_signed`≤1MiB/`rcpt_*_raw`/`attachments[{id,filename}]`/`gateway_time`/`results`） | **载荷里绝不出现哈希**；超限置 `not_verifiable` | 载荷 JSON 断言（禁止字段名 `bh`/`rh`/`hash`） |
| 3 | `GET /anchor/{id}` 只读代理 | 负缓存、限流、≤1.5s 硬超时；超时 ⇒ SDK `chain_unavailable` | 契约测试 + 超时用例 |
| 4 | 最小发行端点（绑定+激活合并一次请求） | 幂等（同 did+address 返回既有）；失败返回结构化错误码，**不静默成功** | 幂等用例 + 错误码表 |

- **依赖**：M2.1（preimage 字节同源）。
- **注意**：网关是**独立仓库**，改动需先发版（M1 的既定流程：gateway 先发，SDK 再跑）。

### M2.6 `did status`

- **产出**：密钥/VC/锚定有效性/最近验签/当前策略的诊断输出；**无秘密**（不打印 seed、api_key）。
- **判据**：输出可诊断（每项都有"为什么"），缺失项明确报 `did_unsupported` / `not_configured`；工具名由 `aimail-contract` 命名面决定，不在文档里写死字面值。
- **证据**：三种状态（无 DID / 已绑未验 / 锚定失效）的真实输出。

### M2.7 审计行与证据

- **产出**：`did sign` / `did verify` / `did dropped` / `anchor` 四类审计行，字节与 M1 冻结的模板一致。
- **判据**：行字节与常量表逐字一致；`did dropped` 行必须能唯一定位审计副本。
- **证据**：审计日志样本 + 常量表对照。

### M2.8（收口）策略开关与回滚演练

- **判据**：`Enforce → Record` 切换**立即生效**（不重启）；`Off` 时行为与 M1 字节一致；§6.3 的语义门禁全绿。
- **证据**：切换前后的行为日志 + L3 复跑。

---

## 4. 红线（违反任何一条，M2 不算完成）

1. **A2：载荷里不出现任何哈希**，SDK 只对**本地字节**复算；网关给的东西只能当"声称"。
2. **不静默降级成"看起来通过"**：未实现的能力必须显式报错（`sealed_unsupported` / `did_unavailable` / `not_verifiable`）。
3. **三态不扩**：`Dropped` 必须 ack；降级走 `Delivered` + 标记，不新增第四种状态。
4. **`Record` 不等于"已验证"**：台账必须能区分四种结论。
5. **冻结面不动**：`Binding` / `DeliverOutcome` / 数据布局 / ABI / 枚举 / 审计模板的任何改动都要先写 ADR（`aimail-m1-freeze.md` §解冻）。
6. **用户可见流程不变**：激活 prompt、工具名与参数、welcome 链路不动。
7. **证据优先**：每个结论至少两个来源（执行端 + 云端/台账），单侧证据不算。

---

## 5. 冻结面速查（改之前先看）

| 冻结对象 | 位置 |
|---|---|
| 数据布局（表/列/文件路径） | `aimail-m1-freeze.md` §1 |
| 端口 trait 形状（`Keystore`/`AnchorLookup`/`Confirm`/…） | §2 |
| FFI 用例集与 JSON 键名 | §3 |
| 枚举（`DeliverOutcome`/`Reason`/`KeyPurpose`…） | §4 |
| 审计行模板 | §5 |
| 版本三线 | §6 |
| 向量命名与结构 | §7 |
| 双轨开关（保持为 0） | §8 |

**解冻流程**：写 ADR（动机、影响面、迁移方案、回滚）→ 评审通过 → 改代码 + 改冻结记录。

---

## 6. 检验（M2 出口）——可直接执行的清单

### 6.1 正向闭环

```text
[ ] A 端签名 → 网关纯转发（mode=a，不写任何结论头）→ B 端 SDK 独立算出 verified
[ ] A、B 在不同机器、不同宿主（至少跨语言侧，例如 dsh→hermes）也成立
[ ] 附件 0 / 1 / 2 三种情况都 verified；替换一个字节 ⇒ body_hash_mismatch
[ ] 手工撤销后新邮件 ⇒ anchor_revoked；过期 ⇒ anchor_expired
```

### 6.2 反向矩阵（12 条，逐条要台账行）

```text
改正文一字节          → body_hash_mismatch        → Enforce 拒
改头 To               → rcpt_hash_mismatch
只改 bh 回显          → body_hash_mismatch（归因到回显）
改 did                → signature_invalid
换签名                → signature_invalid
改 t 超窗口(±300s)    → timestamp_out_of_window
伪造 vc               → anchor_not_found
搬别人的签名          → signature_invalid
未签名（旧客户端）    → did_absent → 照收（Record/Enforce 相同）
载荷缺 body_signed    → not_verifiable → 收 + 告警
伪造 DID-Auth-Results → 不影响 SDK 判定（只记录）
锚定代理超时          → chain_unavailable → 收 + 标记（不拒）
```

### 6.3 语义门禁

```text
[ ] Enforce 每次拒收：did/rejected/<mail_id>.json 存在（含 reason 与关键字段）+ 该 mail_id 已 ack
[ ] 拒收后该地址 pending 下一轮归零（不无限重投）
[ ] Record 下全部投递，台账能区分 verified / failed / not_verifiable / absent
[ ] Enforce → Record 切换立即生效（不重启）
[ ] 六宿主 L2 全绿；未签名入站按 `did_absent` 照收（`AIMAIL_DID` 已取消，见 D-5）
```

### 6.4 L3 侧如何承接（**新增检测点，不复用 M1 的 14 个**）

M1 的 C0–C13 证明的是"激活链路"，M2 要证明"可信链路"。建议在 `tests/L3/lib/checkpoints.sh` 的 ID 表里追加：

| 新检测点 | 内容 | 证据 |
|---|---|---|
| C14 | 出站签名存在且与向量一致 | 头 dump + 向量比对 |
| C15 | 入站独立复算得到 `verified`（**不采信网关结论**） | 台账 + 复算中间值 |
| C16 | 反向矩阵至少覆盖"改正文/改头/换签名"三类，且结论正确 | 每类的 reason |
| C17 | `Enforce` 拒收：审计副本存在 + 已 ack + pending 归零 | 文件 + 台账 + pending 查询 |
| C18 | 未签名件照收（`did_absent`），`Record` 与 `Enforce` 行为一致 | 两档对照 |

> 实现方式不变：**缺记录 = MISSING = 失败**；允许带理由的 SKIP。

---

## 7. 操作手册（当前可用的命令）

```bash
# 单平台单宿主（最快闭环）
gh workflow run l3-matrix.yml -f cell=linux-amd64 -f agents=pi -f welcome_timeout=180

# 单平台两宿主并发（真实用户形态）
gh workflow run l3-matrix.yml -f cell=linux-amd64 -f agents="dsh pi"

# 本地契约与边界（提交前）
python3 tests/L0/contract/check-contract-single-source.py
python3 tests/L0/contract/check-core-boundary.py
```

**发行顺序（M1 既定，M2 不变）**：gateway 先发 → SDK 平台包 + 主包 → PyPI → 再跑 L3。
**LLM**：`402` = 额度不足（不是链路问题）；`429` = 限流（已内置 3 次重试）。
**派发纪律**：一次只派一个平台（并发组会取消排队中的运行）。

---

## 8. 风险与待拍板

| # | 议题 | 现状 | 需要谁决定 |
|---|---|---|---|
| 1 | deerflow / PI-Desktop 是否纳入 L3 | M1 报告 §5.1 已列为遗留 | 产品/老板 |
| 2 | gate（L2）的 rustup 安装失败 | 本轮未修，L2 无绿证据 | 需排期（建议 M2 第一周内） |
| 3 | 锚定集中式的对外措辞 | 设计文档 §3.2 已写"不得宣传为无需信任服务商" | 对外材料口径，老板确认 |
| 4 | 存量地址 DID 化 | 设计文档 §1.3：必须重新激活一次 | 产品口径（用户可见） |
| 5 | `did status` 的工具名 | 由 `aimail-contract` 命名面决定 | 契约负责人 |

---

## 9. 第一周建议（可直接照做）

| 日 | 任务 | 完成判据 |
|---|---|---|
| D1 | 读 §1 现状 + 冻结面；把 M2.1 的向量文件建起来（先向量后实现） | 向量文件入库（空实现也能跑出"未实现"） |
| D2 | `aimail-protocol::mail` 的 Content-v1 投影 + 七行对象 | N1–N4 向量绿 |
| D3 | `bh`/`rh` 同源 + 参数化头解析 | N5–N8 向量绿 |
| D4 | `FileKeystore` + DID 生成 + 落盘（不参与发信） | 往返用例 + 权限日志 |
| D5 | 出站签名端到端（本地两实例互发） | 一封真实邮件 `verified`（本地不算 M2 出口，但证明方向对） |

> 第二周：入站复算与裁决（M2.4 的骨架）→ 第三周：网关四件事 + 最小发行 → 第四周：反向矩阵 + 语义门禁 + L3 新检测点。

---

## 10. 交接检查表（接手人第一件事）

```text
[ ] 能跑通 `gh workflow run l3-matrix.yml -f cell=linux-amd64 -f agents=pi` 并看到 14/14 的表
[ ] 能解释 C0–C13 每一项的证据来源，以及那两处 SKIP（C9）为什么是 SKIP
[ ] 能找到 M1 冻结面（aimail-m1-freeze.md）并说清"改哪一条要写 ADR"
[ ] 能指出 §1.2 里三个最关键的缺口（协议模块、自验裁决、网关锚定代理）
[ ] 知道 402/429/并发取消/job 超时分别意味着什么（不然会误判为产品缺陷）
```
