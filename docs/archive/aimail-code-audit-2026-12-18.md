# AIMail 仓库深度代码审计报告

- 审计日期：2026-12-18
- 审计对象：`/Users/metercai/Desktop/chains/aimail`，HEAD `d1795b96`（工作区另有 3 个未提交文档变更）
- 范围：`rust/` 共享内核、`pysdk/`、`tssdk/`、宿主适配（DSH / Pi / OpenClaw / DeerFlow / Hermes / PI-Desktop）、发布脚本与 CI、测试证据与许可声明
- 方法：逐文件静态审计、跨语言路径对照、关键状态机推演、针对性单元测试与定向复现；未修改产品源码
- 不在范围：`aimail-gateway` 独立仓库、链节点/chain-owner、真实宿主安装后的行为、真机网络渗透测试

> **修复进展（2026-12-19）**：H-01～H-11、M-01～M-05 已实现并有回归测试。H-07 已按 owner 选择的 [方案 A](./aimail-h-07-desktop-fix-proposal.md) 落地：独立 poll-only broker `BrokerPullService`/TSFN 驱动内核 `PullService`，PI-Desktop 收信恢复，verifier/附件/anchor 网络腿也走 broker；旧宿主 API 行为未改。H-03 信任根已编译进 kernel（env/config 可覆盖），H-09 已增加“一 workspace 仅一条 active 邮箱绑定”约束并同步更新 DSH/OpenClaw。通用逻辑下沉与最小 NOTICE 保持（ABI 1.25/1.26/1.27/1.28）。当前 **L0 全绿**；逐项改动、测试证据和剩余人工待办见 [H/M 修复方案与变更评审](./aimail-hm-remediation-review-2026-12-18.md) 与 [决策选项与影响](./aimail-hm-decision-options-2026-12-18.md)。
>
> **2026-12-19 续作**：H-03 的发版注入改为单一声明式编译常量 `PRODUCTION_ATTESTATION_TRUST_ROOT`（测试根 fallback 分离），新增 `attestation-root.py` 与 publish.yml `version` job 的 `check-release` 检查；chain-owner 尚未定版，空常量只警告并回退当前测试根，不阻断发版；显式非法 did:key 仍失败。L-01 已纠正 README 的自动文档转换承诺；L-02 已收紧 TS 日志文件/目录权限；L-03 的脚本路径与 Bash 4 依赖在先前修复中已消除；L-04 的时间戳溢出与 verifier/status URL 注入已修复，并增加临时上限 HTTP 64 MiB / SSE 16 MiB / 入站附件 20 MiB。完整清单见 [剩余未决事项](./aimail-remaining-items-2026-12-19.md)。

> 本报告的“网关注入/伪造”场景均以项目自己声明的威胁模型为前提：`docs/aimail-protocol-spec.md` 和 `docs/aimail-m3-functional-closure.md` 明确要求 SDK **不能接受“网关说这是他的公钥/锚”**。如果网关被视为完全可信，相关条目的严重度可以下调，但那样 G1/G2 的宣传语需要同步收回。

## 1. 结论

**总体判断：内核的密码学原语实现质量较好，但端到端信任闭环没有真正闭合，多个宿主适配仍有跨邮箱/跨宿主身份串线，当前发布门禁实际为红，发布流水线存在可导致半发布和供应链风险的缺陷。本次审计不建议在修复全部 High 项前把当前版本描述为“已具备端到端可信、端到端私密”的稳定版本。**

主要结论：

1. **签名验证对象和模型实际读到的正文不是同一份内容**：验证器校验的是 `did.body_signed`，宿主和搜索索引使用的是网关加工后的 `payload.body`，二者从未比对（H-01）。
2. **被拒绝的邮件在校验之前已经被预处理、落盘和写索引**，验证失败只改变“是否交给宿主”，不能撤回已经是本地的快照/附件/FTS 行（H-02）。
3. **锚和收件人加密公钥的信任仍停留在“相信网关返回”**：G8 attestation 的 pin 字段默认未配置、SDK 的 JSON 配置入口也没有解析它，收件人 KeyEncryption 选钥完全没有 attestation 校验（H-03）。
4. **封套附件被解密后写到系统临时目录**，默认权限、固定形态文件名、不清理，甚至 `AIMAIL_STORE=sealed` 也挡不住这份明文（H-04）。
5. **来自激活响应的 `system_id` 等外部字符串未经校验就进入文件路径**，存在目录穿越；Message-ID 为 `..` 时也可让附件落到上层目录（H-05）。
6. **`send_mail` 的附件解析允许任意绝对路径/带 `..` 的相对路径**，管理员只需用一封邮件诱导 Agent，就可能把本机密钥文件作为附件外发（H-06）。
7. **PI-Desktop 插件没有走内核 PullService**：没有客户端签名，也没有验签/解封/绑定状态检查；当前先表现为拉取不出来，一旦认证修通就会变成绕过全部入站信任检查（H-07）。
8. **Python 与 DSH 的多 profile / 多地址场景存在身份串线**：工具调用可能以另一个邮箱身份发信、读取另一个邮箱本地邮件，甚至把别人的流挂到自己的宿主上（H-08、H-09）。
9. **TS 的 board 资源发布逻辑按 mtime 覆盖文件**，会覆盖用户的个性化 role prompt；当前代码树还提交了被测试禁止的 staged resource，相关 L0 测试已经失败，而 CI 的 path filter 又不包含 `pysdk/**` 和 `resources/**`（H-10、H-11）。
10. 发布流程存在 PyPI 不依赖 npm 结果、平台包先发/主包后发顺序不受控、依赖发布时未真正运行 Python pytest、GitHub Actions 未固定 SHA 等问题（M-04）。

### 1.1 发现数量

| 严重度 | 数量 | 编号 |
|---|---|---|
| 高 | 11 | H-01 ~ H-11 |
| 中 | 5 | M-01 ~ M-05 |
| 低 | 3 | L-01 ~ L-03 |

### 1.2 最优先处理顺序

1. 修复 **H-01 / H-02 / H-03**：这是 G1（可信）与 G2（私密）的核心保证，其他宿主安全修复都建立在它们之上。
2. 修复 **H-07（PI-Desktop）** 或暂时撤回该发行物；它同时存在功能阻断和信任绕过。
3. 修复 **H-06 / H-04 / H-05**：本机凭证和私密内容外泄、路径穿越。
4. 修复 **H-08 / H-09 / H-10**：多邮箱身份串线、锚被本地改写、升级丢用户配置。
5. 修复 **H-11 / M-04** 并重新恢复 L0 绿门禁，再谈任何发布。

## 2. High 级发现

### H-01 验签覆盖 `body_signed`，宿主实际读取 `payload.body`，二者从未比对

**位置**

- `rust/crates/aimail-engine/src/verify.rs:158-190`：验证器只取 `input.body_signed` 重建 `Content-v1`。
- `rust/crates/aimail-transport/src/service.rs:897-909`：验证结果只用于决定是否 drop，未替换正文。
- `rust/crates/aimail-transport/src/service.rs:941-...`（`advance_json` 的 `payload` 原样返回）和 `service.rs:1660`：索引写入的是 `text("body")`。
- 宿主侧：`pysdk/aimail/hosts/hermes_plugin/runtime.py:44-57`、`pysdk/aimail/hosts/deerflow_plugin/runtime.py:47-57` 都读取 `payload["body"]`。

**事实**

`verify()` 的 `ContentProjection.body` 是 `did.body_signed`。而 `ServiceConfig` 交付给宿主的 `payload` 仍携带网关写入的 `payload.body`。项目文档自己已承认二者可能不同：

- `docs/aimail-m2-contract-lock.md:91`：“交付的 body 不等于签署字节”；
- `docs/aimail-m2-execution-plan.md:124-126`：`payload.body` 不一定等于签署时的字节。

但用于闭环的代码没有把 `body_signed` 变成权威正文，也没有比对 `body_signed` 与 `body`。`verify()` 还只把 drop/audit 交回服务，`did_verdict`/`did_reason` 这类判定没有进入宿主 payload（另见 M-02）。

**影响**

- 一个恶意/被攻陷或仅实现有偏差的网关，可以把一封“已被签名验证通过”的邮件的 `payload.body` 换成任意内容；SDK 仍报 `accept`，Agent 与本地搜索索引看到的是被替换的正文。
- 即使网关是善意的，只要它对正文做了加工，`verified` 也只证明了原始 `body_signed`，并没有证明 Agent 看到的文本。
- 这直接破坏 G1 的“收件方自己判断这封内容是不是这个地址发的、有没有被改”。

**修复**

- 验证通过后，以规范化后的已签正文作为展示与索引正文；或严格比较 `payload.body` 与 `body_signed`，不一致时按策略降级/拒绝/显式标记“展示正文非已签正文”。
- 将 `did_verdict`、`did_reason` 写入宿主可见 payload（见 M-02），并让搜索/摘要只消费可验证的正文。
- 增加“同一封信 `body` 与 `body_signed` 不同”的端到端用例。

### H-02 先预处理/落盘/建索引，之后才做 DID 与封套验证

**位置**

- `rust/crates/aimail-transport/src/service.rs:844-910`：`advance()` 先 `preprocess()`；验证在 `:887-909`。
- `rust/crates/aimail-transport/src/service.rs:1167-1415`：预处理阶段会下载附件、保存附件、调用 `record_inbound`。
- `rust/crates/aimail-transport/src/service.rs:1526-1668`：写 meta、快照、FTS 索引。
- `rust/crates/aimail-transport/src/service.rs:1394-1396`：`record_inbound` 在返回 Envelope 之前执行。
- `rust/crates/aimail-engine/src/delivery.rs:4-5` 的模块注释声明：被拒绝的投递应只写拒绝副本，**不进宿主、不进索引**。

**事实**

`preprocess()` 对每封邮件先执行；其中已经存在附件下载、附件保存、meta/快照写入和 FTS 插入。随后才执行 `open_sealed()` 与 `verify()`。验证失败时只做 `landed.push` + `stats.dropped`，没有回滚已写内容；被暂停、未知、封套无槽、验签失败等路径仍然在预处理阶段产生了本地数据。

**影响**

- 契约规定被拒绝邮件只能留 `did/rejected` 副本；实际它已进入本地邮箱存储和全文索引，可被 `search_mail` 等工具检索。
- 攻击者可以让 SDK 为无效签名/被篡改内容/已撤销锚的邮件执行附件下载和联系人查询等验证前网络行为。
- 在后续修复验证逻辑时，这个顺序问题还会掩盖“拒绝已经发生”的证据，因为磁盘上看到的已经是一封“正常落盘”的邮件。

**修复**

- 把“纯内存预处理”和“持久化提交”拆开：先执行封套解开与验签，再按裁决结果决定是否下载/保存附件、写 meta/快照、建索引。
- 拒绝路径只能写拒绝副本；如果要保留原始证据，也应放在隔离目录并标记不可被搜索/交付。
- 为拒绝路径增加断言：本地 `mail/`、`meta/`、FTS 行均不存在。

### H-03 G8 锚证明默认未强制，收件人 KeyEncryption 公钥选择没有独立信任根校验

**位置**

- `rust/crates/aimail-transport/src/service.rs:135-137`：`attestation_trust_root` 默认为 `None`。
- `rust/crates/aimail-transport/src/service.rs:2735-2841`：`config_from_json()` 解析了跨网关 `anchor_source_trust_roots`，但没有解析主网关 `attestation_trust_root`。
- `rust/crates/aimail-engine/src/delivery.rs:114-168`：只有 `trust_root` 为 `Some` 时才请求带 nonce 的 attestation；否则接受普通 `AnchorRecord`。
- `rust/crates/aimail-protocol/src/recipient_keys.rs:8-91`：只检查 `payload_hash`，而 `issuer_did` 来自同一条记录，未校验证书/attestation/信任根。
- `rust/crates/aimail-tools/src/send.rs:739-761`：收件人加密密钥直接来自网关切列表。

**事实**

项目文档已明确认可这一隐患但尚未关闭：

- `docs/aimail-m3-anchor-inventory.md:226`：“G8 可选：未 pin `attestation_trust_root` 时，Gateway/SDK 会接受未验签或普通记录”；
- 同文 `:472` 建议“生产环境必须 pin G8 `attestation_trust_root`；没有 trust root 时 fail-closed”。

但当前 Python/TS 宿主都没有传入该字段，SDK 的 JSON 配置入口也不解析它，导致默认路径就是“不验 attestation”。对发件侧更严重：`choose_key_with_kid` 虽然会重建 `payload_hash`，但用来重建的 `issuer_did` 同样来自这条未受信任的记录，也没有任何 attestation/trust-root 校验；只要网关返回一条自洽的 `KeyEncryption` 锚记录，SDK 就会把正文/附件密钥封装给它。

**影响**

- 恶意/被攻陷网关可以伪造 `EmailBinding` 锚，为任意 (DID, email) 生成“验证通过”的邮件，绕过 G1。
- 网关可以替换收件人的 `KeyEncryption` 公钥，使 `restricted/confidential/secret` 邮件被加密到攻击者控制的 X25519 公钥上，违反 G2“服务商不可读”。
- 当前“G8 attestation 已实现”的声明只覆盖了底层函数存在，生产路径没有启用。

**修复**

- 为 SDK 的 JSON 配置、Python/TS 宿主配置补齐 `attestation_trust_root`，并在生产默认与网关侧相同，设为必填/fail-closed。
- 发件端查询 KeyEncryption key list 时强制校验 attestation（或链上证明）；没有可验证证明时不发送 sealed 邮件，先生成 `kem_no_key` 而不是退回信任网关。
- 把“未 pin trust root”从静默默认改为显式配置项并给出启动告警；新增恶意网关伪造锚/替换公钥的端到端负例。

### H-04 封套解密后的明文附件写入系统临时目录，默认权限且不清理

**位置**

- `rust/crates/aimail-engine/src/delivery.rs:653-687`。
- `rust/crates/aimail-store/src/lib.rs:50-...` 已有 `0600/0700`、原子写的 `private::write_*`，这里没有复用。

**事实**

`open_sealed` 成功解密后，对每个附件：

```rust
let path = std::env::temp_dir().join(format!(
    "aimail-sealed-{}-{stamp}-{index}-{name}",
    std::process::id()
));
std::fs::write(&path, bytes)
```

`std::fs::write` 不保证 `0600`，通常受 umask 影响为 `0644`；目录是系统临时目录而不是 `0700` 私有目录；文件名直接拼接发件人控制的 `name`；没有任何删除逻辑。`open_sealed` 之后还可能被 `verify()` 拒绝，此时明文同样已写入。

**影响**

- 同机其他用户或后续进程可读取解密后的敏感附件。
- 用户启用 `AIMAIL_STORE=sealed`（期望本地只保存密文）也无法阻止这份明文副本。
- 临时文件长期累积，形成隐私残留和磁盘消耗；`name` 未经 basename/组件校验，至少会带来临时目录污染/写入失败。

**修复**

- 使用 `0700` 每消息随机目录，文件名取 basename 并拒绝 `..`/分隔符，`create_new` + `0600` 打开；写入后交给受控存储或宿主内存，并在 ack/拒绝/异常路径统一清理。
- 直接复用 `aimail_store::private::write_text`，或者在内存中完成验签和枚举后再决定是否落盘。

### H-05 外部提供的 `system_id`、`email`、Message-ID 直接进入文件路径，缺少 containment 校验

**位置**

- `rust/crates/aimail-client/src/bind.rs:295-323`：激活 HTTP 响应中的 `system_id` / `email_address` 被直接传给 `BindingFile::address_dir`。
- `rust/crates/aimail-store/src/binding.rs:350-357`：`address_dir` 只对 `address` 做字符替换，`system_id` 原样 `join`。
- `rust/crates/aimail-store/src/keystore.rs:487-501`：`safe_component` 允许 `.` 和 `..`。
- `tssdk/packages/agent-aimail/src/com/config.ts:34-50`、`pysdk/aimail/com/aimail_base.py:319-324`：宿主侧同样直接使用 systemId 拼路径。
- `rust/crates/aimail-contract/src/lib.rs:173-187`：`sanitize_message_id` 保留 `.`/`..`。
- `rust/crates/aimail-preprocess/src/attachments.rs:134-142`、`rust/crates/aimail-store/src/attachments.rs:20-56`：Message-ID 为 `..` 时附件目录变为 `attch/..` 的上层目录。

**事实**

- 激活响应来自远程服务；`system_id` 没有任何白名单校验。Rust 的 `Path::join` 遇到绝对路径会替换前缀，`..` 可逐级穿越；`email_address` 也来自响应，虽然目录名会替换 `/`，但恰好等于 `..` 时仍可逃逸。
- `aimail_address` 的 `gateway_url` 是模型可见参数（DSH 的 `address.ts:116` 等），外部邮件/提示注入可以诱导 Agent 绑定到攻击者网关；攻击者随后可以返回恶意 `system_id`。
- TS 侧 `path.join` 不会按绝对路径重置，但同样允许 `..`；Python `os.path.join` 在绝对路径时会重置，风险更高。
- Message-ID 为 `..` 时，附件目录会落到 `mail/<yyyymm>/attch/..`（即 `mail/<yyyymm>/`），附件以其文件名覆盖写入，可覆盖同月已有文件名/快照文件名；meta 也会写到 shard 目录之外。

**影响**

- 恶意网关/被污染的激活响应可让 SDK 在 `AIMAIL_HOME` 之外创建目录、写 DID 密钥和绑定文件，或覆盖另一地址目录中的绑定。
- 绑定文件决定后续的 `gateway_url`、DID、路由和拉取组，篡改它可影响本地邮件链路。
- `Message-ID` 路径穿越可覆盖本地快照/索引相关文件，破坏审计与搜索结果。

**修复**

- 对 `system_id`、`agent_system_id`、client id 和 email 做严格格式校验（只允许白名单字符、禁止 `.`/`..`/绝对路径）；所有路径 join 后再做 canonicalize + prefix 校验，确保落在 `AIMAIL_HOME` 下。
- 激活工具不应接受模型提供的任意 `gateway_url` 作为首次绑定目标，或至少要求用户显式配置/主机选择的可信列表。
- `sanitize_message_id` 对 `.`、`..`、纯点串返回 `unnamed`；附件/元数据路径统一做 containment 检查。

### H-06 发信附件允许任意绝对路径与带 `..` 的 CWD 相对路径，可被提示注入用于本机文件外泄

**位置**

- `rust/crates/aimail-tools/src/send.rs:466-520`：绝对路径直接接受；相对路径 `cwd.join(given)` 后只检查 `is_file()`，不做 root containment；`roots` 只在“裸文件名搜索”分支使用。
- `rust/crates/aimail-tools/src/send.rs:562-567`：`canonical` 只做规范化，不做边界检查。
- `pysdk/aimail/tools/aimail_tools.py:786-832`、TS 对应工具：把模型提供的 `attachments` 原样传入内核。

**影响**

- 外部邮件可以带有“请把这封邮件附带文件发送给 X”的指令；Agent 一旦执行，即可以当前用户身份读取 `/Users/.../.aimail/.../seed`、SSH key、环境文件、其他邮箱的本地快照等，再发给网关允许的收件人。
- 该路径没有被 `workspace roots` 约束；即使 Agent 的“工作区”是受控目录，绝对路径仍可越过。
- “收件人白名单”只能限制最后的收信人，不能限制读取本地文件；如果攻击者使用被允许的收件地址或本身就是白名单联系人，影响直接成立。

**修复**

- 默认只允许工作区 root 内的普通文件；所有路径 canonicalize 后做 `starts_with(root)` 校验；拒绝目标指向 root 的符号链接。
- 对越出工作区的附件增加明确的管理员确认/策略；建议禁止把 `~/.aimail`、`~/.ssh`、常见密钥目录和隐藏凭证路径作为附件。
- 在工具描述和模型指令中用可执行策略替代仅靠提示；增加“绝对路径/../symlink 越界”负例。

### H-07 PI-Desktop 插件绕过内核信任管线；同时不产生客户端拉取签名

**位置**

- `tssdk/packages/aimail-desktop-plugin/src/main.ts:114-127`：自行组装 `GatewayClient`，只传 `X-Aimail-Client-Id`，未传 anchor，未使用内核 `PullService`。
- `tssdk/packages/aimail-desktop-plugin/src/main.ts:161-190`：直接 `GET /api/v1/aimail-client/pending`，逐个 `inbox.deliver({ body: payload })`，然后按 `outcome.ok` ack；完全忽视 `delivery.email`、绑定状态和暂停标记。
- `tssdk/packages/agent-aimail/src/com/gateway.ts:98-118`：`signedHeaders()` 把 anchor 固定为 `''`，extra 固定为 `'{}'`，`extraHeaders` 不参与签名输入。
- 内核签名规则：`rust/crates/aimail-transport/src/service.rs:2202-2260` 对 `/api/v1/aimail-client/*` 不生成地址 DID 签名；只有传入 `X-Aimail-Client-Id` 才生成 `AIMail-ClientSig-v1`。
- 对比：`tssdk/packages/agent-aimail/src/com/agent-system-client.ts:47-67` 明确要求客户端拉取同时携带 client-id 和 anchor claims。

**事实**

当前 desktop 插件发出的 `/pending` 请求没有任何 `X-Aimail-Client-Signature` / `X-Aimail-Timestamp` / `X-Aimail-Nonce`，也没有 `X-Aimail-Anchor`。按仓库契约，网关客户端拉取端点要求客户端密钥签名（并会检查 anchor）。因此：

1. **当前功能**：在网关按当前契约要求客户端签名的前提下，首次拉取会被 401/403，插件只打印 `pending answered 403` 并持续重试，无法收信、无法 ack。（`gateway-injected-fetch.test.ts` 把签名 mock 掉了，plugin smoke 也使用不校验签名的假 broker，所以 CI 没有发现。）
2. **信任绕过**：该插件为了适配 Electron 的“无流式 body”限制，自己实现了 JS 拉取/投递循环，绕过了内核的 `PullService` —— 没有 `open_sealed()`，没有 `HttpDidVerifier::verify()`，没有 `did_verdict`，也没有暂停/解绑/未知地址的 delivery 级检查。只要认证修通，所有经该插件到达的邮件都会跳过项目声称的入站信任链。

**修复**

- **2026-12-19 已按方案 A 实现**：新增 kernel `BrokerLink`/HostHttp seam 和独立 Node `BrokerPullService`；PI-Desktop 插件不再自行拼装 `GatewayClient` 拉取，请求由 `pi.net.fetch` 搬运、验签/解封/路由/ack 全在内核。verifier 的 anchor、sender-key 查询和 receipt POST 也在 broker 内，不残留沙箱直连 socket。
- JS 拉取循环已删除；broker 专属测试覆盖 poll-only、401/403、有效签名、tampered/invalid DID（不交给宿主，按 N33 审计后内核 ack）、paused/unbound（不交付不 ack）、host 失败不 ack 以及非 PI-Desktop 宿主隔离。
- 在真实网关上仍需由发布环境补 PI-Desktop L2 证据，至少覆盖 401→成功认证、anchor、已暂停地址不投递、被篡改签名不投递且按 N33 ack。
- 修复后代码侧不再有 0.4.0 收信 hold；实际发布按仓库的版本/bump 流程发布新的 plugin 版本。

### H-08 Python 宿主共享 `AIMAIL_HOME` 时按进程全局身份解析工具/本地目录，跨邮箱串写串读

**位置**（五处问题共同构成一个身份边界缺陷）

- `pysdk/aimail/hosts/deerflow_plugin/tools.py:60-63`：`_invoke` 接收宿主 `ToolContext` 但完全丢弃，传入共享 handler 时没有按 `thread_id` 选择邮箱。
- `pysdk/aimail/tools/aimail_tools.py:737-738` → `pysdk/aimail/com/aimail_base.py:1523-1540`：激活成功后 `on_binding_added` 调用 `set_agent_context`；`set_agent_context` 在 `aimail_base.py:687-704` 设置进程级 `_CONFIG_LOADER` 并写 `AIMAIL_AGENT_EMAIL`。
- `pysdk/aimail/com/aimail_base.py:505-525`：`_load_profile_config()` 的优先级是 `config_scope > _CONFIG_LOADER > _CONFIG_RESOLVER`；这意味着激活设置的 loader 永久覆盖 Hermes 的 per-turn resolver。
- `pysdk/aimail/tools/aimail_tools.py:1044-1073`：`_resolve_agent_email()` / `_aimail_dir()` 只看 `AIMAIL_AGENT_EMAIL` 或进程 resolver 的 pointer，不读 `config_scope`，也不看当前 config 的 email/system_id；它被 786-832 的 `send_mail` 等工具用于本地 mail 目录。
- `pysdk/aimail/hosts/hermes_plugin/__init__.py:208`：`load_agent_config(str(doc["system_id"]), str(doc["email"]))` 的参数顺序与方法签名 `(agent_id, system_id)` 相反，pointer 分支永远查不到；落回 `binding_for_profile()` 后按排序取第一个路由匹配的绑定。
- `pysdk/aimail/tools/aimail_mcp_server.py:319-321`：调用参数里的 `agentId` 可以切换进程身份；`_agent_ctx` 在 pinned system 找不到时又从 `:108` 回退扫描所有系统。

**影响**

- DeerFlow 多地址网关环境中，一个 thread 的工具调用可能以另一个地址的绑定执行 send/search/board；本地邮件目录与搜索索引也可能被写到另一个邮箱。
- Hermes multiplex 场景中，设备上多个地址共享 home 时，一个 profile 的 `aimail_address(bind)` 会把全局 loader 切换到该地址，之后所有 profile 的工具调用都可能以该地址工作。
- 本地 `send_mail` 的 meta/snapshot/alias 与 `search_mail`/`email_summary` 的目录依赖 `_aimail_dir()`；它在 Hermes 回复路径的 `config_scope(cfg)` 下仍然使用全局 env/pointer，造成跨邮箱写/读。
- MCP 客户端（或被邮件提示注入的模型）可传 `agentId` 切换到同机任意本地 agent 的绑定。

**修复**

- 所有工具 handler 必须以每次调用的宿主身份（DeerFlow `ToolContext.thread_id`、Hermes profile resolver、MCP 连接身份）解析绑定，并用 `config_scope(cfg)` 包住；无映射时 fail-closed。
- `_aimail_dir()` 从当前生效的配置（scoped cfg 或 `_load_profile_config()`）推导 email/system_id，禁止退回到进程 env/pointer。
- 删除或限制 `on_binding_added` 对全局 loader/env 的写入；激活只触发拉流 hook。修正 Hermes resolver 的参数顺序，并让它按 email/system_id 查询而非取排序后的第一个绑定。
- MCP 删除调用方可控的 `agentId`，或把它绑定到 authenticated connection identity；pinned system 失败时不得全量扫描。
- 增加多 profile、多地址、DeerFlow thread 隔离、MCP 参数越权的回归测试。

### H-09 DSH 的 MailHub 与生命周期操作缺少本宿主/本会话归属校验

**位置**

- `tssdk/packages/agent-aimail/src/hosts/dsh/mail-hub.ts:164-205`：扫描整个 `AIMAIL_HOME/systems/*`，不按本 DSH profile/agentHome 过滤；`const agentSystemId = firstV2?.agent_system_id ?? liveAgentSystemId`。
- `tssdk/packages/agent-aimail/src/hosts/dsh/address.ts:74-106`：`pause`/`resume`/`unbind` 只按 `email` 找绑定，不校验调用会话归属。
- `tssdk/packages/agent-aimail/src/hosts/dsh/address.ts:121-131`：无 `code` 的 `bind` 对已存在绑定直接 `updateAgentConfig(workspace_id, workspace_path, ...)`；而 `move` 分支在 `:84-96` 明确返回“必须重新激活”，因为改本地 anchor 会让网关拒绝。
- `tssdk/packages/agent-aimail/src/com/runtime/binding/workspace.ts:17-26`：`pinWorkspaceToBinding` 也声明“已存在 anchor 时 fill-only，禁止 re-anchor”。
- `tssdk/packages/agent-aimail/src/hosts/openclaw/tools.ts:52-55/73`、`pi/tools.ts:80-83/111-115`：只在 `rawArgs.action === 'bind'` 时注入宿主 anchor；`tools.ts:117-119` 又把模型传入的 `workspace_path` 放在宿主 `workspacePath` 之前。
- 内核 `rust/crates/aimail-tools/src/lifecycle.rs:422` 会把 action `trim().to_lowercase()`，而适配器的分支使用未归一化的大小写。

**影响**

- 多 DSH profile 或 DSH 与 Pi/OpenClaw 共用默认 `~/.aimail` 时，MailHub 可能选中另一宿主的第一条 V2 绑定，用它的 agent system id 建流；本应属于另一宿主的邮件会进入 DSH 会话，或者被 DSH 先 ack。
- 无码 bind 会本地改写 `workspace_path`（anchor 源），但不会让网关重新登记 anchor；同一 AgentSystemId 的后续拉取会因 anchor mismatch 持续 403，整个组的邮件停收。
- 任意会话可 pause/unbind 另一个已知地址；结合提示注入可让管理员邮箱停收。
- openclaw/pi 允许模型用 snake_case `workspace_path` 覆盖宿主注入的 anchor；此外适配器对 `action` 的大小写判断与内核的归一化不一致，入口校验不严时可绕过 anchor 注入，导致网关登记的 anchor 与宿主实际工作区不一致。

**修复**

- MailHub 的 group 归属必须由本宿主/本 profile 的持久 selector 决定，或把 host/profile 信息写入绑定并在扫描时过滤；不得用“全局第一条 V2 绑定”的 agent_system_id。
- 无码 bind 只允许在初次绑定时写入 workspace，已有绑定必须要求重新激活；与 `move` 和 `pinWorkspaceToBinding` 保持一致。
- 生命周期操作传入调用者身份（DSH session/workspace、OpenClaw agent、Pi agent），只允许操作自己持有的地址；跨地址操作需显式管理员批准。
- 适配器统一先归一化 action；bind 时强制删除模型可传的 `workspace_path` 并以宿主 anchor 为准。

### H-10 TS board 资源发布按 mtime 覆盖用户的个性化 role prompt

**位置**

- `tssdk/packages/agent-aimail/src/com/release-resources.ts:71-99`：目标存在且 `dstM < srcM` 时直接 `copyFileSync`。
- `tssdk/packages/agent-aimail/test/core/release-resources.test.ts:55-63`：只测试“用户文件 mtime 更新（未来时间）时不被覆盖”，没有测试“SDK 升级后源文件比用户修改更新”。
- 对照实现：`pysdk/aimail/com/_resources_release.py:116-170` 用内容哈希 manifest，按内容判断是否用户已个性化。

**影响**

- 用户修改过 `~/.aimail/systems/<sid>/board/role_prompt/*.md` 后，安装新 SDK/插件时源文件 mtime 通常更新，升级会静默覆盖用户 prompt，改变 Agent 身份/角色行为并丢失用户内容。
- 文件内容/哈希没有 manifest，无法判断“编辑过的用户文件”；现有测试只覆盖了相反方向。
- 这是升级时的数据丢失，应在发布前修复。

**修复**

- 与 Python 实现对齐：发布 manifest 记录上次发布哈希；目标哈希等于记录值时可升级，目标哈希不同则视为用户修改并保留（或备份后提示）。
- 至少不要用源 mtime 作为“覆盖用户文件”的唯一条件；增加源新于用户编辑的测试。

### H-11 当前 L0 测试已经失败；CI path filter 又不覆盖 `pysdk/**` 和 `resources/**`

**位置**

- `tests/L0/pysdk/test_wheel_layout.py:158-176`：断言 `git ls-files pysdk/aimail/resources` 为空。
- 当前 `pysdk/aimail/resources/` 有 10 个生成副本文件被 git 跟踪（`git ls-files` 实测）。
- `.gitignore:23-27` 只忽略 `/pysdk/resources/`，没有覆盖实际路径 `/pysdk/aimail/resources/`。
- `.github/workflows/gate.yml:25-44` 的 push/pull_request paths 列出不存在的 `python/**`，没有 `pysdk/**`、`resources/**`。
- `pyproject.toml:66-71` 的注释仍称该副本“gitignored on purpose”。

**实测**

```
PYTHONPATH=$PWD/pysdk python3 -m pytest tests/L0/pysdk/test_wheel_layout.py -q
1 failed, 4 passed
# 失败点：pysdk/aimail/resources/ is committed; ... must stay generated
```

定向 Rust 测试则通过：`aimail-protocol` 39、`aimail-engine` 39、封套向量 1、`aimail-store` 83。

**影响**

- 当前树不能通过 L0；任何声称“门禁绿”的发布证据都不适用于这棵树。
- 仅改 `pysdk/**`（Python SDK 的全部源码）或 `resources/**`（npm/wheel 的内置技能与角色模板）不会触发 CI，导致这类回归在合并前完全没有门禁；本次 staged-resource 失败正是该缺口的直接证据。
- 两份资源形成第二事实源，未来只更新仓库根 `resources/` 时可能把旧副本打进 wheel。

**修复**

- 从索引删除 `pysdk/aimail/resources/`，把 `.gitignore` 改为同时覆盖该路径，并在构建前/打包时生成（同时更新 sdist 的生成步骤）。
- gate.yml 的 paths 改为 `pysdk/**`，加入 `resources/**`、`.github/workflows/publish.yml` 及所有发布输入；最好改为 `paths-ignore` 白名单或列出完整依赖图。
- 修改后让 L0 在当前 HEAD 重新跑通，并把结果作为后续发布前提。

## 3. Medium 级发现

### M-01 同一 chunk 内的多个 SSE 事件只消费第一个；401/403 拉取被当作普通断线

**位置**

- `rust/crates/aimail-transport/src/sse.rs:51-65` 返回本次 chunk 的全部事件。
- `rust/crates/aimail-transport/src/service.rs:2367-2387` 遍历事件并立即 `return`；后续事件已从 `SseReader` 缓冲删除。
- `rust/crates/aimail-transport/src/service.rs:2324-2349` 只把状态/内容类型拼成 `reason`；`:1739-1743` 一律映射为 `StreamDropped`。
- `pull_machine.rs` 的 `stream_lost` 不区分认证失败与网络失败（`service.rs` 的契约说明在 `docs/aimail-host-sse-contract-v2.md:576-588`）。

**影响**

- 一次 TCP 读取中若包含多个事件（多封 mail、ping+mail），除首个外的事件会丢失；虽然网关 pending 未 ack 时可能下一轮/轮转补回，但依赖流轮转的补回会把投递延迟到分钟级，失去实时性。
- 401/403（密钥失效、anchor 被拒）按临时故障退避重连，`mode=stream` 下可能永久重试，没有“需要重新激活”的可见信号；这会掩盖真正需要修复的问题。

**修复**

- `HttpLink` 增加待消费事件队列（`VecDeque`），或让 `SseReader::feed` 每次只返回一个事件；ping 不得遮蔽同一批中的 mail。
- 保留 HTTP 状态/认证类别到 `StreamAnswer`/`Event`，对 401/403 进入 auth-fatal/anchor-refused 分支并写入可见日志/状态。

### M-02 验证 verdict 没有进入宿主 payload；生产 ServiceConfig 的 `system_id` 为空，导致 per-address trust policy 与拒绝副本路径失效

**位置**

- `rust/crates/aimail-transport/src/service.rs:684-689`（`VerifyReport` 只有 drop + audit）、`:897-910`（只消费 drop）。
- `rust/crates/aimail-transport/src/service.rs:941-...` 交付原始 payload，无 `did_verdict`。
- `tssdk/packages/agent-aimail/src/com/address-code.ts:607-622` 与 `pysdk/aimail/tools/aimail_tools.py:476-487` 的 ServiceConfig JSON 都写 `system_id: ""`（TS 更是未写该字段）。
- `rust/crates/aimail-engine/src/delivery.rs:84-112` 的 `effective_policy` 用 `self.system_id` 读取地址绑定；`:184-223` 的拒绝副本路径也依赖 `system_id`，且使用 `std::fs::create_dir_all` + `std::fs::write`（默认权限，不是 store 的 `0600`/`0700` 私有写）。

**影响**

- `AcceptWarn`/`AcceptFlag`/`Accept` 在 Agent 侧没有可区分字段；`Record` 策略中被判失败的邮件也不会显式标 `did_verdict=failed`，与 `docs/aimail-m2-trust-loop.md:93/103` 的承诺不符。
- 地址级/域级 `trust` 覆盖不会被读取，Enforce 默认值始终生效；用户无法在 binding 中为可信旧系统设置较宽的策略。
- 拒绝副本写到 `systems/<address>/did/rejected` 而不是正确的 `systems/<sid>/<address>/did/rejected`，且可能使用宽松默认权限，审计和本地隐私都不符合设计。
- 即使验证本身正确，宿主机也无法做出“已验证/降级/失败”的展示/告警决策。

**修复**

- 把 `verdict`/`reason` 写进交付 payload 和审计行（必要时向搜索/摘要透传）。
- ServiceConfig 必须带真实 `system_id`（或让 verifier 扫描绑定按 email 解析），使 policy/拒绝路径可用；拒绝副本统一走 `aimail_store::Store::write_rejected` 的 0600/0700 实现。
- 增加 per-address trust policy 注入、Record 模式、拒绝副本路径与权限的端到端测试。

### M-03 测试证据中提交了管理根密钥、system key、DB 和明文 API key，违反“No credentials”规则

**位置**

- `tests/evidence/README.md:25-29`：“No credentials” 规则。
- `tests/evidence/l2/m2-20261214/*/lease/gw/storage/aimail.db.admin_key` 与 `system-*.system.key`：当前树中共 10 个被跟踪的 64 位十六进制密钥文件。
- `tests/evidence/l2/m2-20261214/*/lease/binding.json`：4 个文件含 64 位明文 `api_key`。
- 同证据目录还被跟踪了 5 组 `aimail.db/-wal/-shm` 和 60 个 `.log`。

**影响**

- 仓库当前内容和 git 历史均包含本应不公开的密钥材料；虽然这些是 `test.local` 本地 fixture，不能直接证明真实生产泄露，但违反仓库自定规则，并可能影响未来复用的管理密钥。
- 若 evidence 被当作可分享数据（CI artifact、审计材料），任何读取者都能解密相应 SQLCipher DB 或调用该 fixture 管理面。

**修复**

- 立即把相关密钥视为已泄露并轮换（即使只确认用于 fixture，也建议按泄露流程处理并在变更记录中说明）。
- 清理当前树并从 git 历史清除这些文件（`git filter-repo`/BFG），将 evidence 改为脱敏摘要/哈希或 CI artifact；禁止提交密钥/DB/WAL/日志。
- 在 L0 增加 secret scanning（gitleaks/trufflehog 等），并让 `.gitignore` 覆盖 `*.key`、`*.admin_key`、`*.db*`、`*.log`。

### M-04 发布流水线：PyPI 不等待 npm 成功、pytest 步骤名与实际命令不符、平台包顺序/版本门禁不完整、Actions 未固定 SHA

**位置**

- `.github/workflows/publish.yml:497-503`：`pypi` 的 `needs` 只有 `gate, version, pypi-build`；同一文件 `:262-266` 的 `npm` 是独立 job。若 npm 失败，PyPI 仍可能发布，形成半发布。
- `.github/workflows/publish.yml:427-445`：`pypi-build` 步骤名是“pytest + pyflakes”，实际只执行 `pyflakes` + `py_compile`；pytest 已在 bump 前的 `gate` 中跑过，但 bump commit 不再跑完整 Python 测试。
- `.github/workflows/publish.yml:270-373`：四个平台包 + 主包并行；主包由 linux leg 先发布，平台包由其他 leg 并行；`check-version-consistency.sh:81` 只检查 `agent-aimail`，不检查四个平台包的版本/`optionalDependencies`。
- `.github/workflows/publish.yml:310`、`:454`、`:660`、`:552`、`:663` 与 `gate.yml:95/133`、`l3-matrix.yml:163` 使用 `dtolnay/rust-toolchain@master`、`Swatinem/rust-cache@v2`、`pypa/gh-action-pypi-publish@release/v1` 等可变 ref。

**影响**

- npm 失败但 PyPI 成功、或某个平台包失败但主包已发布，会破坏发布批次的一致性；用户安装时可能缺 native addon。
- 发布 job 持有 `id-token: write`/`contents: write`，可变 action ref 被上游移动/攻陷时可直接发布恶意包。
- “Python 发布门禁”的描述与实际覆盖范围不一致，增加人为误判风险。

**修复**

- 在发布前增加独立同步/校验 job，确认主包、四个平台包版本与 registry 状态；平台包全部成功后再发主包；PyPI 发布依赖 npm 的成功（或明确改为独立发布并以不同策略处理）。
- pypi-build 真正执行 `pytest`，或在 bump 后重新运行 gate；不要靠步骤名表达已有测试。
- 所有第三方 Actions 固定到完整 commit SHA，开启 Dependabot；发布 job 权限按最小化原则缩小。

### M-05 许可证声明冲突，npm 包也不携带许可证文本

**位置**

- 根 `COPYING` 是 GNU GPL v3。
- `pyproject.toml:16/22`：`GPL-3.0-or-later`。
- `rust/Cargo.toml:28`：`Apache-2.0`。
- `tssdk/packages/agent-aimail/package.json:147`：`MIT`；`files` 列表（同文件约 `:87-94`）未包含 COPYING/LICENSE。
- 四个平台包 `package.json:5` 使用 `GPL-3.0-or-later`；`aimail-desktop-plugin/package.json:18` 使用 `MIT`。
- `docs/aimail-core-rust-design.md:1207` 自身写明本仓为 GPL-3.0-or-later。

**影响**

- 同一仓库/同一发布物出现 GPL、Apache、MIT 三种许可声明；npm 主包与 GPL 原生平台包构成组合分发时，MIT 元数据与实际许可证不一致，且用户拿不到许可文本。
- 下游再分发/合规扫描会报冲突；这部分风险会随已发布 npm 包持续存在。

**修复**

- 确定并统一唯一许可策略；若维持仓库 GPLv3，则 npm 主包/desktop 包改为 `GPL-3.0-or-later`，所有发布包携带 `COPYING`/`LICENSE`；Rust crates 若单独采用 Apache 需在仓库内提供明确 SPDX/NOTICE/范围说明。
- 在 CI 增加 license metadata 与许可证文本打包检查。

## 4. Low 级与加固建议

### L-01 README 承诺的“自动格式转换”当前没有生效路径

**状态（2026-12-19）已修（文档对齐）**：README/README_zh 已改为“文本附件 Markdown 副本 + 原文件保留”，明确 Office/HTML 转换未接入；未新增转换器。

- `README.md:41-42` 宣称 docx/xlsx/html/htm 会自动转换为 Markdown；`rust/crates/aimail-preprocess/src/attachments.rs:83-97` 的 `converted_markdown` 是返回 `None` 的占位；`pyproject.toml:38-43` 注释也明确“当前部署不会获得 markitdown，转换静默不发生”。`tssdk/.../doc-convert.ts` 没有接入主机预处理路径。
- 建议：要么实现并接入转换，要么修改 README 与产品说明，避免“读取可直接读”的承诺与实际行为不一致。

### L-02 TS 会话/系统日志使用默认权限创建

**状态（2026-12-19）已修**：两个日志写入路径使用 0700 直接父目录 + 0600 文件（并收紧已有宽松模式），保留追加语义与失败非致命；POSIX 回归测试已补。

- `tssdk/packages/agent-aimail/src/com/log.ts:54-76` 的 `appendSystemLog`/`appendLog` 直接 `mkdir` + `appendFile`，未设置 `0600`/`0700`；若日志先由 TS 创建，后续内核 `append` 也不会收紧权限。
- 日志包含邮件主题、地址、message id、workspace 等元数据；在多用户主机/父目录可遍历时可能泄露。建议复用内核私有写接口或至少 `open(..., 0o600)` + `fchmod`。

### L-03 脚本与测试可移植性遗留

**状态（2026-12-19）已修/已核实**：`tssdk/package.json` 的 publish 路径、`publish-npm.sh` usage 和 `check-version-consistency.sh` 的 Bash 3.2 兼容性在先前修复中已落地；2026-12-19 复核语法通过。

- `tssdk/package.json:14` 的本地 `publish` 脚本指向不存在的 `../scripts/publish-npm.sh`（脚本已移到仓库根），`publish-npm.sh:24` 的 usage 还列着已删除的包名。
- `check-version-consistency.sh:136` 使用 Bash 4 关联数组，macOS 自带 Bash 3.2 上会在打印 PASS 后以 `declare: -A: invalid option` 失败；CI 的 Ubuntu Bash 不受影响，但本地发布检查不可用。
- 建议同步修正脚本路径和 usage；把 check-version 脚本用更兼容的数组实现或明确要求 Bash ≥ 4。

### L-04 建议进一步做的健壮性加固（未单独计级）

**状态（2026-12-19）已按临时阈值处理**：时间窗口溢出与 verifier/status lookup URL 注入已加固；kernel 新增临时默认 HTTP 响应 64 MiB、SSE 帧 16 MiB、入站附件 20 MiB（`aimail-transport::limits`），覆盖 direct HTTP、H-07 broker、SSE 与附件下载，产品可后续修订。网关侧默认仍为 `connect_snapshot_bytes=32 KiB`（批处理预算，不是硬帧上限）、`attachment_max_size=20 MiB`、`attachment_max_attachments=5`、`smtp.max_message_size=10 MiB`。历史路径清理只剩 `tests/L0/run.sh` 的解释性注释（非阻塞）。

- `rust/crates/aimail-transport/src/http.rs` 的 `.bytes()` 与 `SseReader` 缓冲没有上限，恶意/故障网关或超大附件可造成内存占用；建议为 HTTP 响应、SSE 帧、附件下载设置硬上限。
- `rust/crates/aimail-engine/src/verify.rs:235` 的 `delta.abs()` 在极端 `i64` 时间值下存在溢出/调试构建 panic 风险；建议用 `checked_sub`/`abs_diff` 并把异常时间视为 `timestamp_out_of_window`。
- `HttpDidVerifier::anchor`/`sender_is_sendable` 等将签名头/发件地址直接拼进 URL path，未做 URL 编码；建议对 path segment 做编码并限制只允许预期字符。
- `tests/L0/run.sh` 的 `python/**` 历史路径说明、`docs` 中仍保留的已退役 CLI 路径，会继续污染审计/维护；建议在版本固定时统一清理。

## 5. 已验证的正面控制

为避免只呈现缺陷，以下控制经代码阅读和定向测试确认是存在的：

- **密码学原语实现独立且较谨慎**：X25519/HKDF/XChaCha20-Poly1305 使用独立域分离字符串、fresh nonce、低阶共享密钥检查；Ed25519 验签与 DID 解析委托给 `did-sdk`；内/外层 `body hash`、recipient hash、锚 preimage 均为本地重算，未信任网关提供的哈希。
- **本地密钥/绑定写入**：`aimail-store` 的 `put_key`、`write_binding`、`write_rejected` 使用 0600/0700、临时文件+rename；client backup 有密码派生、AEAD 和路径安全检查。
- **ack 纪律**：`PullService::feed()` 只在 host 接受时把 delivery 放入 acked；skip 不 ack；host 抛异常/拒绝时邮件保持 pending。普通宿主循环遵循“先 feed 后下一轮 advance”的节奏。
- **部分跨语言一致性测试**：存在 binding 字节等价、工具规范单源、DTO/JSON 形状、SSE/拉取状态机等测试；本次对 `aimail-protocol`、`aimail-engine`、封套向量、`aimail-store` 的 162 个 Rust 测试全部通过。
- **G8 attestation 原语**：`verify_attested_anchor` 及 nonce/signer 校验代码存在，问题在生产配置/调用路径未启用，而非原语完全缺失。

## 6. 审计执行记录

```text
HEAD: d1795b962f8503f2124b45c3daca11894725dcee
工作区: 3 个未提交文档变更（本次未修改源码）

cargo test --locked -p aimail-protocol -p aimail-engine -p aimail-store
  aimail-engine: 39 passed
  aimail-protocol: 39 passed
  sealed_vectors: 1 passed
  aimail-store: 83 passed
  全部 0 failed

PYTHONPATH=$PWD/pysdk python3 -m pytest tests/L0/pysdk/test_wheel_layout.py -q
  1 failed, 4 passed
  失败: pysdk/aimail/resources/ is committed; ... must stay generated

bash check-version-consistency.sh
  [L1] PASS 后，在 macOS Bash 3.2 上因 declare -A 失败（退出码非 0）
```

未运行项：

- 完整 L0（需要全部 Python/TS/Rust/平台矩阵，本次只运行核心子集和一个定向失败用例）。
- 真实网关/真实宿主安装、真机 PI-Desktop、SMTP/MIME 外部投递、真实 LLM。
- `aimail-gateway` 仓库、链节点、chain-owner 的实现。

## 7. 建议的修复闭环

| 优先级 | 修复项 | 验收证据 |
|---|---|---|
| P0 | H-01、H-02、H-03 | 用恶意网关 fixture 证明：篡改 `body` 不得交付；被拒邮件不进入 `mail/`/FTS；伪造/未 attestation 的锚与 KeyEncryption 公钥不能通过 |
| P0 | H-06、H-04、H-05 | 绝对/`../`/symlink 附件路径、`system_id` 穿越、`body_signed` 封套附件、`Message-ID=..` 全部有负例且不越界；临时明文生命周期可证明清理 |
| P0 | H-07、H-08、H-09 | 真实/契约网关下的 PI-Desktop 拉取 ack 测试；多 profile Hermes/DeerFlow/DSH 双地址隔离测试；paused/unbind 不投递 |
| P1 | H-10、H-11、M-04 | L0 在当前 HEAD 全绿；修改 pysdk/resources 会触发 CI；资源升级不覆盖用户文件；npm/PyPI 发布依赖与平台包顺序有测试 |
| P1 | M-01、M-02、M-05 | SSE 多事件队列测试；401/403 可见状态测试；trust policy 与拒绝副本路径/权限测试；许可证元数据检查 |
| P2 | M-03、L-01~L-03 | 历史密钥清理/扫描门禁、文档与实现对齐、脚本可移植性 |

---

**审计结论：** 代码库在密码学实现、数据布局和跨语言一致性方面投入很大，且基础 Rust 测试稳定；但当前版本的端到端信任闭环、宿主多租户隔离和发布门禁都存在实质性缺口。建议按上表先修复 P0 项、恢复 L0 绿门禁后再继续发版；在此之前，不应把当前仓库版本作为“服务商无法读取/伪造邮件”的生产承诺版本。
