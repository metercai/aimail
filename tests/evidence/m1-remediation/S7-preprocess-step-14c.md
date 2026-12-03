# 第 1 步（下）：入站步骤 14c —— meta、快照、索引进内核

日期：2026-12-03 · transport 单测 87 → **89** · 无 FFI/ABI 变更 · L0 PASS

## 1. 三件套的分工

| 件 | 何时写 | 开关 | 位置 |
|---|---|---|---|
| 本地 meta | **总是**（回复链依赖，不是缓存） | 无 | `<地址>/meta/<xx>/<mid>.json`，`0600`，原子写 |
| 原始快照 | meta 之后 | 绑定里的 `save_raw_snapshots`（默认开） | `<地址>/mail/<yyyymm>/in-<safe mid>.json`，内容 = **预处理后的** payload |
| FTS 行 | 快照落盘之后 | 同上 | `<地址>/mail/.search/index.db` |

顺序不是随意：索引描述的是"已经在盘上的那份快照"，search 的扫描兜底也按这个假设工作，所以先写文件再写行。

## 2. 照抄的三处细节（都会影响已有数据）

1. **meta 不合并、整份重写**，字段就是 `{message_id, references, thread_id, my_aimail_addr, direction, at}`，`indent=2`、无尾换行、`0600`——
   与 `_save_local_meta` 一致（注：宿主之后盖的 `session_id`/`workspace_path` 会被重提的同一封信覆盖，这是既有行为，不是本轮引入）。
2. **`thread_id` 保留尖括号**：`references` 里的 `<root@…>` 原样写入，规范化只发生在要用它做路径/比较的地方。
3. **入站索引行的 `thread_id` 为空**：`store_inbound_message` 传的就是 `""`，search 从它取回的记录里读线程。这里写真实 thread id 会**改变现有搜索结果**，所以照抄并在代码里写明原因。

## 3. 开关读绑定，不新加 FFI 参数

`save_raw_snapshots` 从**绑定文件**读（`BindingFile::path_for(system_id, address)` + `BindingDoc::parse`），
取值 `false/0/off/no` 视为关，其余（含缺失、不可读）为开——与宿主 `config.get("save_raw_snapshots", True)` 同义。
理由：绑定已经是这个开关唯一存在的真相来源，加一个 FFI 参数等于让同一件事有两个入口。

## 4. 失败不拖垮投递

任何一件写失败都只进 ledger 行（`inbound meta not written: …` / `inbound snapshot not written: …` /
`inbound row not indexed: …`），投递照常。一封搜不到的信仍然是一封信；让宿主因为磁盘问题去重投才是真问题。

## 5. 一条新的依赖边（已注明理由）

`aimail-transport` 现在依赖 `aimail-tools`：meta 的路径与文档格式（`ids::{meta_rel_path, local_meta_payload}`）
在那里，是纯函数、只依赖 contract。Cargo.toml 里写明了这是**临时**的：一旦工具面整体搬走，
这两个函数应落到 `aimail-store`（文档格式的家），这条边随之消失。

## 6. 用例

| 用例 | 断言 |
|---|---|
| `step_fourteen_c_writes_meta_snapshot_and_index_row` | meta 的字段集与分片路径；快照内容**是预处理后的 payload**（`recipients.to` 已规范化）；索引行数 1 |
| `snapshots_off_still_writes_meta_and_writes_no_snapshot` | 绑定里 `save_raw_snapshots:false` ⇒ meta 仍写、快照目录不存在、索引 0 行 |

## 7. 第 1 步到此完整

| 步 | 现状 |
|---|---|
| 4–9 显示名 / recipients / sender / direct_message / mentioned | 内核（上一轮） |
| 10 联系人批量注入 | 内核（本轮前一步） |
| 11 thread summary、7–8 persona、role prompt、ctx、template | 内核（更早） |
| 12–13 附件下载 + 落盘 + md 孪生 | 内核（更早） |
| 14c meta / 快照 / 索引 | 内核（本轮） |
| 15 审计行 | 内核 ledger（宿主只负责出口） |

剩下的 `my_aimail_addr` 的 persona 校验（`PERSONA_SUPPORTED` / `list_personas`）是**宿主能力**，
按作用域留在宿主：它读的是宿主的 personalities 配置。
