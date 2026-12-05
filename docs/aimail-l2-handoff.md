# L2 五宿主全绿 —— 交接文档

日期：2026-12-05（最后一次提交 `216ee279`）
判定口径（owner 已定）：**0 RED + 0 GAP 才算通过**；GAP 不算通过。

---

## 1. 目标

1. **5 个宿主一波跑测全绿**：`dsh / pi / openclaw / hermes / deerflow`，一条命令、一个网关、并发 5。
2. **跑测过程中无干等空耗**：不允许出现「等一个不会到来的条件直到上限」的时间段。

命令（唯一入口）：

```bash
cd /home/ubuntu/aimail
L2_CONCURRENCY=5 bash tests/L2/hosts/run-with-ports.sh --attempts 3 > /tmp/l2-run.log 2>&1 &
# 结果：grep -aE "L2/L3 matrix|VERDICT" /tmp/l2-run.log；单台行：grep -aE "^(dsh|pi|openclaw|hermes|deerflow) +PASS="
```

`run-with-ports.sh` 负责：清残留进程/容器、挑空闲端口、起 gateway、探活、失败换下一对端口重试（网关会偶发 `Address in use`，实测 41640/42140/42540 必失败）。

---

## 2. 当前实测状态（最近一次完整五台跑，`/tmp/l2-all13.log`，13:41Z）

```
PASS=74  RED=0  GAP=4  N/A=4        VERDICT: FAIL (GAP 不算过)
[dsh]      GAP  S3 delivery      no injection evidence after 300s — the journey never reached the mail stage
[dsh]      GAP  S9 single slot   the live session never armed the pull (no event:stream)
[pi]       GAP  S9 single slot   the first client did not ack after the attempt, no refusal observed
[openclaw] GAP  S9 single slot   the first client did not ack after the attempt, no refusal observed
hermes / deerflow: 全绿（0/0）
```

**RED 已经清到 0**，剩 4 条 GAP，集中在 dsh 与 pi/openclaw。

单台耗时（`$WORK/<host>/phases.txt` 实算，最近一轮）：

| 宿主 | 跨度 | 最大空档 |
|---|---|---|
| dsh | 643 s | 423 s `turn_end→turn_start`（已加容器消失即 break，`6b672cd1`，未复测） |
| openclaw | ~360 s | 215 s（模型单轮真实耗时） |
| pi | ~186–225 s | 97 s（模型单轮） |
| hermes | ~46 s | 29 s |
| deerflow | ~11 s | 6 s |

一轮五台总墙钟约 **12–15 分钟**（构建 + 5 台并发）。

---

## 3. 已确证的事实（有代码行号 / 运行证据，可直接依赖）

### 产品侧
| 事实 | 位置 |
|---|---|
| client id 是**进程**事实，进程内只生成一次 | `rust/crates/aimail-transport/src/http.rs:109`（`static ID: OnceLock<String>`） |
| pull 服务由进程内的 SDK 扩展实例化并驱动内核 `PullService` | `tssdk/.../core/address-code.ts:543`；`pi/index.ts:481` |
| 五个宿主的 pull 停点：openclaw/dsh/hermes/deerflow 都是进程级；pi 曾是 `session_shutdown`（已删，`1c3c3a4a`） | `pi/index.ts`（现只在进程退出停） |
| 内核把「单地址拒绝」写成结构化记录到 `<home>/logs/aimail-<asid>.log` | `rust/crates/aimail-tools/src/lifecycle.rs:454` |
| 内核把 409 槽位竞争写成 `slot-occupied` 到同一文件 | `rust/crates/aimail-transport/src/service.rs:1837` + `write_system_log()` |
| SDK 把 arm 事件写成 `{"src":"sdk","event":"pull-armed"}` 到同一文件 | `tssdk/.../core/log.ts`（`appendSystemLog`）+ `poll-entry.ts`（`startAgentPull`） |
| 决策模型：direct → followup → anchor-moved → new → last → no-session-reachable | `tssdk/.../core/mapping.ts`、`python/aimail/v2/mapping.py`（各 6 条文量） |
| 宿主钩子：pi=单地址（`last-fallback` 兜底，随机 id 表示 hand-off 成功）；openclaw=多地址（sessionKey 含地址） | `pi/mapping-hooks.ts`、`openclaw/mapping-hooks.ts` |

### 夹具侧（都已实现，读代码即可）
| 事实 | 位置 |
|---|---|
| **判据只读两个原生日志**：pre-addr `systems/<sid>/<addr>/agentmail.log`、pre-system `<home>/logs/aimail-<asid>.log` | 解析器 `tests/L2/hosts/lib/ledger.sh`（`_native_ledger`，audit.log 仅作过渡回退） |
| 各家把原生日志导出到 `$out`：`agentmail.log`、`aimail-system.log` | pi 走 `ledger_flatten_final`；openclaw `:222`；dsh `:214`；hermes `:74`；deerflow `:62` |
| 阶段耗时打点写在原生 `phases.txt`（`t=<epoch> phase=<name>`） | 各 `hosts/*.sh` 与 `lib/slot.sh`；`dsh_activate.py` 也写 |
| S9 的第二客户端必须是**真实第二个进程**（有钩子 `slot_second_turn`），且**默认关闭** `L2_SLOT_SECOND=0`（它会抢走 slot，制造假故障） | `lib/slot.sh` |
| arm 前置判定：`event:stream`（ledger）或 `"event":"pull-armed"`（结构化）或旧的自然语言兜底 | `lib/slot.sh` 的 `_armed()` |
| 冗余检测已删除：s6/s7/s8 不在 stage map（session 映射由决策模型定义，不再由契约检测判定） | `run-release-gate.sh:59` |

---

## 4. 未确证 / 待查（交接重点）

### A. `dsh S3 + S9`（两条 GAP 同源）
- 现象：S3「journey never reached the mail stage」、S9「live 会话从未 arm」
- 已知：dsh 是 **ts 宿主**（`tssdk/.../dsh/`），用 python 驱动 `dsh_activate.py` 说话
- 关键怀疑：dsh 的 live 阶段容器没起来/没加载扩展（`/out/ready` 标记没出现或容器早退）；已加 `docker inspect || break`（`6b672cd1`）但**未复测**
- 下一步：跑一次后看 `$WORK/dsh/{phases.txt,ready,host-live.log,s9_inject.log}`，确认 `ready` 是否产生、`pull-armed` 是否出现

### B. `pi / openclaw S9`：注入邮件没人 ack
- 现象：`acks_before == acks_after`，无 `slot-occupied`
- 已知：arm 前置已通过（`pull-armed` 出现，openclaw 的判词从「never armed」变为「no ack」）
- 下一步：读 `$WORK/<host>/s9_slot.json` + `agentmail.log`，确认该邮件的 `inbound` 是否出现：
  - 无 `inbound` ⇒ 邮件没被 pull 到（网关/poll 侧）
  - 有 `inbound` 无 `ack` ⇒ 宿主投递失败（`deliver*` 返回非 ok）

### C. 耗时（目标 2）
- dsh 的 423 s 空档已定位到 `for i in $(seq 1 300); do [ -f "$out/ready" ] ...` 现在容器消失即 break（未复测）
- dsh `TURN_GAP` 100→30、`TURN_ABSENCE` 120→60（`a599a9a8`、`b52a3caa`）
- `slot_ack_wait` 300→60 s（`4912107e`、`b52a3caa`）
- **未做**：openclaw 的阶段内 gateway 重启（44 s）；S1/S4 合并到同一 live 会话（可省一次 docker run + install）

### D. 重复性（未完成）
- 13:48Z 起了「冻结夹具、同命令连跑 3 次」的测试（`/tmp/rep1.log`…`/tmp/rep3.log`，driver `/tmp/rep-driver.log`）
- 目的：量化每个用例的稳定率，区分「模型随机性」与「夹具竞态」
- **这个测试还没跑完就被交接**，接手者可直接看这三个文件

---

## 5. 已踩过的坑（务必不要再犯）

1. **不要用 shell 在 `docker run ... -lc '...'` 的 heredoc 里插行** —— 会把 shell 行插进 python 块，导致 `IndentationError`，探针根本没发出（实测让 S3 白红一轮）。
2. **不要在适配器顶层引用 `$out`** —— `set -u` 会让 sourcing 直接失败，该宿主一行判定都不产出（实测 `PASS=14` 只剩 pi）。改完必须做 `bash -c 'set -u; source <adapter>'` 自检。
3. **`grep -c ... || echo 0` 会输出两行** → `[ "$a" -gt "$b" ]` 报 `[: 0`。要 `| head -1`。
4. **读不存在的路径 ⇒ 恒为 0 ⇒ 假阴性**（曾据此得出「网关单槽位失效」的错误结论）。判定前先确认文件存在，不存在就写 `unknown`。
5. **不要伪造 client id** —— client id 是进程事实（内核 `OnceLock`），夹具手编 id 相当于伪造进程，测不出任何东西。
6. **不要用「第二个真实进程」去测槽位而不设开关** —— 它会抢走 slot，第一进程必然停止投递，判成产品缺陷。默认 `L2_SLOT_SECOND=0`。
7. **改 `.so`/`.node` 后必须重建再跑**：`cd rust && cargo build -p aimail-py -p aimail-node && cp target/debug/lib_core.so ../python/aimail/_core.abi3.so && cd ../tssdk && pnpm build`；否则跑的是旧内核（曾据此误判 S9）。
8. **杀跑测必须按进程组**：`run-matrix.sh`/`smtp_sink.py` 会变孤儿继续跑；用 `kill -KILL -- -<pgid>`，并清容器。
9. **端口会被残留占住**，用 `run-with-ports.sh` 自动换端口，不要手写固定端口。
10. **轨迹提示**：`phases.txt` 只有 `turn_*` 时，别急着加代码——先确认该阶段是否真的被执行（`_pi_delivery` 曾整段没进）。

---

## 6. 仓库状态

- HEAD：`216ee279`（工作树干净；仅 `handoff.md`、`python/aimail/resources/`、若干 `tests/evidence/l2/*` 未跟踪，均为产物，**不要提交**）
- L0：最后一次 `bash tests/L0/run.sh` → PASS；提交前务必重跑
- `check-core-boundary` 近期因 mapping 从内核搬进 SDK 抬过两次基线（`eb4a571b`、`01fc2f28`，均在提交信息里说明），**删 `aimail-route` 时要降回**
- 未完成的重构：`aimail-route`（539 行，`address::decide` 只被 conformance 调用）待删除，`DeliveryRoute` 改事实字段，ABI 1.20

## 7. 关键文件地图

```
tests/L2/hosts/run-with-ports.sh      跑测唯一入口（端口自愈 + 清理）
tests/L2/hosts/run-release-gate.sh    stage map（s1 s2 s3 s4 neg s9）
tests/L2/hosts/run-matrix.sh          并发调度、证据归档
tests/L2/hosts/hosts/*.sh             五个宿主适配器（含 slot_second_turn、导出、打点）
tests/L2/hosts/lib/ledger.sh          判据读取（_native_ledger / ledger_has / flatten）
tests/L2/hosts/lib/slot.sh            S9：arm 前置判定、注入、ack 窗口、第二客户端开关
tests/L2/hosts/cases/*.sh             s1..s9、neg 断言
tssdk/packages/agent-aimail/src/core/mapping.ts     决策模型（ts）
python/aimail/v2/mapping.py                         决策模型（py，同形）
tssdk/packages/agent-aimail/src/{pi,openclaw}/mapping-hooks.ts   宿主钩子
rust/crates/aimail-transport/src/service.rs           poll/ack/claim/slot 记录
rust/crates/aimail-tools/src/lifecycle.rs             地址绑定、单地址拒绝
```

---

## 8. 建议的接手顺序

1. 看 `/tmp/rep1…3.log`（若已跑完）：得到每个用例的稳定率
2. 按 §4-A 查 dsh 的两条 GAP（一条证据链即可定位）
3. 按 §4-B 查 pi/openclaw 的 S9 注入无 ack
4. 目标 2：复测 dsh 耗时是否降到 ~220 s；再做 openclaw gateway 复用、S1/S4 合并
5. 全绿后再做代码梳理与 `aimail-route` 删除（会降 boundary 基线）

---

## 9. 必读文档索引（按这个顺序读，不要从 M1 开始）

**为什么**：M1 的所有判定都能追溯到更早的规划；不读这些就会把「契约已定的规则」当成可协商的实现细节，反复改夹具（本文件 §5 列的坑大多由此而来）。

### 第一步：整体与契约（先建立判断标准）
| 文档 | 作用 |
|---|---|
| `docs/aimail-core-master-plan.md` | 总体规划：内核 + 可信体系的顶层设计 |
| `docs/aimail-core-acceptance.md` | 验收总纲：功能门禁 / 质量门禁 / 明确不做的事 |
| `docs/aimail-protocol-spec.md` | 协议规范（一体化），术语与字段的最终定义 |
| `docs/aimail-host-sse-contract-v2.md` | Host SSE 契约：流、ack、anchor、单槽位、C15/C16/C17 的规范来源 |

### 第二步：内核与 M1 设计（决定「谁该实现什么」）
| 文档 | 作用 |
|---|---|
| `docs/aimail-core-rust-design.md` | Rust 内核布局；**§6.0 分组不变量**（一个 gw_url + 地址集 ⇒ 一个 poll 服务） |
| `docs/aimail-core-rust-inventory.md` | 哪些公共代码应下沉内核（`aimail-route` 删除的依据也在这里） |
| `docs/aimail-m1-carrier-migration.md` | **M1 详细设计**：载体替换的目标与边界 |
| `docs/aimail-m1-remediation.md` | M1 补救实施计划（本次工作的原始任务书） |
| `docs/aimail-m1-freeze.md` | 冻结记录：哪些改动被接受、逐条对 diff |

### 第三步：V2 改造与差距（夹具为何长成现在这样）
| 文档 | 作用 |
|---|---|
| `docs/v2-gap-and-implementation-plan.md` | V2 契约差距与分批实施（L2 用例的由来） |
| `docs/pysdk-v2-sse-refactor-plan.md` | pysdk：去 CLI、去 push、插件内 SSE |
| `docs/tssdk-sse-unification-plan.md` | tssdk SSE 架构统一（`core/poll-entry.ts` 单入口的由来） |
| `docs/TSSDK-L2-FIX-PLAN.md` | tssdk × gateway 的 L2 修复执行计划 |

### 第四步：按宿主的接入方案（查某个宿主为何这样适配时读）
`docs/pi-host-integration-plan.md`（pi）、`docs/dsh-mail-architecture-v2.md` + `docs/dsh-sse-bridge-revision-plan.md`（dsh）、`docs/hermes-multiplex-v2-refactor-plan.md` + `docs/hermes-aimail-session-routing-plan.md`（hermes）、`docs/deerflow-single-sse-multi-address-plan.md`（deerflow）、`docs/host-capability-matrix.md`（五宿主能力矩阵：单/多地址、ack 语义）

### 第五步：本次上下文与做法
`docs/aimail-m1-context.md`（M1 目标 + 门禁状态 + 三步方案 + 待 owner 决策三点）、本文件（操作细节与坑）、`docs/agent-adapter-playbook_zh.md`（适配点清单）、`docs/v2-l2l3-test-handoff.md`（L2/L3 测试交接）

### 已失效，不要当依据
- `docs/tssdk-v2-revision-plan.md`：首行已注明被合并取代
- `docs/aimail-resident-pull-fix-plan.md`：结论已被 `aimail-m1-context.md` 与代码覆盖（常驻 pull 已实现）
