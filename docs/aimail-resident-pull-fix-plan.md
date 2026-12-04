# 常驻 pull 服务 · 完整修复清单（待审核）

状态：草案，未执行。范围：kernel（本仓库 `rust/`）、SDK（`tssdk/`、`python/`）、网关（`/home/ubuntu/aimail-gateway`，独立仓库）、L2 harness（`tests/L2/`）。

## 0. 已核实的事实（有代码出处，不是推断）

| # | 事实 | 出处 |
|---|---|---|
| F1 | 网关**会**把「开流之后才入队」的 pull 邮件推给已打开的聚合流：插入后 `notify_system` / `notify_email` / `notify_agent_system(asid)` | `aimail-gateway/src/core/api/webhook.rs:313-332` |
| F2 | 聚合流用 `NotifyKey::AgentSystem(asid)`，先 `snapshot` 再等唤醒（防重复投递），`unfold(sse_stream_step)` 持续出帧；`heartbeat_s=15`、`life_s=300` | `aimail-gateway/src/core/api/http.rs:3880-3920` |
| F3 | 网关对聚合 pull 强制 anchor 鉴权：①必须带 `X-Aimail-Anchor`；②该 asid 名下**每个**地址都必须已注册 anchor；③每个 claim 必须等于注册哈希；判据用**一次索引查询** `agent_system_address_anchors_cached(asid)`，失败 **fail-closed** | `aimail-gateway/src/core/api/http.rs:3312-3345`、`src/core/storage.rs:1918` |
| F4 | 该鉴权路径的缓存已有失效测试，但只覆盖 **re-anchoring** 与 **domain 更新**；**地址激活 / 解绑后的失效未见覆盖**（待查，见 C1） | `src/core/storage.rs:4732`、`:3445` |
| F5 | kernel 当前**每 20 s 主动轮换一次流**，理由是「网关不推新插入的邮件」——与 F1/F2 矛盾，属过时结论 | `rust/crates/aimail-transport/src/http.rs:46-52` |
| F6 | kernel 每次请求重新解算 claim 并注入 `X-Aimail-Anchor` | `rust/crates/aimail-transport/src/service.rs:1662` |
| F7 | ts 侧 pull 只在 `session_shutdown` 停；绑定新增时是「全停再全起」（重启语义） | `tssdk/packages/agent-aimail/src/pi/index.ts:440-458`、`core/poll-entry.ts:236` |
| F8 | py 侧 pull 的停止路径**尚未定位**；实测 hermes 的 ledger 最后一次 `event: stream` 在 07:28，而 S3 探针邮件 07:42 才入队，其间无流 | 运行证据 `/tmp/aimail-l2-BOOfi7/hermes/audit.log`、`gw/gateway.log` |
| F9 | 最近一次 5 台单波结果：dsh 2/2/7（含我方回归，已修）、pi 11/2/3、openclaw 12/3/3、hermes 12/1/1、deerflow 13/1/4；`S3 delivery` 四台同一 RED | `/tmp/aimail-l2-BOOfi7/*.console.log` |

## 1. 原则（本次改动的硬约束）

- P1 **常驻**：kernel 支撑的 pull 服务挂在 agent **主进程**，一直在线；关闭只允许在进程退出/显式 dispose。服务一次只起一个（per `gw_url`），pysdk 与 tssdk 各只有一个 pull 入口。
- P2 **连接是长连接**：SSE 靠心跳保活持续；只有可观测的不稳定（读超时 / 传输错误 / 异常关闭）才回退 long-poll，并带退避。
- P3 **订阅变更不重启服务**：本地成员集即时更新 → claim 重解算 → 开新流 ready → 关旧流（重叠交接，无收件空窗）。成员集为空时服务存活待命。
- P4 **一次性的宿主不合格**：不能常驻的宿主，pull/push 都无法支持，判定直接 RED，不用 fixture 顺序去掩盖。
- P5 不通过改名/隐藏规避 ratchet；gate 只允许收紧；每次提交前 L0 全绿；`python/aimail/resources/` 永不入 git。

## 2. 改动清单

### A. kernel（`rust/`，本仓库）

| ID | 改动 | 文件/函数 | 验收 |
|---|---|---|---|
| A1 | 删除 20 s 主动轮换；客户端不设寿命上限，连接寿命交网关（`life_s=300`），网关关闭后立即重连 | `aimail-transport/src/http.rs`（`STREAM_LIFE_MS`、`StreamResponse::deadline`） | 线级测试：开流后不重连直到网关关闭 |
| A2 | 改写该处注释为契约事实（网关通过 `pending_notifier` 向已开流推送；客户端仅在关闭/超时/错误时重连） | 同上 | review |
| A3 | 「网关正常关闭」不计失败、不计故障、不触发降级；重连无退避（立即） | `pull_machine.rs`（`Event::StreamRotated`、`Frame::Rotated`） | 单测：`StreamRotated` 不增加失败计数 |
| A4 | long-poll 仅在读超时/传输错误/异常关闭时启用，指数退避，且状态可观测（事件 + 日志） | `pull_machine.rs`、`service.rs` | 单测：仅错误路径进入 long-poll |
| A5 | 开流可观测：记录本次声明的地址集 + claim 版本 | `service.rs`（`X-Aimail-Anchor` 注入点附近） | 日志/事件断言 |
| A6 | 交接触发原语（open new → ready → close old），供订阅变更使用；同一服务内完成 | `service.rs` | 集成测试：交接期间无收件丢失 |
| A7 | 常驻生命周期：服务随进程创建一次，`stop` 只供进程退出使用 | `service.rs` + 绑定层 | 测试：会话结束不影响服务 |
| A8 | 线级测试：①开流后不重连；②**开流后入队的邮件在同一条连接上收到**；③交接无空窗；④仅错误进入 long-poll | `aimail-transport/tests/http_client.rs` | `cargo test -p aimail-transport` |

### B. SDK（`tssdk/`、`python/`）

| ID | 改动 | 位置 | 验收 |
|---|---|---|---|
| B1 | 挂载点上移到进程：arm 在插件/模块初始化期，停止只在进程退出 / `dispose()` | `tssdk/.../pi/index.ts`（去掉 `session_shutdown` 收摊语义）、其他 ts 宿主入口同改 | 单测：session 结束后 pull 仍在 |
| B2 | 绑定新增/解绑改为**热更新**：更新成员集 → 重解算 claim → 交接；删除 `stop → start` | `core/poll-entry.ts`、`pi/index.ts`（`onBindingCreated`）、`core/system-pull.ts` | 单测：变更期间服务不重启、无空窗 |
| B3 | py 侧：先定位当前停止路径（turn/session 触发），改到 import 期 arm + `atexit` 释放 | `python/aimail/aimail_agent.py`、`v2/system_pull` | 单测 + 运行证据：turn 之间仍有 stream |
| B4 | session 事件降级为「成员集信号」，不再持有启停权 | 两端 | 单测 |
| B5 | 清理一切 per-turn arm/disarm 双路；保持「一个 `gw_url` ⇒ 一个服务」「每 SDK 一个入口」 | 两端 | 入口计数测试 |
| B6 | 单测：绑定变更不重启、解绑后服务存活、成员集为空不退出 | 两端测试目录 | `pytest` / `vitest` |

### C. 网关（`aimail-gateway`，独立仓库）

| ID | 改动 | 位置 | 验收 |
|---|---|---|---|
| C1 | **核对并补齐**：地址激活 / 解绑后 `agent_system_address_anchors_cached(asid)` 必须被失效；缺失则补实现 + 测试 | `src/core/storage.rs`、地址注册/删除路径 | 测试：激活后立刻用它自己的新 claim 通过鉴权 |
| C2 | `stream_opened` 增加：解析出的地址集（或数量）+ claim 校验结果（ok / rejected+reason） | `src/core/api/http.rs:3880-3911` | 日志断言 |
| C3 | 测试：①新增地址后（带扩展 claim）的新流被接受并收到该地址邮件；②陈旧 claim 被拒；③开流后入队的邮件经 notifier 出帧（当前仅代码可读，无回归测试） | `src/core/api/*` 测试 | `cargo test` |
| C4 | 发布新版本（v1.0.24）+ 抬 L2 pin：**在 7/8 步验证通过之后**由 owner 审批再发版 | 发布流程 | owner 审批 |

### D. L2 harness（`tests/L2/`）

| ID | 改动 | 验收 |
|---|---|---|
| D1 | 宿主一律以**常驻模式**驱动；一次性 CLI 调用不再是合法驱动形状 | 5 台跑使用常驻驱动 |
| D2 | 判定新规则：宿主非常驻 ⇒ 该宿主 S2/S3/C9/S9 直接 RED，理由「host is not resident ⇒ pull/push cannot be supported」 | 结果行文本 |
| D3 | S3/S6/S7/S8/S9 场景按常驻模式重排（投递窗口不再依赖 turn 存活） | 场景通过率 |
| D4 | 已在工作树：turn 等待收敛（effect / 完成调用 / 静默中止）+ `timeout -k` + 会话组 kill | 本轮已实测 `how=ceiling` 全 0 |
| D5 | 已修：`dsh_activate.py` 的 `deadline` NameError；`TURN_ABSENCE` 60→120 s | 待 `--only dsh` 复验 |

## 3. 执行顺序（每步可停、可回滚）

1. **B3/F8 定位**：查清 py 侧谁停了 pull（只读，出结论后进入改动）
2. **A1–A3** + A8 的①②，`cargo test -p aimail-transport`，L0 绿
3. **A4–A7** + A8 的③④，同上
4. **B1–B6**（先 ts 后 py），`vitest` / `pytest`，L0 绿
5. **C1**（核对缓存失效，可能零改动）+ C2/C3 本地补丁与测试，**不发版、不抬 pin**
6. **D1–D5** harness 适配
7. **单台验证**：`--only deerflow`、`--only pi` → 看 S3 翻绿、`stream_opened` 间隔从 20 s 变 ~300 s、turn 之间仍有流
8. **5 台单波**：目标 **0 RED + 0 GAP**
9. **C4**：网关发版 + 抬 pin（单独提交，需批准）

## 4. 风险与未知

- R1 常驻 + 长连接会长时间占槽位，可能与 C1.2/C1.3 连续性/409 抢槽冲突——A3/A6 必须与 `slot::takeover_wait_secs` 一起测。
- R2 F4 未证实：若激活后缓存不失效，新地址会被判「无 anchor」而永远收不到信；这是 C1 必须先查的原因。
- R3 py 侧停止路径未定位，B3 的工作量与风险在第一步之后才能定。
- R4 网关侧改动会牵动 L2 pin，属发布决策，不由本次自动执行。
- R5 一次性宿主被判定为不合格后，若某个宿主当前只有一次性驱动，其 L2 会先变红再随驱动改造转绿。

## 5. owner 已定决策（2026-12-04）

1. **C4 顺序**：先做 7/8 步验证；验证通过后由 owner 审批，再发网关版本并抬 L2 pin。
2. **模式范围**：当前 kernel 与 SDK **只做 SSE + long-poll 的 pull 模式**；**push 模式另开仓库实现**，本次不做。网关侧保持**同时支持 push 与 pull**，不受本次改动影响。
3. 由此：清单中所有「常驻」要求只约束 pull；宿主非常驻（P4/D2）仍按 RED 处理，但判定理由限定为「pull 无法常驻」，不涉及 push。
