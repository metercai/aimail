# AIMail 剩余未决事项（2026-12-19）

范围：H-03/H-07/H-09 owner 决策落地后的发版、宿主和低危审计收尾。

## 1. 发布前仍需处理（H-03 不是阻断项）

| 事项 | 当前状态 | 需要的动作 |
|---|---|---|
| **H-07 plugin 正式发布 / 真实宿主 L2** | 方案 A 已实现；L2 gate 步骤 1～5、45 个 surface tests、smoke 通过；第 6 步打包因当前工作树未提交按设计拒绝；未在本机真实 PI-Desktop/真实网关执行 L2 | 提交工作树，走真实发布流程分配新 plugin 版本/tag，并在目标宿主/网关跑 L2 |
| **H-07 宿主二进制响应能力** | 插件以 `pi.net.fetch` 的 `responseType: 'base64'` 搬运附件；若宿主不按该契约返回二进制，附件会被内核拒绝或不能正常保存 | 在目标 PI-Desktop 版本确认该能力；不满足时需宿主适配，不能回退到 JS 直连 |

**H-03 生产 chain-owner signer（非阻断，待定版）**：chain-owner 尚未正式定版，`PRODUCTION_ATTESTATION_TRUST_ROOT` 可以保持为空。`publish.yml` 的 `check-release` 会打印警告并继续，构建使用当前测试根 `did:key:z6MktULudTtAsAhRegYPiZ6631RV3viv12qd4GQF8z1xB22S`。定版后执行 `python3 attestation-root.py set <did:key>` 并提交；如需更强门禁可用 `check-release --strict`。

## 2. 运维 / 后续决策

| 事项 | 当前状态 | 建议动作 |
|---|---|---|
| **H-09 迁移遗留同 workspace 多 active binding** | 新 bind/restore/re-activation 已在消费 code 前拒绝；DSH 读取侧 fail closed | 对已存在的冲突地址人工 unbind/归档；保留需要的地址 |
| **M-03 历史 fixture 凭据** | owner 已接受保留 git 历史；代码中相关材料已清理并轮换/撤销流程另行执行 | 确认任何仍可达的旧 fixture 凭据已经轮换/撤销；如发现新可达信任再评估历史重写 |
| **H-03 多 profile/多 chain-owner 的 Send env** | 当前 FFI 通过进程 env/编译默认解析；不同 chain-owner 共进程时 env 会相互覆盖 | 后续如需多租户发件，改为 Send 显式 pin 参数并扩展 ABI/host 调用点 |
| **H-05 gateway_url** | owner 已接受“用户 prompt 输入即用户确认”，不做 allowlist | 本项无代码动作；仅保留风险记录 |

## 3. 加固阈值（已设临时默认，待产品修订）

| 事项 | 当前状态 | 需要的决定 |
|---|---|---|
| **L-04 HTTP 响应 / SSE 帧 / 附件大小上限** | 已补临时默认：HTTP **64 MiB**、SSE 帧 **16 MiB**、入站附件 **20 MiB**；见下方“当前默认与实现” | 产品/部署可修订这些常量；如要不同的超限语义（如更细的错误码/告警），另开改动 |
| **L-04 历史路径文字清理（可选）** | README 的退役 CLI 提示已补齐；`tests/L0/run.sh` 仍保留解释性历史注释 | 版本冻结时统一清理，非发布阻塞 |

### L-04 当前默认与实现（2026-12-19）

| 层 | 当前默认 | 备注 |
|---|---|---|
| Kernel HTTP 响应体 | **64 MiB**（`MAX_HTTP_RESPONSE_BYTES`）；`Content-Length` 超限提前拒绝，未知长度则按 chunk 累加拒绝 | 默认响应超时：30,000 ms、poll 65,000 ms；H-07 broker HTTP 响应也在 kernel/Node 解析处按 64 MiB 拒绝 |
| Kernel SSE 帧缓冲 | **16 MiB**（`MAX_SSE_FRAME_BYTES`） | 超过后 `SseReader` 标记 overflow，服务关闭该连接并按重连流程处理；正常网关 32 KiB 批预算远低于此 |
| Kernel 入站附件下载 | **20 MiB/附件**（`MAX_ATTACHMENT_BYTES`）；HTTP 下载使用专属 20 MiB 限额，broker 路径和 service 汇聚层也复核 | 仍无单封累计附件上限；网关默认最多 5 个/封 |
| 网关 SSE 批处理预算 | **32 KiB**（`http.connect_snapshot_bytes=32768`，连接快照/多记录帧的 payload+headers 预算）；并发 SSE 默认 **4096**（`http.max_sse_connections`） | **不是硬帧上限**：队列为空时仍至少发送 1 条记录，单封大邮件可超过 32 KiB；budget=0 时只按条数。仍不是 kernel client 的硬约束 |
| 网关附件限制 | 单附件默认 **20 MiB**（`attachment_max_size=20*1024*1024`）；最多 **5** 个（`attachment_max_attachments=5`） | 服务端默认；会限制入站附件实际可下载大小/数量 |
| 网关 SMTP 整封邮件 | **10 MiB**（`smtp.max_message_size`） | 服务端默认；超限整封拒收 |
| 发件工具附件 | **10 MiB/附件**（`ATTACH_MAX_SIZE_MB=10`，按 1024² 字节比较） | 只限制发件上传，不限制入站下载 |
| 已签正文/内联文本 | `body_signed` **1 MiB**；文本附件内联/搜索 **512 KiB** | 仅协议/提示词/搜索的内联阈值，不限制附件字节落盘 |

## 4. 本轮已关闭

- H-03 编译常量与发版检查：单一声明式 `PRODUCTION_ATTESTATION_TRUST_ROOT`，测试根分离；`attestation-root.py set/check/check-release`；chain-owner 未定版时空常量只警告，发布使用当前测试根。
- L-01：README/README_zh 改为“文本附件 Markdown 副本 + 原文件保留”，不再承诺尚未接入的 Office/HTML 转换。
- L-02：TS 两条日志写入路径使用 kernel `ensurePrivateDir`（0700）和 0600 open/chmod，支持追加与已有宽松文件收紧。
- L-03：`tssdk/package.json` publish 路径、`publish-npm.sh` usage、`check-version-consistency.sh` 的 Bash 3.2 兼容性在先前修复中已落地并复核。
- L-04：时间窗口溢出（`i64::MIN/MAX` 不 panic）、verifier 与 status URL 路径段/nonce 编码（共享 `aimail_protocol::url`）；新增临时上限 HTTP 响应 64 MiB、SSE 帧 16 MiB、入站附件 20 MiB（`aimail-transport::limits`），覆盖直接 HTTP、H-07 broker、SSE 与附件下载路径。
- Adapter baseline：owner 接受基线；L-02 后最终 `py-core 6003 / py-plugins 1472 / ts-core 7887 / ts-hosts 5139`（`tests/L0/contract/core-boundary-baseline.json`）。

## 5. 当前验证快照

- `bash tests/L0/run.sh`：**PASS — all gates green**
  - Rust：595 passed（32 个 test result，含 doctest；307 vectors）
  - Python：346 passed（41 suites）
  - TS：72 个测试文件，直接 vitest 460 passed / 2 skipped
  - boundary、carrier、zero-bridge、file-ownership、contract/license/secrets 全部通过
- `bash tests/L2/plugin/gate-pi-desktop-plugin.sh --skip-install`：步骤 1～5 通过（45 tests + smoke）；步骤 6 因工作树未提交被设计性拒绝。
- 本轮未提交工作树，未触发真实 GitHub Actions 发布；`attestation-root.py check-release` 当前按预期**警告并退出 0**（生产根为空，回退测试根）。

### SDK 发布 / L2 就绪度（2026-12-19）

**结论：代码侧具备进入 L2 门禁的候选条件；尚不具备直接发新版的最终条件。**

- 本地插件 L2 gate 步骤 1～5 已过；第 6 步只因工作树未提交不能按发布口径跑。另用 `pack-piplug.py --allow-dirty` 手工验证过打包逻辑（store-only、LICENSE/NOTICE 齐全），但该 allow-dirty 归档不能作为发布证据。
- **当前树的完整 L2 宿主矩阵尚未运行**。最新 L2 证据目录是 2026-12-16 的 `tests/evidence/l2/m3-20261216-*`，早于 H-07/H-09/L-04 当前改动，不能作为本轮发布证据。本机当前没有 Docker（调用 `docker` 不可用）；完整 L2 需在 Docker-capable QA 机器或 GitHub Actions 的 `l2-matrix.yml` 上运行（需要真实 LLM 与已发布网关）。
- L3 按 `tests/L3/GATE.md` 是**发版后**验证（已发布 SDK 自安装/闭环），不作为发版前门禁。
- H-03 `check-release` 只警告并使用当前测试根，不阻断；但新版本会内嵌/回退测试链根，release notes 应写明。
- 当前工作树未提交，因此尚不能触发基于提交的 CI L2/发布流程。
- 未发现新的 SDK 代码红灯；当前缺口是提交、干净树的插件打包 gate 和完整 L2 证据，不是已复现的代码缺陷。

## 6. 发版顺序建议

1. 当前 chain-owner 未定版时无需等待 did:key：提交当前工作树后即可走发布流程，`check-release` 会警告并使用测试根。
2. 提交干净树后运行完整 L0、plugin L2 gate（步骤 6 打包）和完整 L2 宿主矩阵（Docker/真实 LLM/已发布网关），修复任何 RED/GAP 后再发布。
3. chain-owner 定版后执行 `python3 attestation-root.py set <did:key>` 并提交；可通过 `publish.yml` 的正式流程 bump/发布新的 SDK/plugin 版本，并按需用 `check-release --strict`。

相关：[H/M 修复评审](./aimail-hm-remediation-review-2026-12-18.md)、[H-07 方案](./aimail-h-07-desktop-fix-proposal.md)、[决策选项](./aimail-hm-decision-options-2026-12-18.md)、[审计报告](./aimail-code-audit-2026-12-18.md)。
