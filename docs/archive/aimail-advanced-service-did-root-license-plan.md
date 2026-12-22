# Advanced ServiceDID 根密钥与 standalone License 绑定目标方案

日期：2026-12-18  
状态：目标方案已扩展：base Gateway、Advanced Gateway、Advanced/standalone 三种形态
由 base 的共享 ServiceDID bootstrap 使用同一根实现；实现与代码关系见
[ServiceDID runtime root](aimail-service-did-runtime-root.md)。本次不迁移旧版数据。  
关联：

- [Advanced 根密钥/DB 派生调研](aimail-advanced-root-key-did-research.md)
- [M3 实施方案](aimail-self-identity-implementation-plan.md)
- [阶段 0 冻结记录](aimail-self-identity-phase0-freeze.md)

## 0. 目标

本方案的目标态是：

1. **ServiceDID 是 base Gateway、Advanced Gateway、Advanced/standalone 运行期密钥的唯一根**：
   DB、Seal、Code、admin、system 五类密钥全部由 ServiceDID 派生，不再存在与 DID 无关的
   随机部署根。base 是所有形态内嵌的共享实现，见
   [ServiceDID runtime root](aimail-service-did-runtime-root.md)。
2. **standalone 有本地 ServiceDID 和机器身份 MachineKey**，由内置 chain-sdk 初始化/加载
   ServiceDID；License 强制绑定这两个身份。
3. **License 的签发者是 Advanced ServiceID 的 IssuerDID**。License 证明 Advanced 的
   IssuerDID 授权了某个 standalone ServiceDID + MachineKey 组合。
4. **License 的信任链离线可验**：信任锚是 chain-owner root/governance SS58；轮换链随
   License 携带；standalone 不访问 chain-owner、不做 DID resolver、不依赖网络。
5. **不依赖通用 License**：不存在无 ServiceDID、无 MachineKey 的通用 License。
6. **复用现有已验证的 License 流程**：保留现有签发、申请、邮件、机器码、配额/去重、
   存储和验证核心部件，只替换身份根、签名者、必填绑定字段和信任链验证。

## 1. 非目标与边界

明确不在本方案范围：

- 不迁移旧 License 文件；新方案只定义新的绑定 License；
- 不迁移旧 admin-key 根数据；base/Advanced/standalone 的直接重装使用 ServiceDID 根初始化
  （本次明确不做旧版在线迁移）；
- 不提供不绑定 ServiceDID/MachineKey 的通用 License；
- 不把 License 设计成 DB 解密的密码学门禁；License 是启动授权和绑定证明；
- 不移除 admin/system API-key 鉴权；Operator DID/请求签名及 API-key 退役按 D14 独立立项；
- 不实现 D8 的 HA/多 active ServiceDID；
- 不恢复旧 AIMail did:web 路径（D10）；
- 本方案定义目标态；存量 DB 的根密钥切换/数据迁移如需支持，作为独立迁移项目处理；
- 不新增 root DID；chain-owner root/governance 继续使用 SS58 chain account（D3）。

## 2. 信任模型

### 2.1 身份与角色

| 身份 | 归属 | 角色 | 是否签发 License |
|---|---|---|---|
| chain-owner root/governance SS58 | chain-owner 权威 | 长期信任锚；授权 platform authority；最终 IssuerDID 轮换权威 | 否 |
| platform authority SS58 | root 批准的平台管理 authority | 在 root 授权范围内签发 issuer rotation/管理服务绑定 | 否 |
| base Gateway ServiceDID | base Gateway 实例 | base 实例身份；本地 DB/Seal/Code/admin/system 派生根 | 否 |
| Advanced ServiceID IssuerDID | Advanced ServiceID | LicenseIssuerDID；也作 anchor issuer | 是 |
| Advanced ServiceDID | Advanced 实例 | 高级服务实例身份；本地 DB/Seal/Code/admin/system 派生根 | 否 |
| standalone ServiceDID | standalone 实例 | License subject；本地 DB/Seal/Code/admin/system 派生根 | 否 |
| MachineKey | standalone 所在机器 | 机器身份；License 的强制绑定对象 | 否 |

关键边界：

- 信任锚是 **chain-owner root/governance SS58**，不是某个初始 IssuerDID；
- License 签发者始终是 **当前 Advanced ServiceID 的 IssuerDID**，root 不直接签 License；
- standalone 不能用自己的 ServiceDID 签发自己的 License；
- Advanced 的 ServiceDID 与 IssuerDID 分离；ServiceDID 是实例派生根，IssuerDID 是 license/anchor 签发身份；
- leader 变更不改变 IssuerDID；只有 IssuerDID 实际轮换才产生 Issuer 轮换记录。

### 2.2 License 信任链

```text
standalone 内嵌：
chain-owner root/governance SS58（长期信任锚）
   │
   └── License.issuer_chain
         ├── PlatformAuthorityDelegation-v1（使用 platform authority 时；root 签）
         ├── Issuer binding / issuer rotation records（authority 签）
         └── 当前 Advanced ServiceID IssuerDID
                  └── License（由当前 IssuerDID 签）
```

信任规则：

1. root/governance 是唯一离线信任锚；standalone 内嵌 root SS58 公钥并支持 Sr25519 验签；
2. root 可以**直接**签 IssuerDID 的轮换/授权记录，作为紧急/恢复路径；
3. platform authority 只能携带 **root 签名的 PlatformAuthorityDelegation-v1** 签发轮换记录；
4. Issuer 轮换记录由 authority 签名，并包含新 IssuerDID 的 proof-of-possession；
5. **不要求旧 IssuerDID 签名**；旧 issuer 签名最多作为可选审计字段；
6. License 由当前 IssuerDID 签名；issuer 签名与 anchor 签名使用不同 domain-separated 输入；
7. License 携带从信任锚到当前 issuer 的最短有效链；chain-owner 的 service binding history
   保留完整历史，供签发端构造链和审计；
8. 仅当 root/governance 信任锚自身轮换时，才使用“固定信任根 + 新版本/信任根列表”的兜底流程；
   IssuerDID 轮换不需要 standalone 升级信任根。

### 2.3 IssuerDID 轮换与 leader 变更

- **leader 变更**：IssuerDID 不变，不生成新的 issuer rotation record，License 信任链不变；
  license 签发继续由当前持有 IssuerDID key 的 leader/issuer 完成，必要时使用 issuer forwarding；
- **IssuerDID 轮换**：由 root（或带 root delegation 的 platform authority）签轮换记录；
  新 issuer 做 proof-of-possession；随后由新 IssuerDID 签新 License；
- chain-owner registry 是 IssuerDID 绑定的权威来源；standalone 离线只依赖 License 内的链，
  不查询 registry。

## 3. 密钥体系

### 3.1 ServiceDID 与 MachineKey

**Advanced**：

- Advanced ServiceID 的 ServiceDID 是该实例的运行期派生根；
- Advanced ServiceID 的 IssuerDID 是 LicenseIssuerDID 和 anchor issuer；
- 两者是不同的 key/角色，不互相替代。

**standalone**：

- 使用内置 chain-sdk 生成/加载本地 ServiceDID（ServiceDid namespace，KeyVault）；
- 本地 ServiceDID 是运行时生成/持久化的实例身份，不是编译期所有安装共用的静态私钥；
- standalone 不依赖 chain-owner registry；License 绑定 ServiceDID 本身；
- MachineKey 沿用现有机器码/硬件派生体系，继续作为机器绑定身份；
- License 绑定 ServiceDID + MachineKey，两者缺一不可。

### 3.2 派生关系

```text
ServiceDID private key（KeyVault，seed 不可导出）
   ├── derive_key("AIMail:advanced:db:v1")     -> SQLCipher DB key
   ├── derive_key("AIMail:advanced:seal:v1")   -> API key hash seal key
   ├── derive_key("AIMail:advanced:code:v1")   -> activation code key
   ├── derive_key("AIMail:advanced:admin:v1")  -> admin API Bearer（叶子）
   └── derive_key("AIMail:advanced:system:v1") -> system/agent API Bearer（叶子）
```

规则：

- DB/Seal/Code 不经过 `admin_key`；
- `admin_key`、`system_key` 也是 ServiceDID 的派生物，但只是叶子，不作为其他密钥的父密钥；
- 每个 label 独立做 domain separation，禁止跨用途复用；
- 派生结果不单独持久化；ServiceDID 的备份覆盖所有派生物；
- License **不参与** DB/Seal/Code 的密钥派生；
- 按目标态直接派生，不引入额外随机根或 DB DEK 作为前置条件。

### 3.3 KeyVault `derive_key`

建议新增：

```rust
#[async_trait]
pub trait KeyVault {
    async fn derive_key(
        &self,
        key_id: &KeyId,
        expected_namespace: KeyNamespace,
        context: &[u8],
        length: usize,
    ) -> Result<DerivedSecret, KeyVaultError>;
}
```

约束：

- `expected_namespace`、`key_id.namespace()`、KeyVault 内部保存的 namespace 必须一致；
- 先支持 `ServiceDid`/Ed25519；其他 key 类型/后端是否支持另议；
- `DerivedSecret` 不可序列化、不可 Debug/日志输出，离开作用域时 zeroize；
- 用 HKDF-SHA256，以 ServiceDID 私钥材料为输入，context 为带版本 label；
  不得用签名输出充当 KDF；
- seed 不离开 KeyVault；派生结果不作为新 KeyId 落盘；
- FileKeystore/MemoryKeystore 先实现；HSM/remote backend 需要等价 derive 能力，不支持则 fail closed；
- 增加固定向量测试，验证重启/跨后端一致。

需要同步升级 KeyVaultCore 契约。

### 3.4 生命周期后果

- ServiceDID 轮换会改变全部五类派生密钥：
  - DB 需要 rekey；
  - API key hash 需要解封/重封；
  - 激活码需要重解密/重加密；
  - admin/system API Bearer 变化；
  - License 的 subject 改变，需要重新签发绑定新 ServiceDID 的 License。
- ServiceDID 丢失意味着 DB/Seal/Code 无法恢复；KeyVault 备份/恢复是硬要求；
- ServiceDID 轮换不应作为普通重启行为，必须作为显式迁移/运维流程处理。

## 4. License 协议

### 4.1 License v2 文件

推荐在现有 line-envelope 上增加 DID 绑定和 issuer 链，不立即引入完整 W3C VC：

```text
v=2
issuer=did:key:...             # 当前 Advanced ServiceID IssuerDID
service_did=did:key:...        # standalone ServiceDID（必填）
machine_pubkey=...             # standalone MachineKey（必填）
host=...
email=...
pid=...
max_domains=...
...
exp=...
mid=...
cid=...
issuer_chain=...               # root 授权和 issuer 轮换链
signature=...                  # 由当前 issuer DID 做 Ed25519 签名
```

- `issuer_chain` 采用版本化、规范化的紧凑编码（JSON/规范化字节再编码；
  具体序列化在实现阶段固定）；
- `issuer`、`service_did`、`machine_pubkey`、`issuer_chain` 全部必填；
- License 签名对象包含 `issuer_chain`；
- 先保留 line-envelope 和现有字段解析；后续若要标准 VC，作为新版本，不破坏 v2 语义；
- 不使用旧 License 格式，不迁移旧 License。

### 4.2 issuer_chain 记录

目标链包含两类最小记录：

**PlatformAuthorityDelegation-v1（可选）**

- root/governance SS58 签发；
- 证明某个 platform authority 被授权管理指定 ServiceID/ServiceKind 的 issuer；
- 仅当由 platform authority 签发轮换记录时需要；root 直接签时不需要；
- 当前 chain-owner 的 `ServiceAuthorityRecord` 是状态记录，不是离线可验的签名凭证；
  因此在组合模式下必须补一个 root 签名的 delegation 凭证。

**Issuer binding / rotation record**

- 由 root 或带 root delegation 的 platform authority 签发；
- 复用现有 `SelfIdentityBinding-v1` 的 service_id、subject_did、role、authority、epoch、
  validity 语义；必要时扩展为版本化的 issuer rotation record；
- 新 IssuerDID 提供 proof-of-possession（签名证明新 key 可用）；
- 不要求旧 IssuerDID 签名；旧 IssuerDID 签名只能作为可选审计字段；
- 当前 issuer 由链末端的 record 指定。

### 4.3 离线验签

standalone 只需要：

- 内嵌的 chain-owner root/governance SS58 公钥；
- License 内的 issuer_chain、issuer DID、ServiceDID、MachineKey；
- 本地 ServiceDID、MachineKey。

步骤：

1. 验证 issuer_chain 的 root/delegation 签名和链关系，确认当前 issuer DID 被授权；
2. 校验链末端的 issuer DID 等于 License 的 `issuer`；
3. 验证 License 的 issuer Ed25519 签名；
4. 校验 `service_did` 等于本地 ServiceDID；
5. 校验 `machine_pubkey` 等于本地 MachineKey；
6. 校验有效期、产品配额等业务字段；
7. 全部通过后启动业务；任何一步失败均 fail closed。

验签不访问 chain-owner、DID resolver 或网络。

### 4.4 无通用 License / 不迁移旧 License

- License 必须同时包含 ServiceDID 与 MachineKey；
- 拒绝空 ServiceDID、空 MachineKey、无 subject 的通用 License；
- 旧 License 文件不迁移，旧 `license_private_key_path` 不再作为新 License 的签发者；
- 旧 License 文件不在新验证器的兼容目标内；
- License 绑定不可转移到其他 ServiceDID 或其他 MachineKey。

### 4.5 签名域分离

- Advanced IssuerDID 同时用于 anchor 和 License 签名时，两种签名输入必须使用不同的
  versioned domain label；
- issuer rotation record 的 authority 签名、新 issuer proof-of-possession、License 签名
  分别使用不同的 signing context；
- 任何其他协议不得复用这些 signing input。

## 5. License 签发与激活流程

```text
1. standalone 首次启动（无 License）：
   - 内置 chain-sdk 初始化/加载本地 ServiceDID（KeyVault）
   - 读取 MachineKey
   - 输出 ServiceDID + MachineKey + 申请说明
   - 退出；不做业务 DB 初始化

2. 用户在 Advanced 申请页提交：
   - ServiceDID
   - MachineKey / 机器码
   - hostname、邮箱、产品/plan 等

3. Advanced 平台签发：
   - 使用 Advanced ServiceID 当前 IssuerDID 签 License
   - 从权威 service binding history 组装 issuer_chain
   - 必要时包含 root 签的 platform authority delegation
   - 写入 ServiceDID、MachineKey、配额、有效期
   - 通过现有邮件流程发送 License 文件

4. 管理员将 License 文件放到 standalone 正确位置：
   - 现有 /etc/aimail/license.key 或配置路径

5. standalone 重启：
   - 离线验证 issuer_chain、License 签名、ServiceDID、MachineKey、有效期/配额
   - 通过后派生 DB/Seal/Code/admin/system
   - 打开 DB；初始化 API 凭据；启动服务

6. 缺失/过期/不匹配/错误 issuer：
   - 不启动业务；输出明确错误
```

验收语义：

- License 只能在目标 ServiceDID + 目标 MachineKey 上使用；
- 无通用 License；
- 旧 License 不参与迁移；
- 邮件投递和 License 文件落盘继续由现有已验证流程负责。

## 6. 启动与运行

### 6.1 启动顺序

```text
1. 加载配置；准备 root 信任锚（内嵌/预置）
2. 初始化 ServiceDID KeyVault（先于 DB）
3. 加载/生成 ServiceDID、MachineKey
4. standby/license 检查：
   - Advanced：不需要 standalone License
   - standalone：必须验证绑定 License；无/不匹配则退出，不打开业务 DB
5. 由 ServiceDID 派生 DB/Seal/Code/admin/system
6. 用 DB key 打开 SQLCipher DB
7. 初始化 Seal/Code、admin/system API credentials
8. 启动服务
```

- 当前 Advanced 首次启动必须在 `storage.encryption = true` 时 fail closed；
  不允许因旧 admin key 文件缺失而无 key 打开明文 DB；
- DB key 来源改为 ServiceDID，旧 admin root 不再是根；
- License 是 standalone 的启动授权/绑定证明；DB key 不依赖 License；不要求“无 License
  就不能解密 DB”；
- standalone 无 License 时仍可初始化并输出 ServiceDID/MachineKey，但不打开业务 DB。

### 6.2 admin/system API key

- admin/system 均从 ServiceDID 派生，作为 API Bearer 叶子；
- 保留现有 API key 记录、seal、bootstrap/打印流程；
- 不新增随机 admin/system 根；
- D14 Operator DID/请求签名与 API-key 退役不在本方案内。

## 7. 复用既有组件

| 现有组件 | 目标用法 |
|---|---|
| `license.rs` body/field/signature 解析与验证 | 保留 line-envelope、字段解析、验签结构，增加 `service_did`、`machine_key`、`issuer_chain` |
| `api/licenses.rs` 签发 | 保留签发、配额、记录、幂等/去重；signer 从 `license_private_key_path` 换成 Advanced IssuerDID |
| `api/open_apply.rs` 申请/审批 | 保留申请页、产品校验、去重/替换；新增必填 ServiceDID |
| `api/email_notify.rs` | 保留邮件/附件发送 |
| `machine_code.rs` | 保留机器码解析、硬件派生、旧 `machine.key` 语义 |
| License storage/query/revoke | 保留现有记录和 storage API，增加 ServiceDID 字段/索引 |
| `sign_license_body` | 抽象为 Signer/KeyVault 签名，不改 body/邮件/存储主流程 |
| `setup_admin_key`/API key 持久化 | 保留 hash sealing/记录/bootstrap，将随机值改为 derive_key |
| DB open/rekey、API-key seal、activation code | 保留算法和调用点，替换 admin HMAC 来源 |
| KeyVault/FileKeystore/did-sdk | 复用 ServiceDID/IssuerDID 和密钥存储/备份能力 |

目标不是另建一套 License 服务；只新增必要的身份/链能力：KeyVault `derive_key`、
chain-sdk standalone 本地 ServiceDID 模式、root-signed platform authority delegation、
issuer rotation/possession 记录、License v2 绑定字段。

## 8. 安全与运行约束

- root/governance 是最高价值目标；其 SS58 公钥内嵌 standalone，必须防替换、版本化；
- platform authority 必须绑定 root-signed delegation，不能成为无父级信任的影子根；
- 旧 IssuerDID 签名不是必要条件，避免旧 key 丢失/受损时无法恢复；
- 新 IssuerDID 必须做 proof-of-possession；当前 License 签名也是其最终 possession 证明；
- issuer 轮换记录需校验 epoch、service_id、authority、有效期和链序，防重放/错链；
- 信任锚轮换使用固定根 + 新版本/信任根列表的兜底流程；不做每次 issuer 轮换的根升级；
- License 只证明启动授权与绑定，不承担 DB 加密密钥分发；
- ServiceDID/KeyVault 备份是数据恢复前提；ServiceDID 轮换必须伴随 DB rekey 和 License 重签；
- License 文件不应包含私钥/seed；ServiceDID 私钥、MachineKey 私钥都不进入 License；
- 无网络离线验签必须使用内嵌 root 和 License 内链，不隐式访问 chain-owner。

## 9. 实施步骤与验收

建议按目标态一次拆分，不做旧 License 兼容分支：

1. **契约和记录设计**：`derive_key`、root/platform delegation、issuer rotation/PoP、
   License v2 字段和链编码；
2. **keyvault-core**：`derive_key` API、HKDF、错误码、zeroize、固定测试向量；
3. **chain-sdk standalone 支持**：本地 ServiceDID 生成/加载、MachineKey 输出、未授权状态；
4. **license 通用部件改造**：issuer DID signer、ServiceDID 字段、issuer_chain 构造/验签；
5. **申请/签发流程**：Advanced 申请页、ServiceDID 必填、mail、落盘位置；
6. **启动和密钥派生**：ServiceDID 先于 DB、DB/Seal/Code/admin/system 派生、fail closed；
7. **测试和发布**：离线验签、轮换链、Delegation、领导变更、失败回滚、备份恢复。

验收至少覆盖：

- ServiceDID 派生五类密钥的固定向量、重启一致、seed 不导出；
- standalone 无 License 输出 ServiceDID+MachineKey，不打开 DB；
- License 强制绑定 ServiceDID+MachineKey；无通用 License；
- root 签名、platform authority delegation、issuer rotation、新 issuer PoP 均能离线验证；
- 旧 issuer 签名缺失仍可通过；错误 authority/epoch/chain/issuer 均拒绝；
- leader 变更不产生 issuer rotation、不导致 License 失效；
- root 信任锚轮换走兜底流程；
- 错签名、错 ServiceDID、错 MachineKey、过期、重放、篡改均 fail closed；
- 无网络环境验签成功；
- Admin/system key 派生值可用；ServiceDID 轮换时的 rekey/重签/迁移流程可回滚；
- 旧 License 文件不参与新流程。

## 10. 仍需在实现阶段固定的细节

这些不是目标架构选择，而是实现/运维细化：

- root/platform authority/issuer 链的规范序列化、签名算法标识和版本号；
- 短期/完整 issuer_chain 的长度策略（默认最短有效链，registry 保留全历史）；
- ServiceDID 本地 chain-sdk 模式的具体配置、ServiceID 表达和 KeyVault 路径/密码；
- `system_key` 在多 system 场景下是否把 system_id 纳入 derive context；
- MachineKey 在 License 中保持现有 Ed25519/机器码编码，还是增加 did:key 编码；
- KeyVault HSM/remote 后端的 derive 能力与迁移；
- 存量 DB 根密钥切换、旧 admin/system key 的迁移工具（本方案不承诺自动迁移）；
- root 信任锚自身轮换的版本/发布流程。

本次只交付目标方案，不修改代码、契约实现或部署配置。
