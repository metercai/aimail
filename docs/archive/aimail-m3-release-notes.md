# AIMail M3 发布说明（M3.8 / M3.8.1 补丁）

状态：**M3.0a 与 M3.8 已由 owner 于 2026-12-16 签字并发布；M3.8.1 补丁已于 2026-12-17 发布；
两轮 L3 4×4 矩阵均为 16/16 cells PASS。**
owner 已授权创建最终 tag 并发布（2026-12-15）；M3.8.1 补丁按 owner 2026-12-17 的补丁发布指令
发布，L3 在补丁发布后复跑。范围以 [M3 执行计划 v8](aimail-m3-execution-plan.md) 和
[规范验证门](aimail-m3-sdk-spec-validation.md) 为准。

## 1. 发布物与版本矩阵

| 组件 | 版本 | 目标 tag | 当前候选提交 |
|---|---|---|---|
| did-sdk | 0.3.0 | `v0.3.0`（已创建） | `8a883b0` |
| chain-sdk | 0.2.0 | `v0.2.0`（已创建） | `347eb48` |
| chain-owner | 0.2.0 | `v0.2.0`（已创建） | `bb5022f` |
| aimail-gateway | 1.2.1 | `v1.2.1`（已创建） | `0b0e5d2` |
| AIMail Python SDK | 0.6.1 | `pysdk-v0.6.1`（已创建） | `16d76013` |
| AIMail npm SDK | 0.8.1 | 随 Python tag 发布 | `16d76013` |
| PI-Desktop plugin | 0.3.1 | `plugin-v0.3.1`（已创建） | `16d76013` |

依赖线：`did-sdk 0.3.0 → chain-sdk 0.2.0 → chain-owner 0.2.0 → aimail-gateway 1.2.1`。
M3 不支持 did-sdk 0.2.x/0.3.0 混用，不运行 chain-sdk 的 Chain 后端；M4 才做链升级。
网关 v1.2.1 的四个 release asset、sha256 与 `tests/env/pins.env` 已固定；插件 0.3.1 的四个
平台化 `.piplug`（内嵌 native addon）已发布。M3.8 的最终 tags 仍为 aimail `M3`（签字提交）
与 aimail-gateway `M3`（v1.2.0 提交）；M3.8.1 补丁使用 v1.2.1 / pysdk-v0.6.1 /
plugin-v0.3.1。

### 1.1 M3.8.1 补丁（2026-12-17）

补丁关闭 M3.8 后 owner 要求的 L2 s10/s11/s12 取证中暴露的产品缺陷：

- TypeScript/Python `send_mail` 的逐封 `security_level` 工具面；补丁 `ff7f8de6` + `f5b9c422`；
- `PullRegistry` 安装入站 `DeliveryVerifier`，宿主入站重新进行内签/DID 自检；`4ca32c40`；
- 多地址 group 的附件/入站身份按 delivery address，而非 group representative；`761690bd`；
- gateway trusted 模式保留 SMTP 证据计算的结果（`integrity=pass`），不再降级为 delegated；
  aimail-gateway `b0bc32b`。

发布物：Python 0.6.1、npm `agent-aimail@0.8.1`、PI-Desktop plugin 0.3.1、gateway v1.2.1。
补丁的 L3 4×4 矩阵 **16/16 cells PASS**（cell-by-cell 证据：
`tests/evidence/l3/m3-20261217-patch/`；发布 run `49855487638`，macOS 补跑 `49873090393`，
Linux-amd64/openclaw 补跑 `49883506469`）。L2 s10/s11/s12 证据见
`tests/evidence/l2/m3-20261216-s10-s12/`。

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

已建立并复跑：

- did-sdk `cargo test --locked --all-features`：70 passed。
- chain-sdk `cargo test --locked --all-features`：134 passed；v0.2.0 依赖固定 did-sdk v0.3.0。
- chain-owner `cargo test --locked --all-features`：71 passed；v0.2.0 依赖固定 chain-sdk v0.2.0。
- AIMail Rust（排除 native binding 的独立测试）：489 passed；PyO3 单元测试 2 passed；
  `cargo xtask vectors` 307 cases；`cargo xtask freeze` PASS。
- aimail-gateway：**480 passed**，含 V4 真实 chain-owner 探针、SMTP receiver trusted，
  以及 M3 L2 发现的管理面 HMAC/重复路由修复回归。
- Python L0：303 passed；TypeScript：61 files / **394 passed** / 2 skipped，`tsc --noEmit`、
  `pnpm run build`；`tests/L0/run.sh` 在 release gate 上 PASS。
- V1 版本/依赖树、V2 wire fixtures、V3 G8/G9 负例、V6 did-sdk 单基础 SDK 相关测试均包含在
  上述全量运行中。
- **L2**：五宿主 quick `PASS=89 RED=0 GAP=0 N/A=4`；四宿主 full（Q10）`PASS=75`；dsh S9
  DID 重跑 `PASS=21`；C15 lease quick `PARTIAL`（C1.7 skip-ttl 不判定）。证据：
  `tests/evidence/l2/m3-20261215-five-quick/`、`.../full4-q10/`、`.../dsh-s9-rerun/`、
  `.../lease-quick/`。使用本地 pre-release gateway `f3484c3`，不是发布资产验证。
  **Hermes full 单跑 PASS=18、openclaw full 单跑 PASS=19**（Q10 split；`m3-20261216-hermes-full/`、
  `m3-20261216-openclaw-full/`）。openclaw 的 S3 hook run 在等待窗口内完成；此前 11min 提前停止
  造成的 S9 block 不是产品 RED。并发五宿主 full 不作 PASS 依据。M3 s10/s11/s12 新增 L2 已在
  post-release 本地 pre-release gateway `b0bc32b` 上取证通过（final5 PASS=211 RED=0 GAP=0
  N/A=3；openclaw S11/S12 单跑 PASS=24；dsh s12 模式矩阵 9/9）；证据见
  `tests/evidence/l2/m3-20261216-s10-s12/`，不是已发布 gateway `v1.2.0` 资产的验证。
- **PI-Desktop**：plugin gate PASS（DID + 内嵌 native addon，0.3.1）；四个平台化 `.piplug`
  已发布并含 sha256。真机安装/宿主服务监督未运行。
- **L3**：4 平台 × 4 宿主矩阵 **16/16 cells PASS**（owner 2026-12-16 要求加入 Hermes 和
  openclaw；使用 pins 的 gateway v1.2.0 和 npm 0.8.0）。dsh cells 来自 run `49626307301`；
  pi cells 来自 `49611343437` / `49592206081` / `49599257963`；Hermes/openclaw 的
  linux-amd64、linux-arm64、macos-arm64 来自 run `49671655309`，Windows Hermes 来自
  `49746239238`，Windows openclaw 来自 `49728364549`。逐 cell 日志与 run 链接见
  `tests/evidence/l3/m3-20261216/` 与 [L2/L3 矩阵](aimail-m3-l2l3-matrix.md)。
- **L3（M3.8.1 补丁）**：针对已发布 gateway v1.2.1 + npm 0.8.1 / Python 0.6.1 的 4×4 矩阵
  **16/16 cells PASS**（发布 run `49855487638`；macOS 补跑 `49873090393`；Linux-amd64/openclaw
  补跑 `49883506469`）。逐 cell 日志见 `tests/evidence/l3/m3-20261217-patch/`。发布 run 的 L3
  整体因 Linux-amd64/openclaw 的宿主 flake 与 macOS 取消而失败，逐 cell 复跑通过；该 flake
  不改变已发布产物。
- **owner 发布授权**：2026-12-15 确认最终 tag 与发布（Python 0.6.0 / npm 0.8.0 / plugin 0.3.0、
  L2 远程主机、L3 GitHub runners、4×dsh/pi、管理面 HMAC 保留、PI 完整 native 修复）；最终
  M3 sign-off 在 L3 后完成。

## 4. 已知限制

- 无前向保密；sealed 只保护静态与传输中的内容，不承诺密钥泄露后的历史消息安全。
- M3 的锚定服务是中央化的 chain-owner；去中心化锚定与自动撤销传播在 M4。
- 管理面 API-key HMAC 仍存在（owner 已确认作为独立管理认证）；agent/用户侧已无 API-key 兼容路径。
- `AIMAIL_STORE=sealed` 采用禁用明文 FTS 的方式实现搜索边界；显式解锁后的临时索引不在 M3。
- `recipient_binding=strict` 可能因 Bcc、转发或别名误伤；默认 `off`，建议先 `signal` 观察。
- 并发五宿主 full 不作为 PASS 依据；L2 采用 Q10 split（四宿主 full + openclaw full 单跑 +
  Hermes full 单跑）。L3 范围见矩阵与 GATE。
- L3 默认矩阵已扩为四宿主，16/16 cells PASS。
- 当前发布证据不能替代最终 L2/L3 运行；未运行项不得写成通过。

## 5. 发布与签字

最终 tag：did-sdk `v0.3.0`、chain-sdk `v0.2.0`、chain-owner `v0.2.0`、aimail-gateway
`v1.2.1`、AIMail Python `pysdk-v0.6.1`（npm `agent-aimail@0.8.1`）、PI-Desktop
`plugin-v0.3.1` 已创建并推送；M3.8 的 aimail `M3`（签字提交）与 aimail-gateway `M3`
（v1.2.0 提交）保留，M3.8.1 补丁用 v1.2.1 / pysdk-v0.6.1 / plugin-v0.3.1。

发布前已关闭：

1. V1–V6 最终证据与 L0 全量门禁；
2. L2 五宿主 quick / 四宿主 full / Hermes full / openclaw full / dsh S9 / lease quick 与发布后 L3 矩阵；
3. release 依赖固定（did-sdk → chain-sdk → chain-owner → gateway；aimail-protocol rev +
   chain-sdk tag）；
4. gateway 四平台 assets、sha256 与 `tests/env/pins.env`；SDK/npm/PyPI 发布；
5. 无未决 release blocker，除 PI 真机安装与 M3 s10-s12 的 post-release 本地补充取证
   （owner 已授权发布并在签字中登记；见 [L2/L3 矩阵](aimail-m3-l2l3-matrix.md)）；
   L2 Q10 split 已完成。s10/s11/s12 取证发现的产品缺陷已在 M3.8.1 补丁发布
   （Python 0.6.1 / npm 0.8.1 / plugin 0.3.1 / gateway v1.2.1），L3 patch 16/16；见
   [签字记录 addendum](aimail-m3-signoff.md) §6。

当前状态：**M3.0a 与 M3.8 已签字，M3.8 已发布；M3.8.1 补丁已发布，补丁 L3 16/16 cells PASS；
M3 仓库 tag 与 v1.2.1 / pysdk-v0.6.1 / plugin-v0.3.1 已创建。**
逐 cell 链接与证据见 [签字记录](aimail-m3-signoff.md) 和 [L2/L3 矩阵](aimail-m3-l2l3-matrix.md)。
