# M1 里程碑：目标、方案与当前卡点（完整上下文）

发版前置条件一句话：**重构后的 SDK（tssdk + pysdk）必须通过 5 个真实宿主的 L2 门禁（0 RED + 0 GAP）才能发版**。当前卡在这里。

---

## 1. M1 里程碑是什么

**M1 = carrier replacement（载体替换）**：把「契约的实现」从 Python/TS SDK 搬进 Rust 内核，SDK 退化为薄桥。

- **契约的唯一实现是 Rust 内核**（`rust/crates/aimail-*`）：连接状态机、入站预处理、账本措辞、地址绑定语义、claim 校验配合、存储落盘。
- **SDK（tssdk / pysdk）只做三件事**：宿主适配（初始化、工具注册、钩子）、把内核能力暴露给宿主、把宿主的决定记录回去。
- **网关（aimail-gateway，独立仓库，L2 固定 v1.0.23）**：投递、单槽位、anchor/claim 鉴权、SSE 推送。

**验收为什么用 5 个真实宿主**：py 与 ts 两套 SDK 必须各自在真实宿主里跑通，否则「SDK 变薄」只是纸面结论。宿主清单：
| 宿主 | SDK | 形态 | 地址模型 |
|---|---|---|---|
| pi | ts | 一次性 `pi -p` 或常驻 `pi --mode rpc` | 单地址 |
| openclaw | ts | embedded agent（无 gateway during turns） | 多地址 |
| dsh | ts | 宿主 mux + python 驱动 `dsh_activate.py` | 多地址 |
| hermes | py | hermes 插件 + profile 路由 | 多地址 |
| deerflow | py | deerflow 插件 + 驱动 `deerflow_drive.py` | 多地址 |

---

## 2. 重构定下的架构不变量（重要，判定要以它为准）

1. **一个 `gw_url` + 它的地址集 ⇒ 一个 poll 服务**；多个网关 ⇒ 多个服务。这个关系由**宿主侧维护**。
2. **内核只拥有那条 SSE-poll 连接的状态机 + 入站预处理 + 记录**；**deliver / session 映射的决策在宿主**。
3. **client id 是进程事实**（内核 `static ID: OnceLock`，`http.rs:109`），同进程内所有流共享；不同进程必然不同。
4. **pull 服务挂在宿主主进程**，随进程存活；不能随 turn/session 起停。
5. **日志只有两个原生流**：
   - pre-addr：`<home>/systems/<sid>/<addr>/agentmail.log`（地址级：inbound/dispatch/ack）
   - pre-system：`<home>/logs/aimail-<asid>.log`（系统级：单地址拒绝、`slot-occupied`、`pull-armed`、初始化）
   两者的记录**都由生产者写结构化 JSON 行**，含 `src: kernel|sdk`。
6. **L2 判据只读这两个原生日志**（夹具可导出同名副本，但不允许读派生文件、CLI 输出、模型散文）。
7. **session 是抽象 id**：openclaw 里是 sessionKey（含地址），pi 里是它自己的对话标识；映射规则由 SDK 的决策模型统一，宿主只提供钩子。

---

## 3. 已完成的重构成果（都已提交、L0 绿）

| 类别 | 内容 |
|---|---|
| 决策模型 | `core/mapping.ts`（97 行）+ `v2/mapping.py`（58 行）同形实现，各 6 条文量：direct → followup → anchor-moved → new → last → no-session-reachable |
| 宿主钩子 | pi（单地址，`last-fallback` 兜底，成功即返回 id）+ openclaw（多地址，sessionKey 含地址、可建可 resume）；dsh 已有等价链（`deliverTo`/`deliverFresh`/`allowCreate`） |
| 投递修复 | claim 双重哈希（导致 403 `anchor_mismatch`）、ts `home` 指错目录（导致每封 skip）、skip 后死循环（`Step::Idle`）—— 这三条把 deerflow 从 13/1/4 拉到 26/0/1、pi 从 11/2/3 拉到 17/0/2 |
| SSE | 去掉客户端 20 s 自轮换，`STREAM_LIFE_MS` 330 s（网关 `life_s=300` 先关），新增线级测试钉住 |
| pull 常驻 | pi 删除 `session_shutdown` 里的 stop；热加改为交接（先开新流再停旧的）；`HOST_PULL_SCOPE=continuous` |
| 日志规整 | 内核 `<home>/logs/aimail-<asid>.log`（单地址拒绝、`slot-occupied`）；SDK 同流写 `{"src":"sdk","event":"pull-armed"}` |
| 判据收敛 | `lib/ledger.sh` 单点解析原生文件；S6/S7/S8 冗余检测移除（session 映射已由决策模型定义）；S9 第二客户端默认关闭（它会抢走 slot 制造假故障） |
| 耗时 | `run-with-ports.sh`（端口自愈）；`phases.txt` 全链路打点；`slot_ack_wait` 300→60 s；dsh `TURN_GAP` 100→30、`TURN_ABSENCE` 120→60 |

---

## 4. 当前门禁状态（最近一次完整五台跑，13:41Z，`/tmp/l2-all13.log`）

```
PASS=74  RED=0  GAP=4  N/A=4      VERDICT: FAIL（GAP 不算过）
[dsh]      GAP  S3 delivery      journey never reached the mail stage
[dsh]      GAP  S9 single slot   the live session never armed the pull
[pi]       GAP  S9 single slot   first client did not ack, no refusal observed
[openclaw] GAP  S9 single slot   first client did not ack, no refusal observed
hermes / deerflow: 0 RED / 0 GAP
```

- **RED 已清零**（此前最高 11 条）
- 4 条 GAP 归成两组：**dsh 的 live 阶段没起来**（S3/S9 同源）、**pi/openclaw 的 S9 注入邮件没人 ack**
- 单台耗时：hermes 46 s、deerflow 11 s、pi ~190 s、openclaw ~360 s、dsh 643 s（其中 423 s 是等 `ready` 标记的空转，已加容器消失即 break，未复测）

---

## 5. 为什么卡住（诚实归因）

1. **测量工具与产品边界没有一次划清**：S9 先后用了「伪造 client id」（违反 C1.8）、「真实第二进程」（抢走 slot）、「默认跳过」（保住但不再测槽位），三次改动之间没有固定口径。结果是「只有 pi 有问题」→「网关未互斥」→「夹具自己制造故障」三段结论互相推翻。
2. **我自己在两轮之间持续改夹具**（阈值、导出路径、判定文案），导致每轮测的是不同版本，结果不可比 —— 这是「结果没规律」的主因。
3. **真实随机性只有一处**：模型是否派发工具（同 prompt 有时 6 s 成功、有时 96 s、有时不派发），它让 S1/S3/S4 时红时绿。
4. **夹具竞态**：单网关 + 5 宿主 + 单 SMTP sink，`apply` 用 flock 串行；固定等待阈值（60 s ack、30 s turn gap）在负载下时够时不够。

---

## 6. 解决方案（三步，每步有独立验收）

### 第 0 步：把测量钉死（1 轮，不改代码）
冻结夹具，同一条命令连跑 3 次，输出每个用例的稳定率（3/3、2/3、1/3）与单台耗时区间。
**验收**：能明确回答「哪条是模型随机、哪条是夹具竞态、哪条是真缺陷」。
（这项已起跑：`/tmp/rep1.log`…`rep3.log`）

### 第 1 步：清掉 4 条 GAP
- **dsh 两条**：查 `$WORK/dsh/{ready, host-live.log, phases.txt}` —— `ready` 是否产生、live 容器是否早退。一条证据链即可定位。
- **pi/openclaw 的 S9**：查 `s9_slot.json` + `agentmail.log` 中该邮件是否有 `inbound`：
  - 无 `inbound` ⇒ 邮件没被 pull 到（poll/网关侧）
  - 有 `inbound` 无 `ack` ⇒ 宿主 `deliver*` 返回非 ok（投递侧）
**验收**：五台 0 RED + 0 GAP。

### 第 2 步：压缩耗时（目标 2）
- 复测 dsh 是否 643 → ~220 s（`6b672cd1` 的 break 是否生效）
- openclaw 阶段内 gateway 重启（44 s）改为复用
- S1/S4 合并进同一 live 会话（省一次 docker run + install）
**验收**：一波总墙钟 ≤ 8 分钟，且 `phases.txt` 里无 >30 s 的 `turn_end→turn_start` 空档。

### 第 3 步（可选，发版后）：删 `aimail-route`
`address::decide` 只被 conformance 调用，539 行；删除后 `ts-core`/`py-core` 基线降回，`DeliveryRoute` 改事实字段，ABI 抬到 1.20。

---

## 7. 需要 owner 决策的三点

1. **S9 的槽位语义归属**：单槽位互斥由网关负责（`aimail-gateway` 仓库，当前 pin v1.0.23）。若确认网关未对「不同 client id 抢同一 key」返回 409，这属于网关侧缺陷，需要网关发版 + 抬 pin；否则 L2 的 S9 只能考核「宿主的单一 poll 服务持续收信」。
2. **`B` 门禁粒度**：是否接受「5 台一波」改为「ts 三台 + py 两台分两波」以降低相互干扰（当前 5 并发会互相拖慢、放大竞态）。
3. **模型随机性容忍度**：S1/S3/S4 是否允许「预算内重试成功即算过」（当前已是此语义，需确认）。

---

## 8. 关键文件地图

```
tests/L2/hosts/run-with-ports.sh      跑测入口（端口自愈、清理残留）
tests/L2/hosts/run-release-gate.sh    stage map：s1 s2 s3 s4 neg s9
tests/L2/hosts/lib/ledger.sh          判据读取（原生文件单点解析）
tests/L2/hosts/lib/slot.sh            S9：arm 前置、注入、ack 窗口、第二客户端开关
tests/L2/hosts/hosts/*.sh             五个宿主适配器（钩子、导出、打点）
tssdk/packages/agent-aimail/src/core/mapping.ts + python/aimail/v2/mapping.py   决策模型（同形）
tssdk/packages/agent-aimail/src/{pi,openclaw}/mapping-hooks.ts                  宿主钩子
rust/crates/aimail-transport/src/service.rs   poll/ack/claim/slot 记录
rust/crates/aimail-tools/src/lifecycle.rs     地址绑定、单地址拒绝
```

更细的「已踩过的坑」与逐项待查清单见 `docs/aimail-l2-handoff.md`。
