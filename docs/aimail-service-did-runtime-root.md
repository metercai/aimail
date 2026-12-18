# ServiceDID runtime root — base Gateway / Advanced / standalone

日期：2026-12-18

## 1. 结论

ServiceDID 是三种 Gateway 部署形态的唯一启动信任根：

1. **base Gateway**（`aimail-gateway` 二进制，内嵌 `aimail_base`）；
2. **Advanced Gateway**（`aimail-advanced` 默认构建，内嵌 base）；
3. **Advanced/standalone**（`aimail-advanced --features standalone`，内嵌 base）。

DB、Seal、Code、admin、system 五类密钥都由同一本地 ServiceDID 通过
`chain-sdk` 的 `KeyVault::derive_key` 派生。`admin_key`/`system_key` 是 API
Bearer 叶子，不再是 DB/Seal/Code 的根。

## 2. 代码关系（重新审查结果）

```text
aimail-gateway
  ├─ lib aimail_base
  │    └─ core::service_identity      ← 唯一的 ServiceDID bootstrap / derive 实现
  │    └─ core::server                ← API-key 叶子 provisioning
  └─ bin aimail-gateway               ← 场景 1：base Gateway，RootDomain::Gateway

aimail-advanced
  ├─ Cargo: aimail-gateway            ← 内嵌 base
  ├─ advanced/service_identity        ← 仅 re-export base
  └─ bin aimail-advanced
       ├─ 默认 feature                ← 场景 2：Advanced Gateway，RootDomain::Advanced
       └─ feature standalone          ← 场景 3：Advanced/standalone，RootDomain::Advanced
```

**base 是根实现的唯一所有者。** Advanced 不再复制一份 ServiceDID 加载/派生代码；
Advanced 的 `service_identity` 模块只 re-export base 的实现。Advanced 的 license、
IssuerDID 与 anchor 仍保留在 Advanced 上层，不属于 base 根 bootstrap。

## 3. 启动顺序

三种形态共用同一顺序：

1. 读取配置；
2. 在打开数据库之前加载/生成本地 ServiceDID；
3. `derive_runtime_keys()` 派生 DB/Seal/Code/admin/system；
4. 初始化 Seal 叶子；
5. 用 ServiceDID 派生 DB key 打开数据库；
6. 用派生 admin/system 叶子执行 API-key bootstrap；
7. （仅 standalone）在 DB 之前完成本地 License 校验；
8. 运行服务。

ServiceDID 不可用或显式配置的 `service_did_key` 不在 KeyVault 中时，在打开数据库前
失败关闭；不存在从 admin-key 根开明文 DB 的降级路径。

## 4. 密钥上下文

根实现按产品域隔离版本化 label：

| 部署形态 | RootDomain | 上下文前缀 |
|---|---|---|
| base Gateway | `Gateway` | `AIMail:gateway:{db,seal,code,admin,system}:v1` |
| Advanced Gateway | `Advanced` | `AIMail:advanced:{db,seal,code,admin,system}:v1` |
| Advanced/standalone | `Advanced` | `AIMail:advanced:{db,seal,code,admin,system}:v1` |

Advanced/standalone 继续使用既有 `AIMail:advanced:*` 上下文；base Gateway 使用
`AIMail:gateway:*`。域分隔避免同一 KeyVault 被误指向两个产品时资产密钥冲突。

## 5. 本地 ServiceDID 与显式 identity

- 配置了 `[chain_anchor]` identity（`service_did_key`、`key_vault_path`、密码等）时，
  三种形态都使用该 KeyVault 中的 ServiceDID。
- 未配置时，base Gateway 在 `<storage>/service-identity-keys` 生成本地 ServiceDID；
  Advanced/standalone 使用同一 fallback。chain-owner 连接不是加载本地 ServiceDID 的前置条件。
- 本地 fallback 的密码环境变量按域区分：
  - base Gateway: `AIMAILGW_SERVICE_KEYSTORE_PASSWORD`
  - Advanced: `AIMAILADV_SERVICE_KEYSTORE_PASSWORD`

## 6. 不再保留 admin-key 根

- base Gateway 不再从 admin-key 文件派生 DB key、Seal key；
- `admin_key`/`system_key` 只由 ServiceDID 派生，写入 API-key bootstrap 与既有 key 文件；
- Advanced 的旧 `derive_base_key(admin_key)` 已删除；standalone 的 Code key 由
  `AIMail:advanced:code:v1` 派生；
- 旧 admin-key 根数据不做在线迁移。按本次范围，存量安装直接重装，使用新的 ServiceDID
  根初始化。

## 7. 验证

- `aimail-gateway` 单元测试覆盖：Gateway/Advanced 密钥域标签不同；同一 ServiceDID
  重复派生稳定、跨域派生不碰撞。
- `aimail-gateway`：`cargo test --locked` 通过（lib 489、health 1、v4 anchor
  integration 1）；`cargo clippy --locked --all-targets -- -D warnings` 通过。
- base Gateway 实际启动验证：在没有 `[chain_anchor]` 的配置下生成
  `<storage>/service-identity-keys`，日志显示 `service_identity_loaded`，admin/system
  文件和 API-key bootstrap 正常创建；`storage.encryption = true` 的新库以
  ServiceDID DB key 直接创建为 SQLCipher 加密库，无明文窗口。
- Advanced Gateway（默认 feature）：`cargo test` 146 passed，9 个 machine-code 用例
  因本机 `/etc/machine-id` 缺失失败（既有环境限制）；启动 smoke 使用 ServiceDID 根，
  DB 加密 key 与 admin 文件正常创建。
- Advanced/standalone：`cargo test --features standalone` 116 passed，9 个同名环境
  用例失败；启动在 License 校验之前加载 ServiceDID 并输出同一 `service_did`，未授权时
  按设计拒绝打开业务 DB。
- Advanced 依赖已改为新 base commit `fd4bc0b`（使用 base 的同一模块与上下文）。
