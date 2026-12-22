# AIMail M3 签字记录（M3.0a / M3.8）

状态：**M3.0a 与 M3.8 已由 owner 于 2026-12-16 签字；L3 4×4 矩阵 16/16 cells PASS；M3 最终 tag 已创建。**
2026-12-16 追加：owner 要求的 L2 s10/s11/s12 已补齐并取证；取证发现的产品缺陷已在 main 修复。
2026-12-17 追加：M3.8.1 补丁已发布（Python 0.6.1 / npm 0.8.1 / plugin 0.3.1 / gateway v1.2.1），
补丁 L3 4×4 矩阵 16/16 cells PASS；见 §6–§7。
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
| V1 依赖/版本 | **已跑**；最终依赖固定与 tag 已完成 | 依赖树/版本测试；发布说明版本矩阵 |
| V2 线协议 | **已跑** | chain-sdk/chain-owner M3 fixtures、API compile |
| V3 安全负例 | **已跑** | G8 nonce/tamper、G9 domain、权限/载荷 |
| V4 跨仓链路 | **已跑** | gateway `v4_gateway_anchor`、SDK 无 direct chain-owner |
| V5 全新安装 | **agent 路径已清理**；管理面 API-key HMAC 仍保留 | fresh-install/DID/HMAC retired 测试、SDK DID-only 迁移 |
| V6 D3/S3 | **已跑** | did-sdk 单基础 SDK、chain-sdk 服务侧超集、host KeyVault |
| L0 | 主要套件通过（Python 303，含 wheel-layout） | 发布说明 §3 |
| L2 | **五宿主 quick PASS、四宿主 full PASS、Hermes/openclaw full 单跑 PASS**（本地 pre-release）；PI-Desktop plugin gate PASS | `tests/evidence/l2/m3-20261215-five-quick/`、`m3-20261215-full4-q10/`、`m3-20261216-hermes-full/`、`m3-20261216-openclaw-full/` |
| L3 | **16/16 cells PASS**（4×4；真实 M3 chain-owner/DomainControl fixture） | `tests/evidence/l3/m3-20261216/`；L2/L3 矩阵 §3 |
| Release assets / pins | **已生成**；gateway v1.2.0 四平台 assets + sha256，`pins.env` 已更新 | gateway release、`tests/env/pins.env` |
| 最终 tag | did-sdk/chain-sdk/chain-owner/gateway/SDK/plugin **已创建**；aimail `M3`（本签字提交）与 gateway `M3`（`02ec4c0`）已创建 | 发布说明 §5、发布记录 |
| 管理面 HMAC 范围 | **owner 已确认保留为独立管理认证**（2026-12-15） | 发布说明 §2.3/§4 |

## 3. 发布前必须关闭

- [x] V1–V6 最终证据在最终候选提交上重跑（`67c015aa` release commit）；
- [x] `tests/L0/run.sh` 全量 PASS（Python 303、TS 394、Rust/FFI、vectors、freeze、gen、boundary），在 release gate 上复跑；
- [x] L2 五宿主 quick PASS（`PASS=89`）；四宿主 full PASS（`PASS=75`，Q10）；Hermes full PASS=18 / openclaw full PASS=19（Q10 split）；PI-Desktop plugin gate PASS；目标环境：owner 指定的 192.168.9.241；
- [x] L3 M3 最小矩阵（Q8）dsh/pi 8/8 PASS（2026-12-15 范围）；
- [x] L3 Hermes/openclaw 扩展矩阵 8/8 PASS（Linux x64/arm64、macOS、Windows）；
- [x] gateway 四平台 release assets、sha256 与 `tests/env/pins.env` 更新；
- [x] release 依赖改为固定 tag/rev（不得使用未固定的 sibling path）；
- [x] AIMail SDK 最终版本确定（owner：Python 0.6.0 / npm 0.8.0）；
- [x] owner/架构/信任声明确认（owner 2026-12-16 签批）；
- [x] G8/G9=A、D3/D4=S3、Q1–Q33 表无未决 blocker（owner 2026-12-16 签批）；
- [x] 管理面 API-key HMAC 保留为独立管理认证（owner 已确认）；
- [x] L3 M3 矩阵范围：2026-12-15 为 4 平台 × dsh/pi = 8 cells；2026-12-16 owner 扩展为 4 平台 × 4 宿主 = 16 cells（Hermes/openclaw 加入）；
- [x] owner 释放授权：创建最终 tag 并发布（2026-12-15）；最终 M3.0a/M3.8 签字在 L3 后完成。

## 4. 签字栏

2026-12-16: owner 先将 Hermes/openclaw 两个宿主加入 L2/L3 矩阵；补齐后 L2 Hermes/openclaw
full 均 PASS，L3 为 **16/16**。owner 审阅后选择 **“Approve both and create M3 tags”**，
批准 M3.0a 与 M3.8 并授权创建最终 M3 tags。签字如下。

| 关口 | 角色 | 结论 | 签字/日期 |
|---|---|---|---|
| V1–V6 / M3.0a 规范冻结 | Owner | ☑ approve ☐ reject | Owner · 2026-12-16 |
| 架构/信任声明 | Owner / 架构 | ☑ approve ☐ reject | Owner · 2026-12-16 |
| G8/G9=A | Owner | ☑ approve ☐ reject | Owner · 2026-12-16 |
| D3/D4=S3 | Owner | ☑ approve ☐ reject | Owner · 2026-12-16 |
| 命名、版本线、Q 表 | Owner | ☑ approve ☐ reject | Owner · 2026-12-16 |
| L0/L2/L3 发布门禁 | Release reviewer | ☑ approve ☐ reject | Owner final release approval · 2026-12-16 |
| 最终 tag（M3 / v1.2.0 等） | Release reviewer | ☑ approve ☐ reject | Owner · 2026-12-16 |

## 5. 当前结论

**M3.0a 与 M3.8 已签字，M3.8 已发布，L2 补齐、L3 16/16 cells 通过；最终 M3 tags 已创建。**
上游/SDK/plugin 最终 tag、gateway assets/pins、L2/PI 与发布门禁均已完成。

已完成发布顺序：

1. did-sdk `v0.3.0`；2. chain-sdk 固定 did-sdk 0.3.0 后 `v0.2.0`；3. chain-owner 固定
chain-sdk 0.2.0 后 `v0.2.0`；4. gateway 固定 chain-sdk 0.2.0 / aimail-protocol release rev 后
`v1.2.0`；5. AIMail Python/ npm SDK（Python `pysdk-v0.6.0`，npm 0.8.0）与 plugin 0.3.0 发布；
6. 更新 `tests/env/pins.env`；7. 发布后 L3。

已完成：owner/架构最终签字 → M3 仓库 tag（aimail `M3` 指向本签字提交，aimail-gateway `M3` 指向
v1.2.0 提交）。


## 6. Post-signoff addendum — s10/s11/s12 remediation (2026-12-16)

Owner 在 M3.8 签字后要求补齐此前未实现的 L2 `s10/s11/s12`，并确认 SDK/agent/用户侧 HMAC
已完全退役、仅保留独立管理面认证。三个 case 已实现并运行；证据：
`tests/evidence/l2/m3-20261216-s10-s12/`。

- 五宿主 final：`PASS=211 RED=0 GAP=0 N/A=3`；openclaw S11/S12 单跑 `PASS=24 RED=0 GAP=0`；
  dsh s12 外部签名 SMTP 模式矩阵 9/9 PASS（transparent/verified/trusted × off/signal/strict）。
- s10：sealed restricted + 一个附件；宿主 inbound/ack、SDK 自检内签、解封、附件哈希均验证。
- s11：全新地址使用 DID-only；`X-Aimail-Did`/`X-Aimail-Signature` 存在，无 agent HMAC；
  gateway `hmac_policy=reject-agent`，新地址无 agent API key。
- s12：SMTP 入口 side 的 gateway `DID-Auth-Results` 与 SDK verdict 对照；trusted/off 为
  `integrity=pass; integrity-source=gateway`，strict 真实 SMTP 550。

取证暴露并在 main 修复的产品缺陷（这些修复**不在**已发布 M3.8 资产中）：

| 缺陷 | 修复提交 |
|---|---|
| TypeScript/Python `send_mail` 未向调用方暴露逐封 `security_level` | aimail `ff7f8de6`（测试 `f5b9c422`） |
| `PullRegistry` 未安装 `DeliveryVerifier`，宿主入站未做内签/DID 自检 | aimail `4ca32c40` |
| 多地址 group 用 representative identity 拉附件/组 payload；deerflow s10 403 | aimail `761690bd` |
| gateway trusted 模式的 SMTP 证据结果未保存/转发，被降级为 delegated | aimail-gateway `b0bc32b` |

当前状态：上述修复已在 **M3.8.1 补丁**发布（Python 0.6.1 / npm 0.8.1 / plugin 0.3.1 /
gateway v1.2.1）；M3.8 的 `M3` tags 保留指向原签字提交。本 addendum 不回溯修改原
M3.0a/M3.8 签字栏。

## 7. M3.8.1 patch release — 2026-12-17

Owner 2026-12-17 指令：先发布补丁版本，再跑 L3 获取证据。已发布：

- gateway `v1.2.1`（commit `0b0e5d2`），四个 release asset 与 `tests/env/pins.env` 已更新；
- AIMail Python `0.6.1`（`pysdk-v0.6.1`）、npm `agent-aimail@0.8.1`、PI-Desktop plugin
  `0.3.1`（`plugin-v0.3.1`，四个平台 `.piplug`）；发布 commit `16d76013`；
- 补丁 L3（4 平台 × 4 宿主）**16/16 cells PASS**；证据
  `tests/evidence/l3/m3-20261217-patch/`（发布 run `49855487638`；macOS 复跑 `49873090393`；
  Linux-amd64/openclaw 复跑 `49883506469`）。逐 cell 记录见该目录 README。
- L3 发布 run 的整体失败来自 Linux-amd64/openclaw 的宿主 flake 和 macOS runner 取消；两处
  逐 cell 复跑通过，不涉及补丁产物变更。L2 s10/s11/s12 证据见
  `tests/evidence/l2/m3-20261216-s10-s12/`。

补丁验证还修复了 `send_mail` 工具面进入 core-boundary ratchet 的超限（adapter 行数压回
baseline 以内），并补充了 `aimail-contract/tool-spec.json` 的源定义。`M3.8.1` 标签指向
本补丁的最终记录提交；原 `M3` 标签保持指向 M3.8。

