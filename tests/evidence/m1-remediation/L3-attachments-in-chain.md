# L3-attachments — 附件装配进预处理链（最后一段补齐）

日期 2026-12-02。上一轮把附件目录算进了信封，但**下载 / 落盘 / markdown 孪生**仍在适配层。
附件属于预处理，这一段现在也归内核。

## 补上的内核缺口

`aimail-preprocess::attachments::markdown_twin_text(name, bytes) -> Option<Value>`：

- **只对列出的文本扩展名**（`.txt/.md/.../.sh` 17 个）——`.docx` 需要转换器，假装是文本会毁文件；
- **只到 512 KiB**（`MAX_INLINE_BYTES`），超了不内联；
- **围栏要比正文里已有的反引号更长**，否则正文会「逃出」自己的围栏把 prompt 撑坏。

三条都是 py `_md_escape_attachment` / ts `collectAttachmentsMd` 里踩出来的，现在只有一份。

## 服务内的装配

`PullService` 新增端口 `AttachmentSource`（真实实现 `HttpAttachments`：签名 + `GET /api/v1/attachments/{id}`；
默认 `NoAttachments`；测试用脚本源）。预处理链第 5 步：

1. `attachments::plan(mail_dir, month, payload)` 给出目录与文件名（basename 防护早已在内核）；
2. 逐个 `fetch` → `aimail_store::attachments::save`（`0700`/`0600`/原子、唯一临时名）；
3. 文本附件取 `markdown_twin_text` → 进 `envelope.attachments_md`，并回写 `payload.attachments_md`；
   保存路径回写 `payload.attachments`（与 py 的 `local_atts` 同形）；
4. **单个附件失败不致命**：`attachment <name> not fetched/not saved` 进 ledger，信照常投递。

`Envelope` 因此多了 `attachments: Vec<PathBuf>` 与 `attachments_md: Vec<Value>`。

## 用例

- `attachments_are_fetched_saved_and_inlined_by_the_chain`（真 store + 脚本源）：
  两个附件（一个取不到）→ 只落一个、`attachments_md[0]` 是 ```` ```md ```` 围栏、payload 同步、
  落盘路径 `…/mail/202612/attch/m-51_test.local/note.md`、**权限 0600**、取不到的那个在 ledger 里、**不影响投递**。
- `aimail-preprocess`：围栏增长、二进制不内联、超限不内联三条单测。

## 仍留在适配层的（唯一一段）

`.docx/.xlsx/.html` 的 **外部转换器**（ts `convertToMarkdown`，需 markitdown 之类工具）：那是调用宿主环境里的
工具，不是纯逻辑，故意留在宿主侧；它产出的文本可以回灌同一个 `markdown_twin_text` 规则。

## 验证

```
cargo test -p aimail-transport    # 83 + 5 passed（场景 12 条）
cargo test -p aimail-preprocess   # 52 passed
cargo clippy --all-targets        # 0 warning
bash tests/L0/run.sh              # PASS — all gates green（SDK 仍未改）
```
