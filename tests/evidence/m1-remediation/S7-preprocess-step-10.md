# 第 1 步（中）：入站步骤 10 联系人注入下沉

日期：2026-12-03 · `aimail-transport::service::ProfileSource` 新增 · transport 单测 85 → **87** · 无 FFI/ABI 变更

## 1. 补的是哪一步

**step 10（B1 批量联系人）**：一次 `GET /api/v1/contacts?addresses=…` 同时回答「发件人是谁、收件人是谁、
我是谁」，结果注入 payload 的 `my_profile` / `sender_profile` / `recipients_profile`。

| 部分 | 归谁 | 现状 |
|---|---|---|
| 问谁、按什么顺序问、query 怎么编码、答案怎么读、注入哪些键 | 内核（`aimail-preprocess::contacts`，早前已移植：`batch_addresses` / `path` / `parse` / `inject`） | 不变 |
| 真正发出那一个请求 | 本轮新增端口 `ProfileSource`，真实实现 `HttpProfiles`（走内核客户端 + 同一套签名头） | 新增 |
| 什么时候发、失败怎么办 | 内核服务（本轮） | 新增 |

## 2. 排序是承重的，所以它不在端口里

`batch_addresses` 把**发件人排在第一位**，因为端点把第一个地址当作入站发件人、并为它返回
`my_profile`。这个顺序留在共享模块里、由测试固定：本轮的服务级用例断言端口收到的列表就是
`[boss@corp.test, a@test.local, peer@corp.test]`（发件人 → to → cc）。**顺序错了不会报错**——
仍然是一个带 profile 的 200，只是每封信都被记到别人名下，所以它必须被一条用例钉住而不是靠注释。

## 3. 失败非致命（按契约）

`ProfileSource::fetch` 返回 `Err` 时，链路继续、**不注入任何 profile**，而不是伪造一个：

```
a_failed_profile_lookup_costs_the_profiles_and_nothing_else
    → 邮件照常 Deliver，payload 里没有 my_profile，subject 原样
```

这也和两套宿主实现一致（py/ts 的 step 10 都是 "Failures are non-fatal (no profiles injected)"）。

## 4. 顺序：联系人在附件之前（照抄，不是我的发明）

py/ts 的链路都是 step 10 → step 11（thread summary）→ step 12-13（附件）。所以内核在**附件并行段之前**
同步取联系人。上一轮我说过"和附件并行"，那是设计愿望；按"移植等于被替换实现"的规矩，这里按原顺序做，
少一个并发路径也就少一处可以漂移的地方。

## 5. 装配

* `PullService::new`：`home` 存在时用 `HttpProfiles`，否则 `NoProfiles`（与 `HttpAttachments`/`NoAttachments`
  同一判据）；
* `with_profiles(...)`：给宿主自有目录和测试用；
* FFI/ABI：**不变**。配置 JSON 里已有 `base_url`/`api_key`/`home`，端口自己会签名，不需要新参数。

## 6. 计数

| | 之前 | 现在 |
|---|---|---|
| `aimail-transport` 单测 | 85 | **87** |
| 向量 / preprocess 单测 | 273 / 61 | 不变 |
| pytest / vitest / L0 | 371 / 479+15 / PASS | 不变 / 不变 / **PASS** |
| `cargo xtask freeze` | 7 面 hold | 7 面 hold（端口 trait 面不含这个新端口：它是服务内部端口，不是跨 FFI 契约） |

## 7. 第 1 步最后一块：step 14c

入站三件套（本地 meta + 原始快照 + FTS 索引）。模块都在，缺服务里的组合与开关：

* `aimail-tools::ids::{local_meta_payload, meta_rel_path}`；
* `aimail-store::snapshot::Store::{write_snapshot, has_snapshot}`；
* `aimail-store::search::index_row`（`IndexRow` 从 payload 构造）；
* 开关 `save_raw_snapshots`（默认开）：应读**绑定文件**里的值，而不是新加一个 FFI 参数——绑定是唯一
  已经存在的真相来源。
