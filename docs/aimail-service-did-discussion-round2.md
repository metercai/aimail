# Service DID 讨论记录（第二轮）

日期：2026-12-17  
状态：讨论记录，未定案。后续共识模型见
[Service Identity v0.2](aimail-service-identity-v0.2.md)。  
关联文档：

- [服务进程自举 DID 与归属模型（讨论稿）](aimail-service-did-proposal.md)
- [M3 锚定物清单](aimail-m3-anchor-inventory.md)

本轮按以下前提继续讨论：

1. `AimailClientId` 也是服务/进程实例自举 DID 的一种；
2. 倾向 `Service DID = Service.ID = system_id = platform_id`（Base）以及
   `Service DID = platform_id`（Advanced），不额外保留一个“ID 再绑定 DID”的映射；
3. Advanced 中 `system_id` 当前只是资源区分标识，无身份属性；
4. Service DID 是后续替换旧 API-key 管理鉴权的准备；
5. Service DID 与链上账户/链账户操作是两套身份，只建立绑定；
6. 所有 DID 私钥共享 did-sdk 内的 KeyVault 抽象，存储/加密适配按场景落地；
7. HA/多副本下，Service DID 是具体实例身份，集群有额外的服务抽象层显示名；
8. 需要 `AimailClientId` 与 Gateway Service DID 绑定/迁移的方法和工具。

## 1. 关于 AimailClientId 是不是 Service DID

上一稿把 `ServiceDID` 狭义地用于“后端基础设施服务进程（Gateway、chain-owner）”，所以没有
把 `AimailClientId` 纳入。若按本轮更宽的定义——**所有进程实例自举身份都是 Service DID**——
则 `AimailClientId` 应当属于同一大类，可以建模为：

```text
ProcessInstanceDid
  ├── ClientHostDid        = AimailClientId（客户端宿主实例）
  ├── GatewayServiceDid    = Base system 或 Advanced platform 的服务身份
  └── ChainOwnerServiceDid = chain-owner 服务实例身份
```

也就是说，**它在密码学类型、密钥来源和自举方式上与 Gateway/chain-owner 的 Service DID
相同**；差异在角色和能力，不在 DID 类型。

上一稿把它分出去的具体理由仍然成立，但应表述为“角色差异”，不是“不是 Service DID”：

- `AimailClientId` 的授权对象是地址成员、客户端拉取、Client Rebind/leave；
  Service DID 的授权对象是 anchor 签发、G8 attestation、服务管理。
- `AimailClientId` 通过地址激活/join proof 注册到 Gateway；后端 Service DID 通过
  chain-owner participant/服务注册获得范围授权。
- `AimailClientId` 改变 key 时走 Client Rebind（client ID 变化 + 成员迁移）；
  Service DID 改变 key 时走服务身份迁移。两者语义不同。
- Gateway/chain-owner 不应仅因为持有某个 Service DID 就获得客户端成员或邮箱权限；
  反过来也不应把客户端 DID 当成 anchor issuer。

因此建议在术语上区分：

- 若使用“Service DID”作为总称，增加 `ServiceKind::ClientHost`，保留 `AimailClientId` 作为
  协议/对外名称；
- 若“Service DID”特指后端服务身份，则在文档中明确它是狭义后端口径，并单独称
  `AimailClientId` 为客户端宿主实例 DID。

这不是密码学上的二选一，而是术语和授权模型要统一。

## 2. Service DID 直接就是 ID 是否可行

方向上可行，且与 `AimailClientId = did` 一致：不再维护独立的 `Service.ID` 与 DID 的映射，
直接让裸 `did:key` 作为 Service ID。

### 2.1 单实例下

```text
Base:
  service_did = platform_id = system_id = 裸 did:key

Advanced:
  service_did = platform_id = 裸 did:key
  system_id = 资源区分标识（非身份）
```

Base 的 platform 可以视为隐式的单 system platform，因此
`service_did = platform_id = system_id` 在 Base 是成立的；Advanced 的 `system_id` 只是平台
下的资源 ID，不承担身份属性。这里不需要给 Base 额外再建一个 platform 实体或额外 DID。

### 2.2 代价：ID 与密钥生命周期绑定

`did:key` 是自证公钥，不能在不改变 DID 的情况下换密钥；因此如果 `Service ID = Service DID`：

- 服务 key 轮换、丢失、或迁移到新 key，都会导致 platform_id/system_id 本身变化；
- 所有以该 ID 为外键的数据都要迁移或重新绑定，包括但不限于：
  - API key 的 `system_id` scoping；
  - 域名/地址、配额、成员关系；
  - 客户端与 Service DID 的绑定；
  - chain-owner participant/issuer 引用、已有锚的 issuer 字段；
  - 审计和历史锚的查询路径；
- 这与 `AimailClientId` 的 Client Rebind 类似：客户端 ID 本身会变，需要显式迁移。
  区别是 platform/platform_id 影响范围通常比单个客户端更大。

因此这不是“客观上不允许”，而是必须回答：

> 是否接受 Service ID 随服务密钥生命周期变化，并把服务 DID 轮换/丢失定义为一次显式的
> Service ID 迁移？

如果接受，可以保持简单；如果不接受，就需要稳定的逻辑 Service ID（或让 DID 使用可换钥的
DID 方法），这又回到“ID 与 DID 分离”的模型。

## 3. Base/Advanced 的归属模型

本轮可以确认：

```text
Base Gateway:
  Service DID = platform_id = system_id
  platform 是隐式的；system 即唯一资源
Advanced Gateway:
  Service DID = platform_id
  system_id 是平台下的资源区分标识，当前不具备独立身份属性
```

实现上可以把 Gateway 的 ServiceScope 统一成“平台/服务”：

- Base：一个隐式平台，平台 ID = system ID = Service DID；
- Advanced：显式 platform，平台 ID = Service DID，多个 system 归属于该 platform；
- `system_id` 在 Base 与 platform 重叠，在 Advanced 只作资源 ID；之后如果 system 需要独立
  对外身份，再增加 system-level DID/委托，不需要现在提前引入。

这要求 base 内嵌代码不要把 `system_id` 当成进程身份；它只作为资源授权范围。Service DID
来自进程启动的 ServiceIdentity。

## 4. 替换 API-key 管理鉴权

把 Service DID 作为后续替换旧 API-key 管理鉴权的准备是合理目标，但需要把三件事分开：

1. **认证（authentication）**：请求由哪个 Service DID 签名；
2. **授权（authorization）**：该 Service DID 属于哪个 platform/system，能执行哪些管理动作；
3. **凭证形式（credential）**：不再使用长期共享 API key，而使用 DID 签名请求/短期会话。

建议需要补充的设计：

- 新增服务请求签名规范，明确 method、path、body hash、timestamp、nonce、Service DID，
  并做重放保护；不要复用地址 `X-Aimail-Did` 的语义；
- Service DID 注册时绑定 role/scope；仅有 DID 不等于有管理权限；
- 管理 API 的审计 actor 记录 Service DID 与 scope；
- 切换期保留 API key 验证的显式兼容/双轨开关和迁移工具，不能在未验证前直接关闭；
- **人类管理员**的鉴权需要单独考虑：Service DID 主要替换机器/服务管理凭据；如果平台/系统
  管理还会由人操作，需要 operator/user DID 或其他机制，不能只靠 Service DID；
- chain-owner 的链账户写入认证仍由 chain account 完成（见第 5 点），Service DID 不替代它。

## 5. Service DID 与链上账户

两者是分开的两套身份：

```text
Service DID (did:key)  ──绑定──>  chain-owner participant / chain account / issuer
```

- Service DID 由进程本地 KeyVault 生成，属于服务实例/范围身份；
- chain account（SS58/sr25519）是链上治理和写锚的认证账户；
- 绑定关系由注册/治理确认，不应把 chain account 私钥当作 Service DID，也不应把 Service DID
  自动当成链账户；
- Service DID 可作为 anchor issuer/participant controller，但 chain-owner 写入请求仍要有
  chain account 签名；两者的授权层不同；
- chain-owner 自身的 Service DID 与其 `root_controller`（SS58）也不相同：
  `root_controller` 继续是链治理根，Service DID 是服务进程/G8 身份。

## 6. 共同 KeyVault 抽象

方向同意。DID 私钥应通过 `did-sdk`/`keyvault-core` 的统一接口获取：

- 统一抽象：加载/生成、签名、获取公钥、did:key 编码、密钥元数据、备份/恢复入口；
- 底层实现：文件 keystore、KeyVault 加密、HSM/未来远程 signer 可以有不同 adapter；
- Client、Gateway Service、chain-owner Service、attestation/operator 使用不同 key namespace/
  purpose，不能因为共用 crate 就复用同一 seed；
- 当前 `aimail-store` 的 client `FileKeystore` 仍使用自己的文件布局，底层密码学来自 did-sdk；
  后续应把服务 DID 抽象与现有 client/keystore 的公共接口收敛，至少保证加载/签名/备份语义一致；
- chain-owner 当前已通过 KeyVault/FileKeystore 管理 participant/operator/attestation 密钥，
  可复用它的存储适配作为 chain-owner Service DID 的落地方式。

## 7. HA/多副本与服务抽象层

同意“Service DID 是具体实例；集群有额外的服务抽象显示名”。这类似：

```text
外部稳定服务名称/地址
        │
        ├── Service DID A（实例 A）
        ├── Service DID B（实例 B）
        └── Service DID C（实例 C）
```

建议区分：

- `ServiceHandle` / `ServiceName`：稳定的外部/集群级显示名，可被 DNS/路由/客户端发现使用；
- `ServiceDID`：具体进程实例的身份，HA 下可有多个；
- `ServiceBinding`：ServiceHandle 到 active ServiceDIDs 的映射；
- 资源归属（platform/system）应与稳定的 ServiceHandle/平台归属关联，而不是让每个实例
  生成新的 platform ID。

### 这里的冲突需要明确

第 2 点希望 `Service DID = platform_id`，第 7 点又说 Service DID 是具体实例且 HA 有多个
实例 DID。如果 HA 下 platform ID 仍等于每个实例的 Service DID，会出现：

- 多个副本拥有多个 platform_id；资源/客户如何在它们之间共享？
- 或者要求所有副本共享同一把 service key/DID，和“具体实例 DID”冲突；
- 或者 platform_id 必须改成稳定逻辑句柄，从而不再等于 Service DID。

因此需要明确一个选择：

1. **共享 Service DID**：同一个 platform/system 的 HA 副本共用一个 Service DID/key；
   `Service DID = platform_id` 严格成立，但实例 DID 不是每副本一个，密钥共享要求高。
2. **每实例 Service DID + 稳定 ServiceHandle**：HA 推荐这种；`ServiceHandle` 对应
   platform/system 的稳定归属，`Service DID` 只标识实例；此时严格等式在 HA 下不成立。
3. **每实例 DID 且 platform ID 随实例变化**：平台资源 owner 会随副本变化，不建议。

目前看，第 2 种更适合 HA 和多副本，但需要决定是否接受“HA 下 platform_id 是逻辑句柄而不是
实例 Service DID”。如果现在不做 HA，可以保留单实例的严格等式，但应预留 ServiceHandle 层，
避免后续大规模改 ID。

## 8. AimailClientId 到 Gateway Service DID 的绑定与迁移

当前代码还没有 `AimailClientId ↔ Gateway Service DID` 的绑定表/会话归属；当前客户端通过
Gateway URL、client key 和 membership 访问。若未来为 HA/session stick 引入该绑定，建议
增加类似：

```text
client_service_bindings
  aimail_client_id
  service_did              -- 具体 Gateway 实例 Service DID
  service_handle          -- 外部稳定集群/服务名称（如使用）
  platform_id / system_id -- 资源归属
  state                    -- active / migrating / revoked
  session_epoch
  updated_at
```

迁移语义：

- 这不是 Client Rebind：`AimailClientId` 不变、client key 不变，只迁移**服务实例绑定**；
- 如果 HA 副本共享同一数据面，迁移主要是会话/绑定状态；如果跨不同 Gateway 数据面，还需要
  membership、地址、anchor、待发邮件等数据面迁移，必须明确工具边界；
- 单写者保证：迁移期间同一 client 不能同时在两个 Service DID 上提供拉取，以免重复交付；
- 建议迁移协议至少包含：
  1. 旧服务将 client 标记为 draining（停止新会话/不再发送）；
  2. 目标服务验证 client key、scope、membership/anchor；
  3. client 或管理员/旧服务签名迁移证明，至少绑定
     `client_id, old_service_did, new_service_did, scope, nonce, timestamp, membership_hash`；
  4. 目标服务建立 binding，旧 binding 失效或设置过期；
  5. session epoch 增加，旧会话/连接被断开；
  6. 写审计记录。
- 迁移工具应提供：
  - 预检（scope 一致、目标可用、客户端可达、数据是否共享）；
  - 执行/回滚状态机；
  - 旧服务的 drain/revoke；
  - 幂等与审计；
  - 迁移后客户端 SDK 的 binding 更新（无需换 client key）。
- 如果 HA 采用每实例 Service DID + ServiceHandle，客户端通常面向 ServiceHandle/集群入口；
  实际绑定到哪个 Service DID 属于内部路由，迁移不需要改变外部 ServiceHandle。

## 9. 本轮形成的待决问题

1. 术语是否用广义 `Service DID` 覆盖 `AimailClientId`（建议增加 `ServiceKind::ClientHost`，
   保留 `AimailClientId` 名称）？
2. 是否接受 `Service ID = Service DID`，从而接受服务密钥轮换/丢失导致 ID 迁移？
3. HA 下选择共享 Service DID，还是每实例 Service DID + 稳定 ServiceHandle/platform ID？
   这会直接决定第 2 点的严格等式是否成立。
4. `ServiceHandle` 是纯粹的显示名/路由名，还是正式的稳定平台 ID？
5. Service DID 是否直接作为 anchor issuer（需要 chain-owner 接受 did:key controller），
   还是先做身份再迁移 issuer？
6. G8 attestation signer 与 Service DID 是否同 key？
7. 去掉 API-key 管理的范围：只替换机器/服务管理凭据，还是连人类管理员也一起 DID 化？
8. `AimailClientId` 服务绑定迁移的边界：HA 同数据面绑定迁移，还是跨 Gateway 数据面迁移？

本轮没有修改运行代码，也没有把上述任何一项记为定案。
