# L2 批量 7 — 附件落盘（布局 + 字节私有写，ABI 1.5）

日期 2026-12-02。判据同前两问：附件目录布局 `{mail dir}/{yyyymm}/attch/{safe mid}/` 是**公共规则**
（py 两处、ts 两处一模一样），写盘要求**可一致**（都是 0600/0700 + 原子）。因此下沉。

## 四处调用点，三种不一致

| 站点 | 之前 | 问题 |
|---|---|---|
| py 出站 `_save_outbound_snapshot` | `mkdir` + `dest.write_bytes(...)` | 无 mode → 跟随 umask（实测 0644） |
| py 入站 `store_inbound_message` | 同上 | 同上 |
| ts 出站 `saveOutboundSnapshot` | `ensurePrivateDir` + `copyFile` + `chmod 0600` | 先写后 chmod：崩溃窗口里文件是宽的 |
| ts 入站附件 | `mkdir` + `writeFile(localPath, content)` | 无 mode → 0644；且 `content` 是 `Uint8Array` |

三件事被这四处重复：目录规则、文件名 basename 化、权限与原子性。第四件是**字节**：附件常是
`.docx`/PDF，经字符串中转会静默毁坏（与 `sign_v1`/`sign_v1_bytes` 同一条教训）。

## 实现

- `aimail-store::attachments`（[attachments.rs](../../../rust/crates/aimail-store/src/attachments.rs:1)）：
  `dir()` / `path()` / `save()`（`0700` 目录、`0600` 创建、唯一临时名 + rename）/ `copy_from()`。
  `base_name()` 用 `Path::file_name`，所以 header 里的名字**不能选目录**（`../../etc/passwd` → `passwd`）。
- `sanitize_message_id` 上移到 `aimail-contract`（[lib.rs:146](../../../rust/crates/aimail-contract/src/lib.rs:146)）：
  三处文件命名（`meta/` 分片、snapshot 名、attch 目录）本来就是同一条规则，`aimail-tools::ids`
  改为 re-export，行为逐字不变（`UNSAFE` 字符集与"先去尖括号再替换"的顺序都照搬）。
- 导出：`attachment_save_bytes(mail_dir, yyyymm, mid, name, bytes)`、
  `attachment_copy_from(mail_dir, yyyymm, mid, name, source)`；napi 同名 camelCase，`bytes` 收
  `napi::bindgen_prelude::Buffer`。FFI 30 → **32**，ABI **1.4 → 1.5**。

## 适配层删掉了什么

- py：两处 `mkdir + write_bytes` → 一行 `_ffi.attachment_copy_from(...)`；出站失败从"整批失败"变成
  单个附件失败（更小的影响面，且日志带文件名）。
- ts：`ensurePrivateDir + copyFile + chmod` → `attachmentCopyFrom`；入站 `mkdir + writeFile(bytes)` →
  `attachmentSaveBytes`（含 md 转换产物的 `.md` 也走同一 API，不再直接 `writeFile`）。
- `preprocess.ts` 不再需要 `sanitizeMessageId` 导入（内核自己 sanitize）。

行数：py-core 7593→**7584**、ts-core 7426→**7419**（基线已跟降）。

## 验证

```
cargo test -p aimail-store        # 57 passed（新增 4 个 attachments 单测：布局/权限、路径穿越、二进制往返、改名复制）
cargo clippy --all-targets        # 0 warning
cargo xtask gen && cargo xtask freeze
python3 -m pytest tests/L0/pysdk -q   # 443 passed
cd tssdk && npx vitest run            # 516 passed | 3 skipped
bash tests/L0/run.sh                  # PASS — all gates green
```

## 顺带修的

`aimail-contract` 里 `CAPABILITY_BITS` 的文档注释在插入新代码时被切断（clippy `empty line after doc
comment` 抓到），已复原——记在这里是因为它说明"插入点贴着既有文档"这类错误只有 clippy 看得见，而
`cargo test` 全绿。

## D1/D2 现状

剩余 **111**；符号组 `hmac-sign` 0、`fts-index` 0 已归零，`http-client` 16、`sse-parse` 17 待 L3，
legacy 各组 2/6/12/47/11 待 L2 收尾与 L3–L5。
