# L2 覆盖与汇总（契约 C1–C18）

## 0. 名词先对齐（更正我之前的说法）

**s6 / s7 / s8 就是 L2**，不是 L2 之外的附加项。它们是 L2 门禁的 stage 名，对应契约条款：

| stage | 判的契约条款 |
|---|---|
| s1 | C2 / C3 / C4（激活产物、绑定目录、AgentSystemId 存在） |
| s2 | C5 / C10 / C14（聚合武装、重启后可投、传输回退的部分） |
| s3 | C9（ack） |
| s4 | C1 / C18（第二地址拒绝 + 层可解释） |
| s5 | C12（pause / unbind） |
| s6 | C8（映射优先级） |
| s7 | C17（session 消失后的重挂） |
| s8 | C16（锚点隔离） |
| neg | C11 的一部分（坏码不写 binding） |

我之前把 `s1 s2 s3 s4 neg` 这一组叫"L2 行"、把 s6/s7/s8 叫"C8/C17/C16 行"，那是**旧门禁按行执行的产物**，
不是契约分层。对外汇报时我把执行单元说成了层级，这是我的表述错误。

## 1. 契约条款覆盖矩阵（当前真实覆盖）

"判据在哪"指哪个 stage 的哪类断言；"强度"分三档：**明判**（有专门断言且失败会红）、
**间接**（由别的断言顺带覆盖，失败未必能归因）、**无**（没有任何 case 判它）。

| 条款 | 内容 | 判据 | 强度 |
|---|---|---|---|
| C1 | 单地址宿主拒绝第二地址 | s4（typed 失败信封 + `max_bindings<=1`） | 明判 |
| C2 | 仅靠 code 完成绑定 | s1（binding 写出 + `has_key` + `no_webhook`） | 明判 |
| C3 | `systems/<sid>/<address>/` 目录分组 | s1（binding 路径/mode）+ L0 布局门禁 | 间接 |
| C4 | AgentSystemId 同机稳定 | s1 只查"存在且是 `asid_`" | **间接**（稳定性未判） |
| C5 | 单 Gateway 聚合 | s2（`stream` 事件）+ s4（`from 2 bindings` reconcile） | 间接 |
| C6 | 多 Gateway 各一条投递、不混 pending/ack | —— | **无** |
| C7 | 同 Gateway 下多系统正确路由 | —— | **无** |
| C8 | 映射优先级 E1/E2/E3 | s6（同 thread 复用、新 thread 新会话、数量不增长） | 明判 |
| C9 | 投递成功后才 ack | s3（ack 必须在本封之后且 `acked>=1`）+ s6 前置 | 明判 |
| C10 | 重启后即可投递 | s2（重启后 armed）+ s3（投递成功） | 间接 |
| C11 | 无 raw key/code 日志；外部预写不算激活 | neg（坏码不写 binding） | **部分**（日志泄密未判） |
| C12 | 解绑停路由/聚合/pointer | s5（pause 标记、unbind 删文件） | 明判 |
| C13 | 同系统 move / 跨系统重激活 | —— | **无** |
| C14 | stream 不可用降级 poll 且继续 ack | s2/s3 只跑其中一种传输 | **部分** |
| C15 | 单槽 409 | —— | **无** |
| C16 | 锚点隔离（不跨锚点投递） | s8（anchor-moved 标记 + edge + from） | 明判 |
| C17 | 目标 session 消失后重挂 | s7（acked / reason / root / 新会话） | 明判 |
| C18 | 拒绝给出 `failed[]` 第一层 | s4（typed 信封里的层） | 明判 |

**结论：18 条里 8 条明判、6 条间接/部分、4 条完全没有 case（C6 / C7 / C13 / C15）。**
所以"L2 全绿"目前**不能**等同于"所有契约检测点都正确"——它是"已写的 case 全绿"。

## 2. 全量并发门禁汇总（2026-12-01，一 gateway + 五宿主并发）

`OUT=/tmp/l2-fullconc bash tests/L2/hosts/run-release-gate.sh`（无 `--quick`，各宿主按义务分派 stage）

| 宿主 | stages | PASS | RED | GAP | N/A | RISK-ACCEPTED |
|---|---|---|---|---|---|---|
| dsh | s1 s2 s3 s4 neg s6 s7 s8 | 32 | 0 | 0 | 0 | 0 |
| hermes | s1 s2 s3 s4 neg s6 s7 s8 | 24 | 0 | 0 | 6 | 1 |
| deerflow | s1 s2 s3 s4 neg s6 s7 s8 | 29 | 0 | 0 | 2 | 0 |
| openclaw | s1 s2 s3 s4 neg s6 s8 | 26 | 0 | 0 | 1 | 0 |
| pi | s1 s2 s3 s4 neg s6 | 16 | 0 | **1** | 5 | 0 |
| **合计** | | **127** | **0** | **1** | 14 | 1 |

**零 RED。** 唯一一条 GAP 是 pi 的 S4：第二地址的答案只经过模型散文到达日志，typed 信封没被采集到
（§8.1 已裁定的口径：读不到 ⇒ GAP，不报红）。要消掉它，唯一稳定的做法是让适配器**自己落盘**第二次
bind 的 typed 结果，而不是指望模型把 JSON 抄进日志。

### 2.1 上一轮的红/GAP 是怎么消失的（两个门禁缺陷，不是产品缺陷）

| 行 | 内容 | 判断 | 处置 |
|---|---|---|---|
| hermes S3 | `no ack for it followed — last line: inbound (subj "C8 threading…")` | **门禁误报**：多 stage 合跑后"最后一个投递标记"是 s6 的探针 | ack 绑到探针本身（subject，兜底为首个投递标记，且 `acked: 0` 一律拒） |
| openclaw S1 + 5 GAP | `no binding written`，`rc` = `turn error: URLError [Errno 111] Connection refused` | **归因错误**：环境失败被记成产品红 | s1 先读 `rc`，命中 turn/连接/超时/限流 ⇒ GAP 并附证据；rc 干净的"无绑定"仍是 RED |
| deerflow S3 | 同上（其投递标记是 `dispatch delivered`，不带 subject） | 绑定兜底缺失 | helper 增加"首个投递标记"兜底 |

三次修正后连续的全量并发跑：`127 PASS / 0 RED / 1 GAP`。

## 3. 因此，"L2 全绿"目前该怎么说

- 已写的 case：dsh / pi / deerflow 全绿；hermes 1 条门禁误报待修；openclaw 根因待查。
- 覆盖：4 条契约（C6/C7/C13/C15）无 case，C4/C11/C14 只被间接或部分覆盖。
- 所以对外应说：**"L2 已写用例全绿（除 hermes 一条门禁误报与 openclaw 一条根因）"**，
  并且**不能**说"所有契约检测点都正确"。

## 4. 待办（按价值排序）

1. **s3 的 ack 绑定到探针本身**（注入时间后的第一封），消掉 hermes 那条误报；
2. **openclaw 并发下未绑定**的根因（rc 文件里应有原因）；
3. 为 C6 / C7 / C13 / C15 写 case（多 Gateway、多系统路由、迁移、单槽 409）；
4. C4 稳定性（两次运行 asid 一致）、C11 日志泄密、C14 回退路径补成明判。

## 5. C15（单槽）进度：探针已建在现行传输上，判据就位

- `lib/slot_probe.py`：用宿主 binding 打共享网关，第二个客户端只换 `X-Aimail-Client`，签名与宿主同一函数。
- 第一版探针打的是 `/api/v1/admin/pending/stream`，网关回 **410 `pull_scope_retired`** —— 那个端点已退役，
  现行传输是 `POST /api/v1/agent-system/pending/stream`，且必须带 `X-Agent-System-Id` 与
  `X-Aimail-Anchor`（`email;sha256(anchor)`）。已按 SDK 的现行实现改正。
  （顺带发现 `aimail_tools.py::PULL_STREAM_PATH` 仍写着退役端点；`v2/pull_client.py` 显式传了正确路径，
  所以**投递路径不受影响**，但这是个会误导人的陈旧默认值，记为后续清理项。）
- `lib/slot.sh::slot_check` 在**旅程内部**执行（watcher 与容器在 stage 判定时都已消失）：先探针，再注入一封，
  再有界等待一次新 ack。
- `cases/s9_single_slot.sh`：409 ⇒ pass（并检查 body 是否含 `occupied`）；200 ⇒ RED（两个 puller 会劈流丢信）；
  未观测到拒绝且 holder 也没 ack ⇒ **GAP**（不可归因）。
- 接线：目前只接了 **dsh**（ts 族）；其余四个适配器各需一行调用。
- 未闭环：最后一次 dsh 跑里 `first_still_ok=0`（注入已发出、180 s 内无新 ack），需要下一轮定位是注入未入队
  还是 pull 未取；在那之前 C15 只算"dsh 上判据就位、结论未定"。

### 5.1 C15 实测（2026-12-01）：poll 与 SSE 行为不同，而权威（附 C）不存在

| 传输 | 第二客户端 | 证据 |
|---|---|---|
| 长轮询（hermes，pysdk） | **409 `occupied`**（`another client holds the mailbox for this …`） | C15 前半条成立 |
| SSE（dsh，tssdk） | **200 + `: ping` 心跳流**（第二个读者被接受） | 见下 |

契约 §8 同一句里既写"第二客户端 409"，又写"**SSE 租约与长轮询租约不同（见附 C）**"；而**文档里没有附 C**
（全文只有两处引用它）。所以：

- **poll 上 200 = RED**（两个 puller 会劈同一个队列，丢信是必然）；
- **SSE 上 200 目前记为 NOTE**，不算红也不算绿——按现有文字无法判定它是违规还是"每连接独立水位"的设计。
  我们不替契约做决定，但把这个缺口写进覆盖表。

需要 owner 补的一件事：**把附 C（租约语义）写出来**，明确 SSE 是否允许第二个读者、若允许它与 poll 的互斥关系。
写清之后这一行就能从 NOTE 变成判据（409 或明确的"SSE 多读者允许，且互不丢信"）。

`first_still_ok`：hermes=1（acks 1→3，被拒之后 holder 继续收并 ack）；dsh 的注入在没有 turn 的情况下没被取到，
需要在注入外包一次 turn（同 pi 的 `_pi_threading_seq` 做法）——deerflow/openclaw 的 s9 也因此尚未验证。

### 5.2 三观察实验（2026-12-01，dsh 的活跃槽上，多读者）

`lib/slot_experiment.py`（`SLOT_EXPERIMENT=1` 时由 `slot_check` 在旅程内调用），读者全部是原始 SSE 客户端，
没有宿主 SDK 抢着 ack，所以每一步的 `seen` 就是"这个读者确实收到了哪些 delivery id"。

| 观察 | 做法 | 结果 |
|---|---|---|
| E1 基线 | 读者 A 连上，注入 1 封 | A `200`，收到 id `[2]` |
| E1 扇出 vs 单播 | A 仍连着，再接读者 B，注入 1 封 | **B `409`**（`occupied`），A 收到 `[2,3]`——**单播，不是扇出** |
| E2 ack 归属 | A ack `[2,3]`，再接读者 C，注入 1 封 | **C `409`**，A 收到 `[2,3,4]`——连接层就被拒，不存在"两读者各自 ack"的情形 |
| E3 断线重连 | 换新 client id 重连（B2） | **B2 `409`**，槽仍在 A 手里 |

结论（修正我 2026-12-01 早先的判断）：**SSE 同样执行单槽**。上一次 dsh 探针拿到 `200 + : ping` 不是因为
"SSE 允许多读者"，而是**那一刻没有任何客户端持有槽**（宿主 SDK 的流正处于重连/切换窗口），探针自己把槽抢到了。

由此得到两条对附 C 真正重要的事实：

1. **占用是独占且跨传输的**：一个 SSE 持有者会让后来者（包括宿主自己重启后的新 client id）全部 409；
2. **重连用新 id 会被锁在外面**（E3），所以"退出 MUST 释放、崩溃由租约过期兜底"不是措辞，而是**唯一**让宿主
   恢复收信的方式 —— 租约 TTL 因此必须写成可测常数。

仍未测：**干净退出是否立即释放**、**崩溃后多久释放（TTL）**。这两条决定"宿主重启要不要等"，也决定 s9 怎么写。
