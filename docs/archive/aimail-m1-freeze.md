# M1 冻结记录（migration §6 逐条对 diff）

签署对象：M1 里程碑验收。冻结依据是 `docs/aimail-m1-carrier-migration.md` §6 的七项清单；
本文逐条给出**代码现状 + 判据**，并登记清单文字与实现之间的差异（差异不算破例，但必须写明，
否则下一个接手的人会以为文档才是真相）。

判据不是"我读过"，而是 `cd rust && cargo xtask freeze`：八条检查（§6 七项 + 双轨开关保持为 0），
已在 `tests/L0/run.sh` 里，红了就是 L0 红。任何一条破了都会打印**表面名 + 期望 + 实际**。

```text
[freeze] 1 数据布局: holds
[freeze] 2 端口 trait 形状: holds
[freeze] 3 FFI 用例集与 JSON 键名: holds
[freeze] 4 枚举: holds
[freeze] 5 审计行模板: holds
[freeze] 6 版本三线: holds
[freeze] 7 向量文件命名与结构: holds
[freeze] 0 双轨开关（M1.10 删除，保持为 0）: holds
[freeze] PASS — 7 frozen surface(s) hold; only additive changes go to abi minor
```

## 1) 数据布局

冻结的是**一个地址目录内部**的相对路径（`aimail-store` 的路径构造器是唯一产出点）：

| 路径 | 谁定义 |
|---|---|
| `did/keys/<keyid>/`、`did/keys/primary.json` | `Store::key_dir` / `primary_path` |
| `nonce-index.json` | `Store::nonce_index_path` |
| `did/rejected/<safe>.json` | `Store::rejected_dir` |
| `<binding file>` | `Store::binding_path`（名字来自 `aimail-contract::naming`，不写字面量） |
| `<ledger file>` | `Store::ledger_path`（`aimail_store::ledger::LEDGER_FILE`） |
| `<alias file>` | `Store::alias_path`（`aimail_store::alias::ALIAS_FILE`） |
| `mail/.search/index.db` | `Store::search_index_path`（= `search::index_path(mail_dir)`；索引是缓存，丢了不丢信，schema 变更即重建） |
| `mail/<yyyymm>/in-<safe>.json`、`out-…` | `Store::snapshot_dir` / `snapshot_path` |
| `mail/<yyyymm>/attch/<safe mid>/<name>` | `aimail_store::attachments::dir` / `path`（字节写：`0700`/`0600`/原子） |
| `anchor/<xx>/<sha256(root)>.json` | `Store::thread_edge_path`（两位分片） |

**与总纲 §5.3 的差异（登记）**：总纲图里 `mail/<clean_addr>/…` 挂在 `~/.aimail/` 顶层，且
`did/`、绑定文件挂在 `systems/<sid>/<clean_addr>/`。实现（以及 2026-09-23 的三层收敛）
把两者合并进**同一个地址叶**：`systems/<sid>/<clean_addr>/` 下的 `mail/`、`did/`、绑定、台账、
别名、nonce、anchor。顶层 `mail/` 已废弃。冻结按**实现**执行；总纲图属文字滞留，改图不改码
（改图是文档修复，不需要 abi）。

## 2) 端口 trait 形状

`aimail-host` 的四个端口：`Keystore`（generate/sign/public/rotate）、`AnchorResolver`（lookup）、
`RecipientKeyResolver`（encryption_key）、`Confirm`（confirm），加 `MemoryKeystore` 的键语义。

冻结方式是**编译**：`rust/xtask/src/freeze.rs` 里为四个 trait 各写一个实现。改方法名、加参数、
换返回类型 ⇒ `cargo xtask` 编不过 ⇒ L0 编不过。`KeyPurpose` 的三用途互不代签（N30）由
`MemoryKeystore` 的单测守。

## 3) FFI 用例集与 JSON 键名

M1 的 FFI 面就是两个函数：`abi_version()` 与 `capabilities()`（`rust/bindings/aimail-py`，
`#[pyfunction]` 集合被冻结检查逐个比对）。跨 FFI 的 JSON 键名 = `CapabilitySet` 的四个线名
`did-sign` / `did-verify` / `sealed-v1` / `did-http-auth`，值来源是 `aimail-contract::CAPABILITY_BITS`，
不是就近硬写。

Python 侧唯一入口是 `pysdk/aimail/_ffi.py`（ABI 不匹配在 **import** 期就失败，F5）。

## 4) 枚举

`BodyForm`(2)、`Reason`(18)、`DeliverOutcome`(3，内部标签 `outcome`)、`CapabilitySet`、
`AuthScheme`(2)、`KeyPurpose`(3)。冻结方式是**穷举 match**：在 `freeze.rs` 里把每个变体连同它的
线值列出来并序列化比对。加变体 ⇒ 编不过（逼着改冻结记录 + 抬 `abi minor`）；改线值 ⇒ 检查红。

## 5) 审计行模板

`aimail-contract::AUDIT_TEMPLATES_DID` 六条，前缀 `[aimail-`、占位符 `{…}`；检查条数、前缀、占位符
三件事。M2 起**只允许填占位符**，新增模板行要走 `abi minor`。

## 6) 版本三线

| 线 | 值 / 位置 | 判据 |
|---|---|---|
| abi | `2.0`（`aimail-contract`；M1 时为 1.19） | 冻结检查比对 major=2/minor=0；M2.5 新增 `bind_address`、M3.7 新增 `did_status`、M3.3b 新增 rotate/revoke/rotate_api_access 导出、M3 self-identity supplement 新增 `ensure_client_identity` / `leave_client_member` / `rebind_client`、H-05 基线新增 `is_valid_system_id` / `is_valid_client_ref` / `is_valid_email` / `address_dir_name` / `sanitize_message_id`、binding admission 决策新增 `binding_verdict_json`（scope / provenance / groupable / armable 一次判定，TS 与 Python 共用）、H-10 资源释放新增 `release_resource_dir`（内容哈希 manifest 的 copy / skip / upgrade / 不覆盖用户编辑规则，TS 与 Python 共用）、H-07 方案 A 新增 `BrokerPullService`（仅 poll 的宿主传输 broker：内核线程 + ThreadsafeFunction + 请求 id，验签/路由/ack 仍在 kernel，旧 `PullService`/`PullRegistry`/`HttpLink` 契约不变；仅 Node 新类，无新增 Python 导出）；每次加法导出抬 minor 并在 `xtask/src/freeze.rs` 显式改这一行；2.0 是删除 `anchor_id` / `anchor_header` / `derive_agent_system_id` / `ensure_client_identity` / `tool_role_calibrator` 的 breaking major（无兼容 shim） |
| 产品版本 | `pyproject.toml` 与 `pysdk/aimail/__init__.py` 一致；四前端一致性由 `check-version-consistency.sh` | 冻结检查比对两处；脚本在 L1 |
| 协议版本 | **M2.0 已补**：`MAIL_PROTOCOL_VERSION=0.1`、`ANCHOR_PROTOCOL_VERSION=0.1`（`aimail-contract`）；`httpsigproto`/`sealed` 仍留给 M3 | `cargo xtask freeze` 读取两个常量并比对 `0.1`，同时要求 `aimail-protocol/src/{mail,anchor}.rs` 存在 |

GAP 的处理（2026-12-14 更新）：M2.1 已落 `aimail-protocol::{mail,anchor}` 与两条协议版本常量，
M2.0 的契约锁定见 [`aimail-m2-contract-lock.md`](aimail-m2-contract-lock.md)。`httpsigproto` / `sealed` 仍没有实现，仍登记给 M3。

## 7) 向量文件命名与结构

目录 `rust/crates/aimail-conformance/vectors/`。M1 冻结 6 个：`did_constants.json`、
`entry_results.json`、`hmac_v1.json`、`ident.json`、`sealed_refuse.json`、`tools.json`。
M2.1 追加 3 个：`mail_content_v1.json`、`mail_sign_v1.json`、`anchor_binding_v1.json`；
加上 M1 期间已登记的 `preprocess_enrich.json` / `pull_timing.json` / `slot_policy.json`，当前共 12 个。
每个文件必须带 `why`（为什么存在）与 `cases`（非空）或 `constants`（非空）；
没有执行器的文件在 `cargo xtask vectors` 里直接红（"a vector nobody runs proves nothing"）。

**与 §6 的差异（登记）**：清单写的是 `aimail-protocol/vectors/*`，实际目录是
`aimail-conformance/vectors/`——设计 §2 把执行器放在 conformance crate，向量随执行器走。
名字以本记录为准。

## 8) 双轨开关（M1.10 删除，保持为 0）

"M1 换载体"的反面是留一个开关在旧实现和新内核之间选：两条路都活着、都要修，证据门禁还得先证明
跑的是哪条。M1 全程没有引入这种开关（M1.2 provisioning 退役、M1.0′ did-sdk 邮件面删除、M1.3
命名面单源都是删而不是开关），冻结检查把它固定为**模式扫描 = 0**：`AIMAIL_USE_RUST`、
`AIMAIL_USE_KERNEL`、`AIMAIL_LEGACY`、`use_legacy_carrier`、`legacy_layout`、`read_old_layout`、
`dual_track`、`feature = "legacy"` 任一出现即红，并打印文件与模式。

与 §7 回滚表的关系：`aimail-store` 的"仅读旧布局"是**回滚预案**，不是双轨开关——它只在回滚时由
ADR 临时开启，不属于 M1 的常态路径，因此不在此扫描范围内，也不预先写进代码。

## 解冻

七项任一解冻 = ADR + `abi major` 抬版 + 本文件与 §6 清单各改一处 + 四前端同版本发。
`abi minor` 允许的变更只有：新增可选字段、新增枚举变体（带默认）、新增模板行。
