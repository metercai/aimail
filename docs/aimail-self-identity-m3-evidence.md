# Self Identity / Service Identity M3 验收证据

日期：2026-12-17  
范围：M3 里程碑补充方案 B+；Self Identity / Service Identity。  
状态：实现与本地验证完成；最终 CI/release 门禁使用同一提交集复跑。

相关：

- [实施方案](aimail-self-identity-implementation-plan.md)
- [阶段 0 冻结记录](aimail-self-identity-phase0-freeze.md)
- [M3 执行计划](aimail-m3-execution-plan.md)

## 1. 交付范围

### 1.1 did-sdk

- `ServiceDid` / `IssuerDid` / `Attestation` KeyVault namespace 与 Ed25519 约束。
- `SelfIdentityManager`（ID=DID）生命周期、lineage 历史、备份/恢复。
- `SelfIdentityBindingProvider` 扩展接口。
- 依赖方向保持 did-sdk -> keyvault-core，不引入 chain-sdk/AIMail 依赖。

### 1.2 chain-sdk

- `ServiceIdentityManager` 运行时、`ServiceIdentityRegistry`。
- `SelfIdentityBinding-v1` 统一凭证与 SS58 Sr25519 签名验证。
- `AnchorRecord.service_id` / `AnchorCreateOptions.service_id`。
- G8 独立 did:key 信任根路径保持不变。
- 服务 participant key 允许 `participant-did/` 或 `issuer-did/`。
- `CentralizedChainSdk` 从 chain-owner `/services/{id}` 读取服务注册信息。

### 1.3 chain-owner-sdk / chain-owner

- chain-owner 权威 service registry/authority 状态、审计和历史。
- root 授权 platform authority；服务 DID 注册/撤销与范围校验。
- did:key participant 支持（AIMail 路径不使用旧 did:web）。
- G8 signer 使用 `Attestation` namespace。
- `ServiceRegistryAdmin` 提供 Mock/Centralized 治理路径。

### 1.4 Gateway / Advanced

- Gateway `service_id` 配置注入到锚 creation options。
- Gateway `service_did_key` 通过 did-sdk `SelfIdentityManager` 载入 ServiceDID context。
- Gateway participant key 支持 `issuer-did/`；集成测试使用 IssuerDID participant。
- Gateway anchor 集成测试向真实 chain-owner 写入 `service_id` 并回读。
- Advanced 复用 Gateway `[chain_anchor]` 配置；`service_id` 作为 platform ServiceID，
  `system_id` 保持资源 ID。

### 1.5 AIMail client

- 新增 `AimailClientKeyVault`，保持 `AIMAIL_HOME/clients/<AimailClientId>/did/keys`。
- client 生成/加载通过 did-sdk `SelfIdentityManager`。
- client 签名通过 KeyVault adapter。
- `AimailClientId = did`、selector/current、join/rebind wire 不变。

## 2. 测试与门禁

### 2.1 本轮执行结果

| 仓库/测试 | 结果 |
|---|---|
| `did-sdk`: `cargo test` | 全量通过 |
| `did-sdk` keyvault-core: `cargo test -p keyvault-core` | 全量通过 |
| `chain-sdk`: `cargo test` | 全量通过 |
| `chain-sdk`: Service identity tests | 3/3 通过 |
| `chain-owner`: `cargo test` | 全量通过 |
| `chain-owner` centralized service: service registry API test | 12/12 API tests 通过 |
| `aimail`: `cargo test -p aimail-store` | 83/83 通过 |
| `aimail`: `cargo test -p aimail-transport` | 110 + 6 通过 |
| `aimail`: `cargo test --workspace --exclude aimail-py --exclude aimail-node` | 全量通过 |
| `aimail`: `cargo check --workspace` | 通过 |
| `aimail-gateway`: `cargo test` | 487 lib tests + v4 integration 通过 |
| `aimail-gateway`: v4 anchor integration | 通过（service_id 写入与 IssuerDID） |
| `aimail-advanced`: `cargo check` | 通过 |
| `aimail-advanced`: `cargo test` | 137/146 通过；9 个 machine-id 测试受本机 `/etc/machine-id` 缺失影响（既有环境失败） |
| AIMail static gates | core-boundary / carrier / file-ownership / zero-bridge / legacy-push / contract-single-source 通过 |

说明：`aimail` workspace 全量 `cargo test` 会尝试链接 Python/Node 绑定；本地环境缺少对应的
Python 链接符号。非绑定 workspace 测试已全量通过，绑定 crate 的构建/链接由 CI/打包环境处理。

### 2.2 契约冻结

- 阶段 0 已冻结，契约增量见 [阶段 0 冻结记录](aimail-self-identity-phase0-freeze.md)。
- did-sdk / keyvault-core / chain-sdk / chain-owner-sdk / centralized-chain service
  均未新增独立契约文档，只在现有契约中增量升级。

## 3. 依赖与发布注意

- 跨仓本地开发使用 path 依赖：
  - `chain-sdk` -> `../did-sdk`
  - `chain-owner` -> `../chain-sdk`
  - `aimail/rust` -> `../../did-sdk`
  - `aimail-gateway` -> `../aimail/...`、`../chain-sdk`、`../chain-owner/services/centralized-chain`
- 发布前需要将上述 path 依赖固化为对应 release tag，并重新生成 lockfile/版本矩阵。
- Advanced 的当前环境失败仅来自 `/etc/machine-id` 测试前置条件，不属于本次 Service Identity
  代码回归。

## 4. 结论

阶段 0 已冻结，方案 B+ 的 SDK/Gateway/Advanced/AIMail client 实现与本地验证已完成；剩余为
release tag 固化、完整 CI 复跑和最终发布门禁。
