# AIMail M3 签字记录（M3.0a / M3.8）

状态：**PENDING — 尚未签字，未创建最终 tag。**
依据：[M3 执行计划 v8](aimail-m3-execution-plan.md)、[规范验证门](aimail-m3-sdk-spec-validation.md)、
[M3 决策登记](aimail-m3-decision-register.md)、[L2/L3 矩阵](aimail-m3-l2l3-matrix.md)。

## 1. 签字范围

本记录同时覆盖两个需要独立确认的关口：

1. **M3.0a 规范冻结签字**：G8/G9=A、D3/D4=S3、三 SDK 契约/版本/错误码、V1–V6 可复跑证据；
2. **M3.8 发布签字**：L0/L2/L3 证据、release assets/pins、版本线、最终 tag。

任何一项未完成时不签对应关口；不把“在代码中已实现”当作“发布门禁已通过”。

## 2. 当前状态快照

| 项目 | 状态 | 证据 |
|---|---|---|
| V1 依赖/版本 | **本机证据已跑**；最终 tag 固定未做 | 依赖树/版本测试；发布说明版本矩阵 |
| V2 线协议 | **已跑** | chain-sdk/chain-owner M3 fixtures、API compile |
| V3 安全负例 | **已跑** | G8 nonce/tamper、G9 domain、权限/载荷 |
| V4 跨仓链路 | **已跑** | gateway `v4_gateway_anchor`、SDK 无 direct chain-owner |
| V5 全新安装 | **agent 路径已清理**；管理面 API-key HMAC 仍保留 | fresh-install/DID/HMAC retired 测试、SDK DID-only 迁移 |
| V6 D3/S3 | **已跑** | did-sdk 单基础 SDK、chain-sdk 服务侧超集、host KeyVault |
| L0 | 主要套件通过（Python 303，含 wheel-layout） | 发布说明 §3 |
| L2 | **五宿主 quick PASS、四宿主 full PASS**（本地 pre-release）；openclaw full blocked/PI-Desktop 未运行 | `tests/evidence/l2/m3-20261215-five-quick/`、`m3-20261215-full4-q10/` |
| L3 | **未运行**（M3 最小矩阵） | L2/L3 矩阵 §3 |
| Release assets / pins | **未生成**；`pins.env` 仍为上一发布 | 发布候选文档 |
| 最终 tag | **未创建** | 发布候选文档 |
| 管理面 HMAC 范围 | **owner 已确认保留为独立管理认证**（2026-12-15） | 发布说明 §2.3/§4 |

## 3. 发布前必须关闭

- [ ] V1–V6 最终证据在最终候选提交上重跑；
- [x] `tests/L0/run.sh` 全量 PASS（Python 303、TS 393、Rust/FFI、vectors、freeze、gen、boundary），在最终候选提交上复跑；
- [ ] L2 五宿主 quick 已 PASS（`PASS=89`）；四宿主 full 已 PASS（`PASS=75`，Q10）；openclaw full/S9 blocked；PI-Desktop 仍待运行；目标环境：owner 指定的 192.168.9.241 远程主机；
- [ ] L3 M3 最小矩阵（Q8）；目标环境：GitHub runners；
- [ ] gateway 四平台 release assets、sha256 与 `tests/env/pins.env` 更新；
- [ ] release 依赖改为固定 tag/rev（不得使用未固定的 sibling path）；
- [x] AIMail SDK 最终版本确定（owner：Python 0.6.0 / npm 0.8.0）；
- [ ] owner/架构/信任声明确认；
- [ ] G8/G9=A、D3/D4=S3、Q1–Q33 表无未决 blocker；
- [x] 管理面 API-key HMAC 保留为独立管理认证（owner 已确认）；
- [x] L3 M3 矩阵范围：4 平台 × dsh/pi = 8 cells（owner 已确认，2026-12-15）。

## 4. 签字栏

以下为待签字项，**当前均为空**。

| 关口 | 角色 | 结论 | 签字/日期 |
|---|---|---|---|
| V1–V6 / M3.0a 规范冻结 | Owner | ☐ approve ☐ reject | |
| 架构/信任声明 | Owner / 架构 | ☐ approve ☐ reject | |
| G8/G9=A | Owner | ☐ approve ☐ reject | |
| D3/D4=S3 | Owner | ☐ approve ☐ reject | |
| 命名、版本线、Q 表 | Owner | ☐ approve ☐ reject | |
| L0/L2/L3 发布门禁 | Release reviewer | ☐ approve ☐ reject | |
| 最终 tag（M3 / v1.2.0 等） | Release reviewer | ☐ approve ☐ reject | |

## 5. 当前结论

**未达到 M3.0a 签字条件（最终候选/依赖固定）与 M3.8 发布条件（L2/L3、assets/pins、owner
签字）。** 继续完成[L2/L3 矩阵](aimail-m3-l2l3-matrix.md)中的运行和发布固定步骤；在此之前不
创建最终 tag，不对外宣称 M3 已发布。

签字完成后的发布顺序（计划）：

1. did-sdk `v0.3.0`；
2. chain-sdk 固定 did-sdk 0.3.0 后 `v0.2.0`；
3. chain-owner 固定 chain-sdk 0.2.0 后 `v0.2.0`；
4. gateway 固定 chain-sdk 0.2.0 / aimail-protocol release rev 后 `v1.2.0`；
5. AIMail SDK 最终版本 tag（与 M3 tag 分开）；
6. 更新 `tests/env/pins.env`、进行 L3 发布后验证。
