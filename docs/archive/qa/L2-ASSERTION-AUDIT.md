# L2 断言审查：可信、稳定、有效

对象：`tests/L2/hosts/cases/*.sh`（s1–s8、neg）与 `lib/{assert,ledger}.sh`，共 8 个 case、约 60 个断言点。
目的：L2 是发版前门禁，所以每个断言必须能回答三个问题——

1. **绑条款吗**：它检验的事实，是不是它打印的那个契约条款？
2. **观测面稳吗**：它读的是产品写的结构化记录，还是宿主/模型的自然语言？
3. **能真的变红吗**：产品坏掉时它会不会红？会不会因为读不到东西而静默通过/记 GAP 洗白？

本文件是审查结论 + 已落地的修正 + 仍需决定的事项。**结论先放这里**：整体骨架是好的
（s2/s3/s7/s8 都已按"唯一真相 = SDK ledger"重写过），但有 6 类系统性缺陷会把红洗成绿、
或把绿洗成红，其中 4 类已在本轮修掉（见 §3），2 类需要规则决定（§4）。

---

## 1. 逐 case 判定

| case | 判的条款 | 观测面 | 稳定性 | 结论 |
|---|---|---|---|---|
| s1 activation | C2/C3 + §7.1 字段 | binding.json（产品写）、mode、`mail_rows` | 稳 | 修了 2 处（§3.5/§3.6） |
| s2 arming | C5/C14（armed） | SDK ledger `event: stream` | 稳（唯一真相） | 无需改 |
| s3 delivery | C9（ack）+ 入链 | SDK ledger `inbound` / `ack` | **原先不稳**：`ledger_has ack` 不绑这封信 | 已修（§3.1） |
| s4 multi-address | C1 + C18 | `journey_state`（产品）+ **模型写日志** | **原先不稳**：接受模型转述当 PASS | 已修（§3.2） |
| s5 lifecycle | C12（pause/unbind） | `journey_state` + 工具调用帧 | 稳（有 GAP 归因） | 无需改 |
| s6 threading | C8（M 类）+ C9 前置 | `s6.json`（驱动读宿主） | **半稳**：`acked` 是窗口采样 | 已修标签（§3.3），窗口待改（§4.1） |
| s7 session-gone | C17 | `s7_gone.json`（驱动） | **原先被豁免吃掉** | 已修（§3.4） |
| s8 anchor isolation | C16 | `s8_anchor.json`（驱动读 pysdk edge 记录） | 稳（结构化记录，非模型散文） | 无需改 |
| neg | 反向：坏码不写 binding | binding 目录 | 稳 | 无需改 |

---

## 2. 六类系统性缺陷（这是审查的主体）

| # | 缺陷 | 后果 | 状态 |
|---|---|---|---|
| D1 | **断言不绑定对象**：`ledger_has X ack` 匹配任意 ack 行 | 前一封信的 ack 让本封"通过"；`acked=0` 也能绿 | 已修 |
| D2 | **拿模型散文当证据**：s4 接受"日志里出现 second-address 字样" | 同 commit 一次红一次绿 | 已修（改判 GAP） |
| D3 | **条款挂错**：C9 的 ack 前置打印成 C8 的行，且 S 类宿主也被判 C8 | 门禁输出违反契约适用范围（pi 的"C8 红"） | 已修 |
| D4 | **豁免吃掉硬断言**：`unconfirmed`+签署 ⇒ 整个 s7 跳过，连不需要宿主能力的 acked/reason/root 也不判 | "我们看不见"变成"我们不查" | 已修（拆分） |
| D5 | **读不到就静默**：s1 的 `mail_rows` 缺失时该断言直接消失 | 少一个断言仍然全绿 | 已修（改 GAP） |
| D6 | **计数污染**：SHOULD 级 NOTE 记成 PASS | 绿灯数虚高 | 已修（新增 `note()`） |
| D7 | **夹具伪造默认值**：`root_ok` 被写成 `acked and used and used != victim`（身份断言的别名），`reason` 在 hermes/pi 上硬编码 `""` | "没观测"变成"观测到 false"：s7 的"root 存活"断言在 4 个宿主上**永远不可能独立失败**，而身份不可观测时它会报"root 变了"（一条关于未执行比较的判决） | 已修（见 §3.7） |

**D7 是怎么被发现的**：把 s7 的豁免拆成"宿主无关 / 宿主相关"之后，hermes 立刻从 1 行
`RISK-ACCEPTED` 变成 `1 PASS + 2 RED + 1 RISK-ACCEPTED`。追下去发现那 2 条 RED 是**夹具**制造的
（`reason` 硬编码空串、`root_ok` 是别名），不是产品缺陷 —— 也就是说：**旧的豁免同时掩盖了
一次真实的观测缺失和两条假判决**。这比"红被洗绿"更难发现，因为它在报告里只显示一行"已签风险"。

---

## 3. 本轮落地

### 3.1 s3：ack 必须属于这封信

新增 `lib/ledger.sh::ledger_ack_after_inbound`：只接受**出现在本封 inbound 行之后**、且带计数时
`acked >= 1` 的 ack 行；`acked: 0` 判负。自测：

```text
inbound → ack{acked:1}      → 通过
inbound → ack{acked:0}      → 不通过
无 inbound                  → 不通过
```

同时把红字从"delivered into the session but never acked"（overclaim）改成
"entered the inbound chain but no ack for it followed"。

### 3.2 s4：散文不算证据

`SINGLE_ADDRESS_HOST|second-address|already bound` 之类只在**模型日志**里出现的转述，从 PASS 改为
`gap`："C1 unproven, fixture cannot see the structured answer"。仍接受两种结构化证据：
`{"success": false, …}` + single-address 语义；或 `failed=wake|L3`。

### 3.3 s6：把 ack 前置从 C8 剥离

`CASE="C9 ack (S6 precondition)"`，措辞改为"等待窗口内未观测到投递（acked=…），因此 C8/C17 无对象可判"。
红保留（未 ack 是队列缺陷），但归属改为 C9，且 S 类宿主不再出现 C8 红。`GATE.md` 记
`CLAUSE-LABEL-1`。

### 3.4 s7：把 C17 拆成"宿主无关"与"宿主相关"

| 断言 | 依赖 | 现在怎么判 |
|---|---|---|
| reply 被 ack（不永久 pending） | SDK ledger | **所有宿主都判**（含 `unconfirmed`） |
| 降级记为 `session-gone` | 产品日志/记录 | **所有宿主都判** |
| thread root 存活 | 产品记录 | **所有宿主都判** |
| 哪个 session 接手（`used`） | 宿主探测 | `probe`/`deterministic-thread` 判；`no-session-model` ⇒ N/A；`unconfirmed`+签署 ⇒ RISK-ACCEPTED |

`RISK-ACCEPTED` 的措辞也改了：明确写"上面三条 acked/reason/root 仍受判，只有 session 身份不可观测"，
避免下一次被读成整段豁免。

### 3.5 s1：读不到就记 GAP

`mail_rows` 缺失 ⇒ `gap`（"the plugin loaded" 未被证明），不再静默跳过。

### 3.6 `note()`：观测不计数

`lib/assert.sh` 新增 `note()`：打印 `NOTE` 行、不进 `N_PASS`。`expires_at`（SHOULD）用它。

### 3.7 s7 + 夹具：null 表示"没观测"，false 才表示"观测到错"

- 四个夹具（`hermes.sh`、`pi.sh`、`s7_drive.py`、`deerflow.sh`）不再伪造 `reason`/`root_ok`：
  没做比较就写 `null`；
- `s7_session_gone.sh` 三值解析：`-`（null）⇒ **GAP**（"本夹具没观测"）、`1` ⇒ PASS、`0` ⇒ RED。

这条修完之后，s7 的四条断言各自独立：acked（ledger）、reason（产品 dispatch 行）、root（**需要真做一次
root 比较** —— 目前 dsh/openclaw 的驱动解析得到 reason，但 root 比较仍缺，记 GAP）、identity（宿主探测）。

> 顺带记录了本轮最重要的教训：**豁免（N/A / RISK-ACCEPTED）最容易掩盖的不是"红"，而是"没测"**。
> 一条 `RISK-ACCEPTED` 行会让同一段里的其它断言一起消失，于是谁也不会去问"那几条到底测了吗"。

### 3.8 s7 的 `reason` 与 `root_ok`：从"伪造"变成"真采集/真比较"

- **root 比较**（全部宿主）：读产品自己写的 `meta/{xx}/{safe_mid}.json` 的 `thread_id`，
  取**被回复的原信**与**回信**两条记录比对。两边都缺 ⇒ `null` ⇒ GAP；都读到且相等 ⇒ PASS；
  读到但不相等 ⇒ RED。不再是 session id 的别名。
- **reason**：
  - dsh/openclaw：从产品 dispatch 行的 `"reason"` 解析（已有），现在与 root 比较分开；
  - hermes/deerflow：会话 id 由 thread root 派生 ⇒ 删除会话后下一次投递会重建**同一个** id，
    **不存在 redirect，也就不存在 `session-gone` 记录**。夹具现在显式输出 `reason:"no-redirect-model"`，
    由 case 依 `HOST_SESSION_MODEL=deterministic-thread` 判 `N/A`（契约 §16 C17 适用范围），
    而不是用空串把断言弄成永远红、也不是用豁免把整段吞掉。

**实测（改完立即跑）**

| 行 | 结果 | 说明 |
|---|---|---|
| dsh c17 | `PASS=21 RED=0 GAP=0` | 四条 C17 断言全为真证据：acked / `reason=session-gone`；root 比较 `s7-a@example.com == s7-a@example.com`（绑定到本次两封信并归一化表示）；`used` 换到新会话 |
| hermes c17 | `PASS=14 RED=0 GAP=0` | acked **PASS**；`reason` → **N/A**（派生根，无 redirect 可记，且产品如实记了 `thread-session`）；root **PASS**（产品 dispatch 行的 `threadRoot` 真比较）；identity → RISK-ACCEPTED |
| deerflow l2 | `PASS=15 RED=0 GAP=0` | 修掉我自己引入的假红：s3 的参照线只认 `inbound`，而 deerflow 的投递证据是 `event: dispatch, status: delivered` |
| deerflow c17 | `PASS=19 RED=0 GAP=0` | acked / reason N/A / root **PASS** / 身份 **PASS**（root 派生 id）—— 四条全为真证据 |

> 收口过程中我在自己的修改里制造了 **4 次假红**，每一次都由"断言没绑定对象"或"窗口采样"引起，
> 全部记在上面的规则里：s3 参照线过窄、root 用了 s6 的常量、root 用"最后两条 dispatch"、root 在回信
> 记录落盘前读取。第 5 次是纯实现疏漏（两个 heredoc 少 `re`/`time`，s7_gone.json 变空 ⇒ 夹具 GAP）。
> 它们都不是产品缺陷，但没有一条能靠"读代码"发现 —— 只能跑。

hermes 的 root GAP 追到了**产品面**：pysdk 不写逐封 `meta/{xx}/*.json`，也没有 dispatch 行
（`_local_meta_path` 形状是对的，文件根本不存在）。**已补**：`com/events.py` 新增 `log_dispatch`
（status/reason/threadRoot/sessionId），hermes 与 deerflow 在投递成功后各写一条，并按同一路径写
逐封 meta（`_save_local_meta`，失败不影响投递）。夹具改为从 dispatch 行的 `threadRoot` 取 root
（最后两次投递 = 被回复的信 + 回信），meta 作兜底 —— 于是 root 从 GAP 变成**真 PASS**。

> 这里顺带确认了一个**产品面的差异**：pysdk 的两个适配器（hermes/deerflow）不写 `dispatch` 行
> （tssdk 的 dsh 写，且带 `reason`/`threadRoot`）。所以"记录降级"这条义务在 pysdk 侧只有派生
> session 的宿主可以名正言顺地 N/A；若哪天 hermes 改为可分配会话，它必须先补 dispatch 记录。

---

## 4. 仍需决定（我列了代价，不擅自改）

### 4.1 `[ ]` s6 的 `acked` 采样改成事件驱动

- 现状：驱动在固定窗口内采样 `s6.json` 的 `acked`；实测同 commit `[false,false,false]` / `[true,false,true]`，
  下一次 `[true,true,true]`。
- 方案 A：驱动等"ack 事件出现在 SDK ledger"（事件驱动，最长 N 秒），把"窗口耗尽"与"投递失败"分开，
  前者记 GAP、后者记 C9 红。**代价**：每行多等最多 N 秒，但结论确定。
- 方案 B：保留窗口，但把 C9/C8/C17 在此之前的所有结论标为"采样"并禁用于发版判定。等于 L2 不能用。
- 不做：L2 会继续在同一个 commit 上给出不同结论（这正是你指出的问题）。

### 4.2 `[ ]` C17 的"兜底"要不要变成准入条件

- 现状：`unconfirmed` 宿主可签 `RISK-ACCEPTED`，即"ack 了但可能没落地"被接受。
- 你的立场（我同意）：`不得永久 pending` 是硬规则，妥协说明规则或实现有问题。
- 方案 A（准入条件）：**没有落地信号就不许作为入站目标**——pi/openclaw/hermes 要么宿主侧给确认，
  要么只做出站/激活。`RISK-ACCEPTED` 从门禁消失。**代价**：三个宿主失去入站能力（产品范围变化）。
- 方案 B（不 ack 直到落地）：SDK 在无落地信号时不 ack ⇒ 队列可见 pending + 告警。**代价**：这些宿主上
  邮件可能长期 pending，需要告警与人工处置流程。
- 方案 C（维持分级）：保持现状 + 明确"这些宿主的 C17 记为未证明"。**代价**：就是现在这个状态。
- 我的建议：**A**，理由是它把"未证明"从门禁词汇里删掉，而不是给它一个更好听的名字。

### 4.3 `[ ]` 反向验证（bite test）：每个条款至少一次"故意弄坏"

- 现状：没有任何证据证明某个红**确实会在产品坏掉时出现**。红的存在只被"历史曾经红过"支持。
- 建议：对每个条款做一个 mutant 跑（本地分支：去掉 session-gone 重挂 / 让 ack 早于落地 / 去掉第二地址拒绝），
  断言对应 case 变红，并把这个 mutant 矩阵做成 CI 的 `--mutants` 目标。**代价**：一次性投入，
  但这是"有效"的唯一证据。
- 不做：门禁只能证明"当前没红"，不能证明"坏了会红"。

---

## 5. 规则（写进门禁，评审时按此拒收）

1. 一条断言只挂它检验的条款；跨条款判 = 缺陷（`CLAUSE-LABEL-1`）。
2. 判据只认产品写的结构化记录（SDK ledger / binding / edge 记录 / 驱动的 JSON）；**模型散文永远不是证据**。
3. 读不到证据 ⇒ GAP（夹具缺陷），不是 PASS，也不是 RED。
4. 任何断言必须绑定对象（哪封信、哪个 id、哪次尝试）；"存在某条记录"不算。
5. `N/A` 只用于"义务为空"（契约明文），`RISK-ACCEPTED` 只用于"宿主能力确实不可观测"且必须带签署引用；
   两者都不得吞掉宿主无关的断言。
6. 计数只统计 PASS/RED/GAP；观测（NOTE）不计入。

---

## 6. 已验证 / 未验证

- 已跑：`bash -n` 全量语法；`ledger_ack_after_inbound` 三种输入的行为测试（§3.1）。
- 已跑（本轮）：hermes 的 l2 / c8 / c17 行——
  - l2：`PASS=14 RED=0 GAP=0`（s1 的 composed-profile 断言改为按宿主声明 N/A，不再误记 GAP）；
  - c8：`PASS=12 RED=0 GAP=0`；
  - c17：`PASS=13 RED=0 GAP=2`，S7 四行 = `PASS`(acked) + `GAP`(reason 未采集) + `GAP`(未做 root 比较)
    + `RISK-ACCEPTED`(identity)。**这就是 D4/D7 修复后应有的形态**：不再是 1 行豁免盖住整段。
- 已跑（本轮）：pi 的 l2 行 `PASS=14 RED=0 GAP=0`（s4 改判后不再靠散文）。
- 待做（实现，不是决定）：hermes 的 s7 夹具要真正采集 `reason`（产品 dispatch 行）并做一次真 root 比较，
  这两条 GAP 才会变成 PASS 或 RED。dsh/openclaw 的驱动已解析 reason，但 root 比较同样缺。
- 未做：§4.1/4.2/4.3 三项需要决定的改动。

---

## 7. mutant 矩阵（bite test）——三个条款都咬到了

`tests/L2/mutants/run-mutants.sh`（`--list` / `--only m02`）。每个 mutant 做一次外科式破坏、只跑
应当抓到它的那一行、要求出现预期 RED，然后还原并 `git diff --quiet` 验证干净（还原失败算 mutant 失败）。

| id | 破坏 | 期望 | 实测 |
|---|---|---|---|
| m01 | pysdk 不 ack（`pull_ack([])`） | s3 红 | **RED**：`no ack for it followed … last line: {"event":"ack","ids":1,"acked":0}` |
| m02 | dsh 把降级 `reason` 记成 `new-session` | s7 只红拒绝记录那一条 | **RED**：`the product recorded 'new-session' …`；acked/root/新会话仍 PASS |
| m03 | 第二地址拒绝报成 `success: true` 且无 `failed` 层 | s4 红 | **RED**：`the second-address refusal was reported as SUCCESS — a model would tell the user the bind worked …` |
| m04 | dsh 忽略记录的会话、每次回信都开新会话 | s6 在身份断言上红 | **RED ×2**：`reply created a new host session (9b0b… → d294…)`、`session count grew on a same-thread reply (3 → 4)`；root/新线程/anchor 仍 PASS |
| m05 | dsh 继续重排但不写 `anchor-moved` | s8 在标记断言上红 | **RED ×3**：`no 'anchor-moved' marker`、`marker does not name the abandoned edge`、`marker does not name the foreign anchor`；投递本身仍 PASS |

**五条条款（C9 / C17 / C1 / C8 / C16）各自"坏掉会红"已被观测到**，而且每个 mutant 只把该条款的断言打红、
相邻断言保持绿——这证明它们是**specific** 而非连带失败。

五次跑一共产出**两个门禁缺陷 + 一个已裁定的 scope 边界**：

1. **m02 第一次没咬到** → `s7_drive.py` 的 reason 是"整段日志搜 `session-gone`"，而 `detail` 里也有
   这个词（`— session-gone: <id> not resumable`）。产品停记降级仍然绿。已改为只读 `reason` 字段。
   这是 D1（断言没绑对象）最纯粹的一次实证。
2. **m01 的产品输出**是 `{"event":"ack","ids":1,"acked":0}` —— 一条**零 ack 的 ack 记录**。旧的
   `ledger_has ack` 会判绿；新 helper 因为 `acked=0` 判负。D1 的修复由此端到端成立。
3. **m03 第一次跑（只改 `success`）仍然 PASS** → s4 读的是 `failed=wake`，从不问"拒绝是否被报成失败"。
   已在 §4.7 裁定为 A 并落地：s4 现在解析**该次尝试的信封对象**，`success:true` 一律 RED。
4. **写 m05 时发现 s8 根本没有行在跑**：case 存在、`run-release-gate.sh` 没有排它。已补 C16 行
   （dsh / openclaw / deerflow，stages `s1 s8`）。"一个没人跑的 case"与"没人写的 case"等价。

### 4.7 `[ ]` s4 是否应当同时要求 `success:false`

- 现状：s4 结构化分支接受 `failed=wake`（C18 层）或 `{"success": false}`，但**不强制**"拒绝信封必须是失败信封"。
- 影响：工具把拒绝报成成功时，模型会告诉用户"已绑定两个地址"，s4 不会红。
- 签 A：s4 增加"同一证据里不得出现 `success: true`"（需按"含 second-address 语义的那一行"取值）。
- 签 B：维持现状，把"成功标志"划给 C18/UX，并在 GATE.md 写明。
- 建议：**A**。

---

## 8. 并发执行（一个 gateway，多个宿主）暴露的时间假设

2026-12-01 门禁改成"一个 gateway + 五宿主并发"（`run-matrix.sh --stages-by-host`，并发上限
`L2_CONCURRENCY=3`）。首轮 `--quick`：`PASS=74 RED=0 GAP=0 N/A=4`，约 10 分钟（原来 5 行串行约 1 小时）。

**同一份代码的第二次并发跑**：`PASS=71 RED=1 GAP=2`，失败全部落在 S4：

```text
[dsh] RED S4 multi-address  only 1 binding(s) after the second activation
[dsh] GAP S4 multi-address  reconcile line for 2 bindings not in the log tail
[pi]  GAP S4 multi-address  second address refused in prose but no typed failure envelope was captured
```

三条都不是新缺陷类别，而是同一类的**执行器版本**：s4 假设"第二次 bind 与 reconcile 行在读取时已经就绪"
（串行时总成立），并发下模型 turn 与 gateway 的时序被拉长。处理口径：

| 项 | 结论 |
|---|---|
| `only 1 binding(s)` | 需要**有界等待** `max_bindings >= 2`（现状是一次采样 `journey_state`），或改为向 gateway 查询绑定数（产品状态，而非适配器快照） |
| `reconcile line not in the log tail` | 同上有界等待；GAP 正确（读不到 ≠ 没发生），但不该在并发下常态出现 |
| pi 的 typed 结果缺失 | 并发下模型工具帧更易被截断；这属"证据面不稳定"，要么让适配器把 typed 结果直接落盘（不经过模型日志），要么维持在 GAP 并降低并发 |

**不做的处理**：不把并发上限降到 1 来"修绿"——那等于把串行伪装成并发；也不把 s4 的红改成 GAP。
下一步应当在 s4 里加有界等待 + 让适配器直接落盘第二次 bind 的 typed 结果，然后连续跑两轮并发门禁确认稳定。

### 8.1 s4 的"读不到"改判 GAP（裁定）

三次相同的并发跑里，pi 的 S4 依次表现为：typed 失败信封 → 只有散文 → **什么都没有**。按规则 #3：

- **真正的违规是"第二个 binding 被写了"**（`max_bindings > 1`），这一条保持 **RED**；
- "既没有 typed 信封也没有散文" ⇒ **GAP**（夹具看不到答案），不再报 RED。理由：并发下把"读不到"报成
  "C1 违规"，与把"看不见"洗成"没问题"是同一个错误的反面。

### 8.2 并发门禁的当前形态

| 项 | 值 |
|---|---|
| 调用 | 一次 `run-matrix.sh --sdk all --host "dsh pi openclaw hermes deerflow" --stages-by-host "…"` |
| 网关 | **1 个**（`GW_HTTP_PORT=18440`），5 宿主共享 |
| 并发 | `L2_CONCURRENCY=3`（5 宽会互相饿死，2026-11-29 实测） |
| `--quick`（l2） | `TOTAL PASS=74 RED=0 GAP=0`，约 13 分钟（串行时约 1 小时） |
| 回退 | `--serial` 保留旧的逐行路径，用于定位单个不稳定宿主 |

仍未做：s4 的"第二次 bind + reconcile 行"缺少有界等待（§8 第一条），以及让适配器把第二次 bind 的
typed 结果**自己落盘**（不经模型日志）——这是消除 pi 那条 GAP 的唯一稳定解。
