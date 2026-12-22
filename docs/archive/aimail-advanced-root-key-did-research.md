# Advanced 启动私钥与 DB 加密派生调研

日期：2026-12-17  
状态：调研完成；**未改代码**。  
> 2026-12-18 更新：最终方案见
> [Advanced ServiceDID 根密钥与 standalone License 绑定方案](aimail-advanced-service-did-root-license-plan.md)。
> 本文 §3/§4/§8/§9 保留研究期选项和对比，最终执行以该方案为准。  
范围：Advanced 启动时的密钥生成、DB 加密/凭据密封/激活码密钥派生，DID 根派生，以及 standalone
license 的 DID 适配。

> 评审补充（2026-12-17）：新增 §8（DID signing key -> 子密钥链的评估）和 §9（standalone
> license 与 DID 适配）。结论方向为：**接受 DID 作为统一根，但不建议让可外发的 admin Bearer
> 继续充当 DB/密封/激活码密钥的父密钥；建议从 DID 根派生兄弟子密钥，admin key 作为叶子。**

相关：

- [M3 实施方案](aimail-self-identity-implementation-plan.md)
- [M3 验收证据](aimail-self-identity-m3-evidence.md)
- [阶段 0 冻结记录](aimail-self-identity-phase0-freeze.md)

## 0. 结论摘要

当前 Advanced 的“根密钥”不是 DID 私钥，而是一个随机 256-bit API Bearer key（`admin_key`）。它同时承担：

1. gateway-side 管理 API key；
2. SQLCipher DB 加密密钥的 HMAC 根；
3. API key hash 密封密钥的 HMAC 根；
4. 激活码 AES-GCM 密钥的 HMAC 根。

因此，**不能简单地把 Startup 随机 key 换成 ServiceDID 后继续原样派生**；需要把“身份”和“加密根”拆开，并处理 DB/密封凭证/激活码的版本与迁移。

根据评审意见，推荐方向调整为：**以服务 DID signing key 作为统一根，通过 KDF 派生兄弟子密钥**；`admin_key` 是叶子，不再充当 DB/密封/激活码资产的父密钥：

```text
RootDID signing key（ServiceDID / ServiceRootDID；KeyVault，不可导出）
        │  deterministic-signature + HKDF，或 KeyVault derive_key（需评审）
        ├── AdminKey          -> 管理 API Bearer（叶子，可独立轮换）
        ├── DB-KEK            -> 包裹 random DB-DEK -> SQLCipher
        ├── Seal-KEK          -> API key hash 密封
        └── Code-KEK          -> 激活码加密
```

详情与风险见 §8；不要直接把 ServiceDID/IssuerDID 当 DB 加密根。保留 `admin_key` / `system_key`
作为管理/agent API Bearer 凭据，直到 D14 Operator DID / Service auth 单独推进；不要将“更换根
密钥”与“删除 API-key 鉴权”混在一次改造里。

## 1. 当前实现：启动生成的密钥

### 1.1 Advanced 启动顺序

与密钥相关的当前顺序：

1. 解析配置、加载 license（standalone）；
2. 读取 `admin_key_file`，尝试在打开 DB 前派生 SQLCipher key；
3. 打开数据库；
4. `setup_admin_key()` 创建/检查 admin API key 与 system API key；
5. 写回 admin/system key 文件；
6. `seal::init(admin_key)` 初始化凭证密封；
7. `derive_base_key(admin_key)` 初始化激活码加密；
8. 校验 sealed rows、执行 reseal；
9. 启动服务。

对应代码：

- Advanced DB key 派生：[`aimail-advanced/src/main.rs:331`](../../aimail-advanced/src/main.rs#L331)
- Admin/system key bootstrap：[`aimail-advanced/src/server.rs:101`](../../aimail-advanced/src/server.rs#L101)、[`aimail-advanced/src/server.rs:122`](../../aimail-advanced/src/server.rs#L122)
- `seal::init` / base key：[`aimail-advanced/src/main.rs:379`](../../aimail-advanced/src/main.rs#L379)
- 首次启动 fail-closed 检查：[`aimail-advanced/src/main.rs:414`](../../aimail-advanced/src/main.rs#L414)
- 通用 admin key/system key bootstrap 定义：[`aimail-gateway/src/core/server.rs:232`](../../aimail-gateway/src/core/server.rs#L232)、[`aimail-gateway/src/core/server.rs:286`](../../aimail-gateway/src/core/server.rs#L286)

### 1.2 启动时生成的对象

| 对象 | 生成方式 | 存放/使用 | 当前性质 |
|---|---|---|---|
| `admin_key` | 32 字节随机数，hex 成 64 字符 | DB `api_keys` 中存密封后的 sha256 hash；原始值写 `admin_key_file` | **管理 API Bearer + 部署根密钥** |
| `system_key` | 32 字节随机数 | DB 中密封 hash；原始值写 `<system_id>.system.key` | agent 集成 API key，非根密钥 |
| `system.id` | `system-{:04x}` 随机值 | `storage.path/system.id` | bootstrap system ID |
| SQLCipher DB key | `HMAC-SHA256(admin_key, 上下文)` | 直接传给 `Database::open`，不落盘 | DB 加密派生密钥 |
| 凭证 sealing key | `HMAC-SHA256(admin_key, "aimail-gateway:key-seal:v1")` | 内存 `OnceLock`；用于 `api_keys.key_hash` | API key hash 密封密钥 |
| 激活码 base key | `HMAC-SHA256(admin_key, "aimail-gateway:code:encryption:v1")` | 内存 `OnceLock` | 激活码 AES-GCM 密钥 |
| license 签名私钥 | 外部配置文件，启动时不生成 | `license_private_key_path`（默认 `/etc/aimail/license_private.key`） | 平台 license 签名 Ed25519 key |
| machine 私钥 | 新安装由硬件指纹派生；旧装读取 `machine.key` | 内存/旧 `machine.key` | license 机器绑定 Ed25519 key |

依据：

- AdminKeys 结构及根密钥说明：[`aimail-gateway/src/core/server.rs:218`](../../aimail-gateway/src/core/server.rs#L218)
- Advanced standalone key 生成：[`aimail-advanced/src/server.rs:163`](../../aimail-advanced/src/server.rs#L163)
- 激活码派生：[`aimail-advanced/src/advanced/crypto.rs:17`](../../aimail-advanced/src/advanced/crypto.rs#L17)
- 凭证密封派生：[`aimail-gateway/src/core/api/seal.rs:35`](../../aimail-gateway/src/core/api/seal.rs#L35)
- 机器密钥硬件派生：[`aimail-advanced/src/advanced/machine_code.rs:1`](../../aimail-advanced/src/advanced/machine_code.rs#L1)、[`aimail-advanced/src/advanced/machine_code.rs:228`](../../aimail-advanced/src/advanced/machine_code.rs#L228)
- License 签名私钥读取：[`aimail-advanced/src/advanced/api/licenses.rs:465`](../../aimail-advanced/src/advanced/api/licenses.rs#L465)

### 1.3 当前密钥层次

```text
admin_key (随机 Bearer, 文件)
  ├── HMAC("aimail-gateway:db:encryption:v1" / license mid)
  │     └── SQLCipher DB key
  ├── HMAC("aimail-gateway:code:encryption:v1" / license cid)
  │     └── AES-256-GCM 激活码 base key
  └── HMAC("aimail-gateway:key-seal:v1")
        └── API key hash 密封密钥

system_key (随机 Bearer, 文件)
  └── agent-side API key，不参与根派生

license_private_key (外部 Ed25519 PEM)
  └── license 文件签名（独立 trust root）

machine_key (硬件派生 / 旧文件 Ed25519)
  └── machine code + license 机器绑定（独立 trust root）
```

## 2. 当前实现的问题与约束

### 2.1 根密钥与 API 凭据耦合

`admin_key` 同时是：

- 管理 API 的 Bearer token；
- DB/SQLCipher 根；
- 凭证密封根；
- 激活码加密根。

这导致：

- 更换/轮换 API 凭据会影响 DB 能否打开、密封数据能否解密；
- 备份/泄露 admin key 文件会同时泄露 API 权限和加密根；
- 无法独立做“服务身份轮换”和“加密根轮换”。

### 2.2 首次启动的加密窗口

Gateway 的 base main 对 `storage.encryption = true` 且 admin key 文件不存在的情况有显式 fail-closed 保护：

- [`aimail-gateway/src/main.rs:95`](../../aimail-gateway/src/main.rs#L95) 到 `:126`。

Advanced 的 `main.rs` 没有同样的保护：

- [`aimail-advanced/src/main.rs:331`](../../aimail-advanced/src/main.rs#L331) 直接 `read_to_string` 后 `map`；文件缺失时 `db_key = None`；
- 之后以 `db_key = None` 打开数据库，可能先写明文 DB；
- `setup_admin_key()` 在 DB 打开之后才生成/写出 admin key；
- 之后若将 `storage.encryption` 打开，下一次启动才触发迁移。

这不是本次 DID 改造引入的，但在引入新根密钥时应一并修复：**加密启用时，根密钥材料必须在打开 DB 之前就绪；否则 fail closed。**

### 2.3 DB/密封/激活码没有密钥版本

当前只有隐式派生理：

- SQLCipher 使用一个派生 key；
- API key 密封格式只有 `v1:` 前缀；
- 激活码 ciphertext 没有 key version/id；
- 没有“旧根可解、新根可写”的双读窗口。

因此，任何根密钥变更都必须设计：

1. SQLCipher DB rekey（或迁移）；
2. API key hash 解封后重新密封；
3. 激活码解密后重新加密；
4. 旧/新根版本和回滚路径。

### 2.3.1 额外的启动顺序观察

`setup_admin_key()` 在 `seal::init()` 之前运行。首次启动时新 mint 的 admin/system API key
hash 可能先以未密封形式写入，随后同一启动再 `reseal_credentials()`；在崩溃/中断窗口内
存在短暂的明文 hash 记录。新根设计应在 bootstrap 前先加载 Seal-KEK，或明确接受并保留
reseal 逻辑，不能把该顺序问题带进新的 DID/root 初始化。

### 2.4 KeyVault 当前没有加密根/包裹接口

`keyvault-core` 当前只生成/保存 Ed25519、Sr25519 签名密钥：

- namespace：[`did-sdk/keyvault-core/src/trait_.rs`](../../did-sdk/keyvault-core/src/trait_.rs)
- 签名入口：`sign` / `sign_checked`；
- 没有对称 secret、AEAD wrap/unwrap、HKDF 或 `derive_key` API；
- `SelfIdentityManager` 也只管理 signing DID，不持有 DB 加密根。

因此，单纯说“用 ServiceDID 派生 DB key”会面临：

- 需要从不可导出的私钥得到稳定对称密钥；
- 只能用 deterministic signature KDF 一类非常规方式，或新增 KeyVault 能力；
- DID 身份密钥轮换会牵连 DB/密封/激活码。

### 2.5 ServiceDID、IssuerDID 与 DB 根不是同一个生命周期

- `ServiceDID` 是实例/副本身份，可能换实例；
- `IssuerDID` 是 ServiceID 级 anchor issuer，受 leader/issuer 约束；
- DB 是部署/平台级数据；
- 如果 DB 根直接绑定实例 ServiceDID，实例替换会导致 DB 无法打开；
- 如果绑定 IssuerDID，leader 变更/轮换会牵连 DB；
- D8 本次实现不交付 HA；但不应在数据格式上把这两类生命周期硬绑死。

### 2.6 License/机器绑定是独立 trust root

- License 签名私钥是外部 Ed25519 key，验证端用内嵌平台公钥（`aimail-advanced/src/advanced/license.rs`），不是 admin key；
- 新安装 machine code 由硬件指纹派生 Ed25519 seed，旧 `machine.key` 保留；
- 这些是 license/machine trust root，不能简单用 ServiceDID 替代；否则需要 license/机器码协议升级与迁移。

建议本次不把它们混入 Service Identity 根密钥改造。

## 3. 可选替代方案

### 方案 A：直接用 DID signing key 做根（最小改动）

做法：

- 用 ServiceDID（或 IssuerDID）的 Ed25519 key；
- 用 deterministic signature KDF（例如 `HKDF-SHA256(sign(key, "AIMail-Root-v1"))`）派生 DB/seal/code 密钥；
- 密钥仍在 did-sdk KeyVault 中，不产生 admin root。

优点：

- 改动小，不需扩展 KeyVault symmetric secret API；
- 保持“密钥经 KeyVault，不导出 seed”；
- 与现有 DID 物料一致。

缺点/风险：

- 用签名输出做加密 KDF 不是标准/已评审的 key hierarchy；
- Ed25519 deterministic signature 需要确认所有 KeyVault/HSM backend 都确定性；
- DB/密封/激活码与身份 key 轮换耦合；
- ServiceDID/IssuerDID 的角色被用于非身份用途，破坏角色隔离；
- 需要完整 cryptographer review，且轮换难度高。

**不建议作为最终方案；可作为无 KeyVault API 时的临时备选。**

### 方案 B：独立 ServiceRootKey + DEK 包裹（推荐）

做法：

- 在 KeyVault 增加独立的 **ServiceRootKey**（随机 256-bit secret）或其加密根能力；
- DB 用随机 **DEK** 加密，DEK 用 RootKey 派生的 KEK 包裹后存 key envelope（不进入 DB）；
- API key hash / 激活码使用从 RootKey 派生的独立 domain key；
- ServiceDID/IssuerDID 保持身份/签名用途；
- 根或身份轮换时，通过“解包旧 DEK → 用新根包裹”完成，不重加密整个 DB；
- 需要扩展 `keyvault-core` 能力：
  - 推荐：`KeyNamespace::ServiceRoot` + secret/wrap/unwrap 或 `derive_key` 接口；
  - 或把 RootKey 作为受保护的 KeyVault secret（不可导出）并提供 wrap/unwrap；
  - 需要设计 `keyvault-core` API 和契约增量，可能影响 FileKeystore/HSM/后端。

优点：

- 身份与加密根生命周期解耦；
- 支持根轮换不重写 DB，支持未来 HSM；
- 可以明确版本、AAD、备份恢复；
- 符合“服务身份由 DID 管理、根密钥由 KeyVault 管理”的分层。

缺点：

- 需要 KeyVault 新增 secret/wrap 能力与契约；
- 需要新配置、引导密码和备份/恢复流程；
- 新增根密钥的丢失风险必须由运维流程处理。

### 方案 C：ServiceDID 身份 + 外部 KMS/OS 根

做法：

- DID 只负责身份；
- DB/密封/激活码根由独立 KMS/HSM/OS secret store 提供；
- 不引入 KeyVault secret API。

优点：

- 加密根不由 DID signing key 兼任；
- 可利用 KMS 轮换/审计。

缺点：

- 新增外部依赖与部署复杂度；
- 不是纯 did-sdk/KeyVault 方案；
- 当前项目没有 KMS 抽象。

### 方案 D：保持 admin_key 根，仅把身份换成 DID

做法：

- ServiceDID/IssuerDID 只替换 service 身份；admin key 继续做根；
- DB/密封/激活码不动；
- 只做身份和链上 registry 对接。

优点：

- 风险最小，可快速落地服务身份；
- 不触发 DB/API key 迁移。

缺点：

- 未解决用户提出的“启动随机 key + DB 根派生”替换目标；
- 仍是 admin key 作为根，D14 后也会遗留。

不建议作为最终状态；可作为分阶段过渡。

## 4. 推荐架构

### 4.1 推荐方案

采用 **方案 B 的 DID-root 变体**（§8 为评审补充细节）：

```text
KeyVault（did-sdk/keyvault-core，密码保护；后续可接 HSM）
  ├── RootDID signing key（ServiceDID / ServiceRootDID，待评审）
  ├── IssuerDID key（Ed25519）
  ├── Attestation key（Ed25519）

启动根层次
  RootDID signing key
    └── deterministic signature + HKDF（或 KeyVault derive_key）
          ├── HKDF("AIMail-AdminKey-v1")  -> AdminKey（叶子）
          ├── HKDF("AIMail-DB-KEK-v1")    -> DB-KEK
          │      └── Wrap(AES-256-GCM) random DB-DEK -> key envelope
          │              └── SQLCipher DB key
          ├── HKDF("AIMail-Seal-KEK-v1")  -> Seal-KEK
          │      └── API key hash deterministic AEAD sealing
          └── HKDF("AIMail-Code-KEK-v1")  -> Code-KEK
                 └── 激活码 AES-GCM
```

关键原则：

1. **DID 是身份与根的来源**：ServiceDID/IssuerDID/Attestation 的 signing key 作为统一根；但应避免把 DB 加密根与易轮换的 IssuerDID 直接绑定；
2. **admin 是叶子，不是父密钥**：admin Bearer 不可用于离线推导 DB/Seal/Code；
3. **DB 用 DEK**：不把长期 RootKey 直接交给 SQLCipher；
4. **版本化**：所有 envelope/ciphertext 带版本与 key id；根轮换只 rewrap DEK；
5. **启动 fail closed**：加密启用时必须先取得根/DEK，再打开 DB；
6. **角色分离**：ServiceDID/IssuerDID、admin key、system key、license issuer DID、machine key 各自独立。

### 4.2 身份部分的具体落地

- ServiceDID/IssuerDID 通过 did-sdk `SelfIdentityManager` 生成/加载；
- 通过 chain-sdk `ServiceIdentityManager` 绑定 ServiceID；
- 注册到 chain-owner registry；leader/issuer 规则沿用 D4；
- `IssuerDID` 仍只由 leader 使用，不作为 DB 根；
- Advanced 的 platform ServiceID 使用既有配置/平台 ID；`system_id` 继续是资源 ID；
- 不在启动时依赖 chain-owner registry 才能打开 DB（本地 KeyVault 先就绪，注册/验证后可异步进行）。

### 4.3 启动顺序（建议）

```text
1. 加载配置、license（standalone）
2. 初始化 Service Identity KeyVault（先于 DB）
3. 加载/创建 ServiceDID、IssuerDID（本地；不要求网络）
4. 从 RootDID 派生/解包 ServiceRootKey -> DB-DEK（首次安装则初始化）
5. 用 DB-DEK 打开 SQLCipher DB（加密启用时不再允许无 key 打开）
6. 初始化 Seal/Code 子密钥
7. 启动管理/agent API key bootstrap（仍按现有 API-key 体系）
8. 异步注册/校验 ServiceDID/IssuerDID 与链上 registry
9. 运行服务
```

必须修复当前 Advanced 的首次启动顺序：不能出现 `storage.encryption = true` 但实际打开明文 DB 的窗口。

### 4.4 admin_key / system_key 的处理

**建议本阶段不在启动改造中删除其 API 鉴权**：

- `admin_key` 仍是管理 API 的 Bearer key；但其**不再作为 DB/密封/激活码根**；
- `system_key` 继续作为 agent-side API key；
- API key hash 仍可继续由新 Seal-KEK 密封；
- 后续按之前的 D14 单独立项，把人类管理员迁移到 Operator DID、把服务/agent 迁移到 ServiceDID 请求签名。

这样可避免把“密钥根改造”和“API-key 鉴权迁移”混为一个不可回滚的大变更。

## 5. 迁移路径

### 5.1 新安装

- 直接建立 ServiceRootKey/DEK；
- 首次打开 DB 即用 SQLCipher DEK；
- 不生成/不依赖旧的 admin key root 派生；
- `admin_key` 仅作为 API Bearer 生成；
- 写入 KeyVault 根/DB DEK envelope，备份 KeyVault 与 envelope。

### 5.2 已有安装

已知约束：

- 现有 DB 密钥是 `HMAC(admin_key, context)`；
- 现有 sealed API key hash 是 `v1:`；
- 现有激活码由旧 base key 加密；
- 旧 admin key 文件还承担 API Bearer。

建议迁移流程：

1. 保留旧 `admin_key` 文件，先以旧根启动，确认 DB 可读；
2. 建立新 ServiceRootKey/DEK envelope；
3. 先将 SQLCipher DB rekey 到新 DEK（至少需验证 SQLCipher `PRAGMA rekey`/`sqlcipher_export` 路径；当前仓库只有 plaintext→encrypted 的 `sqlcipher_export`，需补 encrypted→encrypted 迁移）；
4. 对 `api_keys.key_hash` 做旧 Seal-KEK 解封 → 新 Seal-KEK 重封（建议 `v2:` / key version，支持双读窗口）；
5. 对激活码 `code_cipher` 做旧 Code-KEK 解密 → 新 Code-KEK 重加密（记录 key version）；
6. 保留旧根和备份，验证全部后停止使用旧 root；不要立即删除旧 admin key 文件（API Bearer 还需要）；
7. 回滚：保留旧 DB backup、旧 admin key、旧 envelope；新根启用前先离线备份。

风险点：

- 现有 SQLCipher 只有 plaintext→encrypted 迁移路径；**没有 encrypted→encrypted rekey 的生产验证路径**，需要实现和测试；
- 当前 `seal` 全局 `OnceLock` 只能单根；迁移必须在新旧根可切换的启动模式或离线迁移工具中完成；
- 当前 activation code 无版本，需先补版本或整体离线重加密；
- 迁移期间禁止同时运行旧/新版本（需停写/维护窗口）。

### 5.3 不迁移的选择

如果产品接受仅新安装使用 DID 根，已有安装保持旧 admin root：

- 需明确旧 root 的长期安全风险；
- 需要配置/版本识别，避免新旧混用；
- 这不能称为“全部替换”，只能作为过渡。

## 6. 需要评审的决策

| # | 问题 | 选项/建议 |
|---|---|---|
| A1 | DB/密封/激活码根是否必须脱离 admin API key？ | **建议是**；保持 admin 仅 Bearer/API 凭据 |
| A2 | 加密根来源 | **建议 RootDID signing key -> KDF root -> 兄弟子密钥 + DB DEK**；admin key 只做叶子；不以 ServiceDID/IssuerDID 直接充当 DB 加密根 |
| A3 | KeyVault 能力 | 新增 secret/wrap/derive 接口（正式）或 deterministic signature KDF（最小改动，需密码学评审） |
| A4 | RootDID 归属 | ServiceDID、IssuerDID 或新的 ServiceRootDID；若 DB 需跨实例/leader 存活，建议 ServiceID 级 RootDID/ServiceRootDID |
| A5 | 是否支持已有安装迁移 | 建议支持，但要先补 encrypted→encrypted rekey、seal/code 版本；否则明确仅新安装 |
| A6 | admin/system API key | 本阶段保留；Operator DID/API-key 退役按 D14 另立项 |
| A7 | KeyVault 密码/备份 | 需要新的引导秘密、权限、备份/恢复与丢失策略；不得与 DB 同目录 |
| A8 | license/machine key | license 的 DID 适配按 §9 单独评审；license issuer 与 standalone ServiceDID 分离；machine key 暂保持 raw |
| A9 | ServiceDID 与 DB 根关系 | DB 根不直接绑定易轮换的 ServiceDID/IssuerDID；用稳定 RootDID/ServiceRootDID，或明确替换时 rewrap |
| A10 | Standalone license HMAC context | 保留为版本化 domain/AAD 或显式迁移；不能悄悄改变旧 DB 派生 |

## 7. 建议实施顺序（评审通过后）

1. **P0 调研/契约**：确认 A1–A10、D-R1–D-R5、L1–L8；设计 RootDID/secret API 或 KDF、DB DEK envelope、版本字段；
2. **P1 先修启动安全**：Advanced 与 base 同样在加密启用且根缺失时 fail closed；不产生明文 DB 窗口；
3. **P2 DID 身份接入**：Advanced 配置 ServiceID/ServiceDID/IssuerDID、KeyVault 路径/密码；启动先加载本地 DID；
4. **P3 根层次**：实现 RootDID -> 兄弟子密钥/DEK/Seal-KEK/Code-KEK 与 envelope；新旧根双读；
5. **P4 迁移**：SQLCipher rekey、sealed hash 重封、激活码重加密；迁移工具/回滚/审计；
6. **P5 测试**：新安装、旧安装迁移、密钥丢失、根轮换、Identity 轮换、DB/密封/激活码回归；
7. **P6 API 鉴权单独项目**：Operator DID/ServiceDID 请求签名、admin/system key 退役，按 D14 另评审。

## 8. 评审补充：DID signing key -> admin_key -> 其他密钥

### 9.1 用户建议

```text
ServiceDID/ServiceID 的 signing key
  └── 派生 admin_key
        ├── 派生 DB key
        ├── 派生 seal key
        └── 派生 code key
```

目标：所有资产都归属于原始 DID，形成同一条可追溯的信任链。

### 9.2 优势

- **根唯一**：不再存在与 DID 无关的随机部署根；KeyVault/DID 备份覆盖根密钥；
- **身份与资产归属一致**：DB、API 密封、激活码都可以解释为某个 DID 的派生物；
- **减少独立根文件**：不再依赖 `admin_key` 文件作为独立部署根；
- **可演进**：后续 Operator DID/ServiceDID 鉴权与资产根可以共用同一身份谱系；
- **可审计**：派生标签/版本可记录，便于解释“哪个 DID 拥有哪类资产”。

### 9.3 风险与边界

1. **不能把外发的 admin Bearer 继续当资产根**  
   `admin_key` 当前会交给管理端，是 Bearer secret。若 `admin_key` 是 DB/seal/code 的父密钥，
   任何取得 admin token 的一方都可以离线继续派生出资产密钥（即使不知道 DID 私钥）。这会把
   “资产归属于 DID”变成“资产可由 admin token 解锁”，安全边界反而更差。

2. **角色混淆**  
   admin API key 是管理凭据；DID signing key 是服务身份；DB 加密是数据保护。三个角色应该
   通过 KDF domain separation 分开，不应互相替代。尤其 `ServiceDID`/`IssuerDID` 轮换、leader
   切换时，不应无故触发 DB 无法打开。

3. **签名 KDF 不是标准 KDF**  
   用 deterministic Ed25519 signature 作为 KDF 输入需要确认：
   - 所有 KeyVault/HSM 后端对同一输入生成确定性签名；
   - 签名输入有唯一 domain separation，不能复用业务签名；
   - 密码学评审认可“signing key 同时作为 KDF 根”；
   - 不会因为某个 HSM 的空/随机 nonce 行为导致重启后 DB key 变化。

4. **生命周期绑定**  
   如果 DB 根直接跟随 `ServiceDID`：
   - 实例 ServiceDID 轮换会导致 DB 无法打开；
   - D8 的多个 active ServiceDID 若共享 DB，根密钥归属不明确。
   如果跟随 `IssuerDID`，则 leader/issuer 轮换会牵连 DB，且 follower 不能打开 DB。
   因此要明确“原始 DID”是 ServiceDID、IssuerDID 还是 ServiceID 级 ServiceRootDID。

5. **轮换与迁移**  
   根派生一旦变化，除非有 DB DEK 包裹层，否则每类资产都要重加密/重密封。若 admin key 是父
   密钥，轮换 admin key 会连带 DB 和 activation code。

### 9.4 建议的改进版

采用用户提出的“DID 作为根”的大方向，但改为**兄弟子密钥**：

```text
RootDID signing key (KeyVault, 不可导出)
  └── HKDF(domain-separated root material)
        ├── AdminKey          (leaf bearer; 可独立轮换)
        ├── DB-KEK -> random DB-DEK envelope -> SQLCipher
        ├── Seal-KEK          (API key hash sealing)
        └── Code-KEK          (activation code encryption)
```

推荐理由：

- 仍然只有一条 DID 根，资产都可追溯到该 DID；
- 但 admin Bearer 只是叶子，`admin_key` 泄露不能推导 DB/Seal/Code；
- DB 使用 DEK 包裹，ServiceRoot/DB-KEK 轮换只需 rewrap；
- DB/Seal/Code 可按用途独立版本化，无需把 admin API 凭据当父密钥；
- 未来 Operator DID/ServiceDID 鉴权只替换 AdminKey 叶子，不动资产根；
- AdminKey 仍可按现有 API-key 文件/DB sealed hash 形式保存或显示；作为叶子，即使泄露也
  不应允许离线推导 DB/Seal/Code（与当前 admin_key 充当父密钥的状态不同）。

**关键决策**：

- D-R1：原始 RootDID 选 `ServiceDID`、`IssuerDID`，还是新的 ServiceRootDID/平台 RootDID？
  - 若 DB 为实例私有，ServiceDID 可行；
  - 若 DB 需要在实例替换/leader 变化后仍可打开，建议 ServiceID 级 RootDID 或独立 ServiceRootDID；
  - 不建议直接把 IssuerDID 当作 DB 根（leader 密钥生命周期绑定 DB）。
- D-R2：KDF 采用 deterministic signature + HKDF，还是新增 KeyVault `derive_key`/secret/wrap API？
  - 若采用 signature KDF，必须先做密码学评审和 HSM 确定性测试。
- D-R3：admin key 是叶子还是父节点？
  - **建议叶子**；若坚持父链，必须接受 admin token 泄露可派生资产密钥，并纳入安全风险签核。
- D-R4：DB 根是否与 license `mid/cid` 绑定？
  - 建议 license context 只作为版本化 AAD/审计字段，不再作为 DB root 的直接派生输入；否则 license 续期可能影响 DB 可打开性。
- D-R5：根轮换/Instance 替换/HA 的 DEK rewrap 策略。

## 9. Standalone License 的 DID 适配

### 10.1 当前 license 设计

- 签发侧：外部 `license_private_key_path`（Ed25519 PEM）签 license body；
- 验证侧：standalone 二进制内嵌公钥（`_key_a` / `_key_b` 组合），离线验签；
- 签名与 Service 进程 DID 无关，同一签发 key 可服务多个实例/机器，license 通用；
- license body 当前含 host/email/pid/配额/expiry、`mid`/`cid` HMAC contexts、`machine_pubkey`；
- 机器码目前是硬件派生/旧 `machine.key` 的 Ed25519 公钥。

因此，许可证的当前信任根是**平台 license 签发 key**，不是任何 standalone 服务实例的
ServiceDID。这个独立性应保留。

### 10.2 关键原则：区分三个身份

建议明确三类身份，不要混用：

| 身份 | 归属 | 用途 | 是否内置/嵌入 |
|---|---|---|---|
| `LicenseIssuerDID` | 平台 license 签发方 | 签 license 文件 | standalone 内嵌其公钥/信任根 |
| `ServiceDID` | standalone 服务实例 | 服务身份、请求签名、可选 license subject | 安装/首次启动运行时生成并持久化 |
| `MachineKey` | 主机 | 机器码/license 机器绑定 | 新安装硬件派生，旧装文件 |

**License 不应由 standalone 自己的 ServiceDID 自签**，否则变成自签授权；也不应要求每个
standalone 实例拥有唯一的 license 签发 key，否则会破坏 license 的通用性。

### 10.3 推荐适配：DID-signed LicenseCredential-v2

在不引入链上查询的前提下，保留离线 license 模式：

```text
LicenseCredential-v2
  version = 2
  issuer_did = did:key:...        # 平台 LicenseIssuerDID（信任根）
  subject_service_did = did:key:...  # 可选，standalone 的 ServiceDID
  host / email / pid / quotas / expiry
  machine_pubkey = ...             # 仍作为机器绑定；未来可升级为 did:key
  mid / cid                        # license 上下文
  signature = Ed25519(issuer key, domain-separated body)
```

- **Issuer**：平台 license 签发方，独立于 standalone service DID；可继续使用现有外部
  `license_private_key_path`，但将其公钥表示为 `did:key`，或后续迁入 KeyVault/HSM；
- **Subject**：standalone 的 ServiceDID，可选；缺省时 license 保持与当前一样的通用/机器绑定
  语义；
- **Verification**：内嵌信任根从“裸 Ed25519 公钥”升级为“LicenseIssuerDID（did:key）”，
  校验 issuer、签名、有效期、机器绑定、可选 subject；不访问网络、不依赖 chain-owner；
- **格式**：可以保留当前 line-envelope 形式并升级为 `v=2`，也可使用 DID-signed JSON/VC；
  建议先做最小 DID-envelope（少迁移），如未来要标准化再升级 VC；
- **兼容**：v1 license 继续用旧内嵌公钥验证直到自然过期；v2 使用 DID；支持双读/双根列表；
  信任根轮换需显式版本/发布，不可静默替换。

### 10.4 standalone ServiceDID 的“内置”

建议区分：

1. **LicenseIssuerDID**：编译进 standalone 的**信任根**（公钥/DID），不是服务实例身份；
2. **ServiceDID**：安装/首次启动时由 did-sdk `SelfIdentityManager` 在 KeyVault 中生成并
   持久化，作为本实例的身份；不是编译期固定值。

若“内置 ServiceDID”指每个安装固定的常量 DID，则不可取：所有实例共享同一身份/私钥，或者
若只内置公钥而没有本地私钥，无法完成服务身份签名。若希望 ServiceDID 与主机绑定，可另行
评估硬件派生（与现有 MachineKey 区分），但不应和 LicenseIssuerDID 合并。

License 申请/签发流程：

```text
standalone 首次启动
  -> 生成/加载 ServiceDID（KeyVault）
  -> 生成/读取 MachineKey（机器码）
  -> 请求 license（提供 MachineKey 公钥，可选 ServiceDID）
        -> 平台用 LicenseIssuerDID 签 LicenseCredential-v2
        -> 返回 license 文件
  -> standalone 离线验证 issuer_did（内置信任根）
     -> 有效期/配额/机器绑定
     -> 如 license 带 subject_service_did，则比较本地 ServiceDID
```

### 10.5 License 签发/验签与 ServiceDID 的关系

- License sender/issuer 可以是**平台 license issuer DID**；不要使用 standalone ServiceDID；
- 若平台希望复用身份，可把 `LicenseIssuerDID` 作为平台的
  `PlatformAuthorityDID`/`ServiceDID` 的一个角色，但必须固定 trust root；license 通用性只
  在签发 issuer 固定时成立；
- License 可以**可选绑定** `subject_service_did`，使某张 license 只能给指定服务实例使用；
  不绑定则继续保持现有通用/机器绑定许可证；
- ServiceDID 轮换时：
  - 无 subject 的 license 不受影响；
  - 带 subject 的 license 需要重新签发或接受旧 subject 的过渡；
- LicenseIssuerDID 轮换时：standalone 需要新信任根列表/版本；不能悄悄替换内嵌公钥；
- `mid`/`cid` 不做 license issuer 身份；它们是 license 上下文/兼容字段。若把 DB 根改由
  DID 派生，建议不再让 `mid`/`cid` 直接决定 DB 根，避免 license 续期导致 DB 变成不可打开。

### 10.6 需要评审的 License 决策

| # | 问题 | 建议 |
|---|---|---|
| L1 | LicenseIssuerDID 使用独立平台 DID、平台 IssuerDID，还是其他平台身份？ | **独立 LicenseIssuerDID**；与 standalone ServiceDID 分离 |
| L2 | standalone 自己的 ServiceDID 如何“内置”？ | 运行时首次启动生成/持久化；不要编译期共享静态私钥 |
| L3 | License 是否绑定 ServiceDID？ | subject 可选；通用 license 不强制，机器绑定继续可选 |
| L4 | 是否保留 `license_private_key_path` 外部 key？ | 保留为 LicenseIssuerDID 的 key 来源之一，后续可迁 KeyVault |
| L5 | v2 格式 line-envelope 还是完整 VC？ | 先 DID-signed envelope，保留未来升级 VC 的版本 |
| L6 | v1 兼容与信任根轮换？ | v1 自然过期；v2 内嵌信任根列表/版本，显式发布 |
| L7 | MachineKey 是否改 did:key？ | 本次可保持 raw Ed25519；license v2 可在未来加 machine_did |
| L8 | license `mid`/`cid` 与 DB 根关系？ | 不把 license context 作为 DB root；只作为 AAD/版本/审计 |

## 10. 本轮不执行


本次只完成调研与方案，不修改：

- Advanced 启动密钥/DB 派生逻辑；
- KeyVault API/契约；
- DB/密封/激活码迁移；
- admin/system API-key 鉴权；
- license/machine trust root；
- 部署/发布流程。
