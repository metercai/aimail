# AIMail Client 身份与凭据修订方案（评审稿）

| 项目 | 内容 |
|---|---|
| 文档编号 | AIM-CLIENT-001 |
| 版本 | 1.3 |
| 日期 | 2026-12-17 |
| 状态 | 已批准；主体实施完成，验收证据留存于 `tests/evidence/aimail-client-id/20261217-final/`（v1.3 决策：激活码即地址转移授权；Client ID 省略默认 `did:key:` 前缀；残余 host fixture seam 与环境限制见最终证据） |
| 适用仓库 | aimail、aimail-gateway、aimail-advanced |
| 评审方式 | 评审冻结后实施；实施后按第 14 节留存证据并复核 |

## 0. 文档控制与评审

### 0.1 目的

本文档定义 AIMail Client 的身份、client key、成员关系、客户端拉取鉴权、客户端重建迁移、Gateway 契约命名，以及 SDK/宿主侧遗留管理凭据和 API Key 的清理要求。本文档是后续实施与验收的基线；在评审通过前不改变现有运行行为。

### 0.2 结论摘要

1. 一个 AIMail Client 是宿主 Agent 实例的 AIMail 客户端身份；其稳定公开身份为 `AimailClientId`，类型为 `did:key`。`did:key:` 是默认方法前缀，线上和本地存储的规范值省略此前缀（Ed25519 值形如 `z6Mk...`）。
2. Gateway 侧统一使用 `AimailClientId` 概念和契约面：
   - 请求头使用 `X-Aimail-Client-Id`，不再使用 `X-Agent-System-Id`；
   - 端点使用 `/api/v1/aimail-client/*`，不再使用 `/api/v1/agent-system/*`；
   - 成员表使用 `aimail_client_addresses`，列使用 `aimail_client_id`。
3. SDK/宿主内部可以继续保留 `AgentSystemId` 名称；该名称只存在于宿主/SDK 内部，在跨 Gateway 边界映射为 `AimailClientId`。
4. 客户端身份使用 `did:key`，默认方法为 `did:key`，因此规范客户端 ID 不带此前缀；其私钥简称 client key。当前没有正式生产部署，Gateway 命名和契约直接使用新名称，不保留旧契约别名，也不做旧 `asid_*` 数据迁移。
5. 地址 `did_mail` / `did_api` 与 client key 分开生成、分开存储、分开备份；地址 DID 不由 client key 派生。
6. client key 路径固定为：

   ```text
   AIMAIL_HOME/clients/<AgentSystemId>/did/keys/
   ```

   这里 `<AgentSystemId>` 是 SDK/宿主内部名称，其值等于 `AimailClientId`。

7. 客户端成员关系不新增独立表；复用现有成员表（重命名为 `aimail_client_addresses`），成员行保存 `aimail_client_id` 和该地址自己的 `system_id`。
8. 客户端拉取使用 client key 签名，不再使用某个成员地址的 `did_api` 作为客户端读凭据。
9. 一个 `AimailClientId` 允许包含多个 `GatewaySystemId` 的成员；一个 `(AimailClientId, gateway_url)` 仍对应一条客户端拉取服务。
10. client key 从备份恢复且 `AimailClientId` 不变时，不迁移成员关系；client key 被替换时，通过独立 Client Rebind 迁移成员关系；迁移不要求新地址激活码，不重建地址 DID，不重建 EmailBinding 锚。
11. SDK 与宿主侧遗留的 `admin_key`、`api_key`、`AIMAIL_ADMIN_KEY`、旧 API Key HMAC 头、旧 webhook 凭据等全部清理；Gateway 服务端管理凭据不在本次 SDK/宿主清理范围内。
12. 公开可追溯性遵循“信任锚链优先、最小暴露”原则：验证邮件签名和发现加密公钥所需的公开读取必须保留；在保持信任锚链可验证的前提下，限制批量枚举、历史查询和无关字段暴露。详见第 12 节。

### 0.3 变更记录

| 版本 | 日期 | 变更 |
|---|---|---|
| 1.0 | 2026-12-17 | 首版评审稿，统一 AIMail Client 术语，确定 client key 路径，纳入 GatewaySystemId 调研与遗留凭据清理。 |
| 1.1 | 2026-12-17 | Gateway 契约面改为 `AimailClientId`/`X-Aimail-Client-Id`/`/api/v1/aimail-client/*`；确认一个 `AimailClientId` 可包含多个 `GatewaySystemId`；不做旧 `asid_*` 迁移；确认 key 不强制 HSM/OS Keychain、多系统重建需平台批准、保持全成员 anchor 完整性、接受新 ID 走 Client Rebind；增加公开信息可追溯性调研。 |
| 1.2 | 2026-12-17 | 增加私钥存储、备份、授权使用、轮换和事件响应的安全建议；将公开可追溯性结论调整为“信任锚链优先、最小暴露”，明确必须保留的公开读取和需要收紧的枚举面。 |
| 1.3 | 2026-12-17 | 产品决策：有效的一次性地址激活码即地址转移授权，新 Client proof 随激活提交，旧 Client leave 不再是转移前置；激活可覆盖成员并写转移审计。Client ID 规范值省略默认 `did:key:` 前缀，网关/存储/契约统一使用裸 multibase 串。 |

### 0.4 评审签署

| 角色 | 姓名 | 结论 | 日期 |
|---|---|---|---|
| 架构评审 |  |  |  |
| Gateway 负责人 |  |  |  |
| SDK 负责人 |  |  |  |
| 宿主集成负责人 |  |  |  |
| 安全评审 |  |  |  |
| 发布负责人 |  |  |  |

---

## 1. 术语与边界

| 术语 | 定义 |
|---|---|
| AIMail Client | 一个宿主 Agent 实例的 AIMail 客户端身份及其地址集合。 |
| `AimailClientId` | AIMail Client 的稳定公开身份，类型为 `did:key`；`did:key:` 为默认前缀，规范值省略前缀（如 `z6Mk...`）；Gateway 数据库、HTTP 契约和文档的规范名称。 |
| `AgentSystemId` | SDK/宿主内部名称；其值就是 `AimailClientId`。仅在 SDK/宿主内部使用，不作为 Gateway 契约名。 |
| AIMailClientKey / client key | `AimailClientId` 对应的 Ed25519 私钥。 |
| Client Membership | 地址加入某个 `AimailClientId` 的关系，记录在 `aimail_client_addresses`。 |
| Client Pull | 一个 `(AimailClientId, gateway_url)` 组合的一条 SSE/长轮询拉取通道。 |
| Client Rebind | 将成员关系从旧 `AimailClientId` 迁移到新 `AimailClientId` 的客户端级操作。 |
| GatewaySystemId | Gateway 的 `system_id` 资源分区标识；与 `AimailClientId` 是不同概念。 |
| Address DID | 地址的 `did_mail` / `did_api`，地址级身份与凭据。 |
| EmailBinding 锚 | chain-owner 中声明地址与 DID 绑定的 `EmailBinding` 记录。 |
| 地址激活码 | 地址激活凭据，一次性、地址绑定，当前有效期为 24 小时。 |

### 1.1 Gateway 契约命名

Gateway 的规范名称为 `AimailClientId`。本稿要求直接修改契约面，不做旧名称兼容：

| 旧契约面 | 新契约面 |
|---|---|
| `X-Agent-System-Id` | `X-Aimail-Client-Id` |
| `/api/v1/agent-system/pending` | `/api/v1/aimail-client/pending` |
| `/api/v1/agent-system/pending/ack` | `/api/v1/aimail-client/pending/ack` |
| `/api/v1/agent-system/pending/stream` | `/api/v1/aimail-client/pending/stream` |
| `/api/v1/agent-system/rebind` | `/api/v1/aimail-client/rebind` |
| `agent_system_addresses` | `aimail_client_addresses` |
| `agent_system_addresses.agent_system_id` | `aimail_client_addresses.aimail_client_id` |

同时：

- Gateway 代码中的 `AgentSystemId` 类型、变量、错误码、路由和响应字段统一改为 `AimailClientId` / `aimail_client_id`；
- SDK/宿主内部可保留 `AgentSystemId`；
- SDK/宿主在调用 Gateway 时，将内部 `AgentSystemId` 作为 `AimailClientId` 序列化到 `X-Aimail-Client-Id` 或相应 JSON 字段；
- 由于当前没有正式生产部署，直接切换，不保留旧契约别名，不做旧值映射。

### 1.2 地址 DID 与 client key 的关系

```text
AimailClientId (client did:key)
  └── client key：客户端成员管理、客户端拉取、客户端重建

地址 A
  ├── did_mail：邮件签名、历史验签
  ├── did_api：地址级 API 签名
  └── EmailBinding 锚：地址—DID 绑定
```

两类密钥没有派生关系，也没有共同密钥材料。

---

## 2. 背景与问题定义

### 2.1 当前状态

- 地址身份当前使用地址级 `did:key`；
- 当前 Gateway/SDK 中的客户端归属由 `AgentSystemId` 表达；
- 当前没有客户端级 client key，客户端拉取依赖成员地址的 `did_api`；
- 当前成员关系表名和契约面仍使用 `agent_system` 名称；
- SDK/宿主仍遗留若干旧管理密钥、API Key、旧 webhook 配置和旧 HMAC 导出；
- `aimail-advanced` 是平台级多 `GatewaySystemId` 部署，地址激活可以写入不同 `system_id` 的成员行。

### 2.2 待解决问题

| 编号 | 问题 |
|---|---|
| A | 任意地址可在没有客户端授权的情况下加入其他客户端成员关系；当前激活路径把客户端归属当作客户端输入 header 直接入库。 |
| B | 地址的 `system_id` 归属与客户端成员需要明确授权边界；一个客户端是否允许跨 `GatewaySystemId` 已确定为允许。 |
| C | 客户端拉取使用某个代表地址的 `did_api`；单地址凭据可读取整个客户端成员集合。 |
| D | SDK/宿主遗留 `admin_key`、`api_key`、HMAC/API Key 头、旧 webhook 配置等。 |
| E | 客户端密钥丢失、恢复、替换时缺少独立的客户端级迁移接口；复用地址激活流程会连带生成新地址 DID 和新的 EmailBinding 锚。 |
| F | 当前 Gateway 契约面仍使用 `agent_system` 命名；当前无正式生产部署，适合一次性切换为 `aimail_client`。 |
| G | 已知邮箱地址的公开可追溯性已形成结论：信任锚链优先，在保持验证链的前提下最小暴露；详见第 12 节。 |

### 2.3 不做的事情

- 不把地址 `did_mail` / `did_api` 合并为一把 key；
- 不让地址 DID 派生自 client key，或让 client key 派生自地址 DID；
- 不把 Gateway 服务端管理凭据迁移到 SDK；
- 不改变 EmailBinding 锚的 chain-owner 结构；
- 不新增独立的客户端实体表；
- 不自动恢复丢失的私钥；
- 不删除 Gateway 服务端的 admin key；该凭据不在本稿的 SDK/宿主清理范围；
- 不迁移旧 `asid_*` 客户端；旧预发布数据直接切换，不做兼容层。

---

## 3. 身份模型

### 3.1 AimailClientId

- `AimailClientId` 是一个 `did:key`；
- 由宿主 Agent 或宿主插件在首次创建 AIMail Client 时生成；
- 一个 `AimailClientId` 对应一把 client key；
- 当前一个 Gateway 内一个 `AimailClientId` 对应一个 AIMail Client；
- client key 轮换会改变 `AimailClientId`，因此需要 Client Rebind；
- client key 从备份恢复且 DID 不变时，不需要迁移成员关系；
- 一个 `AimailClientId` 允许包含多个 `GatewaySystemId` 的成员。

### 3.2 客户端拉取与密钥

- 一个 `(AimailClientId, gateway_url)` 对应一条客户端拉取服务；
- 客户端拉取使用 client key 签名；
- 地址级 API 继续使用地址 `did_api` 签名；
- 地址 `did_mail` 继续负责邮件签名；
- 不再以“代表地址的 `did_api`”作为客户端拉取凭据。

### 3.3 SDK 内部名称

SDK/宿主内部可以继续使用 `AgentSystemId` 作为变量、binding 字段和宿主 API 名称。其语义必须等同于 `AimailClientId`。跨 Gateway 边界时：

- SDK/宿主内部 `agent_system_id` → Gateway `aimail_client_id`；
- 内部标识发送到 `X-Aimail-Client-Id`；
- Gateway 返回的 `aimail_client_id` 映射回 SDK 内部 `agent_system_id`；
- SDK 不向 Gateway 发送 `X-Agent-System-Id`。

SDK 对外部宿主暴露的名称是否继续叫 `AgentSystemId` 由 SDK 版本决定；本文档要求 Gateway 契约使用 `AimailClientId`。

---

## 4. 存储布局与密钥管理

### 4.1 固定路径

Client key：

```text
AIMAIL_HOME/clients/<AgentSystemId>/did/keys/
```

其中 `<AgentSystemId>` 是 SDK/宿主内部名称，其值等于 `AimailClientId`。

建议沿用现有 key 目录结构：

```text
AIMAIL_HOME/clients/<AgentSystemId>/did/keys/
  <key_id>/
    seed
    meta.json
  primary.json
```

地址 DID：

```text
AIMAIL_HOME/systems/<gateway_system_id>/<address>/did/keys/
```

不得将 client key 存入任何地址目录。

### 4.2 Client key 的用途

建议新增独立用途常量，例如：

```text
KeyPurpose::Client
```

client key 只用于：

- 客户端成员加入/迁移声明；
- 客户端拉取签名；
- 客户端级管理操作。

不得用于：

- 邮件签名；
- 地址级 HTTP API；
- 地址 DID 的派生；
- Gateway 管理 API 的 HMAC。

### 4.3 备份与恢复

| 资源 | 备份范围 | 恢复要求 |
|---|---|---|
| Client key | `AIMAIL_HOME/clients/<AgentSystemId>/did/keys/` | 与 `AimailClientId` 绑定保存；恢复后校验公钥 DID 与路径一致 |
| 地址 DID | 各地址 `did/keys/` | 按地址分别恢复 |
| EmailBinding 锚 | chain-owner | 不备份私钥；由链上/锚服务保存 |
| 本地 binding | `agentmail.json`、system config | 保存 `system_id`、客户端 ID、地址 DID 元数据 | <!-- contract-allowed: archived historical document -->
| Gateway `system_id` | Gateway/binding | 不因客户端重建自动变化 |

恢复顺序：

1. 恢复 `AIMAIL_HOME` 与地址 DID；
2. 恢复 `clients/<AgentSystemId>/did/keys/`；
3. 校验 client key 对应的 DID 与 `AimailClientId` 一致；
4. 恢复 binding；
5. 如果 `AimailClientId` 未变，客户端拉取直接恢复；
6. 如果 `AimailClientId` 已变，调用 Client Rebind，而不是重新激活每个地址。

### 4.4 保护等级

**D2 已确认：不强制 HSM/OS Keychain。**

- 默认使用受权限保护的文件 keystore（seed `0600`、目录 `0700`）；
- HSM / OS Keychain 可作为增强实现，非部署前置条件；
- 当前文件 keystore 的 seed 以文件形式保存，未做应用层封装加密；敏感部署应依赖磁盘加密、受控账号和目录权限，或额外增加加密封装/HSM；
- client key 应与地址 DID 私钥分开备份；
- 备份加密并限制读取权限；
- 不把 client key 放进日志、错误信息或持久化 binding 的可检索字段；
- 不通过环境变量传递 client key 私钥。

### 4.5 宿主重建时的身份来源

`AimailClientId` 一旦写入本地 binding，就应作为该客户端的权威身份；不得在每次启动时用宿主 home 或硬件指纹重新推导并覆盖它：

- 有已保存的 `AimailClientId` 时，使用保存值；
- 没有已保存值时，只有首次创建才生成新的 client key/DID；
- 硬件指纹或 agent home 变化不应自动清空 client key；
- 如需改变 `AimailClientId`，必须走 Client Rebind；
- 现有派生值只可用于首次生成或辅助识别，不能作为已存在客户端的权威 ID。

### 4.6 私钥分级与威胁模型

私钥管理是本方案的核心安全边界。按权限从高到低分为：

| 私钥 | 保护范围 | 主要威胁 |
|---|---|---|
| client key | 客户端成员管理、客户端拉取、Client Rebind | 主机/账号被入侵；备份泄露；恶意插件读取；误用客户端身份 |
| `did_mail` | 邮件签名、历史邮件验签 | 主机/账号被入侵；备份泄露；误签邮件 |
| `did_api` | 地址级 HTTP API | 主机/账号被入侵；会话/请求伪造 |
| KeyEncryption 私钥 | 邮件内容解密 | 主机/账号被入侵；离线备份泄露；解密密钥长期保留 |

需要防御的威胁包括：

- 宿主主机、OS 用户或容器被入侵；
- 备份介质、对象存储或运维终端被窃取；
- 宿主插件或被注入的进程尝试直接读取 seed；
- 管理员误操作、越权恢复或跨环境复用密钥；
- 密钥用途混淆、签名重放、过期密钥继续使用；
- 密钥丢失导致客户端无法恢复；
- 公开接口被批量枚举，造成地址与 DID 的关联泄漏。

### 4.7 存储安全建议

以下为安全建议；D2 已确认不强制 HSM/OS Keychain。

- 使用独立、低权限的 OS 账号运行宿主；不要与不可信服务共用账号；
- `AIMAIL_HOME` 目录权限 `0700`，`seed` 文件权限 `0600`，目录 owner 必须是运行宿主用户；
- 开启宿主机磁盘加密（如 FileVault、LUKS、BitLocker）；文件权限不能替代磁盘加密；
- 不把 `AIMAIL_HOME` 放在共享目录、公共临时目录或被其他容器挂载的目录；
- 不把 seed 放入环境变量、命令行参数、日志、错误信息、崩溃转储或版本控制；
- 插件和工具不要直接读取 seed 文件；应通过宿主/内核提供的签名接口使用密钥，并校验用途；
- 对 seed 读取路径做 symlink、路径穿越和权限检查，避免被替换或劫持；
- 内存中的 seed 使用最小生命周期；使用完毕尽量清零；可选启用内存锁定；
- 禁止在 Debug/Display/错误详情中输出私钥或完整 seed；
- HSM / OS Keychain / 受管密钥服务可以作为高价值部署的增强项，但不是本稿强制的部署前提。

### 4.8 备份与恢复安全建议

- client key 与地址 DID 私钥分别备份；不要相互替代；
- 备份必须加密；优先使用独立的加密密钥/口令，并与被测主机分离；
- 备份介质应离线或置于独立访问域；避免与宿主运行时目录共用同一凭据；
- 不要把未加密的 `seed` 复制到 `AIMAIL_HOME` 内的第二个位置；
- 备份应具备版本标识、完整性校验和创建时间；恢复时校验 DID 与备份元数据；
- 建议执行定期的恢复演练，验证：
  - client key 恢复后 `AimailClientId` 可验证；
  - 地址 DID 的 `did_mail` / `did_api` 与 binding 一致；
  - 恢复后不会产生两个活跃的同一客户端实例；
  - 旧 `did_mail` 的私钥仍可用于历史邮件验签；
  - KeyEncryption 旧私钥仍可用于旧邮件解密；
- 旧密钥如需保留用于历史验签/解密，应与活跃密钥分开标记和访问；不要让旧密钥继续签署新数据；
- 备份访问应受明确授权：个人宿主由用户/宿主账号控制；平台代运维场景应有双人审批或其他受控流程；
- 备份恢复事件必须审计，但审计记录不得包含私钥材料；
- 不要把备份恢复当作“创建新身份”：恢复必须匹配原公钥 DID；不匹配应拒绝。

### 4.9 授权与使用安全建议

- 使用不同的 `KeyPurpose` 隔离 client、mail、API、encryption 用途；建议新增 `KeyPurpose::Client`；
- 每次签名必须声明用途；签名层必须拒绝跨用途使用（例如 client key 不能签邮件，`did_api` 不能做客户端成员变更）；
- 客户端加入必须同时具备地址激活码、地址 DID proof 和 client key proof；client key 单独不能加入；
- Client Rebind 必须有旧 client key 签名和新 client key proof；多 `GatewaySystemId` 必须有平台批准；
- 客户端成员移除、客户端 key 轮换和客户端状态变更应由显式操作触发并记录审计；
- 宿主插件只能通过受限的签名接口请求操作；不得提供“导出私钥”能力；
- 不通过环境变量传递 client key、`did_mail`、`did_api` 或 KeyEncryption 私钥；
- 地址级操作继续使用地址 DID 的 purpose proof；不要把 client key 当成地址级签名 key；
- 多系统客户端的能力是显式平台授权，不应由普通成员加入流程隐式扩张；
- 对密钥使用、备份恢复、Client Rebind 和撤销记录审计：记录 key ID、用途、调用方、操作对象、结果；不记录 seed；
- 不实现服务器端私钥托管或默认密钥托管；服务端只保存公钥、绑定、锚和审计。

### 4.10 轮换、撤销与退役建议

| 密钥 | 轮换/退役方式 | 旧密钥处理 |
|---|---|---|
| client key | 生成新 key，走 Client Rebind；旧 `AimailClientId` 撤销 | 旧客户端停止拉取/成员管理；按审计策略保留必要记录，不再作为活跃凭据 |
| `did_mail` | 新 DID、新 EmailBinding；更新 primary | 旧 key 和旧锚保留用于历史邮件验签，不能用于新邮件 |
| `did_api` | 新 DID、新 EmailBinding；更新 primary | 旧 key 不再用于新请求；按审计需要保留历史记录 |
| KeyEncryption | 新加密 key、新 KeyEncryption 锚 | 旧私钥保留用于旧邮件解密；旧锚按策略保留 |

安全要求：

- 不在两台宿主间复制同一 client key；一个客户端实例只应有一个活跃宿主；
- 不在不同用途间复制 seed；
- 轮换后必须验证旧凭据不再能完成新操作；
- 客户端撤销后必须拒绝客户端拉取和成员操作；
- 旧密钥保留必须有明确用途和保留期限，不能继续签发新数据。

### 4.11 事件响应与审计

- 发现 client key 泄露：立即撤销客户端成员关系，生成新 client key，执行 Client Rebind，通知相关系统管理员并审计；
- 发现 `did_mail` 泄露：轮换 `did_mail`，发布新 EmailBinding；旧 key 只用于历史验签；
- 发现 `did_api` 泄露：轮换 `did_api`，撤销旧绑定；
- 发现 KeyEncryption 私钥泄露：轮换加密密钥并发布新 KeyEncryption 锚，评估历史邮件解密风险；
- 发现备份泄露：按泄露密钥类型执行上述轮换；检查备份访问日志并隔离介质；
- 所有事件响应必须留存证据，但不记录私钥内容；
- 平台级多系统客户端的事件需通知平台管理员，并评估跨系统影响。

---

## 5. 数据模型

### 5.1 成员表

不新增客户端实体表。现有成员表直接重命名并调整字段：

```text
aimail_client_addresses
```

建议语义：

```text
address           TEXT PRIMARY KEY   -- 地址
aimail_client_id  TEXT NOT NULL      -- AimailClientId（did:key）
system_id         TEXT NOT NULL     -- 地址所属 GatewaySystemId
client_status     TEXT NOT NULL     -- active / revoked（建议新增）
created_at        TEXT NOT NULL
```

说明：

- `address` 仍是主键，一个地址只能属于一个 `AimailClientId` 和一个 `GatewaySystemId`；
- `aimail_client_id` 的值就是 `AimailClientId`；
- 不再增加 `client_did`、`client_key` 等重复字段；
- `client_status` 仅作为客户端状态；同一 `AimailClientId` 的所有行必须在同一事务中保持一致；
- 不新增客户端实体表。

### 5.2 成员关系的系统属性

- 每个成员行的 `system_id` 必须来自该地址的地址激活码；
- 客户端不得通过请求头覆盖成员行的 `system_id`；
- 一个 `AimailClientId` 允许包含多个 `GatewaySystemId` 的成员（D1）；
- 地址从一个 `GatewaySystemId` 转到另一个 `GatewaySystemId` 不属于本稿支持范围；
- 客户端删除/撤销时，成员行与其 `client_status` 统一处理。

### 5.3 地址 DID 相关表不变

以下现有结构保持地址级语义：

- `did_bindings`：地址 DID 与 purpose、anchor 的绑定；
- EmailBinding 锚：chain-owner 记录；
- `address_anchor`：地址锚；
- 地址激活码：地址/系统凭证。

client key 不写入 `did_bindings`，EmailBinding 锚不包含 client key。

---

## 6. AIMail Client 生命周期

### 6.1 首次创建

```text
地址激活码（含 system_id）
+ 地址 did_mail proof
+ 地址 did_api proof
+ client key proof
+ anchor
→ 校验
→ 建立该地址的成员行
→ AimailClientId = client DID
```

- 不再由 Gateway 生成随机客户端 ID；
- 因为 `AimailClientId` 是自证明的 `did:key`，不存在对尚未创建的目标客户端 ID 的抢占问题；
- Gateway 不存 client 私钥；
- 首个地址创建时同时建立客户端身份和第一条成员关系。

### 6.2 加入已有 AIMail Client

地址激活仍需要地址激活码；同时要求 client key 对 join payload 签名。

建议 payload：

```text
AIMail-ClientJoin-v1
system_id
client_id
address
did_api
sha256(activation_code)
anchor_id
nonce
timestamp
```

Gateway 校验：

1. 地址激活码有效；
2. 激活码的 `system_id` 与地址所属系统一致；
3. 地址 DID 的 proof 有效；
4. client key 签名的 `client_id` 与目标 `AimailClientId` 一致；
5. 地址尚未属于另一个客户端；
6. anchor 存在且符合要求；
7. 客户端状态允许加入；
8. 所有权限判断通过后，才写成员关系。

地址激活码的 `system_id` 是成员关系的权威来源；客户端请求头不得覆盖它。

### 6.3 地址转移

有效的一次性地址激活码即地址转移授权。新 Client 提交激活码、地址 DID proof 和新 Client 的 join proof 后，Gateway 必须：

- 允许覆盖该地址的成员关系；
- 记录旧 Client 到新 Client 的转移审计；
- 不要求旧 Client 的 leave/迁移签名；
- 不删除地址 DID、API key 或 EmailBinding 锚。

旧 Client 的 leave 仍作为主动退出能力保留，但不是地址转移的前置条件。没有新 Client key proof 的激活码不得建立成员关系。

### 6.4 移除地址

- 客户端可以用 client key 签名的 leave 请求移除成员；
- 管理员可以执行管理移除；
- 移除成员不删除地址 DID；
- 移除成员不删除 EmailBinding 锚；
- 若后续该地址重新加入客户端，需要新的授权。

### 6.5 客户端状态

- active：可进行成员管理和客户端拉取；
- revoked：拒绝成员加入和拉取；
- 状态变更必须审计，并且不能靠客户端自己提交的普通 header 改变。

---

## 7. 客户端拉取鉴权（解决问题 C）

### 7.1 契约面

SSE、长轮询、ack 使用：

```text
X-Aimail-Client-Id: <AimailClientId>
X-Aimail-Client-Signature: <client key signature>
X-Aimail-Timestamp: ...
X-Aimail-Nonce: ...
```

`X-Aimail-Did` 保留给地址级 API，不再作为客户端拉取的身份凭据。

端点：

```text
GET  /api/v1/aimail-client/pending/stream
POST /api/v1/aimail-client/pending
POST /api/v1/aimail-client/pending/ack
```

不提供旧 `/api/v1/agent-system/*` 别名；当前无正式生产部署，直接切换。

### 7.2 签名格式

建议新增：

```text
AIMail-ClientSig-v1
method
path
timestamp
nonce
body_hash
client_id
membership_hash
anchor_hash
```

其中：

```text
membership_hash = sha256(
  sorted(canonical "address|system_id" pairs)
)
anchor_hash = sha256(
  sorted(canonical "address;anchor_id" claims)
)
```

签名必须覆盖：

- 客户端 ID；
- 每个成员的地址和 `system_id`；
- anchor claims；
- HTTP method、path、timestamp、nonce、body。

### 7.3 Gateway 行为

- 验证 client key 签名；
- 从 `aimail_client_addresses` 取得该 `AimailClientId` 的全体成员；
- 校验 membership hash / anchor hash；
- 只返回这些成员的 pending；
- ack 仅能处理这些成员的 pending；
- 按 `(address, system_id)` join pending；
- 不要求 `X-Aimail-Did` 地址凭据；
- 客户端拉取仍为每个 `(AimailClientId, gateway_url)` 一条；
- 一个客户端可以覆盖多个 `GatewaySystemId` 的成员，见第 11 节。

### 7.4 结果

- 地址 `did_api` 泄露不再自动获得整个客户端的读取权限；
- client key 泄露才影响整个 AIMail Client；
- client key 可以通过 Client Rebind 独立轮换；
- 地址级 API、邮件签名和历史验签路径保持不变。

### 7.5 兼容

地址层继续使用 `AIMail-HttpSig-v1`；客户端拉取使用新的客户端签名格式。当前无正式生产部署，直接切换到新契约；不保留旧 header/端点别名。

---

## 8. Client Rebind（解决问题 E）

### 8.1 触发条件

- client key 被替换；
- client key 泄露后的正常轮换；
- 客户端需要更换密钥保管介质；
- 旧 client key 无法恢复，需要管理员迁移。

以下情况不需要 Client Rebind：

- client key 从备份恢复且 DID 未变；
- 只更换地址 DID；
- 只更换宿主硬件，但 client key 和 `AimailClientId` 未变。

### 8.2 接口

```text
POST /api/v1/aimail-client/rebind
```

请求至少包含：

```text
AIMail-ClientRebind-v1
system_ids
membership_hash
old_client_id
new_client_id
nonce
timestamp
```

授权规则（D4）：

- 单 `GatewaySystemId` 客户端：旧 client key + 新 client key proof；
- 多 `GatewaySystemId` 客户端：必须由平台批准，同时保留旧/新 key proof；
- 旧 client key 丢失时走管理员恢复流程；
- 管理员 break-glass 必须有审计，不能静默绕过。

### 8.3 Gateway 事务

在一个事务中：

1. 校验旧客户端存在；
2. 校验 `membership_hash` 与旧客户端成员一致；
3. 校验新客户端状态和权限；
4. 校验新 client key 的 proof；
5. 校验 `system_ids` 与成员行一致；
6. 将成员行的 `aimail_client_id` 从 old 改为 new；
7. 保留每个成员行的 `system_id` 不变；
8. 将旧客户端状态置为 revoked，或移除其成员关系；
9. 写入审计记录。

### 8.4 必须满足的约束

- 不生成新的地址 DID；
- 不重建 `did_api` / `did_mail`；
- 不重建或重签 EmailBinding 锚；
- 不要求新的地址激活码；
- 不修改地址的 `system_id`；
- 不修改地址的 anchor；
- 不丢失 pending 邮件；
- 旧客户端成员关系不能和新客户端同时保留；
- 失败时整体回滚。

### 8.5 本地 SDK 同步

- 将各 binding 的 `agent_system_id`（内部值）更新为新 `AimailClientId`；
- 更新 pull registry 的客户端键；
- 重建拉取服务时使用新的 client key signer；
- 地址 DID、地址 anchor、地址目录不变化；
- 客户端重启或 reconcile 后恢复拉取。

### 8.6 旧 client key 丢失

- 如果旧 client key 不可用，不能证明旧客户端授权；
- 只能由平台/系统管理员执行受控迁移，或按地址重新激活；
- 地址 DID 若还存在，不需要重建；
- 若地址 DID 也丢失，才需要按地址重建 DID/EmailBinding。

### 8.7 D7 的确认

**D7 已确认：接受新 ID，走 Client Rebind。**

不引入“稳定客户端 ID + 可变密钥”的伪轮换；client key 替换就是客户端 ID 替换，由 Client Rebind 完成成员迁移。

---

## 9. Anchor 签名与校验

**D6 已确认：保持全成员 anchor 完整性。**

- 客户端拉取签名必须覆盖全部成员 anchor claims；
- 客户端 join proof 必须包含该地址的 anchor；
- 地址级 `AIMail-HttpSig-v1` 保持不变；
- anchor 仍是防止本地 binding 被改指向其他邮箱的完整性机制；
- anchor 本身不是客户端成员授权凭据；
- 客户端成员授权由 client key 签名负责；
- 一个客户端包含多个 `GatewaySystemId` 的成员时，anchor claims 必须同时覆盖各成员的 `system_id` 与地址。

---

## 10. SDK 与宿主遗留管理凭据 / API Key 清理

### 10.1 清理范围

本任务清理 SDK 与宿主侧的遗留凭据和 API Key 相关代码、配置、导出、注释与测试夹具。**不删除 Gateway 服务端管理凭据**；Gateway 的 admin key 仍属于 Gateway 管理面。SDK/宿主不得读取、保存、转发或依赖该凭据。

### 10.2 清理清单

| 位置/类别 | 现状 | 目标 |
|---|---|---|
| Python SDK `_load_gateway_config` | 读取 `AIMAIL_ADMIN_KEY`、`AIMAIL_PRODUCT_CODE`、`AIMAIL_BRIDGE_URL`，返回 `admin_key`、`product_code`、`webhook_host` | 删除这些环境变量读取和返回字段；配置可用性只依赖有效 DID 绑定/系统配置 |
| Python SDK 配置判定 | 以 `admin_key` / `product_code` / `scope` 判断可用性 | 改为依据 gateway URL、系统配置、DID binding；不读取任何管理凭据 |
| TS SDK `SystemGatewayConfig` | 保留 legacy `admin_key` 字段 | 删除字段和类型声明；读取旧 JSON 时忽略并清理该字段 |
| TS/Python SDK 公开导出 | `compute_api_signature` 等旧 HMAC 签名能力仍可在 SDK 导出 | 从 SDK 公共导出移除；HMAC 仅保留在需要兼容管理 API 的 Gateway/独立 service crate |
| 传输层代码/注释 | `X-Api-Identity`、`X-Api-Signature`、`X-Api-Timestamp` 残留注释或测试断言 | 清理遗留注释、测试夹具和旧命名；保留 DID 签名测试 |
| 宿主注释/配置 | `admin_key`、`webhook_url`、`webhook_secret`、`AIMAIL_BRIDGE_URL`、`webhook_host` 遗留 | 删除读取、写入、类型和说明；旧文件加载时忽略并清理 |
| 旧 binding 字段 | 旧文件可能含 `api_key`、`webhook_secret`、`webhook_url` | 不再读、不再写；迁移时移除；不得作为认证材料 |
| 旧管理密钥环境变量 | `AIMAIL_ADMIN_KEY`、`AIMAIL_API_KEY`、`AIMAIL_SYSTEM_KEY`、`AIMAIL_PRODUCT_CODE`、`AIMAIL_BRIDGE_URL`（以及等价旧变量） | 删除 SDK/宿主读取；文档和启动提示同步删除 |
| L3 夹具 | `AIMAIL_ADMIN_KEY` 曾导出到 Agent 环境；system key 文件曾注入测试 | 从 Agent/SDK 环境移除；测试所需的 Gateway 管理凭据仅保存在测试 harness 的独立本地变量中，不得传给被测 Agent |
| 旧 `api_key` 测试/夹具 | 部分测试保留或断言 `admin_key` 存在 | 改为断言旧字段被忽略/清理；不得再验证其可用性 |
| 客户端 key 相关 | 无当前实现 | 新增 `KeyPurpose::Client`；不要复用 `api_key` 字段 |

### 10.3 具体代码入口

实施时至少覆盖：

- `pysdk/aimail/com/aimail_base.py`：`_load_gateway_config` 的环境变量分支和配置可用性判定；
- `pysdk/aimail/com/_ffi.py`、`pysdk/aimail/com/aimail_base.py`：旧 `compute_api_signature` 公开导出；
- `tssdk/packages/agent-aimail/src/com/provision.ts`、`system-config.ts`：`SystemGatewayConfig.admin_key`；
- `tssdk/packages/agent-aimail/src/com/address-code.ts` 及相关测试：`admin_key` 保留/忽略测试；
- `tssdk/packages/agent-aimail/src/hosts/openclaw/*`、`hosts/dsh/*`：旧 `admin_key`/webhook 注释和残留；
- 旧 binding/config 的 `api_key`、`webhook_*` 字段；
- `tests/L3/run-l3.sh` 等脚本中的 `AIMAIL_ADMIN_KEY` 导出，以及向 Agent 注入 system key 的测试路径；
- 相关文档、README、注释和生成的示例配置。

### 10.4 配置迁移

- 加载旧 `aimail_gateway.json` / binding 时，必须能忽略遗留字段并继续使用有效 DID；
- 迁移可以移除 `admin_key`、`api_key`、`system_key`、`webhook_secret`、`webhook_url`、`webhook_host` 等字段；
- 清理不得删除 `did_mail`、`did_api`、DID anchor、`system_id`、`gateway_url`、客户端 ID 等当前有效数据；
- 旧字段的值不得写入日志；
- 旧字段被清理后不得影响客户端拉取、地址 API、邮件签名和客户端重建；
- 如果无法安全加载旧配置，失败必须明确说明缺少的是当前 DID 信息，而不是要求管理员补充旧的 admin/API key。

### 10.5 清理的验收

- SDK/宿主源码中不存在运行期读取 `AIMAIL_ADMIN_KEY`、`AIMAIL_API_KEY`、`AIMAIL_SYSTEM_KEY`、`AIMAIL_PRODUCT_CODE`、`AIMAIL_BRIDGE_URL` 或 `admin_key` 的路径；
- SDK/宿主源码不导出旧 HMAC/API Key 签名能力；
- Agent 进程环境不包含 Gateway admin key 或旧的 system key；
- 旧配置可加载，但旧凭据字段不参与任何认证；
- 旧配置迁移后字段被移除；
- 网络抓包中无 SDK/宿主发出的 `X-Api-Signature`、`X-Api-Timestamp`、`X-Api-Identity`；
- Gateway 服务端 admin 管理 API 测试不回归；
- 测试 harness 的 Gateway 管理凭据与 Agent 环境隔离。

---

## 11. 多 GatewaySystemId 成员（D1）

### 11.1 决策

**D1 已确认：一个 `AimailClientId` 允许包含多个 `GatewaySystemId` 的成员。**

因此：

- 一个 AIMail Client 可以包含不同 `system_id` 下的地址；
- 一个 `(AimailClientId, gateway_url)` 客户端拉取服务可以拉取多个 `GatewaySystemId` 的成员邮件；
- 成员行的 `system_id` 不是客户端级常量，而是每个成员自己的属性；
- 客户端级请求仍然使用一个 `AimailClientId` 和一个 client key。

### 11.2 当前模型与实现要求

- `aimail_client_addresses` 不限制同一 `aimail_client_id` 下所有行的 `system_id` 必须相同；
- `aimail_client_id`、地址、`system_id` 共同确定一条成员关系；
- 地址激活码的 `system_id` 是成员行的系统来源；
- 地址 `did_mail` / `did_api` 与 `system_id` 保持地址级绑定；
- 系统删除/过期时，必须清理该 `system_id` 下的成员关系，不能留下不可用成员；
- 需补齐 `aimail-advanced` 系统删除/过期对 `aimail_client_addresses` 的清理和审计；
- 客户端拉取、ack、pending 查询按成员元数据校验，不将整个客户端错误地绑定到单个 `system_id`。

### 11.3 仍存在的风险与约束

1. client key 是跨 `GatewaySystemId` 的读凭据；client key 泄露影响该客户端的所有成员系统；
2. 多系统客户端需要平台级审计与明确的管理员权限；
3. 单条客户端拉取通道同时服务多个系统，单成员 anchor 缺失或错误会影响整个客户端；
4. 需要按系统维护公平性、配额、日志和排障视图；
5. 系统管理员需明确其对客户端成员关系的可见性和操作范围；
6. 系统删除/过期的成员清理是实施前置项。

---

## 12. 公开可追溯性、信任锚链与最小暴露面

### 12.1 原则

**信任锚关系链必须可建立、可验证，不能被暴露面收敛破坏；在此前提下尽可能减少公开信息和批量枚举能力。**

- 邮件验签所需的锚读取不能变成需要登录；
- 加密公钥发现所需的地址查询不能删除或隐藏验证所需字段；
- 不能为了隐藏 DID 而破坏 `did:key` 自证明、EmailBinding 锚、KeyEncryption 锚之间的验证链；
- 可收紧的是列表枚举、历史查询、无关元数据和批量发现，而不是验证链本身；
- 如果希望完全隐藏 `did_mail` 并同时保留加密发现，需要重新设计 KeyEncryption 协议，不属于本稿范围。

### 12.2 必须保持的信任锚关系链

#### 邮件验签链

```text
邮件 DID-Signature
  → did_mail
  → vc = chain:<EmailBinding anchor_id>
  → 读取该 anchor_id 的 EmailBinding 锚
  → 从锚记录取得 issuer_did
  → 重建 EmailBinding-v1(did_mail, email, issuer_did)
  → 校验 payload_hash
  → 用 did_mail 的公钥验签
```

因此：

- 邮件接收方必须能够按 anchor ID 公开读取 EmailBinding 锚；
- 锚记录必须保留 `anchor_id`、`anchor_type`、`issuer_did`、`payload_hash`、`valid_until`、`revoked` 等验签所需信息；
- 不能要求接收方持有管理员凭据才能完成验签；
- 如果部署采用 chain-owner attestation 作为信任根，公开读取链路必须保留可验证 issuer/attestation 的能力，不能为了减少字段而删掉信任根。

#### 加密公钥发现链

```text
已知邮箱地址
  → 读取当前 KeyEncryption 锚
  → 取得 did_mail、enc_pub_b64、anchor_id、issuer_did、payload_hash
  → 校验 KeyEncryption-v1(did_mail, email, issuer_did, enc_pub_b64) 的 payload_hash
  → 使用 enc_pub_b64 加密
```

因此：

- 发送方必须在没有登录凭据的情况下，按邮箱地址发现当前可用的 KeyEncryption 锚；
- KeyEncryption 锚中的 `did` 是验证该锚与邮件身份绑定的必要字段，当前协议下不能删除；
- KeyEncryption 锚的 `issuer_did`、payload hash、有效期和撤销状态是信任链的一部分；
- 该关系链导致“已知邮箱地址可发现至少一个 mail-signing DID”，这是当前协议设计的必然结果。

### 12.3 当前公开读取能力

Gateway 当前提供：

```text
GET /api/v1/did/keys/:address?purpose=key-encryption
GET /api/v1/did/anchor/:anchor_id
```

事实：

- `GET /api/v1/did/keys/:address` 为公开接口；当前返回该地址的 KeyEncryption 锚记录，包含 subject、issuer、payload hash、有效期、撤销状态及 `public_payload`；
- `public_payload` 当前包含 `enc_pub_b64` 和 mail-signing `did`；
- `GET /api/v1/did/anchor/:anchor_id` 为公开接口，当前返回验签所需的最小锚字段；但需要先有 anchor ID；
- chain-owner 的 `GET /anchors` 是公开读取接口，支持按 `anchor_type`、`submitter_id`、`issuer_did` 过滤；当前没有 `subject` 过滤，但记录中包含 subject。如果该端口对不可信网络直接可达，可能被枚举。

### 12.4 已知邮箱地址时的可追溯性

| 已知信息 | 可获得 | 说明 |
|---|---|---|
| 邮箱地址 | KeyEncryption 锚、mail-signing DID、anchor ID、issuer、有效期、撤销状态 | 通过 `/api/v1/did/keys/:address`；前提是该地址已发布 KeyEncryption 锚 |
| 邮箱地址 + 邮件样本 | `DID-Signature` 中的 `did_mail`、`vc` 中的 EmailBinding anchor ID | 邮件签名可被转发 |
| 邮箱地址 | EmailBinding 锚 | 通过 `vc` 的 anchor ID 读取；当前 Gateway 没有按邮箱列 EmailBinding 锚的公开端点；chain-owner 列表若公开可达则可枚举 |
| anchor ID | EmailBinding/KeyEncryption 锚记录 | 公开信任数据；当前 Gateway 按 ID 返回最小字段 |
| 邮箱地址 | `did_api` | 当前公开接口不返回 |
| 邮箱地址 | `AimailClientId`、客户端成员关系 | 当前公开接口不返回；客户端拉取头不属于公开发现接口 |

补充风险：

- KeyEncryption 锚中的 `did` 是发布时的 mail-signing DID；如果 `did_mail` 轮换后没有重新发布 KeyEncryption 锚，公开接口可能返回历史 DID；
- 这不是“隐藏 did”的理由，而是 `did_mail` 轮换与 KeyEncryption 锚发布策略需要核对的事项；
- chain-owner 的 `/anchors` 列表可能暴露 subject 和锚记录；该列表不是邮件验签或加密发现的必要条件，应限制为内部/受信访问；
- `GET /api/v1/did/keys/:address` 当前返回完整锚记录；可以收敛为最小 DTO，但不能删除信任链字段。

### 12.5 最小暴露面设计

#### 必须保留的公开能力

1. **按 anchor ID 公开读取锚记录**
   - 邮件接收方凭 `vc` 中的 anchor ID 验签；
   - 不能要求登录；
   - 只返回验签所需字段，不返回 subject/public payload 等无关字段。

2. **按邮箱地址公开发现当前 KeyEncryption 锚**
   - 发送方在无预先邮件样本时需要发现加密公钥；
   - 只返回当前有效、未撤销、可用于加密的锚；
   - 必须包含验证绑定和信任链所需字段：

     ```text
     address
     anchor_id
     did
     enc_pub_b64
     issuer_did
     payload_hash
     valid_until
     revoked
     ```

   - 不建议返回完整 `AnchorRecord` 的所有内部元数据；不要返回 `submitter_id`、`delegated_by_did`、`created_at`、内部审计信息等与加密发现无关的字段。
   - 不建议返回全部历史 KeyEncryption 锚；历史锚仍可按已知 anchor ID 读取，但不应按邮箱批量列出。
   - 在没有 `did` 的情况下，当前 KeyEncryption preimage 无法验证；如果要求隐藏 `did`，必须重新设计该协议，不能只在前端删除字段。

3. **chain-owner 信任根**
   - 公开锚记录必须仍能绑定到受信的 issuer/chain-owner attestation；
   - 不得移除 issuer、payload hash、有效期、撤销状态等验证字段；
   - 公开验证链不能因为减少字段而被破坏。

#### 应收紧或禁止的公开能力

1. **禁止公开 chain-owner `GET /anchors` 全量列表**
   - 不提供匿名按 `anchor_type` 枚举全部锚；
   - 只保留内部/受信读取和按 anchor ID 的公开读取；
   - 如必须提供跨网关读取，使用明确的 allowlist 和按 ID 查询，不提供全量列表。

2. **不提供按邮箱列 EmailBinding 锚的公开端点**
   - 邮件验签不需要按邮箱列出所有 EmailBinding 锚；
   - 接收方已有 `vc` anchor ID；
   - 不提供邮箱→历史 EmailBinding 锚的批量查询。

3. **不提供历史 KeyEncryption 锚的按地址全量列表**
   - 只返回当前有效加密锚；
   - 历史锚通过已知 anchor ID 读取；
   - 不暴露已撤销/过期/历史 DID 列表。

4. **不公开**
   - `did_api`；
   - `AimailClientId`；
   - 客户端成员关系；
   - 本地 binding；
   - 系统管理数据。

5. **反枚举与限流**
   - 对公开地址查询做速率限制；
   - 不在响应或日志中扩大地址→DID 关联；
   - 不提供批量地址查询；
   - 对异常查询做监控。

### 12.6 结论与 D8

- **已知邮箱地址时，公开信息可以追溯到至少一个 mail-signing DID 及 KeyEncryption 锚**；这是发送方发现加密公钥和验证地址绑定所需的当前协议面，不能被完全消除。
- EmailBinding 锚通过 anchor ID 公开读取；EmailBinding anchor ID 从邮件 `vc` 获得。无需公开全量列表；chain-owner 列表应限制。
- `did_api`、`AimailClientId`、客户端成员关系当前不应公开。
- **D8 原则已确认：信任锚链优先；在保持验证链可用的前提下，只保留按 ID 的锚读取和当前加密公钥发现，收紧列表、历史查询、无关字段和批量枚举。**
- 需要将“did_mail 轮换后 KeyEncryption 锚的 did 是否为当前值”列为实施检查项，避免公开发现接口返回与当前邮件身份不一致的历史 DID。

---

## 13. 安全与风险

### 13.1 已解决或已确定

- 任意地址加入客户端：需要 client key proof；
- 客户端拉取使用代表地址 DID：改为 client key；
- 地址 DID 与 client key 混用：分开生成、存储、备份、轮换；
- 客户端重建误用地址激活码：提供独立 Client Rebind；
- SDK/宿主管理凭据残留：按第 10 节清理；
- Gateway 契约面命名：直接切换到 `AimailClientId`；
- 多 `GatewaySystemId` 成员：D1 允许，按成员属性处理；
- 单系统/多系统 Client Rebind 授权：按 D4；
- 全成员 anchor 完整性：按 D6；
- 新客户端 ID 替换：按 D7 走 Client Rebind。

### 13.2 残余风险

- client key 是客户端级主凭据，泄露影响该客户端全部成员；
- 多 `GatewaySystemId` 客户端提升 client key 泄露的影响范围；
- anchor 缺失导致整条客户端拉取失败；
- 客户端拉取单槽位存在拒绝服务/竞争风险；
- 旧配置清理迁移不彻底会留下明文凭据；
- EmailBinding 锚有 365 天默认有效期，历史邮件验证依赖锚记录生命周期；
- 公开接口可追溯 `did_mail` 和 KeyEncryption 锚；
- chain-owner 锚列表如直接暴露，可能被用于枚举公开数据；
- `did:key` 无法在不改变客户端 ID 的情况下轮换密钥，必须通过 Client Rebind。

---

## 14. 验收与事后检验

### 14.1 需求验收矩阵

| 编号 | 验收点 | 期望 | 证据 |
|---|---|---|---|
| C-01 | `AimailClientId` 为 `did:key` | 默认 `did:key:` 前缀省略，规范值为裸 multibase；生成、签名、验签通过 | 单元测试 + L2 证据 |
| C-02 | Client key 路径 | 精确为 `AIMAIL_HOME/clients/<AgentSystemId>/did/keys/` | 文件检查 + 测试 |
| C-03 | 地址 DID 独立 | 客户端重建不改变 `did_mail` / `did_api` / EmailBinding | L2 重建测试 |
| C-04 | 成员加入鉴权 | 无 client key proof 被拒绝 | 负向测试 |
| C-05 | system 归属 | 成员 `system_id` 来自激活码，不能由 header 覆盖；客户端可含多系统成员 | 负向测试 + 多系统测试 |
| C-06 | Client Pull | client key 可拉取，地址 `did_api` 不能代拉整个客户端 | 审计/抓包 + 测试 |
| C-07 | anchor 完整性 | 成员 anchor 被加入客户端签名输入，篡改失败；维持全成员校验 | 负向测试 |
| C-08 | Client Rebind | 旧/新 client key proof 通过；地址 DID/anchor 不变；无需激活码；单系统/多系统授权符合 D4 | L2/L3 测试 |
| C-09 | 密钥恢复 | 同一 client key 恢复后成员关系和拉取恢复 | 恢复演练 |
| C-10 | 遗留 API Key 清理 | SDK/宿主无 `admin_key`/`api_key`/`AIMAIL_ADMIN_KEY`/旧 HMAC 路径 | 静态门禁 + 配置迁移测试 |
| C-11 | Gateway 契约命名 | 使用 `X-Aimail-Client-Id` 和 `/api/v1/aimail-client/*`，无旧契约路径 | 契约测试/抓包 |
| C-12 | 多 `GatewaySystemId` | 一个客户端多系统成员可拉取，系统清理后无残留 | 多系统测试 |
| C-13 | 系统生命周期 | 删除/过期系统后成员关系按策略清理 | advanced 回归测试 |
| C-14 | 公开可追溯性 | 公开接口行为符合第 12 节；信任锚链可验证；保留按 ID 锚和当前 KeyEncryption 发现；不暴露 `did_api`/`AimailClientId`/全量列表 | 公开接口审计 + 信任锚链测试 |
| C-15 | 私钥存储与备份 | client key 路径正确；权限、加密备份、独立恢复、旧密钥历史用途符合第 4.7/4.8 节建议 | 文件检查 + 恢复演练 |
| C-16 | 私钥授权与审计 | purpose 隔离；签名接口限制；多系统 Client Rebind 平台审批；审计不含 seed | 单元/负向测试 + 审计检查 |

### 14.2 必测负例

- 无 client key 的成员加入；
- 伪造 client key proof；
- 旧 client key 对已轮换客户端继续拉取；
- 地址 `did_api` 被用于客户端拉取；
- 修改 `X-Aimail-Client-Id`、membership、anchor 后验签失败；
- `system_id` 与地址激活码不一致；
- 系统删除后仍能拉取已删除系统成员；
- 旧配置包含 `admin_key` / `api_key` 时不被用于认证；
- Client Rebind 失败时成员关系不半迁移；
- Client key 丢失后未授权迁移被拒绝；
- 公开接口泄露 `did_api` 或 `AimailClientId` 时测试失败。

### 14.3 静态门禁

SDK/宿主构建的静态检查必须拒绝：

- `AIMAIL_ADMIN_KEY`、`AIMAIL_API_KEY`、`AIMAIL_SYSTEM_KEY`、`AIMAIL_PRODUCT_CODE`、`AIMAIL_BRIDGE_URL` 的运行期读取；
- `admin_key` / `adminKey` 的 SDK/宿主配置字段；
- SDK 公共导出的 `compute_api_signature` 及旧 API Key HMAC 签名路径；
- `X-Api-Signature`、`X-Api-Timestamp`、`X-Api-Identity` 的生成；
- `webhook_secret`、`webhook_url`、`webhook_host` 的新写路径；
- 旧 binding 的 `api_key` 读取路径。

例外必须限定在 Gateway 服务端管理代码、兼容性测试夹具和明确隔离的 L3 harness 中，且不得进入 Agent 运行环境。

### 14.4 事后检验留存

建议将以下证据留在：

```text
tests/evidence/aimail-client-id/<date>/
```

至少包含：

- 测试命令与运行 ID；
- Client key 路径实际检查记录；
- 地址 DID 变更前后对比；
- Client Pull 请求/响应抓包（脱敏）；
- Rebind 事务前后成员表快照；
- 系统删除后的成员清理记录；
- 旧配置迁移前后文件（密钥字段已脱敏）；
- 静态门禁输出；
- L2/L3 矩阵结果；
- 公开可追溯性测试结果。

---

## 15. 实施阶段

1. **阶段 0：评审冻结**
   - 按 D8 落定最小暴露 DTO、限流和公开接口清单；
   - 冻结 Gateway 契约命名清单；
   - 冻结 Client Rebind 多系统平台批准流程。

2. **阶段 1：Gateway 契约重命名**
   - 将 `agent_system` 客户端概念与表/字段重命名为 `aimail_client`；
   - 引入 `X-Aimail-Client-Id` 与 `/api/v1/aimail-client/*`；
   - 不保留旧契约别名。

3. **阶段 2：SDK/宿主遗留凭据清理**
   - 删除第 10 节所列字段、环境变量、导出和测试；
   - 增加静态门禁和旧配置迁移测试。

4. **阶段 3：Client key 与身份**
   - 增加 `AIMAIL_HOME/clients/<AgentSystemId>/did/keys/`；
   - 新增 client key purpose；
   - 落实第 4.6–4.11 节存储、备份、授权和审计建议；
   - 首次创建、成员加入、成员移除；
   - 移除当前客户端拉取对代表地址 DID 的依赖。

5. **阶段 4：Client Pull 与 anchor**
   - 实现客户端签名；
   - 覆盖 membership/anchor；
   - 地址 API 兼容性回归。

6. **阶段 5：Client Rebind**
   - 新增客户端迁移接口；
   - 实现单系统/多系统授权；
   - 旧 client key 丢失的管理员恢复流程；
   - 多系统成员关系。

7. **阶段 6：验收与留存**
   - 运行第 14 节矩阵；
   - 保存证据；
   - 更新运维文档和发布说明。

---

## 16. 评审决策

| 编号 | 决策 | 结论 |
|---|---|---|
| D1 | 一个 `AimailClientId` 是否允许包含多个 `GatewaySystemId` | 允许。按成员行 `system_id` 归属；一个客户端拉取可以跨系统；必须补系统清理与审计。 |
| D2 | Client key 是否强制 HSM/OS Keychain | 不强制。默认文件 keystore，权限保护；HSM 可选。 |
| D3 | 是否迁移旧 `asid_*` 客户端 | 不迁移。当前无正式生产部署；直接切换，预发布数据清理后重建。 |
| D4 | Client Rebind 授权 | 单系统：旧 client key + 新 client key proof；多系统：平台批准。 |
| D5 | 系统删除/过期如何处理客户端成员 | 必须按 `system_id` 清理成员关系并审计；作为实施前置项。 |
| D6 | Client Pull 的 anchor 校验粒度 | 保持全成员 anchor 完整性。 |
| D7 | Client key 轮换后的 ID 语义 | 接受新 `AimailClientId`，走 Client Rebind；不做稳定 ID 的伪轮换。 |
| D8 | 公开信息可追溯性是否接受/如何收紧 | 信任锚链优先。保留按 anchor ID 的公开读取和当前 KeyEncryption 发现；收紧全量列表、历史列表、无关字段和批量枚举；`did_api`/`AimailClientId`/成员关系不公开。 |

---

## 17. 评审结论

本方案以 `AimailClientId` 作为 Gateway 侧规范身份，SDK/宿主内部保留 `AgentSystemId` 名称；address DID 与 client key 完全分离；客户端成员关系、拉取和重建均以 client key 为授权基础；Gateway 契约面一次性切换为 AIMail Client 命名，不保留旧别名，也不迁移旧客户端 ID；客户端允许包含多个 `GatewaySystemId` 成员；SDK/宿主不再保留旧管理凭据/API Key。

评审通过后，按第 15 节阶段实施，并按第 14 节留存证据进行事后检验。
