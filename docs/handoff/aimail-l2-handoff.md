# M1 重构交接文档（单份，含目标 / 方案 / 现状 / 坑 / 索引）

最后更新：2026-12-05，对应提交 `216ee279`（本文档自身提交另计）
判定口径（owner 已定）：**0 RED + 0 GAP 才算通过；GAP 不算通过。**

---

## 1. 目标与发版条件

**M1 = carrier replacement（载体替换）**：契约的唯一实现搬进 Rust 内核，`tssdk` / `pysdk` 退化为薄桥。

**发版条件**：重构后的两套 SDK 各自在 **5 个真实宿主**上通过 L2 门禁，即 **0 RED + 0 GAP**；同时**跑测过程中无干等空耗**（不允许「等一个不会到来的条件直到上限」）。

唯一跑测命令：

```bash
cd /home/ubuntu/aimail
L2_CONCURRENCY=5 bash tests/L2/hosts/run-with-ports.sh --attempts 3 > /tmp/l2-run.log 2>&1 &
grep -aE "L2/L3 matrix|VERDICT" /tmp/l2-run.log
grep -aE "^(dsh|pi|openclaw|hermes|deerflow) +PASS=" /tmp/l2-run.log
grep -aE "^\[[a-z]+\] (RED|GAP)" /tmp/l2-run.log
```

`run-with-ports.sh` 负责清残留进程/容器、挑空闲端口、起网关、探活、`Address in use` 时换端口重试（实测 41640/42140/42540 必失败，不要手写固定端口）。

宿主与 SDK 归属：

| 宿主 | SDK | 形态 | 地址模型 |
|---|---|---|---|
| pi | ts | 一次性 `pi -p` 或常驻 `pi --mode rpc` | 单地址 |
| openclaw | ts | embedded agent（turn 期间无 gateway） | 多地址 |
| dsh | ts | 宿主 mux + python 驱动 `dsh_activate.py` | 多地址 |
| hermes | py | hermes 插件 + profile 路由 | 多地址 |
| deerflow | py | deerflow 插件 + `deerflow_drive.py` | 多地址 |

---

## 2. 七条架构不变量（判定对错以它为准）

1. **一个 `gw_url` + 它的地址集 ⇒ 一个 poll 服务**；多网关 ⇒ 多服务；这个关系由**宿主侧**维护。
2. **内核只拥有那条 SSE-poll 连接的状态机 + 入站预处理 + 记录**；**deliver / session 映射的决策在宿主**。
3. **client id 是进程事实**：`rust/crates/aimail-transport/src/http.rs:109` 的 `static ID: OnceLock<String>`，同进程所有流共享；不同进程必然不同（C1.8）。
4. **pull 服务挂宿主主进程**，随进程存活；不随 turn / session 起停。
5. **只有两个原生日志流**：
   - pre-addr：`<home>/systems/<sid>/<addr>/agentmail.log`（地址级：inbound / dispatch / ack）
   - pre-system：`<home>/logs/aimail-<asid>.log`（系统级：单地址拒绝、`slot-occupied`、`pull-armed`、初始化）
   两者都由生产者写**结构化 JSON 行**，带 `src: kernel | sdk`。
6. **L2 判据只读这两个原生日志**（可导出同名副本到 `$out`，但不得读派生文件、CLI 输出或模型散文）。
7. **session 是抽象 id**：openclaw 的 sessionKey（含地址）、pi 的对话标识；映射规则由 SDK 决策模型统一，宿主只实现钩子。

---

## 3. 重构已交付的内容（均已提交，L0 绿）

| 类别 | 内容 |
|---|---|
| 决策模型 | `tssdk/.../core/mapping.ts`（97 行）+ `python/aimail/v2/mapping.py`（58 行）同形：direct → followup → anchor-moved → new → last → no-session-reachable，各 6 条文量 |
| 宿主钩子 | pi（单地址，兜底 `last-fallback`，成功即返回 id/随机 token）、openclaw（多地址，sessionKey 含地址，可 resume 可 create）；dsh 已有等价链（`deliverTo` / `deliverFresh` / `allowCreate`） |
| 投递根因修复 | claim 双重哈希（403 `anchor_mismatch`）、ts `home` 指错目录（每封 skip）、skip 后死循环（`Step::Idle`）。效果：deerflow 13/1/4 → 26/0/1，pi 11/2/3 → 17/0/2 |
| SSE | 去掉 20 s 客户端自轮换，`STREAM_LIFE_MS` 330 s（网关 `life_s=300` 先关），线级测试钉住 |
| pull 常驻 | pi 删除 `session_shutdown` 的 stop；热加改「先开新流再停旧的」；`HOST_PULL_SCOPE=continuous` |
| 日志规整 | 内核：单地址拒绝（`lifecycle.rs:454`）、`slot-occupied`（`service.rs:1837` + `write_system_log`）；SDK：`{"src":"sdk","event":"pull-armed"}`（`core/log.ts` 的 `appendSystemLog`，`poll-entry.ts` 调用） |
| 判据收敛 | `lib/ledger.sh` 单点解析原生文件（`_native_ledger`）；S6/S7/S8 冗余检测删除（session 映射已由决策模型定义）；S9 第二客户端默认关闭（`L2_SLOT_SECOND=0`，它会抢槽制造假故障） |
| 耗时 | 端口自愈 `run-with-ports.sh`；原生 `phases.txt` 全链路打点；`slot_ack_wait` 300→60 s；dsh `TURN_GAP` 100→30、`TURN_ABSENCE` 120→60；dsh `ready` 等待改为容器消失即 break |

---

## 4. 当前门禁状态（最近一次完整五台跑，13:41Z，`/tmp/l2-all13.log`）

```
PASS=74  RED=0  GAP=4  N/A=4        VERDICT: FAIL（GAP 不算过）
[dsh]      GAP  S3 delivery      journey never reached the mail stage
[dsh]      GAP  S9 single slot   the live session never armed the pull (no event:stream)
[pi]       GAP  S9 single slot   first client did not ack, no refusal observed
[openclaw] GAP  S9 single slot   first client did not ack, no refusal observed
hermes / deerflow: 0 RED / 0 GAP
```

**RED 已从历史最高 11 条清到 0**；剩 4 条 GAP 归两组：dsh 的 live 阶段没起来（S3/S9 同源）、pi/openclaw 的 S9 注入邮件没人 ack。

单台耗时（`$WORK/<host>/phases.txt` 实算）：

| 宿主 | 跨度 | 最大空档 |
|---|---|---|
| dsh | 643 s | 423 s `turn_end→turn_start`（等 `ready` 标记；已加容器消失即 break，**未复测**） |
| openclaw | ~360 s | 215 s（模型单轮真实耗时） |
| pi | ~186–225 s | 97 s（模型单轮） |
| hermes | ~46 s | 29 s |
| deerflow | ~11 s | 6 s |

一次五台并发总墙钟约 **12–15 分钟**（含构建）。

---

## 5. 卡住的真实原因（诚实归因）

1. **S9 的测量口径被改了三版**：伪造 client id（违反不变量 3）→ 真实第二进程（抢走 slot，制造假故障）→ 默认跳过。三版之间结论互相推翻，浪费多轮。
2. **我在两轮之间持续改夹具**（阈值、导出路径、判定文案），每轮测的是不同版本，横向不可比 —— 这是「结果没规律」的主因。
3. **真实随机性只有一处**：模型是否派发工具（同 prompt 有时 6 s 成功、有时 96 s、有时完全不派发），导致 S1/S3/S4 时红时绿。
4. **夹具竞态**：单网关 + 5 宿主 + 单 SMTP sink，`apply` 用 flock 串行；固定阈值（60 s ack、30 s turn gap）在负载下时够时不够。

---

## 6. 三步方案（每步独立验收）

### 第 0 步：把测量钉死（不改代码）
冻结夹具，同一命令连跑 3 次，得到每个用例的稳定率（3/3、2/3、1/3）与单台耗时区间。
**已有进行中的产物**：`/tmp/rep1.log`、`/tmp/rep2.log`、`/tmp/rep3.log`（driver `/tmp/rep-driver.log`，13:48Z 启动，可能仍在跑或已完成）。
**验收**：能明确区分「模型随机 / 夹具竞态 / 真缺陷」。

### 第 1 步：清掉 4 条 GAP
- **dsh（S3 + S9）**：读 `$WORK/dsh/{ready, host-live.log, phases.txt, s9_inject.log}` —— `ready` 是否产生、live 容器是否早退、`pull-armed` 是否出现。两条同源，一条证据链即可定位。
- **pi / openclaw（S9）**：读 `$WORK/<host>/s9_slot.json` + `agentmail.log`：
  - 该邮件**无 `inbound`** ⇒ 没被 pull 到（poll / 网关侧）
  - **有 `inbound` 无 `ack`** ⇒ 宿主 `deliver*` 返回非 ok（投递侧）
**验收**：五台 0 RED + 0 GAP。

### 第 2 步：压缩耗时（目标「无干等」）
- 复测 dsh 是否 643 → ~220 s（`6b672cd1` 生效与否）
- openclaw 阶段内 gateway 重启（44 s）改为复用
- S1/S4 合并进同一 live 会话（省一次 docker run + install）
**验收**：总墙钟 ≤ 8 分钟，且 `phases.txt` 无 > 30 s 的 `turn_end→turn_start` 空档。

### 第 3 步（发版后可选）：删 `aimail-route`
`address::decide` 只被 conformance 调用（539 行）；删除后 `ts-core` / `py-core` 基线降回，`DeliveryRoute` 改事实字段，ABI 抬到 1.20。注意近期因 mapping 搬进 SDK 抬过两次基线（`eb4a571b`、`01fc2f28`），届时**必须降回**。

---

## 7. 需要 owner 决策的三点

1. **S9 槽位语义归属**：单槽位互斥属网关（`aimail-gateway` 仓库，当前 pin v1.0.23）。若确认网关对「不同 client id 抢同一 key」不返回 409，这属网关缺陷，须网关发版 + 抬 pin；否则 L2 的 S9 只能考核「宿主单一 poll 服务持续收信」。
2. **门禁粒度**：5 台一波 vs ts 三台 + py 两台分两波（后者竞态更小、更易定位）。
3. **模型随机性容忍度**：S1/S3/S4 是否按「预算内重试成功即算过」判（当前实现即此语义）。

---

## 8. 已踩过的十个坑（务必不要再犯）

1. **不要在 `docker run ... -lc '...'` 的 heredoc 里插 shell 行** —— 会插进 python 块导致 `IndentationError`，探针根本没发出（曾让 S3 白红一轮）。
2. **不要在适配器顶层引用 `$out`** —— `set -u` 令 sourcing 直接失败，该宿主零判定行（曾出现 `PASS=14` 只剩 pi）。改完必须 `bash -c 'set -u; source <adapter>'` 自检。
3. **`grep -c ... || echo 0` 会输出两行** → `[ "$a" -gt "$b" ]` 报 `[: 0`；要用 `| head -1`。
4. **读不存在的路径恒为 0 ⇒ 假阴性**（曾据此错误结论「网关单槽位失效」）。判定前先确认文件存在，否则写 `unknown`。
5. **不要伪造 client id**（违反不变量 3），手编 id 等于伪造进程，测不出任何东西。
6. **不要默认用「第二个真实进程」测槽位** —— 它会抢走 slot，第一进程必然停止投递；需显式 `L2_SLOT_SECOND=1`。
7. **改 `.so` / `.node` 后必须重建再跑**：`cd rust && cargo build -p aimail-py -p aimail-node && cp target/debug/lib_core.so ../python/aimail/_core.abi3.so && cd ../tssdk && pnpm build`；否则跑的是旧内核（曾据此误判 S9）。
8. **杀跑测必须按进程组**：`kill -KILL -- -<pgid>`，并清容器；只看父进程会留下 `run-matrix.sh` / `smtp_sink.py` 孤儿继续跑。
9. **端口会被残留占住**：用 `run-with-ports.sh`，不要手写固定端口。
10. **`phases.txt` 只有 `turn_*` 时先别改代码** —— 先确认该阶段是否真的被执行（`_pi_delivery` 曾整段没进来）。

---

## 9. 仓库状态

- HEAD：`216ee279`（本文档提交另计）；工作树应保持干净
- **不要提交**：`handoff.md`（根目录临时文件）、`python/aimail/resources/`、`tests/evidence/l2/*`（跑测产物）
- 提交前必须 `bash tests/L0/run.sh` → `PASS — all gates green`（用 `grep -c` 校验，`grep -q "PASS"` 会漏掉 "FAIL"）
- `check-core-boundary` 近两次因 mapping 搬进 SDK 上抬，理由已写进对应提交；删 `aimail-route` 时必须降回
- 未完成的重构：删 `aimail-route`、`DeliveryRoute` 改事实字段、ABI 1.20

---

## 10. 必读文档索引（按顺序读，不要从 M1 开始）

**为什么**：M1 的所有判定都能追溯到更早的规划；不读它们就会把「契约已定的规则」当可协商的实现细节，反复改夹具（§8 的坑大多由此而来）。

**第一步 · 建立判断标准**
`docs/aimail-core-master-plan.md`（顶层设计）→ `docs/aimail-core-acceptance.md`（验收总纲：什么算过、什么不做）→ `docs/aimail-protocol-spec.md`（术语与字段最终定义）→ `docs/aimail-host-sse-contract-v2.md`（流 / ack / anchor / 单槽位 / C15-C17 的规范来源）

**第二步 · 谁该实现什么**
`docs/aimail-core-rust-design.md`（含 §6.0 分组不变量 = 本文件不变量 1）→ `docs/aimail-core-rust-inventory.md`（哪些代码应下沉，也是删 `aimail-route` 的依据）→ `docs/aimail-m1-carrier-migration.md`（M1 详细设计）→ `docs/aimail-m1-remediation.md`（原始任务书）→ `docs/aimail-m1-freeze.md`（哪些改动被接受、逐条对 diff）

**第三步 · 夹具为何长成现在这样**
`docs/v2-gap-and-implementation-plan.md`（L2 用例由来）→ `docs/pysdk-v2-sse-refactor-plan.md`（py：去 CLI、去 push、插件内 SSE）→ `docs/tssdk-sse-unification-plan.md`（ts 单入口 `core/poll-entry.ts` 的由来）→ `docs/TSSDK-L2-FIX-PLAN.md`（tssdk × gateway 的 L2 修复计划）

**第四步 · 按宿主查**
`docs/pi-host-integration-plan.md`（pi）、`docs/dsh-mail-architecture-v2.md` + `docs/dsh-sse-bridge-revision-plan.md`（dsh）、`docs/hermes-multiplex-v2-refactor-plan.md` + `docs/hermes-aimail-session-routing-plan.md`（hermes）、`docs/deerflow-single-sse-multi-address-plan.md`（deerflow）、`docs/host-capability-matrix.md`（五宿主能力矩阵：单/多地址、ack 语义）

**第五步 · 做法与经验**
`docs/agent-adapter-playbook_zh.md`（适配点清单）、`docs/agent-host-integration-playbook.md`（新宿主对接判定清单）、`docs/v2-l2l3-test-handoff.md`（L2/L3 测试交接）

**已失效，不可作为依据**
`docs/tssdk-v2-revision-plan.md`（首行注明被合并取代）、`docs/aimail-resident-pull-fix-plan.md`（结论已被本文件与代码覆盖）

---

## 11. 接手第一步（照做即可）

```bash
cd /home/ubuntu/aimail
git log --oneline -1                      # 确认 HEAD
bash tests/L0/run.sh | tail -2            # 确认 L0 绿
ls -l /tmp/rep*.log 2>/dev/null           # 若重复性测试已完成，先读这三份
L2_CONCURRENCY=5 bash tests/L2/hosts/run-with-ports.sh --attempts 3 > /tmp/l2-new.log 2>&1 &
# 等待期间：读 §10 第一、二步文档；跑完后按 §6 第 1 步处理两条根因
```
