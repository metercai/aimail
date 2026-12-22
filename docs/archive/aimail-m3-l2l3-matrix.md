# AIMail M3 L2/L3 矩阵（M3.8）

状态：**M3 L2 五宿主 quick、四宿主 full、Hermes/openclaw full 单跑、dsh S9 DID 重跑、gateway/PI-Desktop gate、M3 L2 s10/s11/s12 五宿主与 dsh s12 模式矩阵已通过；M3.8 与 M3.8.1 补丁的 L3 4 平台 × 4 宿主矩阵均 16/16 cells PASS。** 未执行/未通过项不得写成通过。
参考：[M3 执行计划 §5](aimail-m3-execution-plan.md)、[L2 host harness](../tests/L2/hosts/README.md)、
[L3 GATE](../tests/L3/GATE.md)、[发布说明](aimail-m3-release-notes.md)。

## 0. M3.9 supplement 复验（2026-12-18）

发布版本与完整门禁记录见 [M3.9 发布说明](aimail-m3.9-release-notes.md)。

- L2 五宿主 full（published gateway v1.3.0；`L2_M3=1`）：dsh PASS=53、pi PASS=51、openclaw
  PASS=52、hermes PASS=52、deerflow PASS=53，全部 RED=0/GAP=0。run：
  [dsh](https://github.com/metercai/aimail/actions/runs/50141346777)、
  [pi](https://github.com/metercai/aimail/actions/runs/50145001228)、
  [openclaw](https://github.com/metercai/aimail/actions/runs/50141357795)、
  [hermes](https://github.com/metercai/aimail/actions/runs/50141362928)、
  [deerflow](https://github.com/metercai/aimail/actions/runs/50141367790)。
- C15 lease conformance PASS（run
  [50145879550](https://github.com/metercai/aimail/actions/runs/50145879550)，full TTL）。
- PI-Desktop plugin 0.4.0：本地 plugin gate PASS；[plugin-v0.4.0](https://github.com/metercai/aimail/releases/tag/plugin-v0.4.0)
  四平台 `.piplug` 已发布（run [50188617713](https://github.com/metercai/aimail/actions/runs/50188617713)）。
- L3 4 平台 × 4 宿主结果见下方 §M3.9-L3（发布后手动复验）。

### M3.9-L3（发布后复验）

**16/16 cells PASS**（4 平台 × 4 宿主；失败 cell 按既有口径独立重跑）。run 与逐 cell
映射见 [M3.9 发布说明 §5](aimail-m3.9-release-notes.md#5-l3-发布后复验)。

## 1. L0 基线（本机，2026-12-15）

| 范围 | 结果 |
|---|---|
| did-sdk `cargo test --locked --all-features` | 70 passed |
| chain-sdk `cargo test --locked --all-features` | 134 passed |
| chain-owner `cargo test --locked --all-features` | 71 passed |
| AIMail Rust（native exclusions） | 489 passed |
| PyO3 unit tests | 2 passed |
| aimail-gateway `cargo test --locked --all-features` | 480 passed（含 V4、SMTP receiver trusted、M3 L2 修复回归） |
| Python L0 | 303 passed（安装 `maturin` 后 wheel-layout 通过） |
| TypeScript | 61 files / 394 passed / 2 skipped；`tsc --noEmit`、`pnpm run build` PASS（L0 逐文件进程隔离） |
| vectors / freeze / gen | 307 cases PASS / freeze PASS / gen check PASS |
| L0 contract gates | boundary/carrier/legacy/zero-bridge/file-ownership/contract-source PASS |

M3 L2 evidence lives under `tests/evidence/l2/`. It is local/pre-release gateway evidence
(`local-m3-f3484c3`; the 2026-12-16 s10/s11/s12 additions use `local-m3-b0bc32b`), not
published-gateway verification.

| M3 L2 check | 结果 | 证据 |
|---|---|---|
| 五宿主 quick（s1 s2 s3 s4 neg） | **PASS=89 RED=0 GAP=0 N/A=4** | `m3-20261215-five-quick/` |
| dsh S9 with DID second client (`L2_SLOT_SECOND=1`) | **PASS=21**；真第二进程用 host DID，409+宿主持续 ack | `m3-20261215-dsh-s9-rerun/` |
| 四宿主 full（Q10：dsh/pi/hermes/deerflow，含 s9） | **PASS=75 RED=0 GAP=0 N/A=3** | `m3-20261215-full4-q10/` |
| openclaw full 单跑（Q10） | **PASS=19 RED=0 GAP=0 N/A=1**（S9 等 S3 hook run 完成；等待窗口 15min，上一轮 11min 提前停止是假阻塞） | `m3-20261216-openclaw-full/` |
| Hermes full 单跑 | **PASS=18 RED=0 GAP=0 N/A=1** | `m3-20261216-hermes-full/` |
| C15 lease conformance（`--skip-ttl`） | **PARTIAL**：C1.1/C1.3/C1.4/C1.5 PASS，C1.7 N/A | `m3-20261215-lease-quick/` |
| PI-Desktop | **PASS**（plugin gate；0.3.0，四平台 `.piplug` 含 native addon；真机安装未运行） | plugin-v0.3.0 release |
| 五宿主 full 覆盖（Q10 split） | **完成**：四宿主 full（含 Hermes）+ openclaw full 单跑 + Hermes full 单跑均为 PASS；并发五宿主 full 不作 PASS 依据 | `m3-20261215-full4-q10/`、`m3-20261216-*` |
| M3 s10/s11/s12 五宿主 | **PASS**：final5 PASS=211 RED=0 GAP=0 N/A=3；openclaw S11/S12 单跑 PASS=24 RED=0 GAP=0；s12 默认覆盖五宿主 | `tests/evidence/l2/m3-20261216-s10-s12/`（`m3-20261216-final5/`、`m3-20261216-openclaw-s11-s12/`） |
| M3 s12 dsh 模式矩阵（外部签名 SMTP） | **PASS 9/9**：transparent/verified/trusted × off/signal/strict，全部 RED=0 GAP=0 | 同上 `m3-20261216-matrix-dsh-ext*/`、`logs/matrix*.log` |

L0 的 wheel-layout 结果已在安装 `maturin` 后重跑通过；`tests/L0/run.sh` 全量 PASS。

## 2. L2（宿主矩阵）

### 2.1 范围

- 宿主：`dsh`、`pi`、`openclaw`、`hermes`、`deerflow`，以及 PI-Desktop。
- quick：`s1–s4 + negatives`；full：含 `s9`/C15（按发布节奏）。
- M3 新增（2026-12-16 已实现并取证）：`s10` sealed restricted + 1 附件 + 内签；
  `s11` 新地址 DID 鉴权；`s12` trusted / recipient_binding 入站结果与 SDK 判决一致。
  s12 的 trusted / recipient_binding 按入口侧 SMTP 重算范围判定；内部 API 源报文没有
  SMTP/MIME 收据证据，其 `delegated` 结果不作为 trusted 复算来声称。
- 每个 `(AgentSystemId, Gateway)` 聚合流；openclaw 按 Q10 采用四宿主矩阵 + 单跑/串行口径。

### 2.2 当前状态

| 层/宿主 | 阶段 | 当前状态 | 阻塞/前置 |
|---|---|---|---|
| L2 dsh / pi / openclaw | quick s1–s4 + neg | **PASS**（本地 M3 build） | `m3-20261215-five-quick/` |
| L2 hermes / deerflow | quick s1–s4 + neg | **PASS**（本地 M3 build） | 同上 |
| L2 four hosts | full（含 s9/C15） | **PASS=75**（Q10） | `m3-20261215-full4-q10/` |
| L2 openclaw | full 单跑/串行 | **PASS=19**（Q10 split） | 见 `m3-20261216-openclaw-full/` |
| L2 hermes | full 单跑 | **PASS=18** | 见 `m3-20261216-hermes-full/`；四宿主 full 也含 Hermes |
| L2 PI-Desktop | plugin gate | **PASS**（0.3.0；四平台 `.piplug`，内嵌 native addon；真机安装未运行） | plugin-v0.3.0 |
| L2 M3 s10/s11/s12 | M3 additions | **PASS**（final5 PASS=211 RED=0 GAP=0 N/A=3；openclaw S11/S12 单跑 PASS=24；dsh 模式矩阵 9/9 PASS） | `tests/evidence/l2/m3-20261216-s10-s12/` |

M3 五宿主 quick 证据已生成于 `tests/evidence/l2/m3-20261215-five-quick/`。该运行使用本地 M3
`GW_BIN`（`local-m3-f3484c3`）和真实 chain-owner/DomainControl TXT，不应当作发布资产验证；不得把
M2 的 `tests/evidence/l2/m2-20261214/` 当作 M3 证据。

M3 s10/s11/s12 证据在 `tests/evidence/l2/m3-20261216-s10-s12/`，README 记录命令、commit、
逐宿主阶段和实际覆盖范围。final5 使用 aimail `761690bd`、本地 gateway `local-m3-b0bc32b`
（源 `b0bc32b`）、chain-owner `d86b567`。因为 openclaw 的 `/hooks/agent` 一次只准入一个
agent turn，final 将 openclaw 拆成 S10/S11（在 final5 内）与独立 S11/S12 clean run；
S2/S3/S9 继续由既有 clean run 覆盖。s12 模式矩阵只在 dsh 上运行同一封经 SMTP 入站的外部签名
plain mail，覆盖 transparent/verified/trusted × off/signal/strict 共 9/9 PASS；s12
recipient_binding 的 envelope/header mismatch 在单 gateway fixture 上用外部 unsigned SMTP
sender 检查（signal 250 / strict 550），因为单 gateway 的反环路规则会拒绝内部合法 DID
sender。s10/s11/s12 的断言细节、strict 550 的 raw SMTP 记录、trusted 结果传播修复
（gateway `b0bc32b`）及历史产品缺口证据都在该 README 与 evidence 目录中。

## 3. L3（最小矩阵）

M3 的 L3 范围按 Q8：至少一条最小矩阵，覆盖

1. 加密跨语言（Rust ↔ Python ↔ Node 互发互解）；
2. DID 请求鉴权（重放/用途/撤销）；
3. DID-only 全链；
4. verified/trusted 归因（真实 SMTP）；
5. 无槽、降级、失败回执；
6. trusted 篡改/跨网关复算、recipient_binding 边界、附件包跨网关；
7. 手工轮换/撤销；
8. chain-owner 跨进程锚读写、非 Issuer 拒绝、chain-owner 重启/不可用；
9. 断言读取 SDK 台账、接收方解封结果、附件哈希，不只看网关日志。

### 3.1 历史矩阵（M2 基线，仅作运行框架参考）

现有证据 `tests/evidence/l3/20261128T1425Z-matrix-green/` 记录 4 平台 × dsh/pi 的 8 个历史
cell（发布的是 M2 版本）；它不是 M3 证据，也不覆盖 M3 的 sealed/trusted/chain-owner 新用例。

### 3.2 当前状态

owner 于 2026-12-15 确认 M3 L3 基线 **4 平台 × dsh/pi = 8 cells**；2026-12-16 owner 又要求补齐
Hermes 和 openclaw，矩阵扩展为 **4 平台 × 4 宿主 = 16 cells**。当前 **16/16 cells PASS**：
原 dsh/pi 8/8，Hermes/openclaw 的 linux-amd64、linux-arm64、macos-arm64 来自 run 49671655309，
Windows Hermes 来自 run 49746239238，Windows openclaw 来自 run 49728364549。
证据目录 `tests/evidence/l3/m3-20261216/` 逐 cell 保存日志与 run 链接；历史 LLM 402 记录在
`tests/evidence/l3/m3-20261216-windows-llm-402/`（已解决）。gateway/SDK 仍是 pins 固定的发布
资产，真实 chain-owner/chain-sdk v0.2.0 只作为 L3 chain fixture。

按 owner 矩阵逐 cell 取证（完整矩阵尝试暴露的 cleanup、C0 记录、跨平台 verify 锁和 dsh turn
预算问题已修复；没有改产品代码）：

| 平台 × agent | M3 状态 | 证据 |
|---|---|---|
| linux-amd64 / dsh | **PASS** | [run 49626307301](https://github.com/metercai/aimail/actions/runs/49626307301) · `dsh/linux-amd64/` |
| linux-arm64 / dsh | **PASS** | [run 49626307301](https://github.com/metercai/aimail/actions/runs/49626307301) · `dsh/linux-arm64/` |
| macos-arm64 / dsh | **PASS** | [run 49626307301](https://github.com/metercai/aimail/actions/runs/49626307301) · `dsh/macos-arm64/` |
| windows-amd64 / dsh | **PASS** | [run 49626307301](https://github.com/metercai/aimail/actions/runs/49626307301) · `dsh/windows-amd64/` |
| linux-amd64 / pi | **PASS** | [run 49611343437](https://github.com/metercai/aimail/actions/runs/49611343437) · `pi/linux-amd64/` |
| linux-arm64 / pi | **PASS** | [run 49611343437](https://github.com/metercai/aimail/actions/runs/49611343437) · `pi/linux-arm64/` |
| macos-arm64 / pi | **PASS** | [run 49592206081](https://github.com/metercai/aimail/actions/runs/49592206081) · `pi/macos-arm64/` |
| windows-amd64 / pi | **PASS** | [run 49599257963](https://github.com/metercai/aimail/actions/runs/49599257963) · `pi/windows-amd64/` |
| linux-amd64 / hermes | **PASS** | [run 49671655309](https://github.com/metercai/aimail/actions/runs/49671655309) · `hermes/linux-amd64/` |
| linux-arm64 / hermes | **PASS** | [run 49671655309](https://github.com/metercai/aimail/actions/runs/49671655309) · `hermes/linux-arm64/` |
| macos-arm64 / hermes | **PASS** | [run 49671655309](https://github.com/metercai/aimail/actions/runs/49671655309) · `hermes/macos-arm64/` |
| windows-amd64 / hermes | **PASS** | [run 49746239238](https://github.com/metercai/aimail/actions/runs/49746239238) · `hermes/windows-amd64/` |
| linux-amd64 / openclaw | **PASS** | [run 49671655309](https://github.com/metercai/aimail/actions/runs/49671655309) · `openclaw/linux-amd64/` |
| linux-arm64 / openclaw | **PASS** | [run 49671655309](https://github.com/metercai/aimail/actions/runs/49671655309) · `openclaw/linux-arm64/` |
| macos-arm64 / openclaw | **PASS** | [run 49671655309](https://github.com/metercai/aimail/actions/runs/49671655309) · `openclaw/macos-arm64/` |
| windows-amd64 / openclaw | **PASS** | [run 49728364549](https://github.com/metercai/aimail/actions/runs/49728364549) · `openclaw/windows-amd64/` |

dsh-only 4 平台 run（`49626307301`）在 `welcome_timeout=600` 下四平台全 PASS；pi 单元来自
此前 full-matrix run 的 PASS cell（Linux 两平台来自 `49611343437`，macOS 来自 `49592206081`，
Windows 来自 `49599257963`）。Hermes/openclaw 的 3 平台来自 `49671655309`，Windows Hermes 来自 `49746239238`，Windows
openclaw 来自 `49728364549`。每个 cell 的日志包含最终 PASS/VERDICT 或 `JOURNEY PASS` 行；
此前 full-matrix 的失败都归因为 harness 时序/锁/cleanup，不是产品 RED。L3 默认矩阵定义已扩展
为四宿主（workflow/run-v2/run-l3-matrix/GATE）。

### 3.3 M3.8.1 补丁 L3（2026-12-17）

针对已发布 gateway v1.2.1、npm `agent-aimail@0.8.1`、Python `agent-aimail==0.6.1` 的同一
4×4 矩阵 **16/16 cells PASS**。证据目录 `tests/evidence/l3/m3-20261217-patch/` 逐 cell 保存
host log，并保留发布 run 与两次复跑的 stdout：

- 发布 run [49855487638](https://github.com/metercai/aimail/actions/runs/49855487638)：
  linux-arm64、windows-amd64 的 8 个 cell 与 linux-amd64 的 dsh/pi/hermes 3 个 cell PASS；
- macOS 复跑 [49873090393](https://github.com/metercai/aimail/actions/runs/49873090393)：
  4 个 cell PASS；
- linux-amd64/openclaw 复跑 [49883506469](https://github.com/metercai/aimail/actions/runs/49883506469)：
  PASS。

发布 run 的 L3 整体因 linux-amd64/openclaw 的宿主 flake 与 macOS runner 取消而失败；两处
逐 cell 复跑通过，产物与契约不变。首次失败日志留存在证据目录 `history/`。

## 4. 发布判定

- L2 quick 必须至少覆盖五宿主 + PI-Desktop；full 按 owner 口径；
- L3 M3 最小矩阵必须执行并有可复跑证据；
- 所有 cell 的 `RED`/`GAP` 必须归因、修复或由 owner 明确 waiver；
- 五宿主 L2 quick、四宿主 full、Hermes/openclaw full、PI-Desktop gate、L3 16/16 cells 与
  M3 s10/s11/s12 五宿主/模式矩阵已 PASS；上游/SDK/plugin 最终 tag、release assets、pins 与发布已完成；
  M3.8 的 owner M3.0a/M3.8 签字与 `M3` tags 已完成；M3.8.1 补丁（0.6.1 / 0.8.1 / 0.3.1 /
  gateway v1.2.1）与补丁 L3 16/16 已完成，补丁 `M3.8.1` tags 已创建。
