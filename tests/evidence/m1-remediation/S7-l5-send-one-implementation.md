# L5 收口：`send_mail` 的附件/上传/快照/日志也进内核，两 SDK 只剩桥

日期：2026-12-03 · L5 **4 → 1**（仅剩 `aimail_address`）· 胶水 **12** · tools 单测 **85** · pytest 339 · vitest 375+14 · L0 PASS

## 1. 为什么这轮必须做：两份实现已经分叉了

上一轮我只把「写信/重试/记账」搬进内核，把附件与快照留在宿主，理由写的是「宿主业务」。owner 的判断是对的：同一个工具在两个 SDK 里各留一份实现，就等于**契约有两个副本**。搬之前先把两份摊开比对，差异不是风格问题：

| 规则 | py | ts |
|---|---|---|
| 搜索根 | `_workspace_roots()`（配置驱动，含 home） | `[cwd, AIMAIL_HOME]` |
| 多个根都有命中 | 合并全部根，按真实路径去重 | 第一个「恰好 1 个命中」的根就停 |
| 未找到 | `Attachment 'x' not found in workspace. Provide an absolute or CWD-relative path.` | `Attachment not found: x` |
| 歧义 | 多行列出前 5 个候选 + `Use a more specific path.` | `Ambiguous attachment 'x' (N matches)` |
| 解析失败 | 中止发出（`Attachment resolution failed`） | 混进上传错误，只有「全失败」才中止 |
| 快照写盘 | `atomic_write_private` | tmp + `chmod 600` + rename |
| 快照目录 | `_raw_email_dir()` | `agentMailDir(email)` |

同一个文件、同一个模型输入，两端的回答可以不同。这就是要消掉的债。

## 2. 现在谁做什么

**内核（`aimail-tools::send`）** —— 一整套，含测试：

| 新增 | 作用 |
|---|---|
| `resolve_attachments(raw, cwd, roots, limits)` | 绝对路径 → 相对 cwd → 在根下按文件名搜（深度 5、跳过目录、上限 50、去重、歧义列候选）。取 py 的规则为准（py 是钉住的接口面），措辞逐字保留 |
| `size_error` | 10 MB 闸与它那句 `… max allowed is 10 MB` |
| `upload_body` / `uploaded_id` / `UPLOAD_PATH` | multipart 组装（`----HermesBoundary`）+ `attachment_id`/`id` 的读取 |
| `attachments_md` | 文本类附件内联成 fenced markdown（扩展名白名单、512 KB 上限、围栏按需加长） |
| `outbound_snapshot` | `out-<safe>.json`（`to`/`cc`/`attachments`/`attachment_ids`/`in_reply_to`/`references`/`sent_at`/`attachments_md`）+ 附件复制到 `attch/<mid>/` + FTS 行（`thread_id` 空，与 shipped 一致） |
| `log_entry` / `month_of` | 日志行由内核渲染（宿主只决定写哪里）；月份从注入的时钟取 |
| `send()` | 三句 profile 拒绝（`not configured` / `api_key not available` / `email not configured`）也在这里，宿主不再各写一遍 |
| `Sender::post(path, content_type, body)` | 一个端口两种请求（JSON 与 multipart），签名仍是 transport 的一条规则 |

**宿主（两边都只剩桥）**：读 profile → 交根（配置的 workspace_path + cwd + AIMAIL_HOME）→ 调一次 FFI → 把内核给的 `log_line` 追加到自己的日志、把 `attachment_errors` 变成 `note`。py 侧 `_resolve_attachments`/`_check_attachment_size`/`_save_outbound_snapshot`/`_collect_attachments_md` 的调用方、`_GatewayClient.upload_attachment`、四个 `ATTACH_*` 常量全部删除；ts 侧 `resolveAttachments`/`findUnique`/`fileExists`/`saveOutboundSnapshot` 的调用与 `ATTACH_*` 常量同样删除。

## 3. 顺手修掉的两个缺陷

### (a) 上一轮我把 outbound alias 写深了一层

py 传进 FFI 的是 `mail/`（meta/threads 所在），alias 存储却应该在**binding 目录**（`v2.outbound` 只读那里）。于是 alias 落在 `mail/outbound-aliases.json`，C8 的「reply-to-our-reply 回到同一线程」永远不会命中。现在两个目录显式分开：`mail_dir`（meta/threads/快照/索引）与 `binding_dir`（alias），并且内核测试断言 `mail/` 下**没有** `outbound-aliases.json`。

### (b) `thread_bootstrapped` 对回复也报真

上一轮内核无条件写 `true`，而 shipped 规则是「新邮件才 bootstrap」（回复的摘要归模型维护）。现在按 `reply_to.is_none()` 判定，Rust 与 ts 用例同时钉住。

## 4. 判据

| 项 | 值 |
|---|---|
| `cargo test -p aimail-tools` | **85 passed**（+12：解析四种情形、跳过/过深、multipart 字节、文本内联与围栏加长、月份、三条 profile 拒绝、上传部分失败/全失败、终态无快照无 alias、duplicate、回复沿用 persona） |
| `cargo clippy --all-targets` | 0 warning |
| pytest `tests/L0/pysdk` | **339 passed** |
| vitest | **375 passed / 14 skipped** |
| `python3 tools/check-carrier.py` | L5 **1**（`aimail_address`）、胶水 **12**、总命中 17→**8** |
| 边界 | py-core 6112→**5893**、ts-core 6271→**6178**（已 `--update-baseline`） |
| `bash tests/L0/run.sh` | **PASS — all gates green** |
