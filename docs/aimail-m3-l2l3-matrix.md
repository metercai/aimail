# AIMail M3 L2/L3 矩阵（M3.8）

状态：**M3 五宿主 L2 quick、四宿主 full（Q10）与 dsh S9 DID 重跑已通过；openclaw full/S9 被宿主卡住，PI-Desktop、L3 与 M3 s10/s11/s12 仍未完成。** 不得把未执行项记为通过。
参考：[M3 执行计划 §5](aimail-m3-execution-plan.md)、[L2 host harness](../tests/L2/hosts/README.md)、
[L3 GATE](../tests/L3/GATE.md)、[发布说明](aimail-m3-release-notes.md)。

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
| TypeScript | 根 `pnpm test` 61 files / 393 passed / 2 skipped；`tsc --noEmit`、`pnpm run build` PASS |
| vectors / freeze / gen | 307 cases PASS / freeze PASS / gen check PASS |
| L0 contract gates | boundary/carrier/legacy/zero-bridge/file-ownership/contract-source PASS |

M3 L2 evidence lives under `tests/evidence/l2/`. It is local/pre-release gateway evidence
(`local-m3-f3484c3`), not published-gateway verification.

| M3 L2 check | 结果 | 证据 |
|---|---|---|
| 五宿主 quick（s1 s2 s3 s4 neg） | **PASS=89 RED=0 GAP=0 N/A=4** | `m3-20261215-five-quick/` |
| dsh S9 with DID second client (`L2_SLOT_SECOND=1`) | **PASS=21**；真第二进程用 host DID，409+宿主持续 ack | `m3-20261215-dsh-s9-rerun/` |
| 四宿主 full（Q10：dsh/pi/hermes/deerflow，含 s9） | **PASS=75 RED=0 GAP=0 N/A=3** | `m3-20261215-full4-q10/` |
| openclaw full 单跑（Q10） | **BLOCKED at S9**（完成 S3/ack 后等待 S3 hook run，host unhealthy；无 `s9_ready`） | `m3-20261215-openclaw-full-blocked/` |
| C15 lease conformance（`--skip-ttl`） | **PARTIAL**：C1.1/C1.3/C1.4/C1.5 PASS，C1.7 N/A | `m3-20261215-lease-quick/` |
| PI-Desktop | **NOT RUN** | — |
| 五宿主 full（含 s9） | **未完成**：四宿主 PASS，openclaw 单跑阻塞 | 同上 |
| M3 s10/s11/s12 | **NOT IMPLEMENTED / NOT RUN** | — |

L0 的 wheel-layout 结果已在安装 `maturin` 后重跑通过；`tests/L0/run.sh` 全量 PASS。

## 2. L2（宿主矩阵）

### 2.1 范围

- 宿主：`dsh`、`pi`、`openclaw`、`hermes`、`deerflow`，以及 PI-Desktop。
- quick：`s1–s4 + negatives`；full：含 `s9`/C15（按发布节奏）。
- M3 计划新增（建议项）：`s10` sealed restricted + 1 附件 + 内签；`s11` 新地址 DID 鉴权；
  `s12` trusted / recipient_binding 入站结果与 SDK 判决一致。
- 每个 `(AgentSystemId, Gateway)` 聚合流；openclaw 按 Q10 采用四宿主矩阵 + 单跑/串行口径。

### 2.2 当前状态

| 层/宿主 | 阶段 | 当前状态 | 阻塞/前置 |
|---|---|---|---|
| L2 dsh / pi / openclaw | quick s1–s4 + neg | **PASS**（本地 M3 build） | `m3-20261215-five-quick/` |
| L2 hermes / deerflow | quick s1–s4 + neg | **PASS**（本地 M3 build） | 同上 |
| L2 four hosts | full（含 s9/C15） | **PASS=75**（Q10） | `m3-20261215-full4-q10/` |
| L2 openclaw | full 单跑/串行 | **BLOCKED at S9** | 并发五宿主也卡在 openclaw；见 `m3-20261215-openclaw-full-blocked/` |
| L2 PI-Desktop | plugin gate | **NOT RUN** | 需 PI-Desktop 宿主与 M3 SDK；`.piplug` 未生成 |
| L2 M3 s10/s11/s12 | M3 additions | **NOT IMPLEMENTED / NOT RUN** | 需先实现 case 并由 owner 确认资源预算 |

M3 五宿主 quick 证据已生成于 `tests/evidence/l2/m3-20261215-five-quick/`。该运行使用本地 M3
`GW_BIN`（`local-m3-f3484c3`）和真实 chain-owner/DomainControl TXT，不应当作发布资产验证；不得把
M2 的 `tests/evidence/l2/m2-20261214/` 当作 M3 证据。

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

owner 于 2026-12-15 确认 M3 L3 采用 **4 平台 × dsh/pi = 8 cells**（与 M2 8-cell 证据对齐）；
L3 harness 已迁移到 DID 鉴权（`tests/L3`，commit `51513058`），但 M3 结果尚未生成。

| 平台 × agent | M3 状态 | 阻塞 |
|---|---|---|
| linux-amd64 / dsh | **NOT RUN** | 需已发布 M3 gateway + 已发布 M3 SDK |
| linux-arm64 / dsh | **NOT RUN** | 同上 |
| macos-arm64 / dsh | **NOT RUN** | 同上 |
| windows-amd64 / dsh | **NOT RUN** | 同上 |
| linux-amd64 / pi | **NOT RUN** | 同上 |
| linux-arm64 / pi | **NOT RUN** | 同上 |
| macos-arm64 / pi | **NOT RUN** | 同上 |
| windows-amd64 / pi | **NOT RUN** | 同上 |

L3 的 M3 证据目录尚未生成。目标环境为 GitHub runners（owner 指定，2026-12-15）；当前仓库
尚无已发布的 M3 gateway/SDK，发布工作流成功后才会触发 post-release L3。L3 的“未运行”不是
GAP/PASS 的替代，不进入发布通过计数。

## 4. 发布判定

- L2 quick 必须至少覆盖五宿主 + PI-Desktop；full 按 owner 口径；
- L3 M3 最小矩阵必须执行并有可复跑证据；
- 所有 cell 的 `RED`/`GAP` 必须归因、修复或由 owner 明确 waiver；
- 五宿主 L2 quick 已 PASS，但 PI-Desktop/full/L3/M3 新增 case 尚未完成；在它们完成前：
  **最终 tag、release assets、pins.env、owner sign-off 均保持未完成**。
