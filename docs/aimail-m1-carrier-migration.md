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

分组与本文件的检验对应；编号沿用总纲与专项文档（F1–F24）。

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

## 4. 实施步骤（M1 内部顺序）

> 施工细节（每个阶段的删除标准、门禁、验收命令）见 [`aimail-core-rust-design.md`](aimail-core-rust-design.md) §11；
> 这里只给里程碑视角的子步骤与判据。

| 步 | 内容 | 判据 |
|---|---|---|
| **M1.1** 打包与源码树 | maturin 后端、`python/aimail/`、15 处路径替换、`test_wheel_layout.py`、CI matrix | wheel 装得上、`abi_version()` 可读、sdist 无网可重建、六宿主能加载（原生模块为空壳） |
| **M1.2** 退役 provisioning | 系统/域作用域接口与 `register/deregister/rename/cleanup/manager` 家族 | 符号 grep 归零；L0 门禁绿 |
| **M1.3** 内核骨架 + 契约单源 | workspace、`aimail-contract`、`aimail-conformance`、`xtask gen` | `xtask gen --check` 绿；两侧 shim 为生成物 |
| **M1.4** 地基 24 项 | §3 全部 | 每项有单测/向量；**只加不改**由 diff 审查确认 |
| **M1.5** 纯函数下沉 | ident / auth / tool-spec | C8 与签名向量三语言一致 |
| **M1.6** 本地状态下沉 | store（binding/meta/thread/alias/snapshot/FTS/台账） | 字段集/权限/原子写/provenance 逐项不变（不修改断言） |
| **M1.7** 传输与 pull | transport / SSE / 状态机 / ack | L2 的证据行字节不变 |
| **M1.8** 路由与引擎 | route / engine（含 `Dropped` 三态就位） | C16/C17 证据行出现；PY 内联路由删除 |
| **M1.9** 预处理与工具 | preprocess（阶段枚举）/ 15 工具 | persona/align/tool-spec 系列绿 |
| **M1.10** 收口与冻结 | 删双轨开关、行数上限、**冻结声明**（总纲 §5.5） | 冻结清单签字；ABI 版本落定 |

---

## 5. 里程碑检验（M1 出口）

### 5.1 功能门禁

```text
[ ] 六个宿主（dsh / openclaw / pi / PI-Desktop / hermes / deer-flow）适配可用，L2 全绿
[ ] L0 / L2 / L3 全部通过，且**零 assertion 改动**（只允许删除"为死代码而存在"的用例）
[ ] 对外协议零变化：无新头、无新载荷字段、无新端点、无鉴权变化（diff 审查 + 契约门禁）
[ ] capabilities() == {did-sign:false, did-verify:false, sealed-v1:false, did-http-auth:false}
[ ] 24 项地基全部落地，且每项有单测或向量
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
