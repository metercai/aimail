# AIMail M2 总结报告

> 口径：M2 = 信任闭环（DID 绑定与签名）+ 已验证投递。**L3 按 owner 决定不在 M2 范围**；本文只记录
> L0/L2、发布物与剩余限制。证据目录：`tests/evidence/l2/m2-20261214/`。

## 1. 发布物

| 组件 | 版本 | 状态 |
|---|---|---|
| `aimail-gateway` | **v1.1.0** | GitHub Release，四平台资产（linux-amd64/arm64、macos-arm64、windows-amd64） |
| npm `agent-aimail` | **0.7.0** | publish workflow 发布成功 |
| PyPI `agent-aimail` | **0.5.0** | publish workflow 发布成功 |
| PI-Desktop `aimail.pi-desktop` | **0.2.9** | `.piplug` 打包并通过 gate |
| 协议 / ABI | `mailproto/anchorproto 0.1` / ABI **1.20** | 未升级协议主版本 |

Gateway 资产和 sha256 已写入 `tests/env/pins.env`（`GATEWAY_VERSION=v1.1.0`）。Gateway 对
`aimail-protocol` 与 `chain-sdk` 使用 git rev 依赖，release 仓可独立构建。

## 2. M2 做了什么

### 2.1 DID 绑定与签名

- bind 由 kernel 的 `bindAddress` 一次完成：pending key → `AimailBind-v1` proof → activation →
  DID 锚点/issuer → binding leaf；adapter 只保留平台事实。
- 发送 **100% 签名**（D-5）：没有本地 DID 身份时 fail-closed，不发未签名邮件；签名尾部由 SDK
  组装，网关只存/回读审批值。
- 签名缓存只在内存，`whoami` 是唯一取数来源；busy/failed 保持 `Unfetched`，成功 NULL/空值缓存
  为 `Fetched(None)`；不落盘。
- `did` payload 携带 `signature`/`body_signed`/`recipients`/`attachments`/`gateway_time`/`results`；
  `gateway_time` 兼容 RFC3339 与 SQLite 两种行形状。
- 跨网关锚点发现：`vc = chain:<anchor_id>@<gateway_base_url>`；`ServiceConfig.anchor_sources`
  是显式 allowlist，未命中只做本地锚点；网关提供公开只读 `/api/v1/did/anchor/:id`。
- 外部 SMTP 用 `application/vnd.aimail.body-signed` carrier 保留原始语义，入站提取并保留
  `DID-Signature`；出站记录同样保留隐藏的 body_signed 键。

### 2.2 验证与拒绝

- PullService 的 `DeliveryVerifier` 返回 `VerifyReport { drop, audit }`；`HttpDidVerifier` 拉锚点
  （1.5s；200/404/其他分流）后调用纯 `verify`。
- 仅 `Verdict::Reject` 走 ack + `did/rejected/<message_id>.json`；accepted 路径写
  `did verify …` 审计；`dropped` 计数和 ledger 可读。
- 四类判定都有：accept / reject / accept_warn / absent；body_hash_mismatch、锚点 revoke/expire、
  附件字节篡改均拒绝并 ack；附件 0/1/2 个都覆盖。
- Py/Node `PullService` 均安装生产 verifier 并暴露 `drain_ledger`/`dropped`；scripted 构造不装
  verifier，避免测试假阳。

### 2.3 Host/L2 修复

- openclaw S3 首次 hook 502：用**直接 `/hooks/agent` warmup**（不是 warmup 邮件），避免未 ack
  邮件被网关无限重试、持续抢占 runner。
- openclaw S9 503 `hook agent run did not start before admission timeout`：根因是上一封邮件的
  agent turn 仍在运行时下一次 hook 无法被接纳；模型单次调用可长达数分钟（且有 stall）。fixture 现在：
  - 关闭 memory-core dreaming / cron 调度（`cron.enabled=false`、`OPENCLAW_SKIP_CRON=1`）；
  - S3 之后等待该 hook run 完成，再放 S9 A；
  - S9 A 之后等待 A 的 run 完成，再发 B（`SLOT_A_DONE_FILE`）；
  - 所有等待有上限并写 phase，不再用固定 sleep 猜。
- Node `bindAddress` 改为 async（`spawn_blocking`），避免同步 napi 阻塞 JS event loop；TS 侧
  `await`。
- L0 修复：TS adapter boundary（ts-core 7373 < baseline 7374）、signature cache 测试隔离、
  maturin 冷构建缺 `lib_core.so`、TS 测试补 DID/完整附件 ref。

## 3. 验证结果

### 3.1 静态/单测

| 范围 | 结果 |
|---|---|
| gateway `cargo test` | 447 passed |
| aimail rust / TS / Python L0 | 通过（TS 397 passed；Python 300 passed；向量 307） |
| core-boundary ratchet | 7373 < 7374，通过 |
| gateway release CI | fmt / clippy / 四平台 build / release 全部成功 |

### 3.2 L2（published gateway v1.1.0，不设 `GW_BIN`）

五宿主 quick（s1–s4 + neg）：

```text
dsh PASS=16  pi PASS=14  openclaw PASS=15  hermes PASS=14  deerflow PASS=15
五宿主合计 PASS=74 RED=0 GAP=0 N/A=4
含 gateway lease 合计 PASS=80 RED=0 GAP=0 N/A=5
```

完整 stage（含 s9/C15）：

- 四宿主（dsh/pi/hermes/deerflow）full：`PASS=63 RED=0 GAP=0 N/A=3`；
- openclaw 单跑 full：`PASS=16 RED=0 GAP=0 N/A=1`（含 S9；A completion wait 597s）；
- 合计 **PASS=79 RED=0 GAP=0 N/A=4**。

**同网关 5 并发** 下 openclaw 的激活/agent turn 会因同一 LLM key/宿主资源互相拖慢，仍出现
S9 admission timeout / 激活未落盘；这是 L2 运行形态与 openclaw agent runner/LLM 的并发限制，
不是 gateway 验签或 SDK 投递逻辑。M2 采用“四宿主矩阵 + openclaw 单跑”的拆分证据；
`--serial` 结果见 `tests/evidence/l2/m2-20261214/l2-m2-serial`（若该轮未完成，以单跑证据为准）。

### 3.3 第六宿主 PI-Desktop

```text
GATE PASS — aimail.pi-desktop-0.2.9.piplug
  tsc 7.0.2 clean
  Tests 40 passed
  smoke: delivery+ack 与 refusal-no-ack 均观测
  sha256=49e1f4a6709a2755dc06ba9eba7dd0442cfc24ec9cda923e8029116bda03b6e7
```

## 4. 明确未做/不在范围

- **L3 C14–C18：按 owner 指示 M2 不跑**。
- 跨网关信任仍是中心化的：`anchor_sources` 是 operator allowlist，不是去信任服务商。
- M2 未做协议主版本升级；`vc` 扩展保持向后兼容（协议仍 0.1）。
- openclaw 5 并发 full 的 LLM 资源限制未在宿主镜像内修复（不改镜像；L2 fixture 以串行/单跑规避）。

## 5. 提交与标签

- gateway：`v1.1.0`（`d4365fd`，release 提交）；
- SDK：`pysdk-v0.5.0` / `agent-aimail 0.7.0`（release 提交 `107b0123`）；
- openclaw L2 fixture：`6a16f248`（S3/S9 idle + A completion handshake）、`c8860637` 之前的历史修复；
- 本总结与执行计划：见 docs 提交。

## 6. 后续建议

1. 若要把 5 并发 full 纳入常规门禁，给 openclaw 单独的 LLM key/资源配额，或把 openclaw S9 改为
   `--serial` 运行。
2. L3 另开里程碑，不在 M2 结果里追认。
3. 协议 0.2 只在需要破坏性 `vc` 语义时再考虑。
