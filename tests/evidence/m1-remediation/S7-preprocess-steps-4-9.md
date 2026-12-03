# 第 1 步（上半）：入站步骤 4–9 下沉到内核

日期：2026-12-03 · `aimail-preprocess::headers` 新增 · 向量 253 → **273** · py-core 6969 → **6961**

## 1. 补的是哪几步

`preprocess_inbound` / `processInboundMail` 的 15 步里，内核原本只覆盖了 persona、`recipients_text`、
`{{KEY}}`、`build_ctx`（`aimail-preprocess::enrich`）。本轮把 **4–9 步**补进内核：

| 步 | 内容 | 宿主原实现 | 内核现状（本轮后） |
|---|---|---|---|
| 4–6 | 从 MIME 头解析显示名 → `recipients.{to,cc}` 的展示形态 + `sender` 行 | py 嵌套 `_parse_header_addrs`；ts 内联 | `headers::addrs` / `headers::recipients` |
| 7–8 | persona 从 `to` 里取出（`my_aimail_addr` 的 persona 校验仍留宿主：那是宿主配置） | py inline | 已在内核（`parse_address`）+ 本轮沿用 |
| 9 | `direct_message` / `mentioned`（persona 感知） | py inline；ts step 9 | `headers::aimed` |

与内核原有 `recipients` 逻辑的关键差别：**旧内核只看 payload，丢掉了头里的显示名**（`Ann <ann@x>` 会被
压成 `ann@x`），所以 `recipients_text` 交给模型的文本与宿主实现不一致。现在头里有地址就以头为准，
没有才退回 payload（payload 的那份已经过网关自己的扁平化，显示名只存在于头里）。

## 2. 语义按“照抄而不是修正”处理

移植保留了两处**已测得的怪癖**，因为它们是被替换实现的行为：

* `"Doe, John" <j@x>` 会在第一个逗号处被切开（引号内的逗号不保护），前半段没有 `@` 被丢弃 ⇒ 只剩
  `John <j@x>`；
* `mentioned` 的整词匹配是 `token in body.split()`，所以 `alice:`（带冒号）**不**匹配。

两条都写进了 `headers.rs` 的测试注释，避免下一个人把它“修”成不一致的版本。

## 3. 怎么证明移植等于被替换的实现

不是靠我写的测试，而是靠**生成向量**：`gen-enrich-vector.py` 调用**还在仓库里的 Python**
（`header_addrs` / `base_email` / `aimed_facts`）产出期望值，再被三方消费：

| 消费方 | 方式 |
|---|---|
| `cargo xtask vectors` | 三个新 kind 的 Rust 执行器，`preprocess_enrich.json` **49 例**（原 29 + 20） |
| `tests/L0/pysdk/test_conformance_vectors.py` | 同一份向量的 Python 执行器 |
| TS | 该文件在 TS 侧已有声明的 file-level gap（`preprocess.ts` 内联、未导出），原因不变 |

为此把 py 里三个嵌套 helper 提升为模块级 `header_addrs` / `base_email` / `recipients_block` /
`aimed_facts`，`preprocess_inbound` 改调它们（净减 ~10 行，行为不变：371 条 py 用例全绿）。
这也是它们下线的准备——第 3 步会连同 `preprocess_inbound` 一起删。

## 4. 接线

`aimail-transport::service::Preprocess::chain` 在写完 `persona`/`sys_name` 之后调用
`headers::apply(payload, headers, me, profile, system_name)`：把 `recipients`/`sender` 落进 payload，
并写入 `direct_message`/`mentioned`。落进 payload 而不是放在信封旁边，是因为**payload 就是模型读到
的文档**——只转发 payload 的宿主不能丢掉它们。

## 5. 计数

| | 之前 | 现在 |
|---|---|---|
| 向量用例 | 253 | **273** |
| `aimail-preprocess` 单测 | 52 | **61** |
| py-core | 6969 | **6961** |
| pytest / vitest / L0 | 371 / 479+15 / PASS | 不变 / 不变 / **PASS** |

## 6. 还没补的两步（第 1 步下半）

* **step 10**：联系人批量注入（`GET /api/v1/contacts?addresses=`，sender 在首位）——
  `aimail-preprocess::contacts` 已有 `path`/`parse`/`inject`，缺一个 `ProfileSource` 端口和与附件并行的取回；
* **step 14c**：入站写本地 meta + 原始快照 + FTS 索引——`aimail-tools::ids::local_meta_payload`、
  `aimail-store::snapshot`、`aimail-store::search` 都已存在，缺服务里的组合与顺序。
