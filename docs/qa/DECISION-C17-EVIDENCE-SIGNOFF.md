# C17 取证口径：A/B/C 复核 + 待签清单

状态：**方案 C 已于 2026-11-24 由 owner 签署并落地**（依据 `docs/qa/HANDOFF-L2-FIXTURE-CONTINUATION.md` §4.6.1）。
本文件不复审已签的决定，只做三件事：

1. 把 A/B/C 三个方案与代价重述清楚（下一个人不必翻三轮对话）；
2. 用 **2026-11-30 全矩阵实测**（13 行）核对 C 是否仍在正确执行；
3. 把**还没签的那一小段**逐条列成可勾选清单 —— 每一条都写"签这里等于同意什么 / 不签会怎样"。

结论先说：**C17 本身已经没有开着的口子**（probe 两家实测 PASS、unconfirmed 一家按签署记 RISK-ACCEPTED、
no-session-model 一家义务为空）。开着的口子在别处，见 §4：两条 S6(C8) RED 与一条 S4 抖动，
它们**不是** C17，但会被误读成 C17 未闭环。

---

## 1. 三个方案，以及为什么当时选 C

契约 §8.3 的要求是"只有**已投递进 Session** 才 ack"。问题在于三家宿主拿不到"已落进 transcript"的确认：
openclaw 的 200 = cron job 入队、pi 的返回 = 交给 `sendUserMessage()`、hermes 只有 `_gateway_accepted`。
于是同一句话有三种处理方式：

| 方案 | 内容 | 代价 |
|---|---|---|
| **A** 全宿主证明落地 | 改 §8.3 为"必须证明落地才 ack"，六家全部提供 run/session 查询 | pi/openclaw/hermes 的宿主 API 不暴露且上游明确不会开放 ⇒ C17 永远 GAP，M1/M2 出口无法收口；为一条测不了的条款冻结发版 |
| **B** 弱化 ack 语义 | 把 ack 降级为"交给宿主 API 即算投递"，改 §8.3 与 N33 | 实测"ack 而零落地"从**缺陷**变成**合规**，丢信静默化；与 N33、§8.3 直接冲突，等于用口径消灭证据 |
| **C**（已签）按可证性分级 | 只对 `probe` 宿主证明 C17；`unconfirmed` **仍受判**（实测 ack 零落地 = 缺陷）；`admission-only` 在附 E 标注、门禁记 `N/A`；`no-session-model` 义务为空 | 需要逐宿主声明能力 + 一个不会把"看不见"洗成"没问题"的门禁词汇 |

**选 C 的关键在于它没有把"看不见"变成"没问题"**：`unconfirmed` 与 `admission-only` 被拆成两个词 ——
前者仍受判（缺证据记 GAP），后者只在**能力上确实无法**证明时由 owner 书面接受风险，且打印实测值、
既不计绿也不计红。这是 C 能被接受的前提，也是复核时要盯的唯一一条。

签署的落地内容（现在都在库里）：

| 层 | 位置 |
|---|---|
| 契约 | `docs/aimail-host-sse-contract-v2.md` §8.3（可证性取决于宿主）、§16 C17 证明范围、附 E `投递确认` 列 |
| 门禁词汇 | `tests/L2/hosts/lib/assert.sh::na_scope()`、`risk_accepted()`；`GATE.md` 词汇表 |
| s7 分支 | `tests/L2/hosts/cases/s7_session_gone.sh`（`no-session-model` ⇒ N/A；`probe` 缺 `s7_gone.json` ⇒ GAP；`unconfirmed` + 签署引用 ⇒ RISK-ACCEPTED；未知取值 ⇒ GAP） |
| 宿主声明 | `dsh.sh`/`deerflow.sh` = `probe`；`hermes.sh`/`openclaw.sh` = `unconfirmed` + `HOST_RISK_ACCEPTED`；`pi.sh` = `no-session-model` + `HOST_CAN_ALLOCATE_SESSION=0` |

---

## 2. 2026-11-30 全矩阵实测（13 行）

`OUT=/tmp/l2-full bash tests/L2/hosts/run-release-gate.sh`（无 `--quick`）。

| 段 | 行 | PASS | RED | GAP |
|---|---|---|---|---|
| L2 `s1 s2 s3 s4 neg` | ts / dsh | 17 | 0 | 0 |
| L2 | ts / pi | 14 | **1** | 0 |
| L2 | ts / openclaw | 16 | 0 | 0 |
| L2 | py / hermes | 15 | 0 | 0 |
| L2 | py / deerflow | 16 | 0 | 0 |
| C8 `s1 s6` | ts / dsh | 18 | 0 | 0 |
| C8 | ts / openclaw | 10 | **1** | 0 |
| C8 | py / hermes | 13 | 0 | 0 |
| C8 | py / deerflow | 17 | 0 | 0 |
| C8 | ts / pi | 10 | **1** | 0 |
| C17 `s1 s6 s7` | ts / dsh | 22 | 0 | 0 |
| C17 | py / hermes | 13 | 0 | 0 |
| C17 | py / deerflow | 21 | 0 | 0 |

C17 逐条（这是本文件的主体）：

| 宿主 | 声明 | 实测 | 判定 |
|---|---|---|---|
| dsh | `probe` | 4/4 PASS：reply acked；`9ef9… → 7cc9…` 换了新会话；降级记为 `session-gone`；thread root 存活 | **C17 已证** |
| deerflow | `probe` | 4/4 PASS：reply acked；重挂到 root 派生 id `476e…`（lineage by construction）；记 `session-gone`；root 存活 | **C17 已证** |
| hermes | `unconfirmed` + 签署 | `RISK-ACCEPTED`：打印 `acked=True used='' reason=''`（即 ack 了但没有可观测的重新落地） | **按签署处理**，不计绿也不计红 |
| pi | `no-session-model` | `N/A`：会话身份由 CLI 决定，入站无分配/改挂入口 ⇒ 义务为空 | **义务为空** |
| openclaw | `unconfirmed` + 签署 | 不在 C17 行（脚本未排）；若加入则按 hermes 同样走 RISK-ACCEPTED | **未测**，见 §4.2 |

> 与旧文书记载的差异：`GATE.md` 的 `S7-HOOK-1` 写"无宿主实现 `host_s7_session_gone`，s7 报 GAP"。
> 今日实测 dsh / deerflow 的 s7 已产出真实 `s7_gone.json`（钩子在 `tests/L2/hosts/lib/s7_drive.py` 与
> 各宿主 s7 段），因此该行是**历史记录**，不再是现状。改它需要连同 `GATE.md` 的已知项一起改，见 §4.5。

---

## 3. 不需要再签的部分（明确写出来，免得重复讨论）

- **C17 在 dsh / deerflow**：已按"重挂并发 ack、记 `session-gone`、root 存活"四条实测通过，无需签署豁免；
- **C17 在 hermes**：`RISK-ACCEPTED` 引用已写在 `hermes.sh`，门禁打印实测值，无需重复签；
- **C17 在 pi**：义务为空有契约 §16 证明范围支撑（`PI-C8-17-1`），无需重复签。

---

## 4. 待签 / 待定（可勾选）

每一条都是"现在挡在 M1 出口前面、但只能由 owner 或 owner 授权的 QA 决定"的东西。

### 4.1 `[ ]` 复核：C 的前提在这四家里是否仍然成立

- 签 = 确认 dsh/deerflow 仍可 `probe`、hermes/openclaw 仍只能"入队"、pi 仍无分配入口。
- 不签的后果：C17 的 N/A 与 RISK-ACCEPTED 失去依据，门禁只能全按 GAP 记（出口不可达）。
- 证据：§2 表 + 附 E；今天无任何宿主 API 变更。

### 4.2 `[ ]` openclaw 是否纳入 C17 行

- 现状：`run-release-gate.sh` 的 C17 段只排了 dsh / hermes / deerflow，**openclaw 没跑**；但 `openclaw.sh` 里已有 `HOST_RISK_ACCEPTED` 引用。
- 签 A：把 openclaw 加入 C17 行（预期待遇同 hermes：`RISK-ACCEPTED`，打印实测值）。**代价**：一行多跑约 4 分钟，换来"六家里五家有 C17 结论"。
- 签 B：维持不跑，在 `GATE.md` 明写 openclaw 的 C17 **未测**（而不是"没有义务"）。
- 不签的后果：M1 出口清单里 openclaw 的 C17 永远悬着，读表的人会以为它已闭环。

### 4.3 `[ ]` 两条 S6(C8) RED 的归类：`acked=0` 是缺陷还是夹具

- 实测：pi 与 openclaw 的 C8 行都是 `S6 threading — the host did not accept every mail (acked=0); session identity cannot be judged`。
- 这不是 C8 的"分配半条"（那半条在 S 类宿主已按 `HOST_CAN_ALLOCATE_SESSION=0` 豁免），而是 **C9**：三封信没有全部被 ack。
- 签 A：按缺陷处理（P1），在 M1 出口前修 —— 代价是要查 pi/openclaw 的投递路径为何有一封没 ack。
- 签 B：确认这是夹具/环境（例如第二封被网关拒、或日志折叠），记 GAP 并给复现脚本。
- 不签的后果：M1 出口清单"六宿主 L2 全绿"只能对 L2 段成立，C8 段带红进 M2 —— 违反"不允许带着已知红的 L2 进入 M2"的红线。

### 4.4 `[ ]` pi 的 S4（C1）证据强度：接受"模型写的工具结果"吗

- 实测：同一 commit 两次跑，一次 `RED no typed second-address refusal`，一次 `PASS second address rejected (typed tool result: success=false, single-address)`。
- 判据来自 `s4_multiaddr.sh`：优先找结构化 `failed=<layer>`（C1+C18），退化时接受日志里的
  `SINGLE_ADDRESS_HOST|second-address|already bound` 字样（记"paraphrased"），两者都没有就 RED。
- 签 A：接受"paraphrased"作为 C1 证据 ⇒ 该行历史上会出现偶发 RED，需要在 GATE.md 记明"抖动"并给复跑规则。
- 签 B：只认结构化 `failed=wake` ⇒ pi 目前只能记 GAP（C18 层不可见），需要夹具让结构化结果落盘。
- 不签的后果：门禁结论不稳定，同一 commit 两跑两结论。

### 4.5 `[ ]` `GATE.md` 两条过期已知项的处理

- `S7-HOOK-1`（"无宿主实现钩子 ⇒ s7 报 GAP"）：§2 已证 dsh/deerflow 产出真实证据。
- `ACK-1`（"C17 可证性取决于 owner 选 A/B/C"）：C 已签并落地。
- 签 = 授权把这两条改写为"历史记录 + 现状引用§2"；不改的后果是下一个人照着过期条目重报同一件事。

### 4.6 `[ ]` L3 是否以 L2 全矩阵替代

- 现状：`docs/aimail-m1-carrier-migration.md` §5.1 的 `L0 / L2 / L3 全部通过` 一项**保持未勾**。
- 签 A：明确 M1 出口只到 L0+L2，L3 属 M2 验收。
- 签 B：给出 L3 的宿主矩阵与执行窗口，再跑。
- 不签的后果：M1 的"验收通过"无法签发，或者被含糊地当作已通过。

---

## 5. 签完之后门禁怎么变

| 动作 | 门禁变化 |
|---|---|
| 勾 4.1 | 无变化（复核性质） |
| 勾 4.2-A | C17 段 3 行 → 4 行；openclaw 行预期 `RISK-ACCEPTED`，不计绿/红 |
| 勾 4.3-A | 修完 `acked=0` 后 pi/openclaw 的 C8 行转绿；这是唯一能让 C8 段全绿的动作 |
| 勾 4.4-B | pi 的 S4 不再依赖模型措辞；需要夹具输出结构化 `failed=wake` |
| 勾 4.5 | 仅文档；`GATE.md` 已知项从"待办"变"历史" |
| 勾 4.6-A | §5.1 第二项可勾（L3 移出 M1 范围） |

## 6. 不算绿的东西（一并列出，避免下一轮误读）

- **L3**：未跑；
- **C8 段**：pi / openclaw 各 1 RED（`acked=0`，§4.3）；
- **L2 段 pi**：全矩阵那轮 1 RED（§4.4 抖动），复跑 15/0 —— **不以复跑覆盖首轮结论**，两次都记；
- **openclaw 的 C17**：未测（§4.2）；
- **适配器仍未调用内核的 `session-gone` 决策**：内核侧已就位（`df1dfa1f`），接线属 M2（台账已单列）。
