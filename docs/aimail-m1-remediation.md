# M1 回归计划：把"载体替换"真正做完

> 立此文档的原因：M1 的台账已把 M1.5–M1.9 勾成 ✅，但代码里两个 SDK 仍各自实现契约，
> 内核只被 `xtask` 引用来跑向量。不是进度落后，是**出口标准比执行标准宽**，于是"没接线的
> 内核"也能被勾成完成。本文件把目标、平台矩阵、偏差、补救步骤与防漂移机制一次写清，
> 后续所有"完成"都按这里的判据判。

## 0. 目标（唯一判据，三条缺一不可）

M1 的真实目标 = **载体替换**：契约行为由 `rust/` 唯一实现；py/ts 只保留业务对接（宿主生命周期、
会话、回调、模型交互），不得再实现契约。

1. **I2 归零**：两个 SDK 内不出现 HTTP 客户端、SSE 解析、HMAC 签名、FTS 建表（符号级棘轮）。
2. **旧实现 grep 归零**：`reconcile`/`pull` 状态机、路由决策、证据行措辞、binding 路径与权限
   在 SDK 侧的旧实现全部删除（脚本可判，见 §5）。
3. **两个原生包在 4 平台可装可 import**：pyo3 的 `aimail._core` 与 napi 的 `@aimail/core`。

任何一步如果不满足这三条之一，**不许勾 ✅**，也不许签冻结。

## 1. 平台矩阵（4 个，与网关 pin 对齐；开发机只做 1 个）

| 网关 pin 名 | maturin wheel tag | napi triple | 谁编译 | GitHub runner |
|---|---|---|---|---|
| `linux-amd64` | `manylinux_2_34_x86_64` | `linux-x64-gnu` | **开发机**（本地唯一构建）+ CI 复核 | `ubuntu-latest` |
| `linux-arm64` | `manylinux_2_34_aarch64` | `linux-arm64-gnu` | 仅 CI | `ubuntu-24.04-arm` |
| `macos-arm64` | `macosx_11_0_arm64` | `darwin-arm64` | 仅 CI | `macos-latest` |
| `windows-amd64` | `win_amd64` | `win32-x64-msvc` | 仅 CI | `windows-latest` |

规则（写死，避免再漂）：

- **本地 L0 永远只跑 `linux-amd64`**：快、可复现，不引入交叉编译工具链。
- 其余三平台**只在 CI runner 上编译**，证据是 CI 产出的 wheel/tarball + 每个平台一条 import 冒烟。
- 平台清单的**唯一来源**是 `tests/env/pins.env`（网关四资产已在其中）。新增平台 = 该文件加一行 +
  上表加一行 + CI matrix 加一格；不改代码、不改契约。
- 刻意**不**现在扩 musllinux / macOS-x64 / win-arm64：它们不属于当前 4 平台口径，
  以后要加按上一条规矩加。

## 2. 偏差清单（2026-12-02 代码审计结论）

| # | 面 | 偏差 | 证据 |
|---|---|---|---|
| 1 | 载体 | `aimail-node` 不存在 | `rust/bindings/` 只有 `aimail-py` |
| 2 | 载体 | `_core` 只导出 ABI 版本与能力位（四位全假），无行为 | `rust/bindings/aimail-py/src/lib.rs` |
| 3 | 门禁 | L0 不构建 `_core`，FFI 改动无法在 L0 验证 | `tests/L0/run.sh` 无构建步骤 |
| 4 | 打包 | 平台矩阵 1/4 | 发布工作流单 runner |
| 5 | 内核 | `pull::run(control, sink)` 不存在，只有零件 | `rust/crates/aimail-transport/src/pull.rs` |
| 6 | 内核 | 缺 clock/ledger/session/context 四个端口 | `rust/crates/aimail-host/src/lib.rs` 只有 DID 面四个 trait |
| 7 | 内核 | 引擎只有决策映射，没有投递链 | `rust/crates/aimail-engine/src/lib.rs` |
| 8 | 内核 | 存储 crate 零消费者，路径/权限仍由两侧自己管 | `python/aimail/aimail_base.py`、`tssdk/.../core/address-code.ts` |
| 9 | 内核 | preprocess/tools/engine 无运行时消费者 | 依赖图只有 contract/types 被 binding 用 |
| 10 | 旧实现 | py 侧两套循环仍在 | `aimail_tools._stream_round`、`v2/system_pull.py` |
| 11 | 旧实现 | ts 侧循环仍在 | `core/address-code.ts` 的 `for(;;)`、`core/gateway.ts::streamRound` |
| 12 | 旧实现 | 签名各一份 | py `aimail_base`；ts `core/api-signature.ts` |
| 13 | 旧实现 | 证据行措辞各自实现 | `deerflow_plugin/runtime.py`、`openclaw/inbound.ts` |
| 14 | 门禁 | 无 I2 符号闸门 | 现有测试只判"语言隔离" |
| 15 | 门禁 | I5 三语言向量未落地 | 只有 Rust 跑向量 |
| 16 | 门禁 | 无"旧实现归零"脚本 | 计划 §4.4 的判据无法执行 |

## 3. 计划本身的三个矛盾（已在本轮修正）

| # | 矛盾 | 修正 |
|---|---|---|
| P-a | §3.2 端口清单只有 DID 面四个，但 §6 规范点 S2 与 P3 依赖 clock/ledger/会话端口 | `aimail-m1-carrier-migration.md` §3.2 补列 F25–F28 四个载体端口 |
| P-b | §1.1 把"napi 平台包"写进 M1 范围，但 §4 没有任何步骤承载它 | 新增 **M1.11 载体接线**（含 napi） |
| P-c | §5.1 出口表不含"两侧调用内核/旧实现归零"，比 §4.4 执行判据宽 | 出口表补三条（= 本文 §0 的三条） |

## 4. 补救步骤 R0–R7

每步四件事：**做什么 / 判据（可机械执行）/ 证据落盘 / 回退**。

### R0 计划修正（本轮）
- 改 §3.2（补四端口）、§4（加 M1.11）、§5.1（补三条出口判据）；本文档入库。
- **判据**：三处 diff 与本文 §0/§3 逐条对应；`git grep` 得到 §0 三条判据的原文位置。
- **回退**：文档单提交，可整条回退。

### R1 门禁先行（防止继续漂）
- **G-I2 符号棘轮**：统计两个 SDK 内 HTTP 客户端/SSE 解析/HMAC/FTS 的命中数，写成"当前值为上限、
  只许降"的 JSON 基线（与现有 boundary ratchet 同构）。
- **G-CARRIER 载体归零脚本**：`tools/check-carrier-zero.py`，断言 SDK 侧旧实现符号不存在，
  输出"还剩哪些"。
- **G-I5 三语言向量执行器**：py 与 ts 各一个测试，读同一份 `vectors/*.json`。
- **判据**：人为在 py 侧加一处 SSE 解析 → G-I2 与 G-CARRIER 同时变红；撤销后回绿。
  G-I5 在 py/ts 各故意写错一个期望值 → 两侧各自变红。
- **证据**：`tests/evidence/m1-remediation/R1-gates-redgreen.log`。
- **回退**：门禁脚本与基线一个提交，回退不需要改代码。

### R2 补端口（P3 的前置，形状一次定死）
- `aimail-host` 增加 `ClockPort`、`LedgerPort`、`SessionPort`、`ContextPort`，形状与 §6 S2 一致；
  附假宿主实现（无网络、确定性时钟）。
- **判据**：假宿主能在无网络环境下驱动一轮投递决策（`clock.now()` 可注入、`ledger` 收行、`sessions.exists()` 三态）。
- **证据**：`cargo test -p aimail-host` + 一节设计文档（端口形状表）。
- **回退**：端口是新增 trait，无消费者前可整条回退。

### R3 `pull::run(control, sink)`（循环下沉）
- 实现驱动：聚合客户端、SSE/poll 两模式、节奏与回落、取消、统计；
  事件序列做成**时序向量**：连接 → 帧 → 投递 → ack → 掉线 → 回落 → 轮询 → 接管 → stop。
- **判据**：该向量在假宿主 + 确定性时钟下逐事件一致；`cargo xtask vectors` 增加该文件；
  且同一向量文件可被 R5 的 py/ts 复用。
- **证据**：`vectors/pull_timing.json` + 对应执行器输出。
- **回退**：驱动与向量同提交；未接线前无行为影响。

### R4 FFI 面 + L0 构建（让"内核可被调用"变成常态）
- `aimail-py` 导出 ident/auth/route/engine/preprocess/tools/pull 的最小可用面；
  新建 `aimail-node`（napi）导出同一集合；ABI minor 1.0 → 1.1。
- **L0 增加**：构建 `_core`（linux-x64）并跑一条冒烟；`node -e` 加载 `@aimail/core` 并跑一条同款冒烟。
- **判据**：L0 内两条冒烟绿；`cargo xtask freeze` 的 ABI 表面清单同步更新且绿。
- **证据**：L0 日志 + freeze 输出。
- **回退**：ABI minor 只增不改；若需回退，删导出并回到 1.0（不跨 major 即可）。

### R5 两侧替换 + 删旧实现（按层，一次一层）
顺序：ident/auth → store（binding 路径/权限/原子写）→ transport（循环）→ route/engine（含证据行措辞）→ tools。
- **每层判据**：G-CARRIER 该层命中归零；L2 对应证据行**字节不变**；G-I2 命中数下降。
- **证据**：每层一个提交 + L2 证据目录。
- **回退**：每层独立提交，可单层回退（不回退已完成的下层）。

### R6 四平台打包 + 安装矩阵
- CI 增加 matrix（§1 表）：three CI-only platforms；本地仍只构 linux-x64。
- npm 平台包策略（见 §7 决策 D-1）；wheel 按 maturin matrix 产出。
- **判据**：4 平台各一条"装得上 + import/require 通过"的 CI 证据；`npm pack` 产物含对应平台的 `.node`。
- **证据**：CI run 链接 + 产物 sha256 记录。
- **回退**：只发 linux-x64（与今天等价），其余平台标记"未支持"，不得虚报。

### R7 重新冻结
- M1.10 的冻结状态改为"待收口"；R0–R6 全绿后重新签署。
- **判据**：§0 三条 + `cargo xtask freeze` + L0/L2 绿 + L3（dsh）跑通。
- **证据**：新的冻结声明一节，写明本轮的判据与证据路径。

## 5. 防漂移机制（本计划的核心，比步骤更重要）

五条硬规则：

1. **✅ 判据前置**：任何一步勾 ✅ 必须附"脚本/命令 + 证据路径"。脚本不存在 ⇒ 不许勾。
   （本次漂移的根因就是 M1.5–M1.9 的判据只有"crate 有测试"，没有"两侧已调用"。）
2. **出口 ≥ 执行**：§5.1 出口表必须包含 §4 每步的执行判据；出口比执行宽就等于允许漂移。
3. **三条棘轮只许降**：G-I2 命中数、适配层行数、旧实现 grep 命中数。
4. **一次只切一层**：每步只替换一个契约面，并跑 L2 证据行字节比对；不允许"顺手一起改"。
5. **双轨有到期日**：任何"新实现 + 旧实现并存"必须写进台账，带清理提交号；无到期日不许合并。

三条新门禁（R1 落地，全部进 L0）：G-I2、G-CARRIER、G-I5。

## 6. 依赖与批次

```text
R0 ─▶ R1 ─▶ R2 ─▶ R3 ─┬─▶ R4 ─▶ R5 ─▶ R7
                      └─▶ R6 ────────────┘
```

- R0/R1 可与 L2 夹具线（5 宿主 C15）并行；网关发版仍排在"5 宿主 C15 一致"之后。
- R5 是唯一允许分多次合入的步骤（按层），其余每步一次合入。

## 7. 开放决策（需要 owner 定，否则按建议执行）

| # | 决策 | 建议 |
|---|---|---|
| D-1 | npm 平台包怎么发（L2/L3 离线装 tarball，子包无法解析） | 主包 + 平台子包发布到 registry；同时 **CI 额外产出平台专用 tarball** 供离线夹具安装（两轨都有，互不替代） |
| D-2 | windows 平台的 pyo3/napi 首轮验收范围 | 只要求"装得上 + import/require 通过"，不在 windows 上跑 L2 |
| D-3 | sink 回调抛异常的语义 | 记 `Err` ⇒ **不 ack**（mail 保持 pending）+ 一行台账；写进契约，禁止两侧各自发明 |
| D-4 | 循环下沉后 SDK 侧保留什么 | 只保留：宿主生命周期、会话写入、模型交互、配置读取、`stop()`/`AbortSignal` 映射 |
