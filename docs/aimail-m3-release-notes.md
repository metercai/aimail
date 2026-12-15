# AIMail M3 发布说明（M3.8）

状态：**release candidate 文档；最终版本号、最终 tag 与 owner sign-off 尚未完成。**
生成日期：2026-12-15。范围以 [M3 执行计划 v8](aimail-m3-execution-plan.md) 和
[规范验证门](aimail-m3-sdk-spec-validation.md) 为准。

## 1. 发布物与版本矩阵

| 组件 | 版本 | 目标 tag | 当前候选提交 |
|---|---|---|---|
| did-sdk | 0.3.0 | `v0.3.0` | `8a883b0`（`v0.3.0-rc.1`） |
| chain-sdk | 0.2.0 | `v0.2.0` | `7c5736e`（`v0.2.0-rc.1`） |
| chain-owner | 0.2.0 | `v0.2.0` | `d86b567` |
| aimail-gateway | 1.2.0 | `v1.2.0` | `f3484c3`（在 `be1144b` 上修复 M3 L2 发现的两处问题） |
| AIMail Python SDK | 0.6.0 | 待定（最终 tag pending） | `f848c38d` |
| AIMail npm SDK | 0.8.0 | 待定（最终 tag pending） | `f848c38d` |

依赖线：`did-sdk 0.3.0 → chain-sdk 0.2.0 → chain-owner 0.2.0 → aimail-gateway 1.2.0`。
M3 不支持 did-sdk 0.2.x/0.3.0 混用，不运行 chain-sdk 的 Chain 后端；M4 才做链升级。
**以上最终 tag 尚未创建。** 候选 tag 是本地评估 tag，不等于发布。

## 2. M3 新增能力

### 2.1 入口信任与结果

- 网关接收模式：`transparent` / `verified` / `trusted`；默认 `verified`。
- `verified`：做出地址归因，完整性为 `delegated`；只有“锚定失败 + 归因通过”进入 550。
- `trusted`：在网关侧复算 plain 明文与 sealed 外层的完整性，结果为 `pass` / `fail` /
  `delegated`，带 `integrity-source=gateway`；完整性拒收默认关闭
  （`reject_on_integrity_fail=false`）。
- SDK 始终保留本地 selfcheck；不把 `integrity=pass` 或 `integrity=delegated` 当作本地通过。
- `DID-Auth-Results` 是字符串，包含 `result`、`integrity`、`address`；SDK 与网关冲突时以 SDK
  自身判定为准，并写 `address-conflict` 台账。
- 新能力位：`did-sign`、`did-verify`、`sealed-v1`、`did-http-auth`。

### 2.2 sealed-v1

| 密级 | 正文 | 附件 | 说明 |
|---|---|---|---|
| `plain` | 明文签名，不加密 | 不加密 | 默认 |
| `restricted` | 所有收件人共享一份密文 | 每附件共享一份 | 每人一个 KEM 槽 |
| `confidential` | 每收件人独立一份密文 | 附件共享 | 正文逐人 |
| `secret` | 每收件人独立一份密文 | 每附件每人独立一份 | 正文与附件全逐人 |

- 收件人 = To ∪ Cc ∪ {From 自己}，去重小写；Bcc 不增加 sealed 收件人。
- 外签覆盖整份封套原始字节；内签与明文哈希位于密文内；收件端解封后重新验内签。
- 附件以内容寻址的 sealed bundle 传输，按 `bundle_hash` 跨网关定位；一个逻辑附件对应一个
  MIME 附件。
- 无 `KeyEncryption` 公钥时 `restricted`–`secret` 失败为 `kem_no_key`，不静默降级为 plain。
- 无槽、降级、不支持的封套和内部完整性失败都有明确拒绝；解封失败不回退明文。
- 失败回执是已签名的 plain 系统邮件，带 `X-Aimail-Receipt: sealed-failure`，按 From 与
  message-id 去重并限流（10 次/小时），不回执回执。
- `AIMAIL_STORE=sealed` 下只保存密文、禁用明文 FTS；默认模式仍保留明文 FTS。
- **不提供前向保密（forward secrecy）**；这是 M3 的明确边界。

### 2.3 DID 鉴权

- 每个地址有 `mail-signing` 与 `api-access` 两个用途隔离的 DID；用途不能互签。
- 用户/agent HTTP 请求使用 `AIMail-HttpSig-v1`，头为
  `X-Aimail-Did`、`X-Aimail-Address`、`X-Aimail-Timestamp`、`X-Aimail-Nonce`、
  `X-Aimail-Signature`；nonce 唯一、TTL 600 秒、验签后原子入表。
- 激活即绑定 api-access DID，不签发 agent API key；agent-only HMAC 请求返回
  `auth_scheme_retired`。
- `m3.fresh_install` 要求启用 `[chain_anchor]`；不读取本地 `did_anchors` 表，不保留 M1/M2
  旧锚、旧 vc、旧 key 或旧客户端的兼容路径。
- agent 绑定不再包含 `api_key` / `raw_key`；激活响应不带 agent raw key。
- 管理面的 system/platform/agent_admin API-key HMAC 仍保留，作为独立运维管理认证；owner 已确认它不是 agent 请求路径（2026-12-15），不按 Q22 的 agent 路径删除。

### 2.4 DomainControl

- 域名写入/续期前必须读取 chain-owner 的 DomainControl 锚，并进行新鲜的 DNS TXT 查询。
- TXT 记录：`_email-verification.<domain>`，值为 `ev-anchor=chain:<anchor_id>`。
- 无锚、无 TXT、TXT 指向错误 anchor、DNS 超时/SERVFAIL、域名变更均拒绝写入；DNS 不可用是
  可重试错误，不视为验证通过。
- 默认有效期 1 年；续期重新经过 TXT 与锚校验；已发锚在有效期内继续有效，自动撤销与传播留
  M4。
- 运营责任：域名所有者维护 TXT；chain-owner 运营方注册 AnchorType 与 Issuer 参与者；网关
  运营方配置 `[chain_anchor]`、`[m3] fresh_install=true` 与域名策略。

### 2.5 密钥生命周期与诊断

- `mail-signing`、`api-access`、`KeyEncryption` 均支持新增/轮换/撤销；同一 `(address,purpose)`
  只有一个 primary；旧 key/旧锚保留验证历史。
- 1:N DID binding 支持 enroll、primary 切换、续期、撤销；EmailBinding 支持续期与手工撤销。
- 密钥只在本地 keystore 和地址叶目录；网关/chain-owner 不持有用户私钥、seed 或共享秘密。
- `did status`（本地 CLI/FFI，只读）返回 DID 模式、用途、primary、轮换历史、锚、
  KeyEncryption、DomainControl、slots、网关最后结果和鉴权退役信息；不输出私钥。
- `AIMAIL_STORE=sealed` 下 slots 诊断只记录最近使用的密级与解密结果，不保存明文。

### 2.6 锚权威与链上数据

- **M3 的锚定是集中式的**：chain-owner 是唯一锚权威；网关以 Issuer 身份写入/代理读取；
  SDK 只能经网关的 chain-sdk 接口读取，不直接访问 chain-owner，也不直接调用链。
- chain-owner 保存锚 hash、类型、subject、public_payload、有效性、撤销状态与签名证明；
  不保存正文、附件明文、用户私钥或共享秘密。
- G8 读证明：非绑定 nonce 的旧 proof 不能用于新请求；proof 篡改、signer/anchor 不匹配被拒。
- G9 domain 边界：`authorized_domains` 由参与者记录声明；EmailBinding/KeyEncryption 使用
  Email subject，DomainControl 使用 Domain subject；越域/空授权被拒。
- chain-owner 不可用时，读返回 `chain_unavailable`，写入/轮换失败；不落本地假锚。
- Onboarding：注册 `EmailBinding`、`DomainControl`、`KeyEncryption` 三种 AnchorType；注册网关
  Issuer 参与者并填写 `authorized_domains`；网关配置 chain-owner endpoint、participant id、
  controller DID、KeyVault 与 attestation trust root；bootstrap 可重复执行。

### 2.7 运营配置与升级

- M3 为**全新安装**：不迁移 M1/M2 的 `did_anchors`、旧 vc、旧 key、旧 HMAC 或旧数据库；不复用
  旧地址绑定。
- 网关最小配置：
  - `[m3] fresh_install = true`
  - `[chain_anchor] enabled = true`，endpoint/participant/controller/keyvault/attestation trust root
  - `[did] mode = verified`（或显式 `trusted`；默认不拒收）
  - `recipient_binding = off`（默认；观察用 `signal`；仅封闭域显式 `strict`）
- 部署顺序：chain-owner 先启动并完成 AnchorType/Issuer onboarding → 网关接入
  chain-owner → 安全配置 DNS TXT → 激活地址 → 发送/收件验证。
- 管理面的 API-key HMAC 与 agent DID 是不同认证面；不要把管理 key 写进 agent 配置。
- `tests/env/pins.env` 的 `GATEWAY_VERSION` 与四平台 asset sha256 必须在 gateway release
  assets 生成后更新；当前仍为上一发布版本，不能作为最终发布证据。

## 3. 验证状态

已建立（本机可复跑）：

- did-sdk `cargo test --locked --all-features`：70 passed。
- chain-sdk `cargo test --locked --all-features`：134 passed。
- chain-owner `cargo test --locked --all-features`：71 passed。
- AIMail Rust（排除 native binding 的独立测试）：489 passed；PyO3 单元测试 2 passed；
  `cargo xtask vectors` 307 cases；`cargo xtask freeze` PASS。
- aimail-gateway `cargo test --locked --all-features`：479 passed（含 V4 真实 chain-owner
  探针）；SMTP receiver-level trusted 测试通过。
- Python L0：303 passed（安装 `maturin` 后 wheel-layout 也通过）；`tests/L0/run.sh` 全量 PASS。
- TypeScript：`tsc --noEmit` PASS；根 `pnpm test` 61 files / 393 passed / 2 skipped；`pnpm run build` PASS。
- V1 版本/依赖树、V2 wire fixtures、V3 G8/G9 负例、V6 did-sdk 单基础 SDK 相关测试均包含在
  上述全量运行中。

**尚未完成、因此不能签字：**

- L2 五宿主 quick、四宿主 full（Q10，含 s9）与 dsh S9 DID 重跑已在 192.168.9.241 通过（本地 pre-release gateway `f3484c3`）；**openclaw full/S9 被宿主卡住，PI-Desktop 与 M3 新增 s10/s11/s12 仍待运行或实现**；
- L3 4 平台 × dsh/pi 矩阵（owner 2026-12-15 确认）；L3 harness 已迁移到 DID 鉴权，但尚未运行；
- 最终依赖固定（当前 gateway/chain-sdk/chain-owner 的开发依赖仍使用 sibling path；
  release 提交应改为固定的 tag/rev，并重新全量验证）；
- gateway 四平台 release assets 与 `tests/env/pins.env` 更新；
- 最终 tag 与 owner sign-off。

M3 L2 五宿主 quick（s1 s2 s3 s4 neg）已在 owner 指定的远程主机 `192.168.9.241` 通过：
`PASS=89 RED=0 GAP=0 N/A=4`，证据为 `tests/evidence/l2/m3-20261215-five-quick/`。该运行使用
真实 chain-owner、DomainControl TXT 与本地 M3 gateway build，不是发布资产验证。dsh S9 单独
通过（`PASS=21`，真第二进程 DID 409）；四宿主 full（dsh/pi/hermes/deerflow，含 s9）通过
`PASS=75`。openclaw full 单跑在完成 S3/ack 后阻塞于 S3 hook run，host 一直 unhealthy，未写出
`s9_ready`；五宿主并发 full 也卡在 openclaw，因此按 Q10 采用四宿主 full + openclaw 单跑口径，
openclaw full 单元不记通过。C15 lease quick 为 `PARTIAL`（C1.7 在 `--skip-ttl` 下不做判定）。
PI-Desktop、openclaw full 与 M3 新增 case 尚未完成。L3 目标为 GitHub runners，需要先形成已发布
的 M3 gateway/SDK artifacts，当前未运行。

## 4. 已知限制

- 无前向保密；sealed 只保护静态与传输中的内容，不承诺密钥泄露后的历史消息安全。
- M3 的锚定服务是中央化的 chain-owner；去中心化锚定与自动撤销传播在 M4。
- 管理面 API-key HMAC 仍存在（owner 已确认作为独立管理认证）；agent/用户侧已无 API-key 兼容路径。
- `AIMAIL_STORE=sealed` 采用禁用明文 FTS 的方式实现搜索边界；显式解锁后的临时索引不在 M3。
- `recipient_binding=strict` 可能因 Bcc、转发或别名误伤；默认 `off`，建议先 `signal` 观察。
- L3 的范围是 M3 最小矩阵，不覆盖全部宿主/平台组合；具体范围见 L3 GATE 和矩阵文档。
- 当前发布证据不能替代最终 L2/L3 运行；未运行项不得写成通过。

## 5. 发布与签字

最终 tag 计划：did-sdk `v0.3.0`、chain-sdk `v0.2.0`、chain-owner `v0.2.0`、
aimail-gateway `v1.2.0`；AIMail SDK 最终版本已由 owner 确定为 Python **0.6.0** / npm **0.8.0**。

最终 tag 与签字必须在以下全部完成后进行：

1. V1–V6 最终证据与本机 L0 全绿；
2. L2/L3 矩阵运行并记录；
3. release 依赖固定与 gateway assets/pins 更新；
4. owner/架构/G8/G9/D3/D4/Q 表签字；
5. 无未决 release blocker。

当前状态：**未签字、未创建最终 tag。** L2 五宿主 quick、四宿主 full 与 dsh S9 已通过（本地 pre-release）；openclaw full、PI-Desktop、L3 与发布固定仍待完成。
