# M1 补救：会话交接 prompt

> 用法：新会话开场把下面「=== PROMPT 开始 ===」到「=== PROMPT 结束 ===」之间整段粘进对话框。
> 粘完不要补充解释，让执行者自己按 prompt 去读文档与跑命令。

=== PROMPT 开始 ===

你在 `/home/ubuntu/aimail`（SDK 仓库，分支 `main`）工作，配套网关仓库在 `/home/ubuntu/aimail-gateway`。
这是一个**已经漂移过一次**的里程碑的补救任务。你的任务是按既定计划把 M1 真正做完，不要重新设计目标。

## 背景（30 秒）

M1 的实质是"**载体替换**"：契约行为由 `rust/` 唯一实现，`python/aimail` 与 `tssdk` 只剩业务对接
（宿主生命周期、会话写入、模型交互、配置读取、取消映射）。当前状态是：内核 crate 大体齐了，
但**5 个面的行为仍在 py/ts 各自实现**，另有 **3 个面连内核实现都缺**（HTTP 客户端、binding 存储、
富化管线与编排、pull 驱动）。台账曾把 M1.5–M1.9 勾成完成，根因是"出口标准比执行标准宽"——这点已在文档里修正。

## 先读（按顺序，不要跳）

1. `docs/aimail-m1-remediation.md` —— **本次任务唯一执行依据**（目标 DoD、现状快照、R1–R7、门禁、纪律、任务清单）。
2. `docs/aimail-core-rust-inventory.md` —— 哪些代码**应该**下沉（8 面清单与判定口径）。
3. `docs/aimail-core-rust-design.md` —— 怎么做（crate 职责、端口、§6 投递主流程、不变式 I1–I8）。
4. `docs/aimail-m1-carrier-migration.md` —— 里程碑与台账（§3.2 的 F25–F28、§4 的 M1.11、§5.1 的出口三条）。
5. `docs/aimail-m1-freeze.md` —— 冻结面（R7 要增"载体归零"一节）。

## 开局必跑（确认基线，别凭印象）

```bash
cd /home/ubuntu/aimail
git log --oneline -3
bash tests/L0/run.sh                          # 期望：PASS — all gates green
cd rust && cargo test --workspace -q && cargo xtask vectors && cargo xtask gen --check && cargo xtask freeze
cd .. && python3 tests/L0/contract/check-contract-single-source.py    # 期望 PASS
# 并行线自检（不是本任务的门，但别在过期的前提上开工）
grep -E "^GATEWAY_VERSION" tests/env/pins.env                          # 期望 v1.0.23
python3 -c "import json;d=json.load(open('tests/evidence/l2/c15-slot/published-v1.0.23-lease.json'));print(d['verdict'])"   # 期望 PASS
```

若以上有红：**先报告红在哪，不要开始 R1**。历史红线常见于：未跟踪的 staged 资源、棘轮基线、fmt/clippy。

## 执行顺序（不可乱）

`R1 → R2 → R3 → R4 → R5 → R6 → R7`，定义见 `docs/aimail-m1-remediation.md` §6。

- **R1 门禁先行**：`tools/check-carrier.py`（symbols + legacy 两段、`--layer`、`--update` 只许降）+ 两侧向量执行器。
  判据含"人为注入 → 变红 → 撤销回绿"，两段证据都要落盘。
- **R2 四个端口**：`ClockPort`/`LedgerPort`/`SessionPort`/`ContextPort` + `FakeHost`。`SessionPort::exists()` 必须是三态。
- **R3 内核补件**：HTTP 栈（默认 `tokio` + `reqwest`）、`pull::run(control, sink)` 驱动、`store/binding.rs`、
  preprocess 13 步、engine 编排、`pull_timing.json` 时序向量。
- **R4 FFI**：pyo3 导出集合 + `aimail-node`(napi) + ABI minor 1.1 + **L0 里加 core 冒烟**（不要用 maturin，太慢）。
- **R5 逐层替换**：L1 ident/auth → L2 store → L3 transport → L4 route/engine → L5 tools；
  **每层改调用后必须删旧实现**，并跑 `check-carrier --layer N --check` 归零 + L2 证据行字节比对。
- **R6 四平台打包**：本地只构 `linux-amd64`；其余三平台只在 GitHub Actions runner 编译（见计划 §3 表）。
- **R7 重新冻结**：M1.10 的冻结状态先改回"待收口"，三条 DoD 全绿后再签。

## 硬规则（违反即返工）

1. 任何"完成"必须附**可执行判据 + 证据路径**；脚本不存在就不许勾。
2. **L0 必须常绿**；每次提交前跑 `bash tests/L0/run.sh`。
3. 一次只切一层；不允许"顺手一起改"。
4. 三条棘轮只许降：G-I2 命中数、适配层行数、G-CARRIER 命中数。
5. 新旧实现并存必须有到期日与清理提交号，写进台账。
6. 提交信息写"为什么"，不写流水账；每块一个提交；每次推送前 `git log -1` 自查。
7. 不要修改 L2 夹具（`tests/L2/` 的 s1–s9）来解决这条线的需求；两条线互不阻塞。

## 已知陷阱（会直接让结论反向，务必看）

- **契约字面值棘轮会咬文档**：新写的 Markdown 里不要出现端点路径、头名、binding 文件名等契约字面值
  （跑 `python3 tests/L0/contract/check-contract-single-source.py` 验证）。
- **不要提交** `python/aimail/resources/`：它是 maturin 打包用的生成物，`.gitignore` 说明里写着"永不被提交"，
  提交了会让契约单源门禁 fail-closed。
- **L0 目前不构建 `_core`**：R4 之前任何 FFI 改动都无法在 L0 验证——这是设计好的顺序，不要试图跳过 R4 直接接线。
- **py 侧回调**：内核线程 `allow_threads` 后回调；回调内禁止再入内核（会死锁）。
- **napi 侧**：`ThreadsafeFunction` 必须 `ref`，否则 Node 事件循环无 pending handle 直接退出；退出路径要 `unref`。
- **sink 抛异常**：一律记 `Err` ⇒ 不 ack（保持 pending）+ 一行台账；不要两侧各自发明语义。
- **长任务**：一切超过 60 秒的命令用 `setsid nohup ... & disown` 后台跑；`pkill -f` 要用字符类
  （如 `run-matr[i]x.sh`），否则会杀掉自己。

## 交付物

- 代码：R1–R6 的提交（每步一个提交，提交信息含判据结论）。
- 文档：`docs/aimail-m1-remediation.md` §9 任务清单逐项打勾；§14 变更记录追加一行。
- 证据：`tests/evidence/m1-remediation/R{1..7}-*.log`（含"红一次 + 回绿"两段）。
- 结束时一句话结论：三条 DoD（D1/D2/D3）各自绿或红，红的要有 GAP 理由，不许含糊。

## 什么时候算做完

`docs/aimail-m1-remediation.md` §1 的三条 DoD 同时成立，且 R7 完成。在那之前**任何"基本完成"的说法都不许出现**。

## 并行线状态（不属于本任务，但会互相影响；2026-12-02 收尾时）

- **网关已发版 v1.0.23**（4 资产，tag 的 gate 全绿），`tests/env/pins.env` 已指向它，四个 sha256 为下载产物实测。
  该版本修的是长轮询租约（不再随响应释放），是 C15 网关级验收的前置。
- **C15 网关级判定 7 条全 PASS**（用已发布二进制、不带 `GW_BIN`）：
  证据 `tests/evidence/l2/c15-slot/published-v1.0.23-lease.json`。
- **5 宿主 s9**：dsh / hermes / pi / deerflow 全 PASS；openclaw 为 GAP 且已归因（网关侧有该信、
  openclaw 自己的台账在注入前 6 分钟起就没有新行 ⇒ 宿主侧 pull 间歇停顿；它单独跑与两宿主并发跑都 PASS）。
  证据 `tests/evidence/l2/c15-slot/five-host-c15-v1.0.23-postfix.md`。
- **纪律**：M1 补救（R1–R7）**不要改** `tests/L2/` 与网关仓库。openclaw 那条 GAP 属于宿主侧 pull，
  不是契约缺陷，**不许改成 PASS**。

=== PROMPT 结束 ===
