# AIMail M3 Release Record

状态：**M3.0a/M3.8 已签字（2026-12-16），M3.8 已发布；M3.8.1 补丁已发布（2026-12-17）；两轮 L3 均 16/16 cells PASS；最终 M3.8 tags 与补丁 tags 已创建。**
上游、网关、SDK 与 PI-Desktop 最终 tag 已创建并推送；本文件保留“release candidates”文件名，
内容已更新为最终发布记录。候选 `-rc.1` tag 只是评估点，不是发布点。

## Final release matrix

| Repository / 产物 | Version | Final tag | Release commit / 说明 |
|---|---|---|---|
| did-sdk | 0.3.0 | `v0.3.0` | `8a883b0` |
| chain-sdk | 0.2.0 | `v0.2.0` | `347eb48`；固定 did-sdk v0.3.0 |
| chain-owner | 0.2.0 | `v0.2.0` | `bb5022f`；固定 chain-sdk v0.2.0，仓库公开 |
| aimail-gateway | 1.2.1 | `v1.2.1` | `0b0e5d2`；四平台 release asset，sha256 写入 `tests/env/pins.env` |
| AIMail Python SDK | 0.6.1 | `pysdk-v0.6.1` | `16d76013`；PyPI + provenance |
| AIMail npm SDK | 0.8.1 | 随 Python tag | `16d76013`；`agent-aimail@0.8.1` 已发布 |
| PI-Desktop plugin | 0.3.1 | `plugin-v0.3.1` | `16d76013`；四平台 `.piplug`（内嵌 native addon）|

依赖线：`did-sdk 0.3.0 → chain-sdk 0.2.0 → chain-owner 0.2.0 → aimail-gateway 1.2.1`；
gateway 固定 chain-sdk v0.2.0 / chain-owner v0.2.0 / aimail-protocol rev `0a1f8aea`。

## Published artifacts

- Gateway v1.2.1 assets（sha256 与 `tests/env/pins.env` 一致）：
  - linux-amd64 `d7324ddf1825ef765d653db35740ca4bb4954e7f4f459e66b7b7016766eed5e2`
  - linux-arm64 `a12c5b4443e27549f2059d46d2f539cd0a1f5a4fbe3488b9c458ada83e66522e`
  - macos-arm64 `d4116acb99f2667197e204064c95ad76b6ad31ec88fec5e41831dfc12f940375`
  - windows-amd64.exe `079ffb7ab358850582b19f250ebfe58f84793857e818d4af4835254a2202b335`
- PyPI `agent-aimail 0.6.1` 与 npm `agent-aimail@0.8.1`（主包 + 四平台包）。
- PI-Desktop 0.3.1：darwin-arm64 / linux-arm64 / linux-x64 / win32-x64 `.piplug` + `.sha256`。
- L3 发布后验证使用 pins 中的 gateway v1.2.1 与 npm 0.8.1 / Python 0.6.1，不来自工作树。
- M3.8 原发布资产（gateway v1.2.0、Python 0.6.0、npm 0.8.0、plugin 0.3.0）保留历史记录；
  M3.8.1 补丁修订 M3.8 后暴露的四项缺陷（见 [发布说明](aimail-m3-release-notes.md) §1.1）。

## Evidence

- 最终门禁：release gate + sdk-gates（L0）在 `67c015aa` 通过；Rust/Py/TS、vectors、freeze、
  V1–V6 证据见 [发布说明](aimail-m3-release-notes.md)。
- L2 五宿主 quick、四宿主 full（Q10）、Hermes full 单跑、openclaw full 单跑、dsh S9 DID、
  C15 lease quick：见 [L2/L3 矩阵](aimail-m3-l2l3-matrix.md) 与 `tests/evidence/l2/m3-20261215-*`、
  `m3-20261216-hermes-full/`、`m3-20261216-openclaw-full/`；Q10 split 已完整。
- PI-Desktop plugin gate：PASS（DID + native addon，0.3.0）；真机安装未运行。
- L3 M3 fixture：真实 chain-owner v0.2.0、gateway chain KeyVault、DomainControl TXT、
  可移植 DNS；证据/记录见 `tests/evidence/l3/m3-fixture-validation-2026-12-15/` 与 L3 矩阵。
- L3 owner 2026-12-16 扩展为 **4 平台 × 4 宿主 = 16 cells**：M3.8 **16/16 PASS**，逐 cell
  日志见 `tests/evidence/l3/m3-20261216/`。
- M3.8.1 补丁 L3 同样 **16/16 PASS**（gateway v1.2.1 + npm 0.8.1 / Python 0.6.1）：
  发布 run `49855487638`，macOS 复跑 `49873090393`，Linux-amd64/openclaw 复跑 `49883506469`；
  逐 cell 日志见 `tests/evidence/l3/m3-20261217-patch/`。

## Known release limitations

1. L2 full 采用 Q10 split：四宿主 full + Hermes full 单跑（PASS=18）+ openclaw full 单跑
   （PASS=19）；并发五宿主 full 不作为 PASS 依据。openclaw 的 S9 等待窗口为 15min。
2. PI-Desktop 真机安装/宿主服务监督未运行；已完成 plugin gate 与四平台产物。
3. M3 新增 s10/s11/s12 已在 post-release 本地 pre-release gateway `b0bc32b` 上取证通过
   （final5 PASS=211 RED=0 GAP=0 N/A=3；openclaw S11/S12 单跑 PASS=24；dsh s12 模式矩阵
   9/9，证据 `tests/evidence/l2/m3-20261216-s10-s12/`），不是已发布 gateway 资产验证；
   openclaw `/hooks/agent` 单 turn 准入导致 M3 final 拆分取证。取证暴露的产品修复已随
   M3.8.1 补丁发布（见 [签字记录 addendum](aimail-m3-signoff.md) §6–§7）。
4. L3 是 owner 认可的 M3 矩阵（2026-12-16 扩为 4 平台 × 4 宿主 = 16 cells），覆盖 dsh/pi/hermes/openclaw。
5. 管理面 API-key HMAC 作为独立管理认证保留（owner 2026-12-15 确认）；agent 侧 DID-only。
6. 最终 M3.8 tags（aimail `M3`、aimail-gateway `M3`）与 owner M3.0a/M3.8 签字已完成（2026-12-16）；
   M3.8.1 补丁使用 v1.2.1 / pysdk-v0.6.1 / plugin-v0.3.1 与 `M3.8.1` tags。

## Completion status

已完成：最终上游/SDK/plugin tag、网关四平台 asset 与 pins、PyPI/npm 发布、L2 矩阵与 PI-Desktop
gate、V1–V6/L0 最终证据、owner 发布授权（2026-12-15）。已完成：owner M3.0a/M3.8 签字、aimail `M3` 与 aimail-gateway `M3` tags。详见 [签字记录](aimail-m3-signoff.md)。
