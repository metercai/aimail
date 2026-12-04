# 内核 poll 服务白盒修复与宿主契约（固化用）

日期：2026-12-04 · 范围：`rust/crates/aimail-transport`（+ `aimail-preprocess` 的入站链）

这份文档是"白盒审核 → 修复 → 与宿主联合固化"的记录。它列出：不变式、发现的缺陷、每条的修法与验证、
以及宿主侧必须遵守的契约。**改这块代码前先读 §1 和 §4。**

---

## 1. 不变式（与设计文档 §6.0 一致）

1. **宿主管关系**：一个 `gw_url` + 它应收的地址集 = **一个** poll 服务；多网关 ⇒ 多服务。内核不枚举、不分宿主网关。
2. **内核管一条连接**：SSE/长轮询的状态机（probe → stream/poll → 轮转 → 退避 → 停）、入站预处理、账行；deliver/mapping 在宿主。
3. **一进程一个 client id**（C1.8）：进程级事实，与服务数量无关；多网关是不同目的地，不争槽。
4. **claim 是每次请求的事**：网关按该 AgentSystemId 下**所有已注册锚点**的地址逐项校验，部分 claim 等同缺失。
   因此 claim 不能冻结在 arm 时刻 —— 由内核按请求从磁盘重算（见 §2.8）。

## 2. 缺陷与修法（按发现顺序）

| # | 缺陷 | 后果 | 修法 | 提交 |
|---|---|---|---|---|
| 1 | 轮转不取件：`tick()` 只 `OpenStream` | 开流之后插入的邮件永远看不到 | 轮转 = `Sleep{0}+OpenStream+Poll` | `cc0c4091` |
| 2 | 轮转 ≡ 断链：`Ok(None)` 同时表示服务端关闭与"我给这条连接的寿命到了" | 健康轮转被记失败 → 三次后降级 poll 并歇 600s | `ChunkOutcome{Data,End,Expired}` → `Frame::Rotated` → `Event::StreamRotated`（不增失败、不退避） | `a23eb926` |
| 3 | ack 未落地会 ghost 投递：`Err` 丢 ids、`Ok(n)` 保留整块在 `seen` | 一次 403/超时 ⇒ 该投递**进程生命周期内不再下发**，网关切一直保留 | 两种情况都 `forget(id)`，下一轮重发（§8.3 at-least-once） | `1072ba55` |
| 4 | 角色 prompt 用账本 token 当文件名 | persona 校准轮**什么都没加载**；board 只能拿 `common.md` | 传 `role_file()` | `1072ba55` |
| 5 | 一轮的"忙"按下发数上报 | 全 skip 的邮箱变成无间隔热轮询 | 按**落地数**上报 | `5d07f9e0` |
| 6 | 409 被当传输失败（指数退避≤300s） | 短于它必须等的 600s 流租约，注定白重试；流腿 409 还会降级 | `PollAnswer::Occupied` → `Event::SlotOccupied` → 睡 `slot::takeover_wait_secs` | `8b15d1d3` |
| 7 | 地址级 role 覆盖用 persona 拼路径 | 该特性静默失效 | 按邮箱目录解析 | `b884d24c` |
| 8 | `advance()` 在未 `feed()` 时继续下发 | `in_flight` 单槽被覆盖 ⇒ 前一封的裁决丢失并 ghost | 单投递在飞，`Idle(1)` 等宿主 | `5c9e44b0` |
| 9 | **claim 冻结在 arm 时刻** | 同组新增/搬迁地址 ⇒ 整条流被 `anchor_mismatch` 拒绝，且不可自愈（直到重启） | 内核按请求从 `home`+`agent_system_id` 重算 claim（`aimail_ident`+`aimail_store`） | `9e9ae5ea` |

按实测**回滚**：开流后立刻补一次 poll（`9e34ed62`）——一次长轮询会把循环占住，而刚打开的流在老化，
导致 38 次 `stream_opened`/2.5min（正常 ~8）。正确做法是让补投不与流老化互相阻塞，未做。
按豁免**未启用**：空 `agent_system_id` 直接 `Stop{fatal}`（L）——会连锁打破 py 4 个测试文件、
py/node smoke 与 ts `MockClient`，需先改夹具再开。

## 3. 验证状态（截至本文）

- `cargo test -p aimail-transport` **95**、`cargo clippy` **0 warning**、`cargo xtask vectors` **273**；
- `bash tests/L0/run.sh` **PASS**（pytest 288 / vitest 380+2 / freeze 7/7 / carrier D1·D2 / boundary 守住）；
- 宿主级：openclaw 单跑在修 #9 之前实测 `pending=1 / ack=0 / 地址目录只有 agentmail.json`；
  **修 #9 之后的宿主级复跑尚未出判定**（`/tmp/l2-YnOcwu` 停在 S1/S2）。

## 4. 宿主侧契约（联合固化的那一半）

宿主（py `v2.system_pull.start_reconcile` / ts `startAgentPull`）必须：

1. **按 `gw_url` 分组**起服务，不按地址；一组一条流（见设计 §6.0 与两侧测试）。
2. **一次只喂一封**：`Step::Deliver` 之后必须先 `feed()` 再 `advance()`；`Idle` 表示"等一会儿再叫我"，
   `Idle(0)`/`Idle(1)` 都算正常，不是错误。
3. **区分两类停机**：`auth-fatal` = key 被拒（拒绝成员、要求重新激活）；
   `anchor-refused` = claim 过期（**不要**标记成员，重新武装或等内核按请求重算后自然恢复）。
4. **不要自己写账行**：`inbound`/`ack`/`skip`/`pull.reconcile` 的措辞归内核。
5. **不要自己解析 SSE / 自建 `advance()/feed()` 循环**：那是本模块的唯一实现。

## 5. 待办（固化前必须闭合）

1. openclaw 复跑判定：`pending` 清空 + 网关 `pending acknowledged` + 地址目录出现 `mail/`、`anchor/`；
   然后看 C16 三条（`anchor-moved` / `edge` / `from`）。
2. hermes 复跑：验证 py 侧白名单修复与单入口武装。
3. L 的夹具改造（清单见 §2）后再启用。
4. 补投与流老化互不阻塞的设计，再评估是否需要"开流即补 poll"。
