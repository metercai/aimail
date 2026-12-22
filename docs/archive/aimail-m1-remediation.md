# M1 补救实施计划（载体替换）

> **版本** v2 · 2026-12-02 · 仓库 `/home/ubuntu/aimail`（SDK）与 `/home/ubuntu/aimail-gateway`（网关）
> **执行者**：可能是一个全新的会话。本文件是唯一的执行依据；聊天记录不作依据。
> **一句话**：M1 的实质是"把契约行为换成 `rust/` 唯一实现、py/ts 只剩业务对接"。台账把它勾成完成了，
> 但代码里两个 SDK 仍各自实现契约。本文件定义"怎样才算真做完"，以及每一步的可执行判据。

---

## 0. 给新会话的 30 秒摘要

- 现状：内核 crate 大体齐了，**但 5 个面的行为仍在 py/ts 各自实现**，3 个面（HTTP 客户端、binding 存储、
  富化管线与编排、pull 驱动）连内核实现都缺。
- 已真下沉的只有：契约常量/命名/ABI/能力位/审计模板（经 `cargo xtask gen` 生成物）+ 工具 spec。
- 本轮（2026-12-02）已完成的只是**计划修正**（R0），代码一行没动。
- 要做的是 R1→R7，**顺序不可乱**：门禁先立，再补端口/驱动，再接 FFI，再删旧实现，最后打包与重签冻结。

## 1. 完成定义（DoD）

M1 只在下面三条同时成立时才算完成（缺一不可，任何一条不成立就不许签冻结）：

| # | 判据 | 判定命令 |
|---|---|---|
| D1 | **I2 归零**：两个 SDK 内不出现 HTTP 客户端、SSE 解析、HMAC 签名、FTS 建表 | `python3 tools/check-carrier.py symbols`（R1 新建） |
| D2 | **旧实现归零**：循环、路由决策、证据行措辞、binding 路径与权限在 SDK 侧全部删除 | `python3 tools/check-carrier.py legacy`（R1 新建） |
| D3 | **两个原生包 4 平台可装可 import**：pyo3 的 `aimail._core` 与 napi 的 Node 包 | CI `native-matrix` 四格 + 本地 `bash tests/L0/run.sh` 的 core 冒烟 |

**反面定义（以下都不算完成，本次漂移的四种形态）**：

1. 内核里有实现、有单测，但 SDK 没调用（"零接线"）。
2. SDK 调用了内核，但旧实现没删（双轨并存）。
3. 只有 linux-x64 能装，其余平台"应该能"（无证据）。
4. 出口表比执行判据宽（§5.1 缺"载体归零"——这是本次漂移的直接原因）。

## 2. 现状快照（2026-12-02 审计，可复现）

### 2.1 八面核对（权威清单：`docs/aimail-core-rust-inventory.md`）

| 面 | 内核实现 | 两侧已改调用 | 状态 |
|---|---|---|---|
| A 契约常量/词表 | ✅ 生成物覆盖命名/ABI/能力位/DID 头名/审计模板/工具 spec | ✅ 读生成物 | **已下沉（子集）** |
| A 剩余：端点、头名、pull 数值、激活错误码、binding 必填字段、ping/pong 前缀、skip 词表 | ❌ 生成物里没有 | ❌ py 11 / ts 17 处手写 | 未下沉 |
| B 身份与纯派生 | ✅ `aimail-ident` | ❌ | 内核完成、零接线 |
| C 签名 | ✅ `aimail-auth` | ❌ | 内核完成、零接线 |
| C SSE 解析 | ✅ `transport::sse` | ❌ | 内核完成、零接线 |
| C **HTTP 客户端** | ❌ transport 无 HTTP 依赖 | ❌ | **未实现** |
| C **pull 驱动** | 🟡 零件齐、无 `pull::run` | ❌ | 部分 |
| D binding 读写/扫描/分组/armable | ❌ store 里没有 binding | ❌ | **未实现** |
| D 目录/权限/原子写 | 🟡 store 内部有 | ❌ | 部分 |
| D alias/台账/snapshot/thread/FTS | ✅ store 有（fts5） | ❌ | 内核完成、零接线 |
| E 13 步富化 | ❌ 只有阶段枚举与 `run()` 骨架 | ❌ | **未实现** |
| F 路由/证据行 | ✅ `aimail-route` | ❌ | 内核完成、零接线 |
| G 编排（reconcile/分组/hot-add/拒绝记忆） | ❌ 只有 `DeliveryPlan` 映射 | ❌ | **未实现** |
| H 15 工具 | ✅ `aimail-tools`（154 向量） | ❌ | 内核完成、零接线 |

**结论数字**：真下沉 ≈ 1.5/8 面；内核完成但零接线 5 面；连内核实现都缺 3 面（HTTP/binding/富化+编排/驱动）。

### 2.2 复现命令（新会话开场必跑）

```bash
cd /home/ubuntu/aimail
git log --oneline -3                      # 期望含 743ba251（本计划）或更新
grep -rn "pub trait " rust/crates/aimail-host/src/lib.rs            # 期望只有 DID 面四个 trait
grep -rn "pub fn run" rust/crates/aimail-transport/src/pull.rs      # 期望无输出（驱动不存在）
grep -rn "SessionPort\|ClockPort\|LedgerPort\|ContextPort" rust/    # 期望无输出
grep -c "def _stream_round" pysdk/aimail/aimail_tools.py           # 期望 1（旧实现还在）
grep -rn "for (;;)" tssdk/packages/agent-aimail/src/core/address-code.ts | wc -l   # 期望 1
```

## 3. 平台矩阵（4 个，与网关 pin 同一张表）

| 网关 pin 名 | wheel tag | napi triple | 谁编译 | runner |
|---|---|---|---|---|
| `linux-amd64` | `manylinux_2_34_x86_64` | `linux-x64-gnu` | **开发机 + CI 复核** | `ubuntu-latest` |
| `linux-arm64` | `manylinux_2_34_aarch64` | `linux-arm64-gnu` | 仅 CI | `ubuntu-24.04-arm` |
| `macos-arm64` | `macosx_11_0_arm64` | `darwin-arm64` | 仅 CI | `macos-latest` |
| `windows-amd64` | `win_amd64` | `win32-x64-msvc` | 仅 CI | `windows-latest` |

纪律：本地 L0 **永远只跑 linux-amd64**；其余三平台只在 CI 编译，证据是 CI 产物 + 每平台一条 import/require 冒烟；
平台清单唯一来源 `tests/env/pins.env`；扩平台 = 该文件加一行 + 本表加一行 + CI matrix 加一格，不改代码。

## 4. 偏差清单（16 项，文件:行见 §2 与下表）

| # | 面 | 偏差 | 关键位置 |
|---|---|---|---|
| 1 | 载体 | `aimail-node` 不存在 | `rust/bindings/` |
| 2 | 载体 | `_core` 只导出 ABI 版本 + 能力位 | `rust/bindings/aimail-py/src/lib.rs` |
| 3 | 门禁 | L0 不构建 `_core` | `tests/L0/run.sh` |
| 4 | 打包 | 平台矩阵 1/4 | `.github/workflows/publish.yml` |
| 5 | 内核 | 无 `pull::run` | `rust/crates/aimail-transport/src/pull.rs` |
| 6 | 内核 | 缺 clock/ledger/session/context 端口 | `rust/crates/aimail-host/src/lib.rs` |
| 7 | 内核 | 引擎只有决策映射 | `rust/crates/aimail-engine/src/lib.rs` |
| 8 | 内核 | store 无 binding；两侧自管路径/权限 | `pysdk/aimail/aimail_base.py`、`tssdk/.../core/address-code.ts` |
| 9 | 内核 | preprocess 只有阶段枚举 | `rust/crates/aimail-preprocess/src/lib.rs` |
| 10 | 旧实现 | py 两套循环 | `aimail_tools._stream_round`、`com/system_pull.py` |
| 11 | 旧实现 | ts 循环 | `core/address-code.ts::startPolling`、`core/gateway.ts::streamRound` |
| 12 | 旧实现 | 签名各一份 | py `aimail_base`；ts `core/api-signature.ts` |
| 13 | 旧实现 | 证据行措辞各自实现 | `deerflow_plugin/runtime.py`、`openclaw/inbound.ts` |
| 14 | 门禁 | 无 I2 符号闸门 | `tests/L0/` |
| 15 | 门禁 | I5 三语言向量未落地 | 只有 Rust 跑 vectors |
| 16 | 门禁 | 无旧实现归零脚本 | `tools/`（不存在） |

## 5. 计划内部矛盾（已修，R0 完成）

| # | 矛盾 | 修正位置 |
|---|---|---|
| P-a | 端口清单只有 DID 面四个，缺 S2 依赖的四个载体端口 | `aimail-m1-carrier-migration.md` §3.2 补列 F25–F28（地基 24→28） |
| P-b | "napi 平台包"在范围里、无步骤承载 | 同文件 §4 新增 M1.11 载体接线 |
| P-c | 出口表比执行判据宽 | 同文件 §5.1 补三条硬判据（= 本文件 §1） |

## 6. 实施步骤

> 每步四件套：**改动清单（文件/符号）· 判据命令 · 证据落盘 · 回退**。估时按"一个熟悉仓库的会话"计。

### R0 计划修正 ✅（2026-12-02 完成）
- 产出：本文件 + 三处计划修正。提交 `743ba251`。
- 判据：`git show 743ba251 --stat` 含上述四份文档。

### R1 门禁先行（估 0.5 天）
**改动清单**
- 新建 `tools/check-carrier.py`：
  - `symbols` 段：统计 py/ts 中 HTTP 客户端、SSE 解析、HMAC、FTS 的符号族命中；
  - `legacy` 段：统计旧实现符号（见 §2.2 的 grep 全集，按层分组：ident/auth、store、transport、route/engine、tools）。
  - 基线文件 `tools/carrier-baseline.json`：`{"symbols": {...}, "legacy": {"layer1": N, ...}}`，**当前值即上限，只许降**。
  - 用法：`--check`（CI）、`--update`（仅允许降时通过）、`--layer <n>`（只看某层）。
- 新建 `tests/L0/pysdk/test_conformance_vectors.py` 与 `tssdk/packages/agent-aimail/test/conformance-vectors.test.ts`：
  读 `rust/crates/aimail-conformance/vectors/*.json`，用**本语言实现**复算期望值（I5）。
- `tests/L0/run.sh` 增加两行调用（`check-carrier.py --check`、pytest 会自然收到新测试）。

**判据**
```bash
# 1) 绿基线
python3 tools/check-carrier.py --check && bash tests/L0/run.sh      # 全绿
# 2) 人为注入必须变红（临时改、事后还原）
printf '\n# sse_probe = "text/event-stream"\n' >> pysdk/aimail/com/events.py
python3 tools/check-carrier.py --check || echo "RED as expected"
git checkout pysdk/aimail/com/events.py
# 3) I5 双侧红：把 py 侧某个向量期望值故意写错 → pytest 红；ts 侧同理 → vitest 红
```
**证据**：`tests/evidence/m1-remediation/R1-*.log`（含"红一次 + 回绿"两段输出）。
**回退**：脚本与基线单提交，回退不影响产品代码。

### R2 四个载体端口（估 0.5–1 天）
**改动清单**
- `rust/crates/aimail-host/src/lib.rs` 新增：
  - `ClockPort { now_ms() }`（测试用确定性实现 `ManualClock`）
  - `LedgerPort { line(template_id, fields) }`（模板只能取自 `aimail-contract`，调用方不能自拼字符串）
  - `SessionPort { exists(&key) -> Option<bool>; write(&key, msg) -> HostVerdict }`（三态，`None` 不得触发 session-gone）
  - `ContextPort { context() -> HostContext }`（只读，缺字段降级不 panic）
- 新增 `rust/crates/aimail-host/src/fake.rs`：`FakeHost` 同时实现四个端口，供 R3 的时序向量使用。
- 设计文档补一节"端口形状表"（`docs/aimail-core-rust-design.md` §5.5 追加）。

**判据**
```bash
cargo test -p aimail-host          # 含：确定性时钟 300 tick 不漂移、None 不触发 session-gone、缺字段不 panic
cargo clippy --all-targets         # 零告警（本仓库门禁要求）
```
**证据**：`cargo test` 输出；设计文档端口表 diff。
**回退**：纯新增 trait，无消费者前可整条回退。

### R3 内核补件 + `pull::run` 驱动（估 3–5 天，本轮最重）
**改动清单**（顺序执行，每项独立提交）
1. `rust/crates/aimail-transport`：引入 HTTP 栈（见 §10 D-5），新增 `http.rs`（错误信封归一、超时、进程稳定客户端 id 头）。
2. `rust/crates/aimail-transport/src/pull.rs`：新增
   `pub fn run<C: Control, S: Sink>(cfg: PullConfig, control: C, sink: S) -> RunReport`
   —— `Control { should_stop(), sleep(ms) }`（由 `ClockPort` 实现）、`Sink { deliver(batch) -> HostVerdict, ledger(line) }`。
   覆盖：auto 探测、连续失败才降级、健康轮重置 streak、ping 超时、单流寿命轮换、poll 自持间隔、重探节奏、取消。
3. `rust/crates/aimail-store/src/binding.rs`（新）：binding 读/写/扫描/去重/按 (asid, gateway) 分组/代表地址/armable 判定，
   路径与 0600/0700/原子写语义照抄现实现（**字节不变**）。
4. `rust/crates/aimail-preprocess/src/lib.rs`：补 13 步富化（含渲染信封的默认实现）。
5. `rust/crates/aimail-engine/src/lib.rs`：补编排（reconcile、分组、逐封重读 binding、hot-add、网关拒绝记忆、状态面）。
6. 新建 `rust/crates/aimail-conformance/vectors/pull_timing.json`：时序向量
   `connect → frame → deliver → ack → drop → poll → takeover → stop`，由 `xtask vectors` 重放；
   该文件同时被 R5 的 py/ts 复用（I5）。

**判据**
```bash
cargo test --workspace                                   # 全绿
cargo xtask vectors                                      # 含 pull_timing，且原有 195 例不回归
cargo xtask gen --check && cargo xtask freeze            # 不破冻结面
# 行为等价：binding 写入字节与今天一致
python3 - <<'PY'   # 用现实现写一份 binding，再用内核写一份，逐字节比较（由 R3 自带脚本提供）
PY
```
**证据**：`tests/evidence/m1-remediation/R3-*.log` + `pull_timing.json` 执行输出。
**回退**：每项独立提交；驱动未接线前不影响产品行为。

### R4 FFI 面 + L0 构建冒烟（估 2–3 天）
**改动清单**
- `rust/bindings/aimail-py/src/lib.rs`：导出 `anchor_id`、`thread_root`、`sign_v1`、`route_decide`、`evidence_line`、
  `preprocess_enrich`、`tool_spec_json`、`pull_run`（返回句柄 + `stop()`）。
- `aimail-contract::abi_version`：minor 1.0 → **1.1**；`cargo xtask gen` 重新生成两侧常量。
- 新建 `rust/bindings/aimail-node`（napi-rs）：导出同一集合；`package.json` 用平台子包命名（见 §10 D-1）。
- `tests/L0/run.sh` 增加 **core 冒烟**（不跑 maturin，避免把 L0 拖到分钟级）：
  `cargo build -p aimail-py` → 用 `importlib` 直接加载产物 → 断言 `abi_version()==(1,1)` + 调一次 `anchor_id`。

**判据**
```bash
bash tests/L0/run.sh                       # 含 [L0] core smoke: ok
cd tssdk && node -e "const c=require('./native'); if(!c.abiVersion) process.exit(1)"   # R4 提供脚本
cargo xtask freeze                          # ABI 表面清单同步且绿
```
**证据**：L0 日志 + node 冒烟输出。
**回退**：ABI minor 只增不改；回退 = 删导出 + 回到 1.0（不跨 major）。

### R5 两侧替换 + 删旧实现（估 5–8 天，按层，每层一次合入）
> 每层都必须：改调用 → 删旧实现 → `check-carrier --layer N` 归零 → L2 证据行字节比对。

| 层 | py 侧要改/删 | ts 侧要改/删 |
|---|---|---|
| L1 ident/auth | `com/anchor.py`、`com/thread.py`、`com/agent_system_id.py`、`aimail_base` 的签名 | `core/anchor-id.ts`、`runtime/session-router.ts`、`core/api-signature.ts` |
| L2 store | `com/binding.py`、`aimail_base` 的路径/权限/原子写 | `core/config.ts`、`core/address-code.ts` 的路径与 mode |
| L3 transport | `aimail_tools._stream_round`、`com/system_pull.py` 的循环 | `core/address-code.ts::startPolling`、`core/gateway.ts::streamRound` |
| L4 route/engine | `hermes_plugin`/`deerflow_plugin` 内联路由与证据行措辞 | `runtime/routing.ts`、`dsh/inbound.ts`、`openclaw/inbound.ts` 的措辞 |
| L5 tools | `aimail_tools` 15 工具语义 | `core/tools.ts`、`core/search.ts`、`core/board.ts` 等 |

**判据（每层）**
```bash
python3 tools/check-carrier.py --layer N --check      # 该层命中 0
bash tests/L2/hosts/run-release-gate.sh --quick      # 与基线矩阵比：证据行字节不变
cargo xtask gen --check && bash tests/L0/run.sh      # 全绿
```
**证据**：每层一个提交 + `tests/evidence/l2/<ts>-<host>/` 目录。
**回退**：按层回退（不回退已完成的下层）。

### R6 四平台打包 + 安装矩阵（估 1–2 天）
**改动清单**
- `.github/workflows/publish.yml`：maturin matrix 4 平台（见 §3）；新增 napi job（4 平台）。
- 新 job `native-smoke`：每个平台一条 `pip install <wheel>; python -c "import aimail; aimail._core.abi_version()"`
  与 `node -e "require('<tarball>').abiVersion()"`。
- npm 平台包策略按 §10 D-1 落地。

**判据**：4 条 CI 绿 + 产物 sha256 记录进 `tests/evidence/m1-remediation/R6-artifacts.txt`。
**回退**：只发 linux-x64（等同今天），其余平台标记"未支持"，不得虚报。

### R7 重新冻结（估 0.5 天）
- `docs/aimail-m1-carrier-migration.md` §5.1 三条打勾；
- `docs/aimail-m1-freeze.md` 增加"载体归零"一节（三条判据 + 证据路径）；
- `cargo xtask freeze` 以 ABI 1.1 重跑。

**判据**：D1/D2/D3 全绿 + `cargo xtask freeze` + `bash tests/L0/run.sh` + L2（`--quick` 起码）+ L3(dsh)。

## 7. 三条新门禁的设计

| 门禁 | 测什么 | 实现要点 | 误报处理 |
|---|---|---|---|
| **G-I2 符号棘轮** | SDK 内 HTTP 客户端/SSE 解析/HMAC/FTS 符号族 | 词表集中在脚本内；允许 `# carrier-allowed: <理由>` 行内豁免并单独打印，不静默丢弃 | 豁免只许新增不改（与既有 literal ratchet 同构） |
| **G-CARRIER 旧实现归零** | 按层统计旧实现符号命中 | 基线 JSON 每层一个数，`--update` 仅在数值下降时通过 | 同左；层内新增符号必须改名，不能平摊 |
| **G-I5 三语言向量** | py/ts 用本语言实现复算同一批向量 | py: pytest 读 JSON；ts: vitest 读同一 JSON；两侧失败信息要打印"期望/实际 + 向量名" | 向量本身的 `why` 字段是必填（已有先例） |

## 8. 执行纪律（每次提交都要过一遍）

1. **✅ 判据前置**：没有可执行脚本 + 证据路径，不许勾完成。
2. **出口 ≥ 执行**：出口表必须覆盖执行判据，不得更宽。
3. **三条棘轮只许降**：G-I2 命中、适配层行数、G-CARRIER 命中。
4. **一次只切一层**：L1→L5 顺序执行，每层跑 L2 证据行字节比对。
5. **双轨有到期日**：新旧并存必须写进台账并带清理提交号。
6. **L0 常绿**：每次提交前 `bash tests/L0/run.sh`；红了先修再提交。
7. **提交信息写"为什么"**，不写流水账；每块一个提交；推送前 `git log -1` 自查。

## 9. 任务清单（可直接当 TODO）

> 状态口径：`[x]` = **有可执行判据 + 证据路径且已跑绿**；`[ ]` 未做。R1/R2 已完成；R3 已按 §16 的
> S1/S2 完成两块（binding 字节等价、HTTP 栈），其余逐项 GAP 理由见 §15，执行顺序见 §16。

- [x] R1-a `tools/check-carrier.py`（symbols + legacy + `--layer` + `--update`）
- [x] R1-b 基线 `tools/carrier-baseline.json`（当前上限：symbols 61 / legacy 1:17 2:42 3:12 4:47 5:11）
- [x] R1-c py 向量执行器（pytest）：`tests/L0/pysdk/test_conformance_vectors.py`，覆盖 hmac_v1 / ident / did_constants
- [x] R1-d ts 向量执行器（vitest）：`tssdk/packages/agent-aimail/test/conformance-vectors.test.ts`，同一覆盖
- [x] R1-e `tests/L0/run.sh` 接线 + 红/绿各一次证据（`R1-carrier-gates.log`、`R1-i5-vectors.log`）
- [x] R2-a `ClockPort`/`LedgerPort`/`SessionPort`/`ContextPort`（`aimail-host::carrier`）
- [x] R2-b `FakeHost` + 设计文档端口表（`aimail-host::fake`、设计文档 §5.6）
- [x] R3-d `store/binding.rs`（字节等价 + 双写逐字节比较脚本）— **S1**（`S1-binding-bytes.md`）
- [x] R3-a transport `http.rs`（错误信封/超时/客户端 id/SSE 流）— **S2**（`S2-http-client.md`）
- [x] R3-b `pull::run` + 8 条时序分支单测 — **S3**（`pull_machine` 纯状态机 + `pull_run` 驱动；证据 `S3-pull-machine.md`）
- [x] R3-e preprocess 纯核（persona / recipients / 模板 / ctx）— **S5a**（`preprocess_enrich.json` 29 例；证据 `S5a-enrichment-core.md`）
- [x] R3-e role 模板查找（`prompt_rules` 落点）— **S5b-1**（`aimail-preprocess::roles`，7 例；证据 `S5b1-roles.md`）
- [x] R3-e B2 thread 摘要预载 — **S5b-2**（`aimail-preprocess::thread`，6 例；证据 `S5b2-thread-summary.md`）
- [x] R3-e 附件落盘策略（目录/命名/转换白名单）— **S5b-3**（`aimail-preprocess::attachments`，9 例；证据 `S5b3-attachments.md`）
- [x] R3-e B1 批量联系人画像（地址顺序 / 查询编码 / 解析 / 注入）— **S5b-4**（`aimail-preprocess::contacts` + `aimail-contract::endpoints`，9 例；证据 `S5b4-contacts.md`）
- [x] R3-e 提示词链（whoami > 校准 > board > 网关头）— **S5b-5**（`aimail-preprocess::prompt_chain`，7 例；证据 `S5b5-prompt-chain.md`）。**13 步的可下沉部分至此全部落地**；board 凭据写入仍属 `aimail-tools`（已有 154 例向量）
- [x] R3-f engine 编排：reconcile 计数/证据行/§8.4 状态面（**S5c**，`aimail-engine::reconcile`）+ hot-add 与逐封重读（**S5c-2**，`aimail-engine::arm`）；证据 `S5c-reconcile.md`、`S5c2-hotadd.md`
- [x] R4-a pyo3 导出集合（13 个）+ ABI 1.1 — **S6a**（`tests/L0/pysdk/core-smoke.py`；证据 `S6a-ffi.md`）
- [x] R4-a `pull_run` 句柄 + `stop()` — **S6b**（`PullSession.step/stop/state`；宿主驱动、无线程回调；证据 `S6b-pull-session.md`）
- [x] R4-b `aimail-node` 新 crate + node 冒烟 — **S6c**（`rust/bindings/aimail-node` + `tests/L0/node/core-smoke.mjs`；证据 `S6c-node.md`）；平台子包命名属 §10 D-1，随 S8 落地
- [x] R4-c L0 core 冒烟 — **S6a**（`cargo build -p aimail-py` + importlib 加载，不跑 maturin）
- [ ] R5-L1..L5 每层：改调用 / 删旧实现 / 该层归零 / L2 字节比对 — 🟡 L2-py 第一刀：`save_agent_config` 改调内核（`write_binding_json`，层 2 42→39；证据 `L2py-write.md`）；L2-py 第二刀：`atomic_write_private` 改调 `aimail_store::private`（层 2 39→38；证据 `L2py-private.md`）；L2-py 第三刀：`load_agent_config`/`list_agent_scope_bindings` 改调内核扫描（层 2 38→36；证据 `L2py-scan.md`）；L2-ts 第一刀：`agentConfigPath`/`saveAgentConfig` 改调内核（层 2 36→34；证据 `L2ts-write.md`）；L2-ts 第二刀：`loadAgentConfig`/`listAgentConfigs` 改调内核读取与扫描（层 2 34→32；证据 `L2ts-read.md`）；L2 批量：py `append_private` + ts `meta.ts` 路径与写入下沉（层 2 32→27；证据 `L2-batch2.md`）；L2 收尾：ts 生命周期写盘 + py 归档名下沉（层 2 27→22；证据 `L2-batch3.md`）；L2 字段策略下沉（`BindingDoc::persistable`，层 2 22→21；证据 `L2-policy.md`）；L2 收尾：目录与写盘统一（`ensure_private_dir`，层 2 21→12；证据 `L2-final.md`）；其余 🟡 **L1-py 基本完成**：auth（`compute_api_signature`，`L1py-auth.md`）+ ident（`anchor_id`/`anchor_header`/`chat_id_for`/`derive_agent_system_id`，`L1py-ident.md`）已下沉，层 1 17→**11**；ts 侧已下沉 anchor（`anchor-id.ts`）与 `threadRoot`（`session-router.ts`，层 1 9→6；证据 `L1ts-ident.md`）；ts 侧签名也已下沉（`api-signature.ts`，ABI 1.2 + `signV1Bytes`，层 1 6→4；证据 `L1ts-auth.md`）；**层 1 余 2 命中**（py `_signed_headers` 属 L3、py `thread_id_for` 属 D-4 宿主键）；ts asid 已下沉（`L1-close.md`）；ts `verifySignature` **经查无调用方，已删除**（`L1-delete-verify.md`）。余项：K1 已修、`thread_root` 已下沉（`K1-thread-root.md`）、py 宿主 webhook 签名已定性为宿主接线并豁免（`L1py-hmac-host.md`）；L2 批量 4：ts 最后六处真实私有写盘下沉 + 内核临时名唯一化（层 2 12→**6**；证据 `L2-batch4-ts-writes.md`），余 6 = 4 处声明形状 + 2 处口径待定；附件落盘已下沉（`L2-attachments.md`，ABI 1.5）；L2/FTS：`fts-index` 10→**0**（py/ts 三份实现 → 内核一份，ABI 1.4；证据 `L2-fts.md`）
- [ ] R6-a maturin matrix 4 平台 — **GAP：未做**
- [ ] R6-b napi matrix 4 平台 — **GAP：未做**
- [ ] R6-c native-smoke job ×4 — **GAP：未做**
- [ ] R7 冻结重签 + §5.1 打勾 — **GAP：未做**（D1/D2 尚有 190 命中，不能签）

## 10. 开放决策（未定则按"默认"执行）

| # | 决策 | 默认 |
|---|---|---|
| D-1 | npm 平台包怎么发（离线夹具装 tarball 解析不到子包） | 主包 + 平台子包发布到 registry；**CI 额外产出平台专用 tarball** 供 L2/L3 离线安装 |
| D-2 | windows 首轮验收范围 | 只要求"装得上 + import/require 通过"，不在 windows 跑 L2 |
| D-3 | sink 回调抛异常语义 | 记 `Err` ⇒ **不 ack**（保持 pending）+ 一行台账；写进契约，禁止两侧各自发明 |
| D-4 | 循环下沉后 SDK 侧保留什么 | 宿主生命周期、会话写入、模型交互、配置读取、`stop()`/取消映射 |
| D-5 | HTTP 栈选型（R3 需要） | `tokio` + `reqwest`（需要流式读 SSE）；不用阻塞客户端，避免与取消语义打架 |

## 11. 风险登记

| # | 风险 | 缓解 |
|---|---|---|
| 1 | GIL 回调死锁（py） | 内核线程 `allow_threads` 后回调；回调内禁止再入内核（运行时断言 + `core-reentry`） |
| 2 | napi 事件循环挂不住（ts） | `ThreadsafeFunction` 必须 `ref`；退出时 `unref` + release；专门一条"进程能退出"的测试 |
| 3 | 接线期间旧实现被加回来 | R1 门禁先落地；L2 证据行字节比对 |
| 4 | binding 字节漂移 | R3-d 用"双写逐字节比较"脚本，任何差异即失败 |
| 5 | 4 平台构建在 CI 失败 | 先用 D-2 的窄验收（能装能 import），再逐步加测试 |
| 6 | 与 L2 夹具线互相拖累 | 两条线分离：M1 补救不修改 L2 夹具；网关发版等"5 宿主 C15 一致"（见 §12） |

## 12. 并行线：L2 夹具与网关发版（不属于本计划，但会互相影响）

**当前状态（2026-12-02 收尾）**：网关已发版、pin 已提、C15 的网关级判定全绿，宿主侧 4/5 全 PASS，
剩 1 个已归因的 GAP。

| 项 | 状态 | 证据 |
|---|---|---|
| 网关修复 | **已发布 v1.0.23**（4 资产；tag 跑 gate: fmt/clippy/441 单测 + windows check 全绿） | `aimail-gateway` 的 `860aef1` + tag `v1.0.23` |
| pin | **`tests/env/pins.env` 已指向 v1.0.23**，四个 sha256 为下载产物实测 | 提交 `89cdc4b0` |
| C15 网关级判定（C1.1/C1.3/C1.4/C1.5/C1.7） | **7 条全 PASS**，用已发布二进制（不带 `GW_BIN`，走 gw_fetch 下载+校验） | `tests/evidence/l2/c15-slot/published-v1.0.23-lease.json` |
| 5 宿主 s9（C1.1 + 持有者不受影响） | dsh / hermes / pi / deerflow = **PASS×2**；openclaw = **GAP（已归因）** | `tests/evidence/l2/c15-slot/five-host-c15-v1.0.23-postfix.md` |
| 矩阵 | PASS=55 RED=0 GAP=1 N/A=4 | 同上 |

**openclaw 的 GAP 归因（不是契约行为，不要当缺陷修）**：网关日志有该信的 `email_received` 与入 pending
（五个宿主各一封，共 10 条），而 openclaw 自己的台账在注入前 6 分钟起就没有新行 ⇒ 它的 pull 在那段时间
不投递；同配置下它**单独跑**、**与 dsh 两宿主并发跑**都 PASS。下一步是查宿主侧 pull 的间歇停顿
（stream 掉线后是否卡在 poll 回落、或派发停顿），仍在 GAP，不许改成 PASS。

**夹具侧本轮修掉的三件事**（都在 `tests/L2/hosts/`，与 M1 载体替换无关，但会直接决定 C15 能否被判）：
dsh 的容器 s9 等待上限 300→900 s（kick 的 turn 最长 240 s，原上限让容器在 drain 前退出）；
pi 的 s9 自己启动 live rpc 会话（此前从未启动，探针进空槽）且 drain 不再停掉唯一在拉取的会话；
注入 Message-ID 唯一化 + ack 等待 180→300 s + 按"宿主台账里有没有 inbound"区分"信没到"(GAP) 与
"收到了不 ack"(RED)。

**并行纪律**：M1 补救（R1–R7）**不要改** `tests/L2/` 与网关仓库；那两条线的未决项写在这里，
由需要改动的一方另开提交并附证据。

## 13. 文档地图（谁是权威）

| 文档 | 角色 |
|---|---|
| `docs/aimail-core-rust-inventory.md` | **哪些该下沉**（8 面清单 + 判定口径） |
| `docs/aimail-core-rust-design.md` | **怎么做**（crate 职责、端口、§6 投递主流程、I1–I8 不变式、P0–P6） |
| `docs/aimail-m1-carrier-migration.md` | **里程碑与台账**（步骤、判据、执行记录；F25–F28 与 M1.11 已补） |
| `docs/aimail-m1-remediation.md`（本文件） | **怎么补救**（判据、步骤、门禁、交接） |
| `docs/aimail-m1-freeze.md` | 冻结面（R7 需增"载体归零"一节） |

## 14. 变更记录

| 日期 | 版本 | 变更 |
| 2026-12-04 | v74 | **把"分组在宿主侧、内核只管一条流"写成文档不变式**：一个 `gw_url` + 它的应收地址集 ⇒ 一个 poll 服务（多网关 ⇒ 多服务），关系由宿主维护，内核只守 SSE-poll 状态机与入站预处理，deliver/mapping 在宿主；并列出三条禁止项（一地址一服务/两态入口、宿主重造内核的循环、内核判断宿主分组）。落到 `docs/aimail-core-rust-design.md` §6.0，附两侧钉住的测试名。同批：py 删除按地址入口与其 695 行测试（py-core 5720→5526）、`aimail_agent` 只走分组入口、hermes mux 探针补白名单、C16 夹具改到内核 `anchor/` 边、ts/py 各加"两网关 ⇒ 两服务"用例；L0 全绿 |
| 2026-12-03 | v73 | **dsh 也接同一 pull 入口（删掉第三份 loop）**：`dsh/mail-hub.ts` 自己枚举+分组+`advance()/feed()` 循环（`startStream`/`StreamHandle`/`sleep`），既不 import 任何入口，也在用自造词表（`accepted/failed/skipped`）喂 `feed()` —— 内核只认 `accepted`/`rejected`/`skip{reason}`，等于宿主拒绝了信而内核收到没见过的词。改：`reconcile` 的分组结果直接交给 `startAgentPull({ members, serviceFor, signal, onEmail })`，删 `startStream`/`StreamHandle`/`sleep`/自造 ack 账行；`AgentPullHandle` 新增可选 `gatewayUrl`（`status()` 每网关一行需要）。ts-hosts 4398→**4343**、ts-core 5990→**5985**。**遗留**：py 的 `start_agent_pull_entries` 仍是 pre-V2（一地址一条流、无分组/provenance/V1 判定/fresh lookup/A' 审计行），与其在 py 里再抄一遍，下一步应把武装决策下沉到内核（新 FFI 出口 + ABI 1.20 + freeze 重签），两侧入口只剩「调它+投递」；见 `tests/evidence/m1-remediation/S7-one-pull-entry.md` §6。vitest 378 passed；L0 PASS |
| 2026-12-03 | v72 | **一个宿主可见的 pull 入口**：`core/index.ts` 曾同时导出 `startPolling`/`startSystemPull`/`startAgentPullEntries`(+`startAgentSystemGroups`)，宿主各挑一个 ⇒ pi 走的是没写账行的那条路（L2 里「进了链、无账行」的形态）。收敛为 `startAgentPull(opts): Promise<AgentPullHandle[]>`：`gatewayUrl` 在 ⇒ 武装该已解析组，否则武装 profile 拥有的（显式 `pool`，或按 `systemId`/`onlyEmail` 枚举）。`logEmail` 从 `system-pull` 的局部量变成 `SystemPullOptions.logEmail?`，`serviceFor` 一并留在 options；`StartAgentSystemGroupsOptions` 删除（6 字段 5 重复），组形状复用 `SystemPullOptions`。pi/openclaw 三处分支、`agentLevel` 热加挂全部改调这一入口；公开面只剩 `startAgentPull`。ts-core 5991→**5990**、ts-hosts 4418→**4398**（中途涨到 6060 是靠删重复还回的，没改名躲门禁）。dsh 的 `MailHub` 不调用任何入口（自己分组），需 `AgentPullHandle` 带 `gatewayUrl`/`lastEventAt` 才能收敛，本轮不动。vitest 378 passed；L0 PASS |
|---|---|---|
| 2026-12-03 | v71 | **pull 走 V2 聚合面 + 账行归内核**：网关已退役按地址的 pull 端点（410 `pull_scope_retired`），而内核 transport 的 `PENDING/ACK/STREAM` 仍是旧路径、适配层也没把 `AgentSystemId` 传下去 —— 五宿主在 L2 全部「邮件没进链」的根因。修：`AGENT_SYSTEM_*` 三端点 + `ServiceConfig.agent_system_id` + 路径选择器 + `X-Agent-System-Id` 统一上到每个 leg；`event: inbound`/`event: ack` 账行改由内核用 `Store::append_ledger` 写（适配层删掉渲染代码，py-core 5728→**5726**、ts-core 持平）。transport 92→**94** 单测；pi 快速档 **PASS 14 / RED 0 / GAP 0**；L0 PASS |
| 2026-12-03 | v70 | **addon 进包（D-1 的离线半边）**：新增 `scripts/build-native.mjs`，`pnpm build` 把 cdylib 复制为 `dist/native/aimail_node.<triple>.node`（一个平台一个包，同平台宿主共用同一 tarball）；加载器按 `AIMAIL_NATIVE_LIB` → 包内该文件 → checkout 的 `rust/target` 顺序解析，并在缺包时报出全部查找路径；`build-native` 若发现 `dist/native` 里有其它平台的二进制则直接失败。L2 改为**断言 tarball 内含 addon**（缺则 GAP 退出），不再靠挂载本地 debug 构建。实测安装 tarball 后 `resolveAddon()` 命中包内文件、`abiVersion() = [1,19]`、`PullService` 可用；L0 PASS |
| 2026-12-03 | v69 | **D1/D2 达成**：`check-carrier` 不再有任何层命中（L1–L5 全 0），剩余 5 条为带理由的 `carrier-allowed:` 豁免（DeerFlow 宿主线程键、发布缓存 0600、`binding_config_path` accessor、py/ts 的循环入口名）；唯一真重复 `_signed_headers` **不是豁免而是删除**——导出 transport 的 `signed_headers_json`（含宿主 `X-Agent-System-Id` 合并，ABI **1.19**、FFI **42**），客户端改为 `signed_headers()` 一层调用。门禁结论变为 `PASS — D1/D2 met: no contract behaviour owned by the SDKs`；pytest 339、L0 PASS。D3（四平台）仍未做 |
| 2026-12-03 | v68 | **L5 归零**：`aimail_base.on_binding_added(cfg)` 把宿主侧「绑定出现」的两个动作收成一个钩子，`aimail_address` 适配层只剩参数规整 + 一次内核调用 + 一个钩子（≤6 语句）→ **L5 0**、胶水 **14**、总命中 6。顺带修门禁第三类量错：`body_is_glue` 把 Python `#` 注释算作语句（`//`、`/* */` 已跳过）。14 个 `it.skip` 处置：2 个环境占位保留；10 个旧宿主传输用例删除用例体并改为指向新所有者的注释（`aimail-transport` 的 `pull_machine`/`service`/`pull_run` 与本包 `scripted(...)` 用例），**未做等价重写**（原本也不执行），`v2-pointer`/`system-pull-anchor-header` 同法；vitest 375 + **2** skip；L0 PASS |
| 2026-12-03 | v67 | **`aimail_address` 接线**：内核算执行层修三处对齐真实网关（成功判定=有 `raw_key`；`profile_dir` 的 `~` 展开+相对路径绝对化；`email_address` 与 `email` 双字段）；两绑定加 `tool_aimail_address`（py `allow_threads`、napi `AsyncTask`），`ActivateCode` 端口实现签名激活请求（含 `anchor_id` 与 `X-Agent-System-Id`）；py 适配层 242→约 45 行、ts `aimailAddress` 同一形状，热加/热停由 `added`/`removed` 驱动，两侧各自的 pointer 写/归档/暂停实现与导入删除。ABI **1.18**、FFI **41**、py-core 5893→**5722**、ts-core 6271→**5991**；L5 仍 **1**（`aimail_address` 的 `added` 分支含两个 hook，如实计数，见证据 §4）；L0 PASS |
| 2026-12-03 | v66 | **`aimail_address` 内核执行层**（owner 指示：先看完 ts 找共同点，主体下沉、适配留宿主）：逐条对齐 py 242 行与 ts `address-code.ts` 后，共同契约（五个动作、三种 bind 模式、pointer 归属、归档/暂停规则、激活落盘字段）进 `aimail-tools::lifecycle`，并消掉**三处已分叉**——带 code 时 ts 兑 code 而 py 走归档（按契约 §13.4 取 code 胜出）、单地址拒绝字段（合并 `existing_email`/`existing_emails`）、ts 独有的 `move`（拒绝：需重新激活）。宿主保留 profile 解析、address_model/context provider、热加/热停回调（内核用 `Outcome.added/removed` 说何时）、env gateway。本轮**无新 FFI、无宿主行为变化**；tools 单测 85→**98**；证据 `S7-address-kernel.md`；L0 PASS |
| 2026-12-03 | v65 | **同一标准回查已迁移工具**（owner 指示：最大化下沉）：`role_calibrator` 的「not activated」拒绝从适配层移进内核（`calibrator::may_call(configured, api_key)`，两绑定都传 `configured`）；`summary::read` 信封补 `success`，py/ts 不再由适配层各自加这一个字段（ts 原来加、py 不加，是第二处分叉），4 条 `summary_read` 向量随之更新。L0 PASS |
| 2026-12-03 | v64 | **L5 收口（同源）**：`send_mail` 的其余宿主逻辑一并进内核——附件解析（根/深度/跳过目录/上限/歧义措辞）、尺寸闸、multipart 上传、出站快照+附件复制+FTS 行、日志行渲染、三句 profile 拒绝；`Sender` 端口带 content-type，一个端口两种请求。搬之前两 SDK 的规则**已经分叉**（搜索根、多根命中、未找到/歧义措辞、失败是否中止、快照写盘方式），证据见 `S7-l5-send-one-implementation.md`。py/ts 适配层只剩「读配置 → 交根与时钟 → 追加内核给的日志行」。顺带修两处：outbound alias 被写进 `mail/` 而非 binding 目录（C8 永不命中）；`thread_bootstrapped` 对回复也报真。L5 4→**1**（仅 `aimail_address`）、胶水 12、tools 单测 73→**85**、py-core 6112→**5893**、ts-core 6271→**6178**；L0 PASS |
| 2026-12-03 | v63 | **L5 第五刀下半（ts `sendMail`）**：ts 的 sendMail 也只留宿主那半（附件解析/上传、outbox 快照、session 戳、`agentmail.log`），compose/retry/duplicate/GUARDRAIL/线程摘要全由 `aimail-tools::send` 负责；删 `buildMessageId`/`storeMessageMeta`/`loadMessageMeta` 与整套重试代码。内核成功封套多返回 `in_reply_to`/`references`/`cc`（宿主快照需要，而不是让快照去猜线程）。`sendmail.test.ts` 改为**本进程起真网关**：桩 `httpRequest` 在新路径上根本不会被调用，13 个用例原本全部超时；改写后线包/meta/快照/日志/线程头仍逐项断言，重试阶梯留在 Rust（脚本化 Sender）。ts-core 6366→**6271**、vitest **375**+14 skip；L0 PASS |
| 2026-12-03 | v62 | **L5 第五刀上半（`send_mail` 内核层）**：`aimail-tools::send` 新增 `Sender` 端口、`new_message_id`、`threading`（`fw:` 不设 In-Reply-To）、`verdict`（1/2/4/8 退避、409 `duplicate_send` 算成功、4xx 终态）、`GUARDRAIL`、`Envelope::to_payload`、`bootstrap_summary` 与 `send()` 组合（先写 meta 再发、成功后才记 alias 与线程摘要）；`aimail-store::meta::write` 补上出站 meta 写的唯一实现。tools 单测 62→**73**；**无新导出、宿主行为不变**、L0 PASS |
| 2026-12-03 | v61 | **L5 第四刀（ts 侧）**：`manageContacts`/`emailSummary`/`setEmailSummary` 改调内核，ts 工具定义 4→2（余 `sendMail`、`searchMail`），L5 7→**5**、胶水 7→**9**、ts-core 6433→**6366**。顺带修两个真缺陷：napi 的两个工具导出原本同步发 HTTP（**阻塞 libuv**，D1 的坑）→ 改 `AsyncTask`；`set_email_summary` 的非字符串 summary 被适配层强转成空串 = **静默删除**，改为传 JSON 值由内核 `SUMMARY_MUST_BE_STRING` 判定。vitest 383→**380**（`contacts.test.ts` D6 组改到工具接缝，网线断言已在内核 `call_tests`）；L0 PASS |
| 2026-12-03 | v60 | **L5 第三刀**：`manage_contacts` 下沉——内核不只给验证与信封，还给「这个 intent 发什么请求」（`contacts::Call` + `call_for` + `finish`），两绑定只剩三步；适配层 90→15 行，`_GatewayClient` 的三个白名单方法删除。ABI **1.16**、FFI **39**。**门禁第三处量错**：`body_is_glue` 把多行签名的参数行当语句（2 条读成 7 条），改为按括号深度区分签名与函数体（TS 签名末尾的 `{` 属函数体，需扣除）；L5 9→**7**、胶水 5→**7**、py-core 6451→**6348**、tools 单测 60→**62**、pytest 335→**341**；L0 PASS |
| 2026-12-03 | v59 | **L5 第二刀**：`role_calibrator` 下沉——`aimail-tools::calibrator`（`WELCOME_PATH`/`welcome_body`/`not_activated`/`envelope`）、transport 的 `signed_headers_for` 成为公开的唯一签名规则、两绑定各一导出（py `allow_threads`、napi `AsyncTask`）、py 适配层只剩读 config。ABI **1.15**、FFI 37→**38**。**门禁再校准**：`body_is_glue` 改按括号深度折续行（原本数物理行，把 4 条语句的委托读成 8 条）；L5 10→**9**、胶水 4→**5**、py-core 6494→**6451**；L0 PASS |
| 2026-12-03 | v58 | **门禁按实现校准**：L4 只计第二份实现/措辞（`session-gone` 等契约词汇不再算）→ **0**；L5 增加「胶水」判定（≤6 语句且调内核）并单列计数；L2 因此 6→3。**L5 第一刀**：`email_summary`/`set_email_summary` 的线程解析与读写进 `aimail-tools::summary`，FFI 加两导出、ABI **1.14**；L5 11→**10**、tools 单测 52→**55**；L0 PASS |
| 2026-12-03 | v57 | 审计行归内核：新增 FFI `ledger_line(name, fields)`（py+napi）、契约补 `PULL_DISABLED`（9 条模板）、5 个 py 常量与 4 处 ts 模板删除；宿主只决定「这行写哪里」。L4 35→**14**（余下全是证据词与契约取值，无决策代码）、FFI 34→**35**、ABI **1.13**、py-core 6489→**6476**；L0 PASS |
| 2026-12-03 | v56 | 第 3 步 py 收尾：删 `process_inbound_mail`/`preprocess_mail_payload`（306 行）/`handle_ping_pong`/`send_pong`/`_log_ping_event`/`com/thread.py::resolve_session`，两个插件与 `aimail_agent` 改吃内核 payload 与 `session_id`/`resolution`；补 `moved_from` 字段（两绑定 + parseStep + 投递字典）供宿主证据行 → ABI **1.12**。py-core 6961→**6489**、L4 41→**35**、pytest 335；freeze 7 面 hold、L0 PASS |
| 2026-12-03 | v55 | 修一个静默回归：**内核吞掉 ping 之后没人回 pong**（py 的 `send_pong` 只在被删的链里、ts 一直没有）。`Link` 增加 `send`（keepalive 的回复半边，宿主看不见这封信，只能由内核回）、`Intercepted::Ping` 带 `reply_to`、`HttpLink` 走签名的 `POST /api/v1/send`，脚本 link 记录并可用 `link_sends()` 断言；新增用例（永不 Deliver + intercepted=1 + pong 主题/收件人 + ledger）。transport 91→**92**；无 FFI/ABI 变更；L0 PASS |
| 2026-12-03 | v54 | 第 3 步收尾：**三个宿主都只做映射+投递**——openclaw 的 `session_key` 归属定案（宿主选、内核记；`PullDeliveryResult.accepted.session_id` 回传实际用的 key）、pi 只 `sendUserMessage`；**删宿主两套链**：`processInboundMail` 及专属 helper、`runtime/routing.ts`、`runtime/session-router.ts` 与其用例，`threadRoot` 改调内核。ts-core 7001→**6433**、ts-runtime 473→209、ts-hosts 4482→4409、L4 45→**41**；vitest 383+14；L0 PASS |
| 2026-12-03 | v53 | 第 3 步上段：**dsh 只做映射+投递**（删 `processInboundMail`/`decideInboundDelivery` 调用，消费 `step.session_id/resolution/thread_root`；`_role_prompt` 由内核写进 payload）；顺带修掉**两个绑定 key 拼写不同**的契约裂缝（napi 输出 camelCase、pyo3 snake_case ⇒ ts 侧每处强转都读到 `undefined`，id 变 0、会话 id 从不回传）——统一为 snake_case，新增 `parseStep` 与一条防回归用例。ts-core 7042→**7001**、ts-hosts 4488→4482、L4 47→**45**；pi/openclaw 留案（会话模型不同，见证据） |
| 2026-12-03 | v52 | 第 2 步：**E1 直属回复进内核**——`aimail-route` 增 `Direct` 与 `DirectEdge`/`current_anchor`，`LocalRouter` 从本地记录读「父信是 outbound + 它的 session/anchor」；优先级 C16 > E1 > 线程 > 新建；直投**不写线程账本**（与 ts 同形）；`route_decide` 追加三个可选参数；ABI **1.11**。route 单测 7→**11**、transport 89→**91**；L0 PASS |
| 2026-12-03 | v51 | 第 1 步收尾：入站 **step 14c 三件套**下沉（本地 meta 总写、快照与 FTS 行按绑定里的 `save_raw_snapshots` 门控，先文件后行；失败只进 ledger 行不拖垮投递）；三处照抄细节写进代码（meta 整份重写、thread_id 保留尖括号、入站索引行 thread_id 为空）。transport 单测 87→**89**；`aimail-transport → aimail-tools` 一条注明理由的临时依赖边；**preprocess parity 完整**；无 FFI/ABI 变更；L0 PASS |
| 2026-12-03 | v50 | 第 1 步中段：入站 **step 10 联系人注入**下沉——新增 `ProfileSource` 端口 + `HttpProfiles`（内核客户端 + 同一套签名头）、`with_profiles` 测试/宿主自有目录接缝；顺序与失败语义照抄宿主实现（发件人排第一、失败不注入但邮件照常交付，两条都有服务级用例）。transport 单测 85→**87**；无 FFI/ABI 变更；L0 PASS |
| 2026-12-03 | v49 | 第 1 步上半：入站 **步骤 4–9 下沉**（`aimail-preprocess::headers`：头显示名解析 + `recipients`/`sender` + `direct_message`/`mentioned`），修掉内核旧逻辑丢掉头里显示名的偏差；py 三个嵌套 helper 提升为模块级供向量生成，`preprocess_inbound` 改调它们。向量 253→**273**、preprocess 单测 52→**61**、py-core 6969→**6961**；pytest 371、L0 PASS |
| 2026-12-03 | v48 | **作用域口径确认**：D1 管契约运输，宿主投递（DeerFlow thread/run、OpenClaw hooks）本就是宿主的活；`webhook_secret`/`webhook_url` 退役（owner：CLI/bridge 已废）——删本地生成、网关 secret 同步整段、两个 admin 客户端方法、`aimail_base` 三个 helper 与 `import secrets`、内核 `persistable()` 的排序特例、ts `AgentConfig` 两个字段；删 6 条测被删行为的用例。py-core 7097→**6969**、ts-core 7046→**7042**、pytest 371；freeze 7 面 hold、binding 字节仍 442 B 一致 |
| 2026-12-03 | v47 | 两处豁免的判决：**删** `replay_inbound_delivery`（含 `resolve_inbound_replay_target`/`ensure_binding_webhook_secret`/`target_for`/`on_email=None` 回退，`on_email` 改必填）——它服务的是已退役的 push 语义，且是第二条投递路径；**迁** deerflow run API（`_post`/`_get` → `_ffi.http_request_bytes`，URL/auth/幂等键/读回语义留宿主）。`carrier-allowed:` 8→**1**、py-core 7243→**7097**、pytest 377 |
| 2026-12-03 | v46 | D1 收口：**宿主侧 HTTP 全部归内核**——py `_request`/`download_attachment`/`replay_inbound_delivery`、ts `GatewayClient` 默认传输与 `downloadAttachment` 改走 `http_request`/`http_request_bytes`；`http-client` 10→**0**；根因是 pyo3 调用全程持 GIL（同进程测试替身 3.00s 超时），四个做 I/O 的导出释放 GIL，`PullService` 改 `Arc<Mutex<..>>` 让并发读等锁而不是报借用；napi 侧 `AsyncTask`（libuv 线程）同理；删 `_CLIENT_ID`/`CLIENT_ID`/`urllib` import；ABI **1.10**；py 383、vitest 479+15、py-core 7275→7243、ts-core 7048→7046 |\n+| 2026-12-02 | v45 | L3 收尾：dsh hub 迁到服务；**删除宿主侧传输**（`SseStream`/`streamRound`/`streamProbe`/`pullList`/`pullAck`、`PullSession`/`SseReader`/`StreamHandle` 三个 FFI 类）；`sse-parse` 6→**0**、legacy 层 3 5→**2**、ts-core 7223→7048；ABI **1.9**；vitest 479+15 |
| 2026-12-02 | v44 | L3-ts：`startPolling` 改 `advance/feed`（ts-core 7385→**7223**、legacy 层 3 6→5）；`startAgentLevel` 默认入链不再重复预处理；12 条旧传输契约用例显式 skip 并注明原因；顺带修掉 `advance` 交付信箱身份而非投递地址的缺陷（`email` 字段）；vitest 484+15 |
| 2026-12-02 | v43 | L3b-1（内核侧）：`aimail-transport::blocking` 同步门面（单 runtime + 按 base_url 缓存连接池）、`http_request`/`http_request_bytes`/`StreamHandle`、`open_stream_with_timeout` + `read_chunk`（区分关闭/停滞/重置）；适配层切换**暂缓**——测试替身按 urllib 写的，切过去真实连接把流测试拖成 60s 且收不到帧（详见 `L3b-kernel-http.md`）；ABI **1.7**、FFI 34 |
| 2026-12-02 | v42 | L3a：SSE 解析下沉（内核 `SseReader` 类，py `_StreamEvents` / ts `SseStream` 只做翻译）；`sse-parse` 17→**11**、legacy 层 3 12→11、py-core 7584→7546、ts-core 7419→7385；ABI **1.6** |
| 2026-12-02 | v41 | 附件落盘下沉：`aimail-store::attachments`（布局 + `0700/0600` + 原子 + 字节写），`sanitize_message_id` 上移 `aimail-contract`（三处文件命名同一条规则）；四处调用点三种不一致（两处 0644、一处先写后 chmod）收敛为一处；ABI 1.4→**1.5**、FFI 32；py-core 7593→7584、ts-core 7426→7419 |
| 2026-12-02 | v40 | FTS 整条下沉（判据：公共 + 可一致）：schema 统一为 `direction` + `att_text` + `thread_id` + trigram（回退 unicode61）+ `PRAGMA user_version` 不符即重建；py/ts 三份实现 → 内核一份，`fts-index` 10→**0**（D1 首个归零组）；ABI 1.3→**1.4**、FFI 30；py-core 7819→7593、ts-core 7659→7426；顺带修掉 ts 扫盘回退的 `count:0` 与 MATCH 空结果不回退两处偏差 |
| 2026-12-02 | v39 | 判据落为"两问"（公共逻辑 + 要求可一致）：指针文档（3 份→1）与 board 凭据（路径+文档+token 4 处→1）下沉 `aimail-store`；ABI 1.2→**1.3**、FFI 23→28；py-core 7854→7819、ts-core 7674→7659、ts-hosts 4522→4501，契约字面量 119→105；并把 abi 次版本从三处测试字面量里拿掉（面是否兼容由 freeze 具名清单判） |
| 2026-12-02 | v38 | L2 批量 4：ts 最后六处真实私有写盘下沉（`ensurePrivateDir`/`writePrivateText`，含两处 sync 调用点——napi 本就是同步，无需新导出）+ 内核临时名改唯一（`<pid>.<seq>`，修掉共享 `<path>.tmp` 的 ENOENT 隐患）；层 2 12→**6**，ts-hosts 基线 4547→4522 |
| 2026-12-02 | v1 | 首版：目标、4 平台矩阵、16 项偏差、R0–R7 |
| 2026-12-02 | v2 | 补：八面核对表与复现命令、每步改动清单/判据/证据/回退、三条门禁设计、执行纪律、任务清单、风险登记、并行线、文档地图 |
| 2026-12-02 | v3 | §12 更新为"网关已发版 v1.0.23 + pin 已提 + C15 网关级全 PASS + 宿主侧 4/5 PASS + openclaw 归因 GAP"；补夹具侧三项修复与并行纪律 |
| 2026-12-02 | v37 | 删除 ts `verifySignature`（无调用方的死代码，注释所述的 v1 路由已退役）；ts-core 7693→7674 |
| 2026-12-02 | v36 | L1 收尾：ts asid 下沉 + ts 入站验签行内豁免；层 1 4→2、hmac-sign 1→0（并纠正上一轮两处表述） |
| 2026-12-02 | v35 | L2 收尾：私有目录/写盘统一（py + ts 八处）；层 2 21→**12**，L2 从 42 降到 12 |
| 2026-12-02 | v34 | L2：绑定字段策略下沉（`persistable`）；层 2 22→21、py-core 7859 |
| 2026-12-02 | v33 | L2 收尾批量：ts 激活/pause 四处私有写 + py 归档名规则下沉；层 2 27→22 |
| 2026-12-02 | v32 | L2 批量：py 日志追加 + ts meta 路径/写入下沉；层 2 32→27，两侧行数只降 |
| 2026-12-02 | v31 | L2-ts 第二刀：读取/扫描下沉（`read_binding_json`/`scan_bindings_json`）；层 2 34→32、ts-core 只降 |
| 2026-12-02 | v30 | L2-ts 第一刀：`bindingPath` 导出 + ts 路径与写入下沉；层 2 36→34、ts-core 只降 |
| 2026-12-02 | v29 | L2-py 第三刀：binding 查找与 agent-scope 扫描下沉；层 2 38→36、py-core 行数只降 |
| 2026-12-02 | v28 | L2-py 第二刀：私有文件写入统一（`aimail_store::private` + `write_private_text`）；层 2 39→38 |
| 2026-12-02 | v27 | L2-py 第一刀：绑定写入下沉（`write_binding_json`，py+napi），字节等价已证；层 2 42→39 |
| 2026-12-02 | v26 | L1-ts(auth) 落地：`signV1Bytes`（Buffer）+ ABI 1.2 + `computeApiSignature` 下沉；层 1 6→4、hmac-sign 3→1 |
| 2026-12-02 | v25 | L1-ts 落地：anchorId/anchorHeader/threadRoot 改调内核，I5 两条声明式偏差自动失效并删除；层 1 9→6 |
| 2026-12-02 | v24 | ts 侧 `native` 入口落地（`src/native.ts` + `./native` 导出 + 3 例判据，含「进程能退出」与 fail-closed）；ts 侧下沉可开工 |
| 2026-12-02 | v23 | L1-py 收尾：宿主 webhook 签名定性为宿主接线（层 1 10→9、hmac-sign 4→3），层 1 只剩 ts 半边 |
| 2026-12-02 | v22 | K1 修复（内核 `thread_root` 切分字符串形态 references）+ `thread_root` 下沉；层 1 17→10 |
| 2026-12-02 | v21 | L1-py(ident) 落地：三个纯派生下沉，层 1 17→11；**发现内核 `thread_root` 对字符串形态 references 不切分**（已回退并登记） |
| 2026-12-02 | v20 | L1-py(auth) 落地：签名实现下沉；同时修掉载体门禁把**调用点**计入 `hmac-sign` 的盲点（18 里有 14 个是调用点，真实实现 4 处）；层 1 17→15 |
| 2026-12-02 | v19 | S7 前置落地：源码 checkout 的 `_core` 加载缝（staging + 新套件 + gitignore），py 侧 L1 由此解锁；ts 侧待 S8 的 `native` 入口 |
| 2026-12-02 | v18 | S6c 落地：`aimail-node`（napi）+ `node tests/L0/node/core-smoke.mjs` 接进 L0；**R4 收口**，下一步 S7（L1–L5 逐层替换） |
| 2026-12-02 | v17 | S6b 落地：`PullSession`（step/stop/state，宿主驱动、无 GIL 回调）+ 状态机不再自写台账（避免未填占位符进日志），向量随之更新 |
| 2026-12-02 | v16 | S6a 落地：pyo3 13 个导出 + ABI minor 1.1 + L0 core 冒烟（importlib，不跑 maturin）；修冻结面 FFI 解析缺陷（`#[pyo3(...)]` 夹在中间会漏看导出） |
| 2026-12-02 | v15 | S5b-5 落地：提示词链（严格优先级、只认一个命中、半匹配不注入）；**S5 的可下沉部分完成**，R3 收口，下一步 S6（FFI/ABI 1.1） |
| 2026-12-02 | v14 | S5b-4 落地：B1 批量画像（发送者排第一、查询编码与 Python 逐字一致、非 200 不半注入），端点常量进 `aimail-contract`；S5 只剩 board 邀请/凭据 |
| 2026-12-02 | v13 | S5b-3 落地：附件落盘策略（按消息分目录、basename 守卫、docx/xlsx/html 转 md、PDF 不转）；S5 剩余 B1/board |
| 2026-12-02 | v12 | S5b-2 落地：B2 thread 摘要预载（线程 id 与写路径同源、三种 miss、不造空字段）；S5 剩余 B1/附件/board |
| 2026-12-02 | v11 | S5b-1 落地：role 模板三级查找（common.md 仅 board 通道）；S5 剩余 B1/B2/附件/board 四处 I/O |
| 2026-12-02 | v10 | S5c-2 落地：hot-add（只动变化的流）与逐封路由/重读（别人的信 unknown、暂停 paused）；S5 只剩 13 步的 I/O 部分 |
| 2026-12-02 | v9 | S5c 落地：`aimail-engine::reconcile`（streams≠bindings、全暂停/无 key 两种不 arming 的行）+ §8.4 状态面；S5 剩余 I/O 部分与 hot-add |
| 2026-12-02 | v8 | S5a 落地：富化的纯核（persona / recipients / 模板 / ctx 九键）下沉到 `aimail-preprocess::enrich`，期望值由已发布 Python 生成并进向量（9 文件 / 251 例）；S5 的 I/O 部分仍待做 |
| 2026-12-02 | v7 | S4 落地：`pull_timing.json` 12 例回放 + xtask 执行器 + 冻结面登记；R3 只剩 S5（13 步富化 + 编排） |
| 2026-12-02 | v6 | S3 落地（`pull_machine` + `pull_run`，8 条时序分支与 D-3 语义各有判据）；§16 状态更新，S4 成为下一步 |
| 2026-12-02 | v5 | 按新评估重排为 S1–S8（§16）；S1（`store/binding.rs` 字节等价）与 S2（transport `http.rs`）已落地并附证据 |
| 2026-12-02 | v4 | R1 落地（`tools/check-carrier.py` + 基线 + py/ts 向量执行器 + L0 接线 + 红/绿证据）、R2 落地（四个载体端口 + `FakeHost` + 设计文档 §5.6）、`HostVerdict` 收敛为一份（`aimail-types`）；补 §15 GAP 台账 |

---

## 15. GAP 台账（2026-12-02 本轮收尾状态）

> 规则：**没跑过的不许勾**。本节逐条写"为什么没做、卡在谁身上、下一步第一件事"，供下一个会话直接接。
> 三条 DoD 当前判定：**D1 红（61 命中）、D2 红（129 命中）、D3 红（无 4 平台产物）**。
> 因此 M1 **不能重签冻结**，R7 未做。

### 15.1 本轮已完成（可复跑）

| 项 | 判据 | 证据 |
|---|---|---|
| R1 门禁 | `python3 tools/check-carrier.py --check`（绿）+ 注入 `event-stream` 变红 + 撤销回绿 + `--update` 拒绝上升 | `tests/evidence/m1-remediation/R1-carrier-gates.log` |
| R1 I5 | py pytest / ts vitest 各"绿 → 改坏向量 → 红 → 还原 → 绿"，且**新增向量文件无执行器即红** | `tests/evidence/m1-remediation/R1-i5-vectors.log` |
| R2 端口 | `cargo test -p aimail-host`（14）+ `-p aimail-contract`（10）+ `cargo clippy --all-targets -D warnings` + `cargo xtask freeze` | `tests/evidence/m1-remediation/R2-carrier-ports.log` |
| L0 | `bash tests/L0/run.sh` → `PASS — all gates green`（含新增 carrier 门禁与两组向量套件） | L0 日志见提交说明 |

### 15.2 未完成项（逐条理由）

| # | 项 | 状态 | 为什么没做 / 下一步第一件事 |
|---|---|---|---|
| G3-a | transport `http.rs`（错误信封/超时/进程稳定 client id） | **已完成（S2）** | `aimail-transport::http`：`Reply` 归一（status 权威 / 数组→data / 非 JSON→body / 无答复→status 0）、`X-Aimail-Client` 进程内稳定、poll 与 stream 两套超时、`StreamResponse::next_chunk`。证据 `S2-http-client.md` |
| G3-b | `pull::run(control, sink)` + 8 条时序分支 | 未做（下一步 S3） | 前置已解除：`http::HttpClient`（S2）与 `FakeHost`（R2）都在。第一步：纯状态机 `PullMachine`（事件进、Effect 出）实现 8 条（auto 探测 / 连续失败才降级 / 健康轮重置 streak / ping 超时 / 300s 轮换 / poll 自持 / 600s 重探 / 取消），再用它驱动 `HttpClient` |
| G3-c | `pull_timing.json` 向量 + 执行器 | 未做 | 依赖 G3-b：`cargo xtask vectors` 会拒绝"没有执行器的向量文件"，所以必须先有回放器，再落向量 |
| G3-d | `store/binding.rs`（字节等价） | **已完成（S1）** | `aimail-store::binding`：有序文档（`serde_json` 的 `preserve_order`）+ 读/写/扫描/去重/分组/代表/armable/fresh_target；`scripts/compare-binding-bytes.py` 双写四项全等。证据 `S1-binding-bytes.md` |
| G3-e | preprocess 13 步 | 未做 | 体量最大的一块（py 约 408 行 / ts 869 行）；依赖 G3-d 的 store 与 R2 的 `ContextPort`（已就绪） |
| G3-f | engine 编排（reconcile/分组/hot-add/拒绝记忆/状态面） | 未做 | 本轮只补了 `HostVerdict` 五态到 `DeliveryPlan` 的映射（`Unconfirmed` ⇒ 视同 Delivered；`Unsupported` ⇒ deferred）；下一步：分组与 hot-add 接 R2 端口 |
| G4 | pyo3 导出集合 + ABI 1.1 + `aimail-node` + L0 core 冒烟 | 未做 | ABI minor 仍是 0，所以 `cargo xtask freeze` 依旧绿；一旦导出集合落地，必须同时改 `freeze::versions` 的期望值（这是"改冻结面 + 抬 minor"的规范路径） |
| G5 | R5-L1..L5 逐层替换 | 未做 | 门禁已就位，五层命中数就是待办清单：L1 17 / L2 42 / L3 12 / L4 47 / L5 11。每层做完必须 `--layer N --check` 归零 + `--update` 锁定，再跑 L2 证据行字节比对。**注意：不能靠 `--update` 平摊，只能靠删代码** |
| G6 | 四平台打包矩阵 | 未做 | 与载体无关的 CI 工作；本地只许构 linux-amd64 |
| G7 | R7 重签冻结 | 未做 | D1/D2/D3 全红 ⇒ 按计划 §1 不许签；`docs/aimail-m1-freeze.md` 的"载体归零"一节也还没写 |

### 15.3 本轮发现的两个真实缺陷（已记录，未修）

1. **TS `threadRoot` 与内核/ Python 不一致**（`R1-i5-vectors.log` 的 `[I5-ts] GAP ident.json#11/#12`）：
   TS 只读小写 `in-reply-to` 头、且没有 `Message-ID` 头回落，而 `ident.json` 的两个用例要求
   "头名大小写无关 + Message-ID 回落"。**不修**的理由：`check-core-boundary` 的 `ts-runtime`
   行数棘轮只许降，修它要加 20+ 行；R5-L1 会把 `threadRoot` 整体删掉改调内核，那才是正确落点。
   已用"声明式偏差"钉住：一旦有人修好，ts 向量套件会红并要求删掉这条声明。
2. **`HostVerdict` 曾经有两份**（`aimail-transport::pull` 与 R2 新增的 `aimail-host` 各一份，变体集不同）。
   本轮收敛为 `aimail-types::HostVerdict` 五态（`Accepted`/`Unconfirmed`/`Skipped`/`Failed`/`Unsupported`），
   宿主端口、循环判定、引擎映射三处读同一份；`grep -rn "pub enum HostVerdict" rust/crates` 现在只有 1 处。

### 15.4 纪律执行情况

- 本轮的**产品代码改动只有注释级**：`pysdk/aimail/deerflow_plugin/runtime.py` 与
  `tssdk/.../openclaw/inbound.ts` 各加 `carrier-allowed:` 行内豁免（说明"这是宿主本地 API，
  不是契约传输"），用来让 D1 的符号棘轮不把宿主本地调用算成漂移。没有改任何行为。
- 未改 `tests/L2/`，未改网关仓库，未改 L0 夹具。

---

## 16. 执行计划 S1–S8（2026-12-02 按新评估重排，替代 §6 的顺序约束）

§6 的 R1–R7 是**能力划分**，不是执行顺序：R3 里六块互相有依赖，R5 又必须先有 R3/R4。按实测依赖重排为
S1–S8，每块仍是一块一提交、一块一判据。**顺序约束只有两条**（其余可并行）：

1. `S3` 需要 `S2` 的客户端形状（`Link` = `http::HttpClient` + `StreamResponse`）；
2. `S7`（逐层替换）必须排在 `S5/S6` 之后——否则适配层会先长胖再删，撞 `check-core-boundary` 的行数棘轮。

| 序 | 块 | 对应 §6 | 状态 | 判据（命令） | 证据 |
|---|---|---|---|---|---|
| S1 | `store/binding.rs`（读/写/扫描/去重/分组/代表/armable/fresh_target + 双写字节比较） | R3-d | **✅ 完成** | `python3 rust/crates/aimail-store/scripts/compare-binding-bytes.py`；`cargo test -p aimail-store`（47） | `S1-binding-bytes.md` |
| S2 | transport `http.rs`（信封归一 / 两套超时 / 进程稳定 client id / SSE 逐块） | R3-a | **✅ 完成** | `cargo test -p aimail-transport`（53 + 5 socket） | `S2-http-client.md` |
| S3 | `pull::run` + 8 条时序分支（纯 `PullMachine`，I/O 在外层） | R3-b | **✅ 完成** | `cargo test -p aimail-transport pull_machine`（11 例）+ `pull_run`（4 例，含 D-3 语义） | `S3-pull-machine.md` |
| S4 | `pull_timing.json` + `xtask vectors` 执行器 + py/ts 复用 | R3-c | **✅ 完成** | `cargo xtask vectors`（222 例 / 8 文件）+ 注入即红 + 两侧声明式缺口 | `S4-pull-timing.md` |
| S5 | 13 步富化 + engine 编排 | R3-e/f | ✅ **可下沉部分完成**：纯核（S5a）、编排（S5c/S5c-2）、role 查找（S5b-1）、B2 摘要（S5b-2）、附件落盘（S5b-3）、B1 画像（S5b-4）、提示词链（S5b-5） | `cargo xtask vectors`（251 / 9）+ `-p aimail-engine`（22）+ `-p aimail-preprocess`（49） | `S5a-…`、`S5c-…`、`S5c2-…`、`S5b1-…`…`S5b5-prompt-chain.md` |
| S6 | pyo3 导出集合 + ABI 1.1 + `aimail-node` + L0 core 冒烟 | R4 | ✅ **完成**：S6a（13 导出 + ABI 1.1 + py 冒烟）、S6b（`PullSession` 句柄）、S6c（napi crate + node 冒烟） | `bash tests/L0/run.sh` 含 core 冒烟；`node -e "require('./native').abiVersion()"`；`cargo xtask freeze` | `S6-ffi.md` |
| S7 | L1→L5 逐层替换（每层：改调用 → 删旧实现 → 该层归零 → L2 字节比对） | R5 | 待 S6 | `python3 tools/check-carrier.py --layer N --check` == 0；`bash tests/L2/hosts/run-release-gate.sh --quick --only dsh` | 每层一个提交 + `tests/evidence/l2/<ts>-<host>/` |
| S8 | 四平台 matrix + native-smoke + 重签冻结 | R6/R7 | 待 S7 | D1/D2 归零 + D3 四格 + `cargo xtask freeze` | `S8-artifacts.txt` |

### 16.1 每块的"进门条件 → 出门判据"细节（省下一次重新摸索）

- **S3**：`PullConfig`（interval/limit/mode/limits）、事件枚举（`StreamAccepted` / `StreamDropped` / `PollEmpty` /
  `PollFailed{streak}` / `PingTimeout` / `Rotated` / `Tick` / `Stop`）、`Effect`（`OpenStream` / `Poll` / `Ack(ids)` /
  `Sleep(ms)` / `Ledger(template, fields)` / `Stop(reason)`）。8 条分支各自"事件序列 → 期望 Effect 序列"，
  退避与轮换全部走 `ClockPort::monotonic_ms`，不许出现 `Instant::now()`。
- **S4**：向量文件同时被 `cargo xtask vectors`、py pytest、ts vitest 读，因此字段必须与
  `ident.json` 同构（`why` 必填 + `cases[]`）；xtask 里没有 arm 的文件会让 `vectors` 直接红，这是有意的。
- **S6**：一次定完导出集合，再一次抬 `abi minor`（`xtask/src/freeze.rs::versions` 的期望值要同提交改），
  否则会出现"ABI 说 1.1 但导出还是 1.0 那三个函数"的半态。
- **S7** 每层固定四步，顺序不能换：① 改调用（SDK 调内核）② 删旧实现 ③ `--layer N --check` 归零 ④
  `--update` 锁定基线 → 再跑 L2 字节比对。**禁止**用 `--update` 把命中在层间平摊。
- **S8**：本地只构 `linux-amd64`；其余三平台证据只能来自 CI 产物 + 每平台一条 import/require 冒烟。

### 16.2 现在就能开工的两件事

S3 与 S5 的前半（13 步富化的纯函数部分）互不依赖，可以并行；S3 是主线（它决定 S4 能否落地）。
S1/S2 已完成，所以本节的 S3 是唯一没有前置的块。

### 16.3 S5 进门清单：13 步富化在两侧的落点（下一块开工时直接用）

S5 是最后一块"补件"（量最大：py 约 408 行 / ts 869 行），进门时不需要重新找代码，按下面这张表逐项搬。
两侧行号是本次实测；**判据是"同一封样例信 → 同一份富化 JSON"**（py 侧先产 golden，Rust 侧比对），而不是逐行翻译。

| # | 步骤 | py（`aimail_base.preprocess_mail_payload`） | ts（`core/preprocess.ts`） | 备注 |
|---|---|---|---|---|
| 1 | 头解析（显示名） | 1052–1099 | 124–153 | 先取显示名再剥头 |
| 2 | recipients / sender | 1099–1119 | 557–590 | |
| 3 | persona 从 `to` 提取 | 1120–1146 | 86–123 | `persona.profile@domain` |
| 4 | persona 校验 + `direct_message` / `mentioned` | 1147–1179 | 628–647 | persona-aware 匹配 |
| 5 | B1 画像批量（一次联系人往返） | 1180–1209 | 648–675 | 走工具侧 `manage_contacts` |
| 6 | B2 thread_summary 预载（纯本地） | 1210–1231 | 676–704 | 读本地 store（S1 已就位） |
| 7-8 | 附件下载 → md | 1232–1300 | 154–210 | 缺 key/配置时降级，不 panic |
| 9 | board 邀请/凭据、WhoAmI 询问 | 1318–1326 | 211–234 | |
| 10 | role_calibrator（welcome / persona 更新） | 1327–1358 | — | ts 侧在 tools |
| 11 | board 上下文注入（board_id / board_role） | 1359–1369 | 211–234 | |
| 12 | L4 网关头 → L5 本地 prompt_rules | 1370–1408 | 798–838 | 规则就在本地，不联网 |
| 13 | 剥后端字段 + 入站日志 + `build_ctx` 模板 | 1301–1317 / 1321+ | 705–797 | 模板占位符语义要下沉，取值留宿主 |

**判据（S5 完成的三条，缺一不可）**：
1. `cargo test -p aimail-preprocess` 含"同一样例信 → golden JSON"的比对（至少 6 个样例：普通信 / 回复信 / ping / 带附件 / 带 persona / 带 prompt_rules）；
2. `cargo xtask vectors` 增一个 `preprocess.json`（同样的样例，两侧可复用）；
3. `bash tests/L2/hosts/run-release-gate.sh --quick --only dsh` 的入站证据行字节不变。

**不要**在本块顺手改 `check-core-boundary` 的行数基线：13 步搬完后再一次性降（否则 ts/py 两侧同时长胖，棘轮必红）。

### 16.4 S7-L1 进门条件（ident/auth 层）—— ✅ 已解决（方案 1 落地）

**2026-12-02 更新**：选方案 1 并落地——`tests/L0/pysdk/core_stage.py` 在 pytest 之前把 `lib_core.so` 复制成 `pysdk/aimail/_core.abi3.so`（`.gitignore` 忽略），conftest 调用它，新套件 `test_ffi_source_checkout.py` 钉住「checkout 里 `_ffi` 可 import + ABI 一致 + 产物未被跟踪」。证据 `S7-pre-ffi-seam.md`。**TS 侧仍缺同样的缝**：`agent-aimail` 还没有 `native` 入口（§10 D-1 的平台子包命名），所以 L1 的 ts 半边要等 S8 的打包决策，py 半边可以先做。

<details><summary>原始三条路径（保留作为决策记录）</summary>

S7 的每一层都是同一套四步（改调用 → 删旧实现 → `--layer N --check` 归零 → `--update` 锁定 → L2 字节比对），
但 **L1 有一个前置**，不解决会连 pytest 都跑不起来：

`pysdk/aimail/_ffi.py` 用 `from . import _core` 加载扩展，这是**安装后的布局**（`aimail/_core.abi3.so`）。
在源码 checkout 里没有这个文件，`import _ffi` 直接抛 `CoreUnavailable`。而 L1 的第一步就是让
`com/anchor.py`、`com/thread.py`、`aimail_base.compute_api_signature` 改调 `_ffi` —— 于是 435 个 pytest 会在
collection 阶段就红。

三条可选路径（**按推荐顺序**，都要在 L1 的第一个提交里定下来并在 §14 记一行）：

1. **L0 里 stage 一份**：`tests/L0/stage-core.sh` 在 pytest 之前把 `rust/target/debug/lib_core.so` 复制成
   `pysdk/aimail/_core.abi3.so`（gitignore），与仓库既有的 `tests/L0/stage-resources.sh` 同构。优点：pytest 与
   wheel 走同一条 import 路径；缺点：需要在 L0 末尾清理，且要核查 `test_wheel_layout.py` 的
   `CoreUnavailable` 断言不会因 staged 文件改变语义。
2. **`_ffi` 加 dev-load seam**：环境变量（如 `AIMAIL_CORE_LIB`）存在时按路径 `spec_from_file_location` 加载。
   优点：不动 L0 布局；缺点：一个"开发回退"入口可能掩盖 wheel 里缺扩展的真实故障，必须 fail-closed（文件不存在即
   抛同一条 `CoreUnavailable`），并且要在 §15 记成有到期日的临时开关（纪律 5）。
3. **L0 跑 `maturin develop`**：最接近发布，但把 L0 从 ~2.5 分钟推到分钟级，与 R4-c 的取舍直接冲突 —— 不推荐。

L1 的删除清单（`--layer 1` 的 17 处命中就是它）：

| 侧 | 改调用 | 删掉 |
|---|---|---|
| py | `com/anchor.py::anchor_id/anchor_header`、`com/thread.py::thread_root/chat_id_for/thread_id_for`、`com/agent_system_id.py::derive_agent_system_id`、`aimail_base::compute_api_signature` | 上列函数体（保留薄封装名，避免调用点全改） |
| ts | `core/anchor-id.ts::anchorId/anchorHeader`、`core/api-signature.ts::computeApiSignature`、`runtime/session-router.ts::threadRoot` | 同上；顺带消掉 I5 里 `ident.json#11/#12` 两条声明式偏差（R1 记录的那两个 TS 差异） |

**顺序纪律**：先删旧实现再改调用会红一片，所以是"改调用 → 立刻删 → 跑 `--layer 1 --check`"。若某一步让
`check-core-boundary` 的行数或符号指标上升，说明新代码把契约行为又写了一遍 —— 停下来重画，不要调基线。

</details>

### 15.5 本轮发现的内核偏差（待修，不要忘记）

| # | 偏差 | 后果 | 修法（下一步） |
|---|---|---|---|
| K1 | `aimail_ident::thread_root` 对**字符串形态**的 `references` 不按空白切分、也不去尖括号 | 网关发字符串形态时，每封回信都落进新线程 | ✅ **已修**（2026-12-02）：`first_ref` 切分去括号 + `ident.json` 两条字符串形态用例 + `com/thread.py` 改调内核；证据 `K1-thread-root.md` |
