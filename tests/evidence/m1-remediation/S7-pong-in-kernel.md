# 内核吞掉 ping 之后，pong 没人发了 —— 补回内核侧

日期：2026-12-03 · transport 单测 91 → **92** · 无 FFI/ABI 变更

## 1. 测出来的缺陷

拉取路径迁进内核之后，`__aimail_ping__:` 这类控制信在 `Preprocess` 里就被 `Intercepted::Ping`
拦下：不进队列、不交宿主、直接 ack。于是**没有任何一方回 pong**——

* py 的 `send_pong` 只在 `process_inbound_mail` 里被调到，而宿主再也看不到 ping；
* ts 侧从来没有 pong 发送者（它一直依赖 py 那条链的语义）。

网关的 keepalive 靠这对 ping/pong 判活：没有 pong 就等于「这个 agent 死了」。这是一个静默回归，
既不会报错也不会失败任何用例——因为当时没有人测「ping 之后 pong 有没有出去」。

## 2. 修法：pong 是内核的回复，不是宿主的活

* `Link` 增加 `send(reply_to, subject, body)`：这是 keepalive 的**回复半边**，与同一个 trait 上的
  `ack` 同级。给它加在 link 上而不是加一个新宿主端口，理由很直接——**宿主根本看不到这封信**，
  一个看不见它的层不可能回它；
* `Intercepted::Ping` 带上 `reply_to`（payload 的 `from`），拦截分支里 `send(PONG_PREFIX+id)`；
* `HttpLink::send` = 一次签名的 `POST /api/v1/send`（网关的 P0 拦截按 `__aimail_pong__:` 主题把它
  路由回 ping，而不是发给外部收件人）；
* `ScriptedLink` / 测试用 `Script` 记录发出的控制信，并新增 `PullService::link_sends()` 供断言；
* 失败不致命：ledger 记 `intercept ping (pong failed: …)`，ping 仍然被消费（下一轮网关会再发）。

## 3. 用例

`a_ping_is_answered_by_the_loop_because_no_host_sees_it`：

* 脚本里放一封 `__aimail_ping__:keepalive-91`；
* 断言 **永远不出现 `Step::Deliver`**（keepalive 不能触发 agent 轮次）；
* 断言 `stats().intercepted == 1`；
* 断言发出了一条控制信，收件人是 `probe@aimail.test`、主题是 `__aimail_pong__:keepalive-91`；
* 断言 ledger 里有 `pong sent`。

## 4. 契约面

* `Link` 不是冻结面里的端口（冻结面 2 只钉 `aimail-host` 的 `Keystore`/`AnchorResolver`/
  `RecipientKeyResolver`），也不是 FFI 面，所以**没有 ABI 变更**（仍 1.11）；
* `Intercepted` 是内核内部枚举，同样不在冻结的 FFI 枚举里。

## 5. 计数

| | 之前 | 现在 |
|---|---|---|
| `aimail-transport` 单测 | 91 | **92** |
| `cargo xtask freeze` | 7 面 hold | 7 面 hold（ABI 1.11 不变） |
| pytest / vitest / L0 | 371 / 383+14 / PASS | 371 / 383+14 / **PASS** |

## 6. 下一步（第 3 步最后一截）

py 宿主仍在跑自己的链：`aimail_base.process_inbound_mail` / `preprocess_mail_payload` 与
`com/thread.py::resolve_session`，加上 deerflow/hermes 两个插件的内联路由（L4 的 22 处）。删掉它们
之后 py 宿主就只剩「拿 `mail["body"]` 交给宿主会话」这一件事；`send_pong` 也可以一起消失——
它已经是内核的了。
