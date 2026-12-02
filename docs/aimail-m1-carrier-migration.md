# M1：载体替换与地基铺设（详细设计 / 规范）

状态：里程碑设计 v1（2026-11-30）。上位文档：[`aimail-core-master-plan.md`](aimail-core-master-plan.md)（总纲，冲突以它为准）。
基础构件的唯一详规：[`aimail-core-rust-design.md`](aimail-core-rust-design.md)。本文件负责**边界、内在逻辑、步骤、检验**。

> M1 的两件事：①**载体替换**（契约实现从两套语言收进 Rust 内核）；②**铺完地基并冻结**（24 项）。
> 对外协议零变化：不加头、不加载荷字段、不加端点、不动鉴权。

---

## 1. 边界（做什么 / 不做什么）

### 1.1 做

| 类别 | 内容 |
|---|---|
| 载体 | maturin 单 wheel；`pysdk/` → `python/aimail/`；napi 平台包；CLI 预留（不在本里程碑交付） |
| 内核 | `aimail-{contract,types,ident,auth,store,transport,preprocess,route,tools,host,engine,conformance}` |
| 地基 | 总纲 §5 的 24 项（类型 / 端口 / 存储 / 证据 / 能力位 / 向量）——**只加不改** |
| 门禁 | 生成物闸门、边界闸门、向量闸门、字面值棘轮、行数上限 |
| 退役 | provisioning 家族（系统/域作用域密钥面，见设计文档附录 E） |
| 发布 | 含原生库的 SDK（PyPI + npm），六宿主装得上、跑得动 |

### 1.2 不做（本里程碑明确排除，违反即越界）

| 不做 | 理由 |
|---|---|
| 任何 DID 签名 / 验签 / 封套 / DID 鉴权行为 | 属于 M2/M3；M1 只放类型与开关位，且开关位全 false |
| 新增邮件头、载荷字段、端点 | 对外协议零变化是 M1 的核心约束 |
| 改数据布局（绑定字段集、目录结构） | 只在 M1 **一次性**定稿；之后按 §5.5 冻结 |
| 网关任何改动 | M1 不需要网关配合 |
| 宿主适配面变化（工具名/参数/skill 名） | 六个宿主的行为与配置保持不变 |

---

## 2. 内在逻辑：为什么地基必须在 M1 铺完并冻结

| 事实 | 后果（如果拖到 M2/M3 才改） |
|---|---|
| 类型是所有层的公共契约（`Binding`、`DeliveryBody`、`DeliverOutcome`、`Reason`、`CapabilitySet`） | 改一次类型 ⇒ 改 FFI ⇒ 抬 `abi.major` ⇒ 四前端必须同版本重发，且宿主侧 catch 不到的老版本会崩 |
| 数据布局一旦上线就有用户数据 | 加字段要迁移；改目录要搬迁；改权限要重写 0600 |
| 证据面被 L2/L3 断言字节 | 改模板 ⇒ 改六宿主的验收脚本 ⇒ 历史证据失效 |
| 端口 trait 是六宿主的实现契约 | 改形状 ⇒ 六份适配同时改（M1 之后没有"顺手改"的窗口） |
| 向量文件是跨仓（网关）契约 | 改命名/结构 ⇒ 网关 CI 一起断 |

结论：**M1 是唯一一次"可以只谈类型、不谈行为"的窗口**。M1 之后所有改动都必须是"只加不改"，否则走 ADR + major。

---

## 3. 地基清单（24 项，M1 必须全部落地）

本节是**清单**（有什么、怎么验）；**落地顺序与消费方见 §4.3**（a–g 七组），两处编号同一套（F1–F24）。

### 3.1 类型（`aimail-types`）

| # | 地基 | 验收方式 |
|---|---|---|
| F1 | `BodyForm { Plain, Sealed }` + `DeliveryBody { bytes, form }` | 单测：两形态可序列化往返；现有代码路径只产生 `Plain` |
| F2 | `InboundEnvelope.did: Option<DidEnvelope>`（头原文 / body_signed / rcpt_*_raw / attachments / gateway_time / results） | 单测：无该字段时可反序列化（前向兼容） |
| F3 | `body` 与 `body_signed` 分离 | 单测：只给 `body` 时 `not_verifiable` 语义可用 |
| F4 | `rcpt_to_raw` / `rcpt_cc_raw` | 同上 |
| F5 | `OutboundMessage { raw_body, tail, extra_headers }` | 单测：尾部拼装点在客户端（内核） |
| F6 | `Binding` 增 5 个可选字段（`did_mail`/`did_api`/`did_mail_primary`/`key_encryption_ref`/`did_binding_id`），缺省 None | 往返序列化 + 旧文件读取不报错 |
| F12 | `Reason` 词表（14 + 预留 4）+ `verdict_of(reason)` 五档 | 向量：每个 reason 的判定与总纲 §6.1 表一致 |
| F14 | `KemSlot` 类型 + `CapabilitySet` 位图 | 编译期 + 单测 |

### 3.2 端口（`aimail-host`）

| # | 地基 | 验收方式 |
|---|---|---|
| F20 | `Keystore`（generate/sign/public/rotate，`KeyPurpose` 三值） | 假实现测试；默认 File 实现（M1 只写不读，见 F7） |
| F21 | `AnchorResolver`（Delegated / Selfcheck / Direct），M1 默认 `Delegated` 且不联网 | 单测：`Delegated` 不发请求 |
| F22 | `RecipientKeyResolver`（M1 恒 `Unsupported`）+ `Confirm`（M1 恒 `true`，不弹窗） | 单测：`Unsupported` 映射为 `kem_no_slot`，不得 panic |
| **F25** | `ClockPort`（`now()`，可注入；测试用确定性时钟） | 单测：注入后 `pull` 节奏/退避可逐事件复现 |
| **F26** | `LedgerPort`（一行一条证据；格式由内核常量决定） | 单测：措辞来自 `aimail-contract`，调用方不能自拼 |
| **F27** | `SessionPort`（`exists()` 三态 `Some(true)/Some(false)/None`，写入返回 `HostVerdict`） | 单测：`None` 不触发 session-gone（S5） |
| **F28** | `ContextPort`（模型/人格/当前时间等渲染上下文；只读） | 单测：缺失字段降级不 panic |

> **补列说明（2026-12-02）**：§6 规范点 S2 写的是"策略与状态机在内核；宿主只提供 clock/ledger/会话"，
> 但原清单只有 DID 面四个端口（F20–F22），**漏列了循环所需这四个**——这正是 M1.7/M1.8 只能做到
> "crate 有实现、两侧没接线"的结构性原因。补列后地基清单为 **24 + 4 = 28 项**。
> 复盘与补救见 [`aimail-m1-remediation.md`](aimail-m1-remediation.md)。

### 3.3 存储（`aimail-store`）

| # | 地基 | 验收方式 |
|---|---|---|
| F7 | 密钥目录 `did/<addr>/keys/<keyid>/` + `primary` 指针（一地址多密钥） | 单测：两地址互不覆盖；轮换后旧键仍可读 |
| F8 | `nonce-index.json`（按 `(from, nonce)`，带 TTL 字段） | 单测：写入/命中/过期清理 |
| F9 | `did/rejected/<mail_id>.json` 目录与写入器 | 单测：权限 0600、父目录 0700 |
| — | `outbound-aliases.json`、`anchor/<xx>/<root>.json` 归位到数据布局 | 与**总纲 §5.3**逐条比对 |

### 3.4 引擎与管线

| # | 地基 | 验收方式 |
|---|---|---|
| F10 | `DeliverOutcome { Delivered, Dropped{reason}, Refused{reason} }` + ack 闸门（`Delivered`/`Dropped` ⇒ ack） | 单测：`Dropped` 会 ack；`Refused` 不 ack |
| F11 | `VerdictPolicy { Off, Record, Enforce }`（M1 固定 `Off`） | 配置读取 + 环境变量覆盖 |
| F19 | 管线阶段枚举 `SystemMail → PingPong → DidVerdict → Enrich`（M1 的 `DidVerdict` 恒 pass-through） | 单测：顺序与吞掉语义 |
| F13 | `Content-v1` 首行 `enc=` 版本位解析（M1 只认 `none`，遇 `sealed-v1` 报 `sealed_unsupported`） | 向量：`sealed_refuse.json` |

### 3.5 传输与鉴权

| # | 地基 | 验收方式 |
|---|---|---|
| F16 | `AuthScheme { Hmac, DidSignature }`（M1 恒 `Hmac`） | 单测：`Hmac` 路径与今天字节一致（签名向量不变） |
| F17 | 网关能力探测位（M1 只解析、不使用） | 单测：缺字段 ⇒ `did_auth=false` |
| F18 | `DID-Auth-Results` 解析但**只记录**（N10/N24） | 单测：篡改该头不影响任何判定 |

### 3.6 证据与能力

| # | 地基 | 验收方式 |
|---|---|---|
| F23 | 审计行模板（含 6 条 DID/锚定/封套预留行）进 `aimail-contract` | 生成物闸门 + 常量表比对 |
| F24 | `capabilities()` 四位（M1 全 false）+ 与 `abi_version()` 同批上报 | 四前端一致性断言 |

---

## 4. 执行计划（步骤 / 依赖 / 每步判据）

> 施工细节见 [`aimail-core-rust-design.md`](aimail-core-rust-design.md) §11（P0–P6）与附录 C（PR checklist）；
> 本节是**里程碑视图**：谁先谁后、每步交什么、怎么判、DID 特性在这一步拿到什么。

### 4.1 主线与依赖

```text
M1.0 基线锁定（验收 §0.1：L0 绿 / L2 绿 / L3 部分红，已实测）
  │
  ├─▶ M1.0' 上游就位（**阻塞**：did-sdk 退出邮件层 + pin 到位，设计 D17–D19）
  ▼
M1.1 打包与源码树（原生模块空壳：能装、能加载、abi_version 可读）
  │                    └─ M1.2 退役 provisioning（与 M1.1 并行，不占主链）
  ▼
M1.3 内核骨架 + 契约单源（gen / vectors 两道闸门就位 —— 其余步骤的门）
  │
  ▼
M1.4 地基 24 项（**DID 的类型、端口、存储、引擎、传输、证据位全部在这一步定型**）
  │
  ├─▶ M1.5 纯函数下沉（ident / auth / tool-spec）
  ├─▶ M1.6 本地状态下沉（store：binding/meta/thread/alias/snapshot/FTS/台账）
  ├─▶ M1.7 传输与 pull（transport / SSE / ack）
  ├─▶ M1.8 路由与引擎（route / engine，`Dropped` 三态就位）
  └─▶ M1.9 预处理与工具（preprocess 阶段枚举 / 15 工具）
        │
        ▼
M1.10 收口与冻结（冻结声明签字、ABI 落定、双轨开关删除）
```

**为什么是这个顺序（三条硬依赖）**

| 依赖 | 理由 | 违反的后果 |
|---|---|---|
| M1.1 必须最先（M1.2 可并行） | 没有可加载的原生模块，后面每一步都无处落代码 | 内核只能先写在 Python/TS 里，等于第二份实现（违反 A3） |
| **M1.0' 必须早于 M1.4（不阻塞 M1.1）** | did-sdk v0.2.1 已经实现过另一套邮件层字节（JSON 头、无尾随 `\n`、无 `Content-v1`）。不先让它退场，M1.4 的向量没有唯一实现可对，M2 会在两套字节之间摇摆 | 两份邮件层实现并存（违反 A3/N21），且"哪套是权威"靠口头约定 |
| M1.3 必须早于任何下沉 | `gen --check` / `vectors --check` 是"只加不改"的唯一机械判据 | 下沉期间没有闸门，类型漂移只能靠人眼发现 |
| **M1.4 必须早于 M1.5–M1.9、且一次性做完** | 地基是公共契约：类型、端口、枚举、审计行一旦被下游调用就不能再改（A5） | 改一次类型 ⇒ 抬 `abi.major` ⇒ 四前端必须同版本重发 |

---

### 4.2 步骤明细

| 步 | 覆盖 | 交付物（可指名） | 判据（可执行） | DID 侧在这一步拿到什么 | 回滚 |
|---|---|---|---|---|---|
| **M1.0** | — | 基线记录 `tests/evidence/baseline/2026-11-30/`（`meta.json` + `l0.txt`） | 验收 §0.1 的三行数字与本机一致 | 一条"没有回归"的对照线；L3 的两条未闭红成为上限 | 无（只读） |
| **M1.0'** | — | **did-sdk 减法版本**：删除 `src/did_signature.rs`、`sign_with_did_key`、`verify_did_signature_header`、`keyvault-core::signing_input::did_signature_v1`、bindings（py/node）两个方法、example 与相关测试；`rust/Cargo.toml` 与 `COMPATIBILITY.md` 钉 tag+rev | 代码文件（`.rs/.py/.ts/.js/.json`）里 `DID-Signature-v1.` 与 `did_signature` **0 命中**（只在文档历史说明中出现）；`cargo test --workspace` 绿且只少掉邮件面那几条测试；aimail 侧 `cargo tree` 拿不到邮件面符号 | M2 的签/验只有一套字节可依（规范 §3） | 上游 revert 到 v0.2.1（本仓无耦合，M1.4 尚未开始） |
| **M1.1** | P0.5 | `python/aimail/`、maturin 后端、15 处路径替换、`test_wheel_layout.py`、CI matrix | `pip install ./dist/*.whl` 后 `aimail._core.abi_version() == (1,0)`；sdist 无网可重建；六宿主能加载空壳 | 后续所有 DID 代码的落点（`aimail-crypto` 以后也编进同一个 wheel） | 回退 hatchling 一个发布周期 |
| **M1.2** | P0.6 | 删除 `register/deregister/rename/cleanup/manager` 家族与 `gateway_api.py`；**例外**：`list_system_domains`/`update_system_domain` 在 `activate_address_code_persist` 里是活路径（附录 E §19.1a），本步不删 | 附录 E §19.1a 的"删"列符号 grep 归零；`check-legacy-push-scope` 绿；激活路径行为不变（L2 激活用例绿） | 去掉"服务商可代用户签名"的路径依赖（G3 的前提） | 单独回滚，与主链无耦合 |
| **M1.3** | P0 / P1 | workspace、`aimail-contract`、`aimail-conformance`、`xtask gen|vectors` | `cargo xtask gen --check`、`xtask vectors --check` 绿；两侧 shim 变生成物 | 契约字面值单源（DID 头名/错误码的唯一出处） | 回退本步；下游未开始 |
| **M1.4** | P0 | 见 §4.3 的 a–g 七组 | 每组自带单测/向量；diff 审查确认"只加不改" | **DID 全部静态面**：`BodyForm`/`Binding` 5 字段/`Reason` 14+4/`Keystore`/`AnchorResolver`/密钥目录/nonce/`DeliverOutcome`/`AuthScheme`/审计行/能力位/四组向量 | 回退本步（尚未被下游调用） |
| **M1.5** | P1 | `aimail-ident`、`aimail-auth` 纯函数下沉 | C8 与签名向量三语言一致；`auth` 存量 HMAC 字节不变 | 锚点 id / thread root 的派生实现（M2 的 `payload_hash` 依赖它） | 回退到 Python/TS 实现（临时第二份实现，须当周清除） |
| **M1.6** | P2 | `aimail-store` 全覆盖 | 字段集/权限/原子写/provenance **逐项不变**（不修改断言） | 密钥目录、`nonce-index.json`、`did/rejected/` 真正落盘（M2/M3 直接用） | 恢复备份目录；保留"只读旧布局"开关一个版本 |
| **M1.7** | P3 | `aimail-transport`（SSE / pull / ack / 错误分类） | L2 的证据行字节不变 | 能力探测位、`DID-Auth-Results` 的只记录语义（M3 的鉴权切换点） | 回退该阶段 |
| **M1.8** | P4 | `aimail-route`、`aimail-engine` | C16/C17 证据行出现；PY 内联路由删除 | `Dropped` 三态与 ack 闸门（N33 的执行点） | 回退该阶段 |
| **M1.9** | P5/P6 | `aimail-preprocess`（阶段枚举）、`aimail-tools`（15 工具） | persona/align/tool-spec 系列绿 | `DidVerdict` 阶段的 pass-through 位置（M2 填实现，不改结构） | 回退该阶段 |
| **M1.10** | — | 冻结声明（§6）、ABI 版本落定、双轨开关删除、行数上限 | 冻结清单签字；`capabilities()` 全 false；L0/L2 绿 | 进入 M2 的入场券：地基不可再改 | 见 §7 |

---

### 4.3 M1.4 内部：DID 地基的七组与落地顺序

顺序不是随意的：**类型 → 端口 → 存储 → 引擎 → 传输 → 证据位 → 向量**。前一组是后一组的编译前提（`Keystore` 返回 `KeyRef`，`KeyRef` 定义在类型里；审计行模板引用 `Reason` 词表）。

| 组 | crate | 地基 | 判据 | 谁在 M2/M3 消费 |
|---|---|---|---|---|
| **a 类型** | `aimail-types` | F1 `BodyForm`/`DeliveryBody`、F2 `DidEnvelope`、F3 `body`≠`body_signed`、F4 `rcpt_*_raw`、F5 `OutboundMessage`、F6 `Binding` +5 可选字段、F12 `Reason` 14+4 + `verdict_of`、F14 `KemSlot`/`CapabilitySet` | 往返序列化；旧 binding 文件读取不报错；每个 reason 的判定与总纲 §6.1 表一致 | M2 的 `verified` 判定完全建立在这八项上 |
| **b 端口** | `aimail-host` | F20 `Keystore`（三用途）、F21 `AnchorResolver`（Delegated 默认、不联网）、F22 `RecipientKeyResolver`（恒 `Unsupported`）+ `Confirm`（恒 true） | 假实现单测；`Unsupported` 映射 `kem_no_slot` 不 panic；`Delegated` 不发请求 | M2 签名/验签、M3 私密与鉴权，全部只经这三个端口 |
| **c 存储** | `aimail-store` | F7 密钥目录 + `primary` 指针、F8 `nonce-index.json`、F9 `did/rejected/`、布局归位 | 两地址互不覆盖；轮换后旧键可读；0600/0700；过期清理 | M2 拒收副本（N33）、M3 密钥轮换与 nonce 防重放（N27） |
| **d 引擎** | `aimail-engine` | F10 `DeliverOutcome` 三态 + ack 闸门、F11 `VerdictPolicy{Off,Record,Enforce}`（M1 固定 `Off`）、F19 阶段枚举、F13 `enc=` 版本位（只认 `none`） | `Dropped` 会 ack、`Refused` 不 ack；`sealed-v1` ⇒ `sealed_unsupported` | M2 的 enforce 开关、M3 的密封入口 |
| **e 传输** | `aimail-transport` | F16 `AuthScheme{Hmac,DidSignature}`（M1 恒 `Hmac`）、F17 能力探测位、F18 `DID-Auth-Results` 只记录 | 存量 HMAC 签名向量不变；缺字段 ⇒ `did_auth=false`；篡改该头不影响判定 | M3/M4 的双轨与退役（按地址切 `did`） |
| **f 证据位** | `aimail-contract` + bindings | F23 审计行模板（6 条 DID/锚定/封套预留行）、F24 `capabilities()` 四位全 false 且与 `abi_version()` 同批上报 | 生成物闸门 + 常量表比对；四前端一致性断言 | M2 起"填占位"，M3 起"开位" |
| **g 向量** | `aimail-conformance` + `vectors/` | `did-signature.json`（规范 §3 字节）、`did_verdict.json`（14 reason 映射）、`did_constants.json`（头名/前缀/错误码）、`sealed_refuse.json` | 三语言同结果；每个向量带 `why`；契约编号 → 向量覆盖表无缺口 | M2 签/验的最小可证伪点；网关侧同跑同一批 |

**g 组是 M1 唯一"允许产出 DID 字节"的地方**：它只把规范 §3 的字节做成向量，不接入任何运行时路径。

---

### 4.4 批次与节奏（每批独立可发布）

| 批次 | 含步 | 出口判据 | 可并行 |
|---|---|---|---|
| **0 上游就位** | M1.0' | did-sdk 邮件面归零（代码文件 0 命中）+ 版本 pin 落纸；与批 A 并行，**但必须早于批 C** | 与批 A 并行 |
| **A 能装** | M1.1 + M1.2 | 六宿主装上含空壳原生模块的 SDK；L0/L2 全绿；provisioning 符号归零 | M1.1 与 M1.2 并行 |
| **B 有闸门** | M1.3 | `gen --check` / `vectors --check` 在 CI 跑起来（此时向量集还只有存量项） | 不可并行（B 不开，C 无判据） |
| **C 定地基** | M1.4 a–g | 24 项全部有单测或向量；**冻结预演**：按 §6 清单逐条对照 diff | a→b→c/d/e 可并行；f、g 依赖 a |
| **D 换载体** | M1.5–M1.9 | 每阶段合入即跑 L2 冒烟；证据行字节不变；旧实现 grep 归零 | 顺序执行（共享 store/transport） |
| **E 冻结** | M1.10 | 冻结声明签字 + `capabilities()` 全 false + L0/L2 绿 | — |

批 C 结束前不进批 D：地基没定完就开始下沉，等于一边盖楼一边改图纸。

---

### 4.5 每个 PR 的开工/收工清单

开工前先认领一条地基编号（F*）或一个阶段（P*），PR 描述里写明：

```text
[ ] 本 PR 属于哪一步（M1.x / 批 A–E），覆盖哪个 F 编号
[ ] 只加不改：本 PR 没有修改任何已合并的地基形状（有则必须先写 ADR）
[ ] cargo test --workspace / xtask gen --check / xtask vectors --check
[ ] tests/L0/run.sh 绿（含改造后的 contract 与 boundary 门禁）
[ ] 触及 store/transport/route 的 PR 追加一次 L2 冒烟（--host dsh --stages "s1 s2 s3"）
[ ] 本 PR 删除的旧实现已 grep 归零；证据路径（设计附录 F）已更新
```

---

### 4.6 M1 期间不许偷跑（DID 提前实现的三种典型形态）

| 形态 | 为什么不行 | 正确位置 |
|---|---|---|
| 在 M1 里真的签一封邮件（哪怕只在测试里） | 行为一旦进运行时，验签、吊销、锚定查询都要一起就位，等于把 M2 塞进 M1 | M2.1 起；M1 只到"向量能算对字节" |
| 把 `capabilities()` 的某一位改成 true 以便调试 | 四前端能力位是跨仓契约，改一位就是改契约 | M1 全 false；调试走单测与向量 |
| 为了让 DID 好写而调整 `Binding`/`DeliverOutcome` 形状 | 形状在批 C 已冻结预演，改一次就是 `abi.major` | 批 C 之前提，批 C 之后走 ADR |
---

## 4.7 执行台账（滚动更新，接手先看这里）

> 目的：不靠记忆交接。每行的"判据"都能在仓库里复跑；提交号指向该块的落地提交。

| 步 | 状态 | 落地内容 | 判据 / 证据 | 提交 |
|---|---|---|---|---|
| M1.0 | ✅ | 基线钉死（L0/L2/L3 + 6 条判定规则） | `tests/evidence/baseline/2026-11-30/`、验收 §0.1 | `f70432ed` |
| M1.0' | ✅ | did-sdk 邮件面删除（−459 行）、0.3.0 | 代码文件 0 命中；did-sdk `c2c69ce` | `8b2e17c5` 起 |
| M1.1 | ✅ | maturin 单 wheel；`pysdk/`→`python/aimail/`；`_core` 可导入 | wheel 布局门禁 5 条；sdist 离线重建 | `f1e7be01` |
| M1.2 | ✅ | provisioning 退役（−1133 行） | L2 s1 `PASS=31 RED=0`（`…T180218Z-*`） | `87c5fd71` |
| M1.3 | ✅ | `xtask gen/vectors`、命名面单源、边界 ratchet | L0 内四条门禁；咬合测试已验 | `2d495d1` / `6029b955` / `f46dd970` |
| M1.4 | ✅ 24/24 | F1–F14、F16–F24 全部落地（F15 不在清单内：只在设计文档 §crate 归属里作 `aimail-protocol` 字节项出现） | 逐条判据见 `docs/aimail-m1-freeze.md` §1/§4/§8；`cargo test` 183 例 + 向量 194 例。补两处缺口：`VerdictPolicy` 默认 `Off` 与 `AuthScheme` 线值/往返（此前只有定义，没人断言） | `f99ef0d0`… / `95d018b8` |
| M1.5 | ✅ | `aimail-ident`、`aimail-auth` | `ident.json` 18 例 / `hmac_v1.json` 5 例（现行为生成） | `8db01858` / `d749a469` |
| M1.6 | ✅ | binding / alias / thread 台账 / snapshot / 台账 / FTS | 249 份现场 binding 往返；store 34 测试 | `b5116559`…`fe78861c` |
| M1.7 | ✅ | SSE 分帧、聚合接线、节奏、计数、ack 决策 | transport 33 测试 | `5b01e107`…`af2e422e` |
| M1.8 | ✅ | 路由决策表（binding/paused/anchor/edge/alive 优先级）+ 投递链（`Dropped` 三态、skip 不产生 outcome、ack 闸门）+ **C16/C17 证据行**（`RouteDecision::evidence_line`） | route 7 / engine 7 测试（含两条证据行的逐字格式） | `442dd4f9` / `7e3d3bd9` / `df1dfa1f` |
| M1.8 | ⬜ M2 | 适配器改为调内核决策（`hermes/deerflow` 的 `v2/thread.resolve` 走 FFI 并删除各自 C16/C17 措辞）：需 `aimail-py` 导出 route 面（abi minor），且 L0 必须先能构建 `_core` | 现由两处适配器各自实现，措辞与内核格式不同 | — |
| M1.9 | 🟡 | 预处理管线（四阶段、吞掉终止、策略门控） | preprocess 5 测试 | `f082fce5` |
| M1.9 | ✅ 15/15 | `aimail-tools`：tool spec 单源迁入 `aimail-contract`（Python 副本由 `xtask gen` 生成）；15 工具语义全齐 —— board 6 / contacts 3 / summary 2 / search 1 / send / role_calibrator / `aimail_address` 生命周期（bind 三态顺序、单地址宿主在花码前拒绝、pause/resume/unbind 原因表、激活七类错误码） | `cargo xtask vectors` → `tools.json` 154 例（全部由已发布 Python 生成，其中 address 24 例）+ crate 58 单测 | `d3536a4e` / `655711aa` / `284255a0` |
| **M1.11** | **载体接线（补）** | `aimail-node`(napi) 新建；`aimail-py` 导出 ident/auth/route/engine/preprocess/tools/pull 最小面；ABI minor 1.0→1.1；两侧改调内核并**删除旧实现**（循环/路由/证据行/binding 路径权限）；L0 增加构建 `_core` 与两条冒烟 | 出口三判据：I2 符号棘轮归零、旧实现 grep 归零、4 平台可装可 import（见 §5.1） | 载体替换真正落地；此前 M1.5–M1.9 只完成内核侧 | 按层回退（ident/auth → store → transport → route/engine → tools） |
| M1.10 | ✅ | 冻结声明签署：七项逐条落成 `docs/aimail-m1-freeze.md`（含两处文档漂移与一条 GAP 登记）；ABI 落定为 1.0；双轨开关 0 个（模式扫描） | `cargo xtask freeze`（已入 L0）：七表面 + 开关扫描，破了打印表面名/期望/实际 | `de92e8ef` |
| M1.10 | ✅ | `publish.yml` maturin dry-run 通过（run `46503555186`）：wheel `cp39-abi3-manylinux_2_34_x86_64` + sdist + 干净 venv 验证 PASS；pypi/plugin/l3 按 dry_run 跳过 | 该 run 之前连修四个真缺陷：YAML 非法（工作流从未注册 ⇒ `workflow_dispatch` 不存在）、验证器缺 `build` 前端、验证器模块清单含已退役 `gateway_api`、wheel 未 staging 资源（干净 checkout 无 skills） | `9fcfd089` / `3ded0eb7` / `b0b23944` / `11c62516` |

**接手第一步**：`cd rust && cargo test && cargo xtask gen --check && cargo xtask vectors`，
然后 `bash tests/L0/run.sh`；这三条绿了再改代码。

## 5. 里程碑检验（M1 出口）

### 5.1 功能门禁

```text
[x] 六个宿主（dsh / openclaw / pi / PI-Desktop / hermes / deer-flow）适配可用，L2 全绿
    —— 2026-11-30 `--quick`（stages s1 s2 s3 s4 neg）：dsh 17 / pi 15 / openclaw 16 / hermes 15 /
    deerflow 16 PASS，五行 RED=0 GAP=0；PI-Desktop 走插件门禁 GATE PASS（41 单测 + 拒绝不 ack 冒烟 +
    .piplug 打包回读）。证据：`tests/evidence/l2/20261130T2237–2249Z-*`。
    **本行不含 C8(s6)/C17(s7)**：前者是宿主会话身份（pi/openclaw 按 GATE.md 记 N/A/EXEMPTED），
    后者是产品缺陷 P0-1，`s7` 至今无人实现 `host_s7_session_gone` ⇒ 记 GAP/RED，不算绿。
[ ] L0 / L2 / L3 全部通过，且**零 assertion 改动**（只允许删除"为死代码而存在"的用例）
    —— L0 ✅（`cargo xtask freeze` + pytest 434 + tssdk + vectors 194）；L2 ✅ 见上一行；
    **L3 未跑**：L3 需要六宿主真机矩阵与 owner 对 C17 取证方案的选择，跑不了的部分不勾。
[x] 对外协议零变化：无新头、无新载荷字段、无新端点、无鉴权变化（diff 审查 + 契约门禁）
    —— 本里程碑未改 `aimail-protocol` 的字节面、未加头/字段/端点；契约单源门禁 + `cargo xtask freeze`
    （枚举线值、审计模板、FFI 键名）逐条对过；`capabilities()` 由 binding 单测与 freeze 同时断言。
[x] capabilities() == {did-sign:false, did-verify:false, sealed-v1:false, did-http-auth:false}
    —— `CapabilitySet::all_off()` 默认即此值（`aimail-types` 单测 + `aimail-py` 单测 + `cargo xtask freeze`）。
[ ] **载体归零（M1.11，2026-12-02 补）**：三条同时成立才允许签冻结 —
    (a) I2 符号棘轮归零（两个 SDK 内无 HTTP 客户端 / SSE 解析 / HMAC / FTS，脚本判）；
    (b) 旧实现 grep 归零（循环、路由决策、证据行措辞、binding 路径与权限，脚本判）；
    (c) pyo3 与 napi 两个原生包在 **4 平台**（与网关 pin 同一张表）可装可 import。
    现状：三条全部不成立 —— M1.5–M1.9 只完成了内核侧，两侧仍各自实现契约。
    复盘与步骤：`docs/aimail-m1-remediation.md`（R0–R7）。
[x] 24 项地基全部落地，且每项有单测或向量（2026-12-02 起为 **28 项**：补列 F25–F28 四个载体端口）
    —— 见 §4.7 M1.4 行与 `docs/aimail-m1-freeze.md`。
```

### 5.2 工程门禁

```text
[ ] `pip install ./dist/*.whl` 与 `npm i <tgz>` 在 7 平台矩阵可装、可 import/require
[ ] sdist 在"无网 + 无 git + 有 rust 工具链"容器可重建出同样 wheel
[ ] wheel 内 aimail/** == python/aimail/**（不多不少）；tag 非 any
[ ] `cargo test --workspace` / `xtask gen --check` / `xtask vectors --check` 绿
[ ] 契约字面值只出现在 rust/crates/aimail-contract（及 message 中标注的行）
[ ] 适配层行数达标（设计文档 §8.3 上限）
```

### 5.3 证据（归档）

| 证据 | 位置 |
|---|---|
| 六宿主 L2 报告 | `tests/evidence/l2/<ts>-<host>/` |
| 打包矩阵结果 | CI 产物 + `dist/` 校验和 |
| 地基清单签字 | 总纲 §5.3/§5.4/§5.5 + 本文件 §3 勾选 |
| 冻结声明 | 本文件 §6 |

---

## 6. 冻结声明（M1 验收时签署）

```text
自本里程碑验收通过之日起，以下对象进入冻结（解冻需 ADR + abi major）：
  1) 数据布局           总纲 §5.3
  2) 端口 trait 形状    aimail-host（含 Keystore/AnchorResolver/RecipientKeyResolver/Confirm）
  3) FFI 用例集与 JSON 键名
  4) 枚举               BodyForm / DeliverOutcome / Reason / CapabilitySet / AuthScheme / KeyPurpose
  5) 审计行模板         总纲 §5.4
  6) 版本三线           总纲 §4.3
  7) 向量文件命名与结构 aimail-protocol/vectors/*
允许的后续变更：只加不改（新增可选字段/新增枚举变体带默认/新增模板行），走 abi minor。
```

---

## 7. 回滚

| 触发 | 回滚动作 | 代价 |
|---|---|---|
| 某宿主在宿主机上加载原生模块失败 | 该宿主 pin 回上一个纯语言版本；内核侧补平台矩阵 | 该宿主暂时拿不到新特性，其他不受影响 |
| 数据布局迁移出问题（M1.6） | 恢复备份目录；`aimail-store` 保留"仅读旧布局"开关一个版本 | 需要一次数据巡检 |
| L2 出现无法解释的红 | 回退该阶段（M1.5–M1.9 各自独立） | 后续阶段暂停，不允许"先合后修" |
| 打包问题（M1.1） | 回退到 hatchling 版本一个发布周期 | 与 M1.2+ 无耦合，可并行修复 |

**红线**：不允许带着"已知红的 L2"进入 M2。M1 的意义就是给后面三个阶段一个干净的地基。
