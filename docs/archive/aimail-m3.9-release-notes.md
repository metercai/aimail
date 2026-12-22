# AIMail M3 Self Identity supplement release notes (M3.9)

日期：2026-12-18  
范围：M3 里程碑补充方案 B+（Self Identity / Service Identity）及其发布门禁。  
状态：L2 宿主矩阵、C15 lease、L0、SDK 发布与 L3 4×4 复验均已完成。

## 1. 版本矩阵

| 组件 | 版本 / tag | 说明 |
|---|---|---|
| did-sdk / keyvault-core | `0.4.0` / `v0.4.0` | `derive_key`、ServiceDID/IssuerDID/Attestation KeyVault namespace |
| chain-sdk | `0.3.0`（业务）/ `0.3.2`（L2/L3 fixture helper） | Service identity runtime；`mini_cli init-keys` 生成 ServiceDID，`bootstrap-service` 注册 ServiceID |
| chain-owner | `0.3.0`（Gateway/Advanced 依赖）/ `0.3.2`（L2/L3 fixture） | Service registry + service DID 绑定 |
| AIMail Gateway | `v1.3.0` | 发布资产四平台；`service_id` / `service_did_key` / address-ServiceDID |
| AIMail Advanced | `v1.1.0` | standalone ServiceDID root；License v2（ServiceDID + MachineKey 绑定） |
| AIMail Python SDK | `0.7.0` | PyPI `agent-aimail 0.7.0` |
| AIMail npm SDK | `0.9.0` | `agent-aimail@0.9.0` 及四个平台包 |
| PI-Desktop plugin | `0.4.0` | [plugin-v0.4.0](https://github.com/metercai/aimail/releases/tag/plugin-v0.4.0) 四平台 `.piplug`（含 native addon） |

## 2. 核心变更

- Advanced/standalone 以本地 chain-sdk ServiceDID 为唯一根：DB、Seal、Code、admin、system
  密钥均由 KeyVault `derive_key` 派生；admin/system 为独立叶子；seed 不导出。
- Advanced standalone License 升级为 v2：
  - 绑定 standalone **ServiceDID + MachineKey**，不再签发/接受通用 License；
  - issuer 为 Advanced ServiceID 的 IssuerDID；
  - 根信任锚为 chain-owner root/governance SS58；
  - 平台 authority 必须持有 root 签名的 `PlatformAuthorityDelegation`；
  - 新 issuer 以 License 签名完成 proof-of-possession；
  - 旧 issuer 签名不是必需项；leader 变更不改变 IssuerDID。
- Gateway 使用 `service_id` + `service_did_key` 将 ServiceDID 注入 anchor creation；base
  activation 的 `AimailClientId` 鉴权保持 M3 语义。
- AIMail client FFI ABI 升到 `1.24`：新增 `ensure_client_identity`、`leave_client_member`、
  `rebind_client`。`signed_headers_json` 在 extra headers 携带 `X-Aimail-Client-Id` 时
  按 client 密钥签名（C15 lease/客户端 pull 面）。
- PI-Desktop plugin 0.4.0 的申请页增加 ServiceDID；standalone 申请与 License v2 字段保持一致。

## 3. 发布顺序与 URL

1. 上游 tag：did-sdk `v0.4.0`、chain-sdk `v0.3.2`、chain-owner `v0.3.2`（业务依赖分别为
   gateway `v1.3.0` / advanced `v1.1.0` 中的 pin）。
2. Gateway 发布：[aimail-gateway v1.3.0](https://github.com/metercai/aimail-gateway/releases/tag/v1.3.0)，
   四平台资产与 `tests/env/pins.env` 一致；随后 Advanced 发布：
   [aimail-advanced v1.1.0](https://github.com/metercai/aimail-advanced/releases/tag/v1.1.0)。
3. L2 宿主矩阵、C15 lease 与 PI-Desktop plugin gate 通过（§4）后，AIMail SDK 发布：
   PyPI `agent-aimail 0.7.0`、npm `agent-aimail@0.9.0`；Python/npm 发布由
   [publish.yml](../.github/workflows/publish.yml) 的 workflow_dispatch 执行，L3 自动触发。
4. L3 复验结果见 §5。

## 4. L2 / L0 证据

- L0 最终 gate：run
  [50145871441](https://github.com/metercai/aimail/actions/runs/50145871441)（`b3f2aab`，
  contract/pytest/tssdk + Rust kernel/clippy）。
- M3 L2 五宿主 full（`s1 s2 s3 s4 neg s9 s10 s11 s12`，`L2_M3=1`，published gateway
  v1.3.0 + chain-owner v0.3.2 + chain-sdk v0.3.2）：

| 宿主 | run | PASS / RED / GAP / N/A | 备注 |
|---|---|---|---|
| dsh | [50141346777](https://github.com/metercai/aimail/actions/runs/50141346777) | 53 / 0 / 0 / 0 | |
| pi | [50145001228](https://github.com/metercai/aimail/actions/runs/50145001228) | 51 / 0 / 0 / 1 | 重跑成功（首次 pi image 依赖临时 ETARGET） |
| openclaw | [50141357795](https://github.com/metercai/aimail/actions/runs/50141357795) | 52 / 0 / 0 / 1 | |
| hermes | [50141362928](https://github.com/metercai/aimail/actions/runs/50141362928) | 52 / 0 / 0 / 1 | |
| deerflow | [50141367790](https://github.com/metercai/aimail/actions/runs/50141367790) | 53 / 0 / 0 / 1 | 使用重建的 deer-flow base（pinned source） |

- M3 C15 lease conformance：run
  [50145879550](https://github.com/metercai/aimail/actions/runs/50145879550)，verdict **PASS**
  （poll TTL 120s / stream TTL 600s）。
- PI-Desktop plugin 0.4.0：本地 L2 plugin gate（darwin-arm64）PASS；发布矩阵
  [50188617713](https://github.com/metercai/aimail/actions/runs/50188617713) 四平台构建成功，
  [plugin-v0.4.0](https://github.com/metercai/aimail/releases/tag/plugin-v0.4.0) 已发布
  darwin-arm64 / linux-arm64 / linux-x64 / win32-x64 四个 `.piplug` 与 `.sha256`。
- M3 L2 宿主矩阵与 C15 的固定 pin 在 `tests/env/pins.env`（Gateway v1.3.0）；deer-flow
  fixture 使用公开 `ghcr.io/bytedance/deer-flow-backend:v2.1.0` 作为 runtime floor 重建
  pinned source，不替换被测源码。

## 5. L3 发布后复验

发布后对已发布的 gateway v1.3.0、Python SDK 0.7.0、npm SDK 0.9.0 执行 4 平台 × 4 宿主矩阵。
首轮全矩阵暴露的都是 L3 测试夹具的旧路径：dsh 仍查询已改名的 `agent_system_addresses`
（应为 `aimail_client_addresses`）、Hermes nudge 仍硬编码 `agent-aimail==0.4.0`、openclaw
container 步骤在 macOS/Windows runner 上无可用的 Docker（该步骤只是可选加速，`continue-on-error`）。
修正后按既有 M3 证据的“失败 cell 独立重跑”口径复验，**16/16 cells PASS**：

- Linux-amd64 / Linux-arm64：全 4 宿主 PASS，run
  [50165560149](https://github.com/metercai/aimail/actions/runs/50165560149)。
- Windows：dsh/pi/hermes PASS（同 run / [50183099212](https://github.com/metercai/aimail/actions/runs/50183099212)
  / [50181430043](https://github.com/metercai/aimail/actions/runs/50181430043)）；openclaw PASS，
  run [50177984914](https://github.com/metercai/aimail/actions/runs/50177984914)。
- macOS：dsh PASS（run [50183099212](https://github.com/metercai/aimail/actions/runs/50183099212)）、
  pi PASS（run [50181430043](https://github.com/metercai/aimail/actions/runs/50181430043)）、
  hermes PASS（run [50177979579](https://github.com/metercai/aimail/actions/runs/50177979579)）、
  openclaw PASS（run [50177984914](https://github.com/metercai/aimail/actions/runs/50177984914)）。

逐 cell 汇总：

| 平台 | dsh | pi | hermes | openclaw |
|---|---|---|---|---|
| linux-amd64 | PASS | PASS | PASS | PASS |
| linux-arm64 | PASS | PASS | PASS | PASS |
| macos-arm64 | PASS | PASS | PASS | PASS |
| windows-amd64 | PASS | PASS | PASS | PASS |

该复验已在发布后完成；本轮无产品侧改动，只有 L3 测试夹具路径修正（`tests/L3/dsh-v2.sh`、
`tests/L3/journey-hermes.sh`、`tests/L3/m3-fixture.sh`、L3 workflow 路径）。
