# L3-preprocess — 预处理链进服务，回调收到的已加工（不是原文）

日期 2026-12-02。此前 `Step::Deliver` 交出去的是网关**原文**，预处理在宿主适配层、回调之后才跑
（py `store_inbound_message` / ts `processInboundMail`）。零件本来就在核里（`enrich`/`roles`/`thread`/
`attachments`/`contacts`/`prompt_chain` + `preprocess_enrich`），缺的是**装配线**。

## 现在：Deliver 携带 `Envelope`

`Step::Deliver { Box<(Envelope, DeliveryRoute)> }`，`Envelope` 含：

| 字段 | 由内核哪一步产生 |
|---|---|
| `message_id` | 归一化一次（去括号）；文件名用的 `sanitize_message_id` 只在建路径时派生 |
| `payload` | 注入 `my_aimail_addr`、`persona`、`sys_name`、`thread_summary`，并把 `to`/`cc` 折成 `recipients` 对象 |
| `address`/`persona`/`sys_name` | `enrich::parse_address`；宿主不支持 persona 时归一化到 base |
| `recipients_text` | `enrich::recipients_text`（步骤 4–6） |
| `ctx` | `enrich::build_ctx`（9 个键，宿主注入的 3 个来自 `HostContext`） |
| `thread_id`/`thread_summary` | `aimail_ident::thread_root`（**去尖括号**，否则 ledger 里每条线程都像新的）+ `thread::preload` |
| `prompt`/`role_prompt` | `prompt_chain::classify` → `roles::read_role` → `enrich::fill_template` |
| `attachment_dir` | `attachments::landing_directory`（`YYYYMM` 由内核算，不引 chrono） |

**控制信在核内终止**：`__aimail_ping__:` / `__aimail_pong__:` 命中即 `Intercepted`，直接 ack
（`stats.intercepted` + ledger `intercept ping`），宿主一次都不会被调用——keepalive 永远不会启动一个 agent。

## 边界因此变成

```
delivery(原文) → [预处理链] → 控制信? → ack，不回调
                            → [路由] → Deliver{Envelope, Route} → 宿主放进 route.session_id
```

宿主只剩四件：`HostContext`（host/模型/skills/toolset/SOUL）、建会话（`record_session`）、
把 `Envelope` 放进会话、给判决。

## 仍未进链的一小段（明确登记）

**附件字节**：`attachment_dir` 已由内核给出，但下载 + 落盘 + markdown 孪生文本仍是适配层的
（`collectAttachmentsMd` / `_md_escape_attachment` 的 md 转义还没下沉到 `aimail-preprocess`；
`attachments::save` 与 `HttpClient` 都已就绪，缺的是那十几行转义）。这是下沉的下一小块，不影响边界形状。

## 新增用例

- `a_ping_is_consumed_without_an_agent_run`：ping 不进宿主、`intercepted=1`、**已 ack**、ledger 有记录。
- `a_delivered_mail_arrives_preprocessed`：真 store + 绑定，断言 persona/sys_name/recipients_text/
  ctx(`INQUIRY_SENDER`)/thread_id/`message_id` 归一化，且 `route.thread_root == envelope.thread_id`。

## 验证

```
cargo test -p aimail-transport   # 82 + 5 passed（场景 11 条）
cargo clippy --all-targets       # 0 warning
bash tests/L0/run.sh             # PASS — all gates green（SDK 仍未改；py 443 / ts 516）
```

## 迁移后 SDK 会少什么

`processInboundMail`（ts，步骤 1–13 的装配）与 py 的 `preprocess_inbound` 主体整块消失，只剩
附件下载那一段；`_deliver_batches`/`startPolling` 也随之换成 `advance()/feed()`。
