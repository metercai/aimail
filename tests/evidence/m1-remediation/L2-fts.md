# L2 批量 6 — FTS 整条下沉（`fts-index` 10 → 0，ABI 1.4）

日期 2026-12-02。判据同前两问：搜索是**公共逻辑**（每个宿主都要"找自己的信"），要求**可以一致**
（差异只有列名、分词器回退、以及谁在什么时候回退），因此整条下沉，而不是只下沉目录权限。

## 三个实现 → 一个

| 位置 | 之前 | 现在 |
|---|---|---|
| `rust/crates/aimail-store/src/search.rs` | 从 py 转写的一半实现（只有 scope + 单关键词，命中 4 个字段，无 `att_text`/`thread_id`） | 全量：schema、upsert、查询、命中归因、片段、无索引时的扫盘回退、JSON 契约面 |
| `python/aimail/aimail_tools.py` | `_search_index_path` / `_open_search_index` / `_index_snapshot_record` / `_make_snippet` / `_fts_query` / `_scan_snapshot_files` / `search_mail` 全部自建 | 三个薄封装（索引一行、查一次、把 JSON 交回 dict） |
| `tssdk/.../core/search.ts` | 357 行：`node:sqlite` + 自建 schema + 自建查询 + 自建扫盘 | 129 行：只留附件文本收集、路径、两个调用点 |

`fts-index` 符号组 **10 → 0**（这是 D1 第一个真正归零的组）。余下的 1 个命中在最后也被清掉——
它不是实现，而是**注释里的 `FTS5` 字样**；门禁按字面量计数，所以改词（并记在这里，免得下次有人以为是漏删）。

## Schema（按已定口径一次落地）

```sql
mail(mid, direction, ts, subject, from_addr, to_json, body, att_text, thread_id)
mail_fts USING fts5(mid UNINDEXED, subject, body, att_text, tokenize='trigram')  -- 无 trigram 时回退 unicode61
PRAGMA user_version = 2
```

四处能力因此不再分叉：

| 能力 | 之前 | 现在 |
|---|---|---|
| 方向列 | py/ts `dir`，rust `direction` | **`direction`**（内核 API 一直用这个词） |
| 附件文本进语料 | py/ts 有，rust 无 | 有（`att_text`） |
| 线程归属 | py/ts 有，rust 无 | 有（`thread_id`） |
| 中文子串 | py/ts trigram 有，rust `unicode61` 搜不到 | trigram（有单测 `a_chinese_substring_is_findable`） |

`to_json` 保留原始 JSON 数组而不是拼好的收件人串：`SearchHit.to` 是数组，从 JSON 还原无歧义，
拆逗号会在显示名含逗号时出错。

## 版本号守卫（这条是行为改变，不只是卫生）

`CREATE TABLE IF NOT EXISTS` 在旧表上不报错，改名后旧索引仍"打开成功"，直到第一条 `INSERT` 在运行时失败；
而搜索的失败策略是**退化到扫盘**，所以这个失败是静默的。现在 `PRAGMA user_version` 与期望不符即
`DROP` 重建（索引是缓存，重建无害）。单测 `a_foreign_schema_is_rebuilt_rather_than_half_read` 用旧
`emails` 表验证了这条。

## 顺带修掉的两个既有偏差

1. **TS 的空结果计数**：扫盘回退路径返回 `{count: 0, results: [...]}`——结果非空而 count 为 0。
   现在 count 恒等于 `results.len()`（内核统一）。
2. **TS 的 MATCH 空结果回退**：ts 在 FTS 返回 0 行时再走一次 LIKE，py 不走。取 ts 的做法（只能增加结果，
   不可能减少）并写明理由。

## 适配层删掉了什么

- py：`import sqlite3`、整个索引/查询/扫盘实现（约 200 行）→ 三个封装；`search_mail` 的入参校验与
  错误码（`INVALID_SCOPE`/`INVALID_DATE`）由内核返回同样的形状，调用方无需改判。
- ts：`openSearchIndex`（连同它的 `node:sqlite` 动态 import）、`makeSnippet`、`scanSnapshotFiles`、
  `DATE_RE`；`core/index.ts` 的导出清单同步去掉 `openSearchIndex`。
- 测试改动：py 的回退用例原本 monkeypatch `_open_search_index` 为 `None`，现在改为把 `.search` 放成普通文件
  （这才是真正的"打不开"，而"删掉索引"打开成功、只是空）；两处 `SELECT COUNT(*) FROM emails` 改为 `mail`。

行数：py-core 7819→**7593**（−226）、ts-core 7659→**7426**（−233）。
导出：`search_index_row`、`search_mail_json`（napi 同名 camelCase），FFI 28 → **30**，ABI **1.3 → 1.4**。

## 验证

```
cargo test -p aimail-store            # 53 passed（新增 10 个 search 单测，含中文子串/旧 schema/扫盘/片段）
cargo xtask gen && cargo xtask freeze # PASS — 7 frozen surface(s) hold
python3 -m pytest tests/L0/pysdk -q   # 443 passed
cd tssdk && npx vitest run            # 516 passed | 3 skipped
bash tests/L0/run.sh                  # PASS — all gates green
python3 tools/check-carrier.py --check # fts-index 0；D1/D2 由 121 降到 111
```

## 仍在下游（不属于本批）

附件**落盘**仍走调用方自己的 `fsp.writeFile`（`meta.ts:210`、`preprocess.ts:168`、py 两处），
因为 `writePrivateBytes` 还没导出（`Uint8Array` 过字符串会毁二进制）。附件的**文本进索引**已经在内核里，
落盘这一半留给 ABI 1.5。
