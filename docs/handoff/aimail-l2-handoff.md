# M1 重构交接文档（单份，含目标 / 方案 / 现状 / 坑 / 索引）

最后更新：2026-12-05（第二轮收尾），对应提交 `4cc78aa3`（夹具）+ `b100d89c`（L0/store）；本文档自身提交另计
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

## 4. 当前门禁状态（2026-12-05 收尾，五台并发 + 网关级 lease）

```
PASS=86  RED=0  GAP=0  N/A=4        VERDICT: PASS
dsh 17 / pi 15 / openclaw 16 / hermes 15 / deerflow 16 / gw 7
[gw] C15 lease C1.1/C1.3/C1.4/C1.5/C1.7 全 PASS（poll TTL 120 s / stream 600 s）
```

发版条件（0 RED + 0 GAP）**已满足**；L0 `PASS — all gates green`（remote，umask 002）。
证据：`/tmp/l2-run-41440/{matrix.log,lease/lease.json}`（2026-12-05 23:19–23:37，`/tmp/l2-final3.log`）；同一命令在 22:49 的那轮也得到 `PASS=86 RED=0 GAP=0`（`/tmp/l2-final2.log`）。

单台耗时（`$WORK/<host>/phases.txt` 实算，本轮）：

| 宿主 | 跨度 | 最大空档 | 空档是什么 |
|---|---|---|---|
| openclaw | 358 s | 213 s | 模型单轮真实耗时 |
| dsh | 317 s | 120 s | negative 阶段的一个 no-dispatch 模型轮（120 s 上限）；主 journey 的重启+S3+S9 已不再等死容器 |
| pi | 134 s | 96 s | 模型单轮真实耗时 |
| hermes | 46 s | 31 s | 模型单轮 |
| deerflow | 11 s | 6 s | |

一次五台并发总墙钟约 **18 分钟**：矩阵约 11 分钟 + 网关级 lease 约 7 分钟（其中 C1.7 必须等 600 s stream TTL，属契约时间，不是空耗）。

> 2026-12-06 review 后复跑：dsh/pi/hermes/deerflow 全 PASS；openclaw 首轮 S1 出现模型传参为空
> （`CODE_INVALID: code and email_address are required`），单独复跑 `PASS=16 RED=0 GAP=0`。这是模型
> 传参随机性，不是 review 删代码（插件已加载、15 工具在）。

## 5. 4 条 GAP 的真实根因（已修，全部是夹具）

产品侧这四条一条都不是缺陷：取证时邮件都已经投递并被 ack，只是夹具没看见/没等到。

1. **dsh S3 + S9（同源）**：`ready` 等待循环把第一次 `docker inspect` 失败当成“容器已死”。
   `docker run ... &` 注册名字有延迟，于是父进程跳过注入、在 t≈0 就跑了 s9（`armed=false`），
   而 `ready` 到 +159 s 才出现。修：与 ledger watcher 相同的 30 s 宽限，只有“见过再消失”才算死。
   同一段还有个重启缺陷：`pkill` 杀掉旧 `dsh web` 后固定 `sleep 3` 就起新的，旧进程还没退干净，
   新进程 `EADDRINUSE` 直接退出 ⇒ journey 里**根本没有 web 进程**。修：按 pid/进程组停、等端口可绑、
   以新 URL 出现（不是固定 20 s）作为 ready。
2. **pi S9**：s9 邮件在 +3 s 已投递并 ack，但 live 会话的账本从头到尾没被采集
   （`ledger_watch_start` 对第二个容器直接 return，`_pi_live_stop` 又先删容器再 flatten）。
   修：重绑 watcher、以 live 日志自己的 `pull armed` 作就绪、删除容器前 flatten。
3. **openclaw S9**：容器在 `journey_end` 就退出，1 秒后注入的邮件没有任何 puller。
   修：照 dsh 的 `s9_go`/`s9_done` 握手，让容器（和它的 gateway pull）活到检查结束。
4. **slot.sh 的 sentinel 自己抢槽**：sentinel 用一次性 client id 开流“证明有人持槽”，
   宿主恰在重连窗口时它会**自己赢下槽位**，之后的 409 指向 sentinel 自己；
   宿主重连被拒、注入的邮件永远不到，检查把要观察的对象自己破坏了（与坑 6 同型）。
   修：删掉 kick/sentinel；`L2_SLOT_SECOND=0` 时 s9 只判 C15 前半条（持有者持续 ack），
   C1.1 的 409 由网关级 `lease-conformance.sh` 判（两个客户端都由 harness 掌握）。

## 6. 三步方案（第 1 步已完成）

### 第 0 步：把测量钉死（已完成）
冻结夹具后重复跑，结论：4 条 GAP 稳定复现、`RED=0` 稳定；真实随机性只在“模型是否派发工具”。

### 第 1 步：清掉 4 条 GAP（已完成 ✅）
见 §5。五台 + 网关级 lease 一次跑完：`PASS=86 RED=0 GAP=0`。

### 第 2 步：压缩耗时（部分完成）
- dsh 643 → 551 s；423 s 的“等一个已死容器”空档已消除（`ready` 宽限 + URL 就绪 + 直接 s9）。
- 仍未做：openclaw 阶段内 gateway 重启复用；S1/S4 合并进同一 live 会话。
- 注意：C1.7 的 600 s TTL 是契约时间，不能算“干等”。

### 第 3 步（发版后可选）：删 `aimail-route`
不变。`address::decide` 只被 conformance 调用（539 行）；删除后 `ts-core` / `py-core` 基线降回，
`DeliveryRoute` 改事实字段，ABI 抬到 1.20。届时必须把两次上抬（`eb4a571b`、`01fc2f28`）降回。

## 7. 需要 owner 决策的三点

1. **S9 槽位语义归属（已按网关级口径落实，需 owner 确认）**：宿主旅程内**不再**出示第二客户端；
   409 由网关级 `lease-conformance.sh` 判（C1.1/C1.3/C1.4/C1.5/C1.7 全 PASS），
   宿主只判“单一 poll 服务持续收信”。理由：真实第二进程会抢槽，sentinel 也会（§5.4）。
   若 owner 要求“宿主旅程内必须 409”，需要另设计一个**不会赢槽**的第二客户端（例如复用网关侧
   已持有的 client id 或只读探测），这不是再加一个 sentinel 能解决的。
2. **门禁粒度**：五台一波（`L2_CONCURRENCY=5`）本轮已跑通，建议保持；需要定位单台时用
   `--only <host>` + `run-matrix.sh --stages` 缩小。
3. **模型随机性容忍度**：沿用“预算内重试成功即算过”。本轮 S4 的第二次 bind 出现过
   `turn_no_dispatch`，靠适配器重试（44 s）通过；不要把“一次 no_dispatch”记成产品红。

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

- HEAD：`4cc78aa3`（夹具）+ `b100d89c`（L0/store）；本文档提交另计；工作树应保持干净
- **不要提交**：`handoff.md`（根目录临时文件）、`python/aimail/resources/`、`tests/evidence/l2/*`（跑测产物）
- 提交前必须 `bash tests/L0/run.sh` → `PASS — all gates green`（用 `grep -c` 校验，`grep -q "PASS"` 会漏掉 "FAIL"）
- `check-core-boundary` 近两次因 mapping 搬进 SDK 上抬，理由已写进对应提交；删 `aimail-route` 时必须降回
- 未完成的重构：删 `aimail-route`、`DeliveryRoute` 改事实字段、ABI 1.20
- L0 在 remote（umask 002）已验证：`PASS — all gates green`；本地 macOS 的 `cargo test` 会在 `aimail-py` 链接 libpython 处失败，属平台环境问题，不是 L0 口径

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
ssh ubuntu@192.168.9.241
cd /home/ubuntu/aimail
git log --oneline -3                      # 确认 HEAD（应为 4cc78aa3 / b100d89c 之上）

# 非交互 SSH 必须自己补 PATH（登录 shell 不会 source ~/.bashrc；/usr/bin/python3 没有 pip）：
export PATH=/home/ubuntu/miniconda3/bin:/home/ubuntu/.nvm/versions/node/v24.15.0/bin:/home/ubuntu/.cargo/bin:$PATH
set -a; . /home/ubuntu/.hermes/profiles/verifier/.env; set +a
export LLM_API_KEY="${LLM_API_KEY:-$XIAOMI_API_KEY}"

bash tests/L0/run.sh | tail -2            # 期望：PASS — all gates green
L2_CONCURRENCY=5 bash tests/L2/hosts/run-with-ports.sh --attempts 3 > /tmp/l2-new.log 2>&1 &
# 约 20 分钟（矩阵 12 + lease 8，C1.7 的 600 s 是契约 TTL）；期望：
#   TOTAL (hosts + gateway)  PASS=86  RED=0  GAP=0  N/A=4
# 失败时按 §9 收集证据；先看 $WORK/<host>/{phases.txt,rc,s9_slot.json,audit.log}
```


## 12. 第二轮收尾（2026-12-05/06）：review、S9 口径、耗时、N/A

### 12.1 代码 review（rust / tssdk / pysdk）

- **注释全英文**：三个区域共 31 行中文散文注释/文档注释翻成英文；中文**测试数据/门禁输出**
  （`"角色"`、freeze 的 7 个面名、`'告警'` fixture、向量数据）保留——它们是数据，不是注释。
  复核扫描结果：三个区域 **0 行 CJK 注释**。
- **过时注释**：按代码逐条核对，修掉约 60 处（CLI/bridge/webhook/V1 push、`aimail_system`、
  `shared_addr_`、已删除 helper、`mail-core autoBind`、本地 listener 等）。
- **死代码**：rust 3 个 helper、tssdk 10 个符号、pysdk 约 40 个 v1 符号（+101/−642 行）；
  逐条 `grep` 证明零引用、非公共子路径导出，L0 全绿。
- **保留并标注**（不删）：`Effect::Ledger`（仅 match 臂）、`FakeHost`/时钟、
  `HostDescriptor`/capabilities（契约 §11 的类型化表达）、`resetAutoBindOnce`/`planStreams`
  （公共子路径/测试）、`set_agent_model`（树外适配器会调）。
- L0：`PASS — all gates green`（cargo fmt/clippy/test、freeze 7 面、273 向量、vitest、pytest）。

### 12.2 S9 口径（owner 已确认契约）

C15：同 `(AgentSystemId, Gateway)`、同 key、**不同 client id** 的第二客户端必须 `409`，且不能收信；
持有者继续收信。

- **权威判定在网关级** `lease-conformance.sh`：C1.1/C1.3/C1.4/C1.5/C1.7 全 PASS，两个客户端都由
  harness 掌握，不依赖宿主是否恰好在流上。
- 宿主旅程内保留“持有者持续收信”（邮件 A → 第二客户端探针 → 邮件 B）；第二客户端探针改为
  **可选**（`L2_SLOT_SECOND=1`）。它是真实第二进程，只在持有者 ack 后发一次请求，拿到响应头即关闭，
  不会自己占槽（这是 sentinel 的教训）。
- 2026-12-05 观测：pi/openclaw = 409；dsh = 200。dsh 根因是重启时旧租约让新进程连吃 3 次 409，
  内核 `PullMachine::start()` 无条件重置为 `Auto` 后降级为 30 s poll；`STREAM_LIFE_SECS=20` 的
  自轮换又放大了空窗。已修：`configured_mode`（`stream` 永不降级）、`STREAM_LIFE_SECS=330`、
  dsh 显式 `AIMAIL_PULL_MODE=stream`。
- **遗留**：最终代码上 dsh 的流仍约 31 s 重连一次（`host.log`/`gateway.log` 实测），30 s poll 周期
  尚未根除，需继续查 `dsh web` 的 profile/env 或网关“断开是否立即释放租约”。因此宿主探针默认关闭，
  C1.1 以网关级为发版判据。

### 12.3 耗时（第二轮 review 前一轮的五台实测）

| 宿主 | 跨度 | 主要构成 |
|---|---|---|
| dsh | 317 s | bind 15 s + 第二 bind 的 60 s no_dispatch + 重试 3 s + 重启/S3/S9 89 s + negative 120 s no_dispatch |
| openclaw | 358 s | plugin install 32 s + bind 31 s + 第二 bind 210 s + gateway boot 44 s + S3/S9 8 s |
| pi | 134 s | 一次 bind + 一次 96 s 模型轮 + S3/S9 |
| hermes | 46 s | 一次 31 s 模型轮 + S3/S9 |
| deerflow | 11 s | 一次 5 s 模型轮 + S3/S9 |

结论：大头是**真实模型轮次**与镜像冷启动，不是 harness 空等；`no idle` 判据满足。
可优化（未做，需单独验收）：negative 用直接 SDK 调用替代模型轮（省 ~120 s）；openclaw 第二 bind
与 S1 合并或直接 `dispatch_action`（省 ~200 s）；openclaw gateway 与 bind 并行（省 ~44 s）。

### 12.4 N/A=4 具体是什么

四条都是 **`S1 activation — composed-profile tool-mail rows`**（pi / openclaw / hermes / deerflow）。
只有 dsh 有 composed profile 概念；其余宿主没有这个对象，所以该子项不适用，记 N/A 而非缺陷。
影响：无——各宿主的工具面由 S1 自己的 host 断言覆盖（dsh 15 / pi 14+ 工具、插件加载）。
能否“修复”：这不是 bug；若要做成通用断言，需要新增“宿主工具行”能力，属新检查，不建议为消 N/A 而做。

### 12.5 提交

本轮 6 个提交：`cf6efff2`（transport 模式/330 s）、`8d6b9344`（rust review）、`77cc1a93`（tssdk
review）、`cfc2e438`（pysdk review）、`d3fce996`（L2 S9 可选探针 + dsh stream）、本文档提交。


### 12.6 为什么 dsh 与 pi/openclaw 不同（owner 追问）

**同一个 `startAgentPull`，不同的生命周期归属。** pi/openclaw 在插件加载/绑定钩子时武装一次句柄，
之后只由内核的 pull loop 维护；dsh 的 `dsh/mail-hub.ts` 自己持有 `handles`，并实现了
`reconcile()/stopAll()`。宿主（`dsh web`）会周期性调用这个入口，`reconcile()` 先 `stopAll()` 再重开
——对网关而言这是一次**客户端主动断流**（abrupt close，零 grace，见 §12.7），所以第二客户端在重开
窗口能拿到槽位（2026-12-05 实测探针 200；同一时刻 pi/openclaw 的流一直开着，409）。

已做的第一步：`ctx.provide('mailHub').reconcile` 改为 `reconcileIfChanged()`（提交见 §12.5）。
但实测 `host.log` 仍有第三条 `SSE reconcile: 1` + 第二次 `pull-armed`（间隔 ~36 s），说明宿主还从
另一条路径调用了完整 `reconcile`。**正确的修法不是再打补丁，而是把“武装/重武装/停止”的生命周期
下沉到 `tssdk/packages/agent-aimail/src/core/` 的共享组件**（例如 `PullSet`：`arm()` /
`reconcileIfChanged()` / `stop()` 一处实现），dsh / pi / openclaw 三个适配器都只用它；适配器只负责
“绑定从哪来、投递落到哪个 session”。这样 dsh 不再有自己的一份 `handles/stopAll/reconcile`，
也就不会出现 30 s 重开流。**该重构尚未完成**，需要一次三宿主 + 五台门禁回归。

### 12.7 网关侧结论（gw 仓已同步最新 v1.0.23）

`aimail-gateway@v1.0.23`（`860aef1`，远程 `origin/main` 无更新）的槽位实现与 owner 口径一致：

- 同 key、同 `X-Aimail-Client`：`try_acquire` 刷新租约，**永远是它**；SSE 与 long-poll 同一把锁。
- 不同 client id：槽位 live 或 grace 内一律 409（`holder_id` 报当前持有者）。
- SSE **max-life rotation**（网关 `life_s=300`）：`release_on_rotation` 给 `SLOT_GRACE_SECS=60`，
  同 client id 立刻重取，陌生人 60 s 内 409。
- SSE **abrupt close**（客户端自己断流）：guard drop，**零 grace**，下一个 client 立刻可拿。
- long-poll：`SLOT_POLL_LEASE_SECS=120`，响应结束**不释放**（`0379aad` 修正），只靠租约过期。

所以 dsh 探针 200 不是网关缺陷：dsh 的 20 s 自轮换 / 30 s reconcile 都是**主动断流**，走的是零 grace
分支。修客户端生命周期即可；网关**不需要**为新版本改槽位语义。若要让“任何断流都保留 grace”，那会
改变 C1.1 的语义（僵尸客户端会锁更久），不建议。

### 12.8 `STREAM_LIFE_SECS=20` 为什么又出现

git 历史：`b2ec5ef0 fix(pull): rotate every 20 s so a delivery inserted mid-stream is seen in time`
在 **M1 内核**里重新引入 20 s；更早的 TS 客户端确实已经改成 330 s（交接 §3 的“去掉 20 s 自轮换”说的
是那一次）。内核迁移时按“网关只在开流时推信”的旧前提写回 20 s，而网关自 v1.0.19 已是事件驱动
（`SSE-EVENT-DRIVEN`），这个前提不再成立。已改回 330 s（提交 `cf6efff2`），并把
`pull_timing.json` 的 rotation 用例从 20 000 ms 移到 330 000 ms；`cargo xtask vectors` 273 全过。


### 12.9 pull 生命周期共享 + SSE 超时修复（2026-12-06，goal round 1）

**共享生命周期已落地**（提交 `0b5b2cf6`，推送）：`aimail_transport::pull_registry::PullRegistry`
（binding-free，JSON-in/JSON-out，Send+Sync；new/configure/advance/feed/stop/stats/keys）。
`configure` 是全量期望集 diff：新增才启动、移除才停止、**已存在永不重建**。napi（`aimail-node`）和
pyo3（`aimail-py`）都是薄包装；tssdk `core/pull-supervisor.ts` 与 pysdk `v2/pull_supervisor.py` 是唯一
driver；dsh/pi/openclaw/hermes/deerflow 共用。dsh `MailHub.reconcile` 按 key diff（只停移除、只启新增），
hermes/deerflow 同样；旧的 `handles/stopAll` 生命周期删除。

**dsh 的 31 s 重开流有两个叠加原因，都已修**：
1. 宿主侧：dsh 的 `MailHub` 周期性 `reconcile` 先 `stopAll` 再重开（已改 diff；埋点确认重启后只有一个
   hub/supervisor 实例，后续 reconcile 看到 `armed=[key]` 不再 arm）。
2. **内核侧（真正根因）**：`HttpLink::open_stream` 把 `ping_timeout_ms`（30 s 读空闲预算）传给了
   reqwest 的**整个请求（含 body）超时**，每 30 s 把健康 SSE 掐断 → 客户端主动重连（网关零 grace）→
   探针可拿槽。修（`50567e22`）：请求总超时 = `STREAM_LIFE_MS`（330 s），`StreamResponse` 单独携带
   idle，`read_chunk` 取 `min(剩余 life, idle)`；新增 `ChunkOutcome::Stalled`（映射 `PingTimeout`，
   是失败不是 rotation）。修后 dsh 的流只在进程启动/重启时打开，31 s 重连消失。

**S9 宿主探针（`L2_SLOT_SECOND=1`）实测**：
- dsh 409（`occupied`，持有者 `fa7e…`）、pi 409、hermes 409；
- openclaw 200：该轮 `S3` 正常但 `S9` 的 `first_still_ok=0`，且网关 `gateway_ready waited_s=240`
  （适配器的 240 s 上限；镜像启动维护在并发下变慢），gateway 的 pull 在 S9 时未投递。属 openclaw
  宿主/镜像时序，不是共享 core 的槽逻辑；待查 gateway 启动后的 pull arm。
- deerflow 403 `anchor_mismatch`：探针只带了一个地址的 `X-Aimail-Anchor` claim，而网关要求该
  AgentSystemId 下**每个**地址的 claim（多地址宿主）；属探针夹具限制，需让探针读全组 members。
- 全量五台在 `L2_SLOT_SECOND=1` 下还被模型未派发拖红（dsh/pi/openclaw 的 S4 第二次 bind 只拿到 1 个
  binding；openclaw S3 未进链），与生命周期无关；release 默认仍是 `L2_SLOT_SECOND=0`，C1.1 以网关级
  `lease-conformance.sh` 为准（该表全 PASS）。

**L0**：`PASS — all gates green`（含 py/node 绑定、99+6 transport、400 tssdk、297 pysdk、273 向量、
freeze 7/7、core-boundary 新基线）。

**仍未完成**：openclaw 的 gateway 启动后 pull 投递、deerflow 多地址探针 claim、五台一次全绿。


### 12.10 openclaw 的 gateway pull 未启动（2026-12-06 续查）

- `gateway_ready waited_s=311` 后，网关日志有 `[aimail-pull] SSE reconcile: 1`，但**没有**
  `stream_opened`，S3 也没有 `inbound`：gateway 进程里的 `startPolling`/registry `advance` 没有真正
  打开流（或第一步就 Stop）。dsh/pi 走同一 `startSystemPull` 却正常，差异在 openclaw 的
  `startInboundPull`/gateway 包装路径。
- 已修夹具时序（`pull entry armed` + 360 s 上限），但这不是根因。
- 下一步：在 gateway 的 `driveGroup`/`startPolling` 首步打印 `advance` 的 step 与 registry key
  （或 `onAuthFailure`/`log` 的 error），确认是 `unknown-group`、`probe refused` 还是 loop 未启动。
- deerflow 的探针 403 仍未修（多地址 `X-Aimail-Anchor` claim）；`L2_SLOT_SECOND=1` 的全量五台还
  会被 S4 的模型未派发拖红。


### 12.11 S9 五台全通过（2026-12-06，goal round 3）

**根因与修复（两处宿主侧）**：
- **openclaw**：插件同时被 `openclaw gateway` 和 `openclaw agent --local` turn 加载；agent turn 也 arm 了
  pull，产生第二个 client id 抢同一槽，gateway 的 probe 拿到 409 → 按 poll 租约睡 120 s（step#1
  `idle 120000`）→ S3/S9 窗口内不投递。修：`openclaw/index.ts` 用进程 argv 判定，**只有 gateway
  进程 arm pull**，agent turn 只注册 15 工具；热加同样跳过。openclaw S9 = **409**，PASS=14 RED=0 GAP=0。
- **deerflow/多地址**：S9 探针只带第一个地址的 `X-Aimail-Anchor`；网关要求该 asid 下每个地址的
  claim（§7.1），于是 403 `anchor_mismatch`（点名 l2deerflow2）。修：探针加 `--members`，发全部
  `email;sha256` claims；dsh/openclaw/hermes/deerflow 适配器在 S4 第二次 bind **之后**导出
  `members.json`。deerflow S9 = **409**，PASS=16 RED=0 GAP=0。

**五台全量（`L2_SLOT_SECOND=1`，探针开）**：S9 行 **五台全部通过**（dsh/pi/openclaw/hermes/deerflow
都没有 S9 的 RED/GAP），即同 key 不同 client id 一律 409、持有者继续 ack。

**剩余的非 S9 波动**：S4 第二次 bind 的模型未派发（dsh “only 1 binding after the second
activation” RED、pi “no evidence of the second-address answer” GAP）。这是 §7.3 的模型随机性，与
pull 生命周期/单槽无关；适配器已有 dsh 第三次 bind 提示等预算内重试。单次全量要 0 RED/0 GAP 仍需
一次模型全成功的运行，或由 owner 拍板“矩阵级预算内重试”口径。

提交：`95172b5c`（openclaw gateway-only arm）、`895d4952`（多地址 S9 claims + members）。


### 12.12 五台全量 0 RED/0 GAP（2026-12-06，goal round 5）

**S4 改为确定性第二次 bind**（`lib/s4_direct.mjs` + dsh/pi 适配器）：S4 证明的是宿主绑定层
（多地址宿主两个 binding 共存 / 单地址宿主在消耗 code 前拒绝），不是模型是否吐 tool call。直接调用
**模型会调用的同一个 `aimail_address` handler**，内核按 `AIMAIL_HOST_ADDRESS_MODEL` 给出结果：
- dsh（multi）：第二地址写入，`dsh_state.py` 的 `max_bindings=2` → S4 PASS（s1 s2 s3 s4 s9 = 17/0/0）；
- pi（single）：类型化拒绝 `{success:false, reason:"second-address", error_code:"SINGLE_ADDRESS_HOST",
  failed:"wake"}`，code 未消耗 → S4 PASS（15/0/0）。
openclaw/hermes/deerflow 的 S4 仍走模型（本轮全量通过）。

**五台全量（`L2_SLOT_SECOND=1 L2_CONCURRENCY=5 run-with-ports --attempts 3`）**：

```text
L2/L3 matrix: PASS=84 RED=0 GAP=0 N/A=4 RISK-ACCEPTED=0
VERDICT: PASS   (matrix rc=0, 含 C15 租约)
```

S9 第二客户端实测：**pi / openclaw / hermes / deerflow = 409**；**dsh = 200**（`first_still_ok=1`，
host 在 probe 后继续 ack 邮件 B）。dsh 的 S9 在**没有 S4 第二地址**时是 409（此前多轮证据）；加了第二
地址后，`host.log` 显示 `1 stream from 2 bindings`，probe 窗口正好落在流重开/重连附近。这仍是“同 key
不同 client id 抢槽”的契约漂移在 dsh 上的残留，下一轮收口（对比 openclaw 同为多地址却 409 的差异：
dsh 的 `MailHub`/restart 路径）。

**L0**：`PASS — all gates green`。为确定性 S4 的夹具 glob 补了 `contract-allowed` 标记；
openclaw 的 gateway-only 守卫让 `ts-hosts` +10，core-boundary 基线 4447 → 4457（宿主进程归属是宿主
知识，内核无法推断）。


### 12.13 dsh 的 S9 409 收口：一个宿主两个 AgentSystemId（2026-12-06，goal round 8）

网关日志暴露了 dsh 的 S9 200 根因：同一个宿主开了两组流——宿主流在 `asid_f7c97…`，而 binding
和 S9 探针是 `asid_585…`。`MailHub.reconcile` 用**实时**的 `getAgentSystemId()` 过滤 binding，这个
id 在 dsh web 重启后漂移（S1 进程取到 web profile 的 id，重启进程退回 OS home）；于是第一地址被
skip、宿主流占的是错的 asid 槽，探针查 binding 的 asid 自然是 200。没有 S4 时两个 id 恰好一致，
所以此前是 409。

修法：
- `MailHub.reconcile` 用**首个 active V2 binding 的 `agent_system_id`**（网关注册的那个）分组，
  实时推导只在没有 binding 时兜底；
- S4 直接 bind 把第二地址固定到第一地址的 asid（`AIMAIL_AGENT_SYSTEM_ID`），两个地址同组。

验证：dsh S4+S9 → 第二客户端 **409**（网关日志宿主流与探针同一 asid，宿主继续 ack 邮件 B）；
五台 `L2_SLOT_SECOND=1 L2_CONCURRENCY=5` → `PASS=84 RED=0 GAP=0 N/A=4`（含 C15 租约），
S9 行五台全部 “refused with 409 (occupied)”。L0 PASS（ts-hosts 基线 4457 → 4468，为 dsh 宿主修复）。

至此目标全部达成：共享 Rust pull 生命周期、dsh/pi/openclaw 只提供绑定与回调、dsh 30 s 重开流消除、
三宿主 S9 同构（全 409）、五台 0 RED/0 GAP、L0 PASS、文档与提交推送。

### 12.14 L2 耗时压缩 + AgentSystemId env seam（2026-12-06，goal round 9–22）

**asid 漂移的最终修法**：`dsh/workspace.ts` 在 module load 时把 `AIMAIL_AGENT_HOME` 固定为
`agentHome()`（S1 activation 早于 `setAgentHomeResolver`，之前会退回 OS home，和 pull 的
profile home 产生第二个 asid）；`tools.ts` 的 `setAgentHomeResolver` 改从
`core/agent-system-id.js` 导入，杜绝模块双实例。binding、宿主流、S9 探针三方同 asid。

**每台压缩（检测点不减）**：
- dsh：S4 删除 3 个模型 prompt，改 `lib/s4_direct.mjs` 直调 `aimail_address`；删 `dsh web`
  restart（~60–90 s），改由 `MailHub` 的 5 s reconcile cadence 收敛第二 binding；negative 直调。
- openclaw：S4 在 gateway 启动前直调，gateway boot 的 `startInboundPull` 自然看到 2；negative 直调。
- hermes：S4 直调，单地址 typed 拒绝（`SINGLE_ADDRESS_HOST`，code 未消耗）；negative 直调。
- deerflow：S4 直调 + runtime 5 s reconcile cadence；negative 直调。
- pi：S4 保持 typed 单地址；negative 直调。
- py 共通坑：`aimail_tools` 内部是 top-level `import aimail_base`，direct 脚本必须
  `sys.modules["aimail_base"] = aimail.aimail_base` 强制同一实例，否则 provider 不生效。
- 租约与矩阵并行：矩阵 `18440/12940`，租约 `18590/12590`，`[gw]` 行进入同一汇总。

**结果**：`L2_SLOT_SECOND=1 L2_CONCURRENCY=5` → `PASS=91 RED=0 GAP=0 N/A=4`
（dsh 18 / openclaw 17 / hermes 16 / pi 16 / deerflow 17 / gw 7），L0 `PASS — all gates green`
（ts-hosts 4468 → 4487、py-plugins 1295 → 1316；宿主 reconcile cadence 是宿主层职责，内核的
`PullRegistry` 已接管生命周期）。
