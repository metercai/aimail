# L5 第五刀（上半）：`send_mail` 的语义与一次发送进内核

日期：2026-12-03 · `aimail-tools` 62 → **73 单测** · ABI 不变（尚无新导出）· L0 PASS

## 1. 为什么先做内核这一层

`send_mail` 是 15 个工具里唯一一个「发出去就不能重来」的，它同时管四件互相关联的事：谁是发件人、
这封信属于哪个线程、附件怎么进去、失败怎么收场。宿主里那 235 行把四件事揉在两个 SDK 各自的实现里，
任何一处改动都得改两遍并祈祷一致。所以先把它拆成**可测的语义**，再让两端各自只剩调用。

| 新增（`aimail-tools::send`） | 作用 |
|---|---|
| `Sender` 端口 + `Reply{status, body}` | 一次网络调用交给调用方；签名、超时、进程 client id 仍是 transport 的 |
| `new_message_id(domain)` | `<32 hex>@domain`，OS 种子的哈希器生成（不引入新依赖）；空 domain 落 `aimail.local` |
| `threading(reply_to, subject, refs)` | `In-Reply-To` + `References`；`fw:` 不设 In-Reply-To，链去重保序 |
| `verdict(status, body, attempt, max)` | `Done` / `Duplicate`（409 `duplicate_send`）/ `Retry(1,2,4,8)` / `Terminal{status,error}` |
| `GUARDRAIL` | 终态失败写给模型的那句「不要再想别的办法」——2026-08-28 重复回信风暴的产物 |
| `Envelope::to_payload()` | `/api/v1/send` 的正文字节；空字段不出现（`cc`/`subject`/`sender`/`attachments`） |
| `bootstrap_summary(subject)` | `Subject: …\nStatus: awaiting response` |
| `send(sender, &Send)` | 组合：读 meta → 定发件人 → 算线程头 → 铸 id → 先写 meta → 带退避重试 → 成功后记 alias + 建摘要 |

`aimail-store::meta::write` 同时补上：此前内核只有 `read`，出站 meta 一直是宿主自己拼盘写。

## 2. 顺序是契约的一部分

`send()` 里的顺序照抄 shipped 行为，并且各有理由：

1. **先写 meta 再发请求**：发出去之后崩了，回复链仍然在（否则对方的回信找不到线程）；
2. **成功后才记 alias、才建线程摘要**：终态失败还留摘要，会让一个从未发出的会话出现在列表里；
3. **409 `duplicate_send` 算成功**：从用户视角内容已经出去了，报失败只会诱发模型重发；
4. **422/403 不重试**：被拒的正文不会因为等待而变得可接受，重试三次正是那份风暴的形状。

## 3. 判据

| 项 | 值 |
|---|---|
| `cargo test -p aimail-tools` | **73 passed**（+11：id 形状、线程头（含 `fw:` 与去重）、退避阶梯 1/2/4/8、4xx 终态引用网关原话、409 两种含义、payload 字段选择、脚本化 Sender 的「重试后成功并落盘」、终态不留 alias、duplicate、回复沿用线程 persona） |
| `cargo test`（全工作区） | 全绿 |
| `cargo clippy --all-targets` | 0 warning |
| `bash tests/L0/run.sh` | **PASS — all gates green** |

**这一步不改变任何宿主行为**：还没有导出、没有适配层改动。下一步（下半）才是 FFI + py/ts 两侧收敛，
L5 会因此再降 3（py `send_mail`、ts `sendMail`、py `_GatewayClient.send_mail`）。
