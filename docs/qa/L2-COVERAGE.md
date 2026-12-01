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
| dsh | s1 s2 s3 s4 neg s6 s7 s8 | 31 | 0 | 0 | 0 | 0 |
| hermes | s1 s2 s3 s4 neg s6 s7 s8 | 23 | **1** | 0 | 6 | 1 |
| deerflow | s1 s2 s3 s4 neg s6 s7 s8 | 29 | 0 | 0 | 2 | 0 |
| pi | s1 s2 s3 s4 neg s6 | 17 | 0 | 0 | 5 | 0 |
| openclaw | s1 s2 s3 s4 neg s6 s8 | **1** | **2** | **5** | 0 | 0 |
| **合计** | | **101** | **3** | **5** | 13 | 1 |

### 2.1 三条红 / 五条 GAP 的性质

| 行 | 内容 | 判断 |
|---|---|---|
| hermes S3 | `no ack for it followed — last line: inbound (subj "C8 threading…")` | **门禁误报**：多 stage 合跑后，"最后一个 inbound"是 s6 的探针，不是 s3 的信。ack 必须绑到 **s3 探针本身**（注入时间之后的第一封） |
| openclaw S1 | `no binding written (see …/openclaw/rc)`，`rc` 内容是 `turn error: URLError <urlopen error [Errno 111] Connection refused>` | **基础设施**：宿主的模型 turn 连不上端点（并发下 3 个宿主的模型调用挤在一起）。后续 5 条 GAP 全是这一条的连带。s1 把它记成 RED 是**归因错误**——按门禁自己的词汇，环境失败是 GAP |
| openclaw S4 | `only 0 binding(s) after the second activation` | 同上连带 |

也就是说：**3 红里 1 条是门禁 bug、2 条是同一个宿主的同一根因**；5 条 GAP 全部挂在 openclaw 那一根因上。
这不是"三个独立缺陷"，把它读成三个缺陷会误导排期。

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
