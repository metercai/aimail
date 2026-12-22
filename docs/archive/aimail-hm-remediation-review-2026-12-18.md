# AIMail H/M 修复方案与变更评审

- 日期：2026-12-18
- 基线：审计报告 [aimail-code-audit-2026-12-18.md](./aimail-code-audit-2026-12-18.md)，审计候选 HEAD `d1795b96` 加当时的未提交文档
- 范围：审计 **H-01～H-11、M-01～M-05**；L-01～L-04 的后续状态见审计报告与[剩余未决事项](./aimail-remaining-items-2026-12-19.md)
- 结论：H/M 项均已完成代码修复并加入回归测试；owner 2026-12-18/19 的 H-03/H-05/M-03/H-09/adapter baseline/NOTICE 决策已落地。通用标识符/消息 ID/地址目录、binding admission verdict、H-10 资源发布已下沉 kernel（ABI 1.25/1.26/1.27）；H-07 方案 A 已实现（ABI 1.28），PI-Desktop 收信恢复；H-03 发版编译常量与发布检查已就绪，chain-owner 未定版时生产常量可留空并回退当前测试根（只警告、不阻断）。当前工作区 **L0 全绿**（`bash tests/L0/run.sh` → `[L0] PASS — all gates green`）。

> H-07 已按 owner 选择的方案 A 实现：PI-Desktop 不再运行自定义 `GET pending`/`POST ack` 循环；内核新增 poll-only broker 传输（`BrokerPullService` + ThreadsafeFunction），插件只通过 `pi.net.fetch` 移动一次 HTTP 请求并返回宿主投递 verdict。旧 `PullService`/`PullRegistry`/HTTP 行为保持不变。详见 [H-07 方案与实现](./aimail-h-07-desktop-fix-proposal.md) 和 [DSH MailHub 核验](./aimail-dsh-mailhub-parity-2026-12-18.md)。

> 2026-12-19 H-09 澄清（已落地）：一个 canonical workspace 至多承载一个 active mailbox binding。第二个 bind / restore / re-activation 在消费 activation code 前被拒绝（`WORKSPACE_IN_USE`；路径无法 canonicalize 时为 `WORKSPACE_UNVERIFIABLE`）；paused 仍占用，archived/unbound 不再占用，同地址自身不冲突。kernel 生命周期与绑定层强制执行，DSH 宿主在 preflight/activation 前检查，OpenClaw 走同一 kernel 生命周期。

> 2026-12-19 L 级续作：L-01 README 对齐、L-02 私有日志权限、L-03 脚本可移植性复核已关闭；L-04 时间窗口溢出与 verifier/status URL 注入已加固。kernel 已补临时大小上限：HTTP 响应 64 MiB、SSE 帧 16 MiB、入站附件 20 MiB；产品可据[剩余未决事项](./aimail-remaining-items-2026-12-19.md)修订。

## 1. 状态总表

| 编号 | 状态 | 一句话结果 |
|---|---|---|
| H-01 | 已修 | 验签后以已签正文替换 `payload.body`；展示/索引同源 |
| H-02 | 已修 | 验证通过前不写 `mail/`、meta、快照、FTS；附件字节只在内存 |
| H-03 | 已修 | kernel 编译 chain-owner attestation root（生产未定版时用当前测试根 fallback；env/config 可覆盖，activation response 不写 pin）；发件 KeyEncryption 必须通过 attestation |
| H-04 | 已修 | 移除系统临时目录明文附件；封套解密只在内存 |
| H-05 | 已修 | `system_id`/client id/email/Message-ID 规则入 kernel FFI；路径 containment 保留在宿主；gateway_url 不做 allowlist（owner 接受风险） |
| H-06 | 已修 | 附件只允许 workspace root 内普通文件，拒绝越界与 symlink |
| H-07 | 已修 | 方案 A：独立 poll-only broker `BrokerPullService` + TSFN；PI-Desktop 恢复收信，校验/路由/ack 仍在内核 |
| H-08 | 已修 | Python 多 profile/多地址/Thread/MCP 身份隔离，无映射 fail-closed |
| H-09 | 已修 | DSH 按 host/workspace 校验生命周期；OpenClaw 按 host-computed workspace anchor 约束；pi 保持 ASID-only；2026-12-19 起一个 canonical workspace 至多一个 active mailbox binding（kernel 生命周期/绑定层 + DSH/OpenClaw 宿主） |
| H-10 | 已修 | board 资源内容哈希 manifest 算法下沉 kernel（ABI 1.27）；用户修改不覆盖 |
| H-11 | 已修 | tracked resources 移除；构建/打包 staged 资源；CI paths 修正；L0 绿 |
| M-01 | 已修 | SSE 多事件队列；401/403 进入 auth-fatal/可见日志 |
| M-02 | 已修 | `did_verdict`/`did_reason` 进 payload；拒绝副本走 Store 私有写 |
| M-03 | 当前树已清理；历史按决策保留 | 删证据密钥/DB/log、脱敏 api_key、secret scan；owner 选 A：轮换/撤销后保留历史，不做本轮重写 |
| M-04 | 已修 | 发布顺序与依赖、bump 后重跑完整 gate、版本门禁、Actions SHA 固定 |
| M-05 | 已修 | 统一 Apache-2.0 + 最小 NOTICE（did-sdk）；LICENSE/NOTICE 随 wheel、sdist、npm、plugin 分发 |

## 2. 入站信任链（H-01 / H-02 / H-04 / M-01 / M-02）

### H-01 + H-02：先验证，再展示、落盘、索引

- `Envelope` 新增 `attachment_bytes`，封套附件以字节进入内存，不再写系统临时目录；`HttpDidVerifier::open_sealed` 以纯内存方式解密并清掉临时路径。
- `VerifyReport` 新增 `verdict`、`reason`、`signed_body`。`PullService::prepare` 只准备/下载到内存，`advance` 顺序改为：**解开封套 → DID 验签 → 写 verdict/已签正文 → enrich → route → commit → deliver**。
- 验证失败、封套失败、路由 skip 都在 `commit` 之前返回；不写附件、meta、snapshot、FTS。拒绝仍按 N33 产生审计副本，但副本由 `Store::write_rejected` 在 `did/rejected/` 以 `0600`/目录 `0700` 写，文件名经 `sanitize_message_id`。
- `payload.body` 与 FTS/snapshot 只消费验证器给出的 `signed_body`；`did_verdict`/`did_reason` 随 payload 交付宿主。
- 回归：
  - `a_verifier_drop_never_persists_attachments_or_mail_index`
  - `a_verified_delivery_uses_the_signed_body_for_payload_and_index`
  - 附加的“拒绝验证不落盘”与“同封信 signed body 覆盖”服务测试
- 边界说明：附件字节必须在验签前下载到内存，因为签名覆盖附件哈希；本次保证的是**验证前不落盘、不污染本地状态**。验证失败后进程外不可见。

### H-04：临时目录与权限

- 不再创建 `aimail-sealed-*` 系统临时文件；封套打开使用内存字节。
- 验签成功后的落盘统一走内核 Store：目录 `0700`、文件 `0600`、临时文件+rename；`AIMAIL_STORE=sealed` 只写密文和密文附件。
- 应用层拒绝副本、待处理状态等均复用私有写接口，而不是 `std::fs::write` 默认权限。

### M-01 + M-02：SSE、认证终态与拒绝副本

- `HttpLink` 增加待消费 SSE 事件队列：同一 TCP chunk 的 ping + 多封 mail 不会丢后续事件；流轮换后仍能消费已解析事件。
- `ProbeAnswer`/`StreamAnswer` 的 `Refused` 携带 HTTP `status`；`pull_machine` 对 401/403 分别以 `auth-fatal`/`anchor-refused` 终止，不再进入无限退避。服务把它们写入可见 `lines`（probe/stream auth refused）。
- 回归：`ping_and_mail_in_one_chunk_both_survive_the_read`、`an_auth_failure_stops_the_loop_for_the_whole_group`、`a_stream_403_stops_the_group_instead_of_backing_off`。
- 拒绝副本：`Store::write_rejected` 使用私有目录权限；`sanitize_message_id` 对空/`<>` 保持空，对 `.`/`..`/纯点串返回 `unnamed`，写路径不会跳层。测试覆盖 `write_rejected("../../etc/passwd")` 仍落在 `did/rejected` 下。

## 3. Attestation 与密钥（H-03）

### 入站/拉取

- **owner 2026-12-19 决策：信任根编译在 SDK 二进制内**（仿 advanced standalone license 的“内置 root + 部署/测试 override”模式）。`aimail-transport::attestation` 的编译默认是 `PRODUCTION_ATTESTATION_TRUST_ROOT`（发版注入）；为空时回退到 `DEVELOPMENT_ATTESTATION_TRUST_ROOT`（当前 chain-owner fixture `did:key:z6MktULudTtAsAhRegYPiZ6631RV3viv12qd4GQF8z1xB22S`）；显式 pin > 非空 `AIMAIL_ATTESTATION_TRUST_ROOT` > 编译默认。
- **发版注入机制**：`python3 attestation-root.py set <production-did:key>` 更新源码常量并校验 Ed25519 格式；`check-release` 对空值/当前测试根**只警告并继续**，对显式非法 did:key 失败。`publish.yml` 的 `version` job 在 bump/tag 前运行它。chain-owner 尚未定版，当前生产常量留空，发布物使用测试根 `did:key:z6MktULudTtAsAhRegYPiZ6631RV3viv12qd4GQF8z1xB22S`；定版后设置常量并可用 `--strict` 做硬校验。
- `ServiceConfig` 的 JSON 入口仍解析 `attestation_trust_root`；`HttpDidVerifier`/`from_service_config` 与 Node/Python Send FFI 使用上述 effective root。显式 invalid pin 不会被静默替换；per-source `anchor_source_trust_roots` 仍按网关源解析，不套用默认根。`PullService` 不再有“无 pin”的启动 warning 路径。
- `attestation_trust_root` 是 chain-owner/attestation signer 的公钥 pin，不是网关生成的密钥；网关只代理 attested anchor。SDK 的 `verify_attested_anchor` 校验 `proof.signer == pin` 与签名。**activation response 不得成为 pin 的来源**：`bind_address` 不把激活响应的 `attestation_trust_root` 写入 binding；`test_bind_does_not_let_the_activation_response_choose_the_attestation_pin` 保留。
- 回归：`attestation.rs` 覆盖开发根的精确 did:key、生产常量优先/空白回退、生产常量若存在必须是合法 Ed25519 did:key、显式/env/default 优先级；`attestation-root.py` 有 set、空常量警告放行、`--strict` 失败、set 拒绝 fixture 的 Python 回归；engine 测试默认 pin、env override、explicit wins、per-source map 不默认；Python/TS H-03 定向；Node/Python core smoke ABI 1.28。

### 发件 KeyEncryption

- `sealed_recipient` 选 KeyEncryption key 后额外 GET `/api/v1/did/anchor/{kid}?nonce=…`，校验 attestation 的 signer/nonce/anchor、active/valid、subject 与公钥一致、payload hash；Python/Node FFI 现在始终传入 effective root（编译默认/环境/显式配置），只有绕过 FFI 直接以 `None` 调用 `tools::send` 的路径保留 `kem_no_key`，不再把网关返回的公钥当信任源。
- `Send` 新增 `attestation_trust_root`；Python/Node FFI 现在解析 effective root（环境变量或编译默认），TS/Python 工具仍把显式配置同步到该环境变量。
- 回归：`a_remote_sealed_key_without_a_pinned_attestation_is_refused`（tools）、`attestation-trust-root.test.ts`（TS）、Python `test_identity_isolation_h08_h05.py` 中的 pin 用例。

### 生产必填与测试配置

- 生产构建默认使用编译 `PRODUCTION_ATTESTATION_TRUST_ROOT`；开发/测试构建在空闲时使用 fixture fallback。部署使用不同 chain-owner signer 时设置 binding/system gateway config 或 `AIMAIL_ATTESTATION_TRUST_ROOT` 覆盖。缺失 pin 不再意味着信任网关；无直接 pin 时由编译 root 校验。
- L2 `lib/m3.sh`/`lib/m3_stages.sh`、L3 `lib/m3-fixture.sh` 以及 DSH/Pi/OpenClaw/Hermes/DeerFlow 启动命令已把 fixture 的 chain-owner trust root 传入宿主；跨容器处使用 `docker run -e`/`docker exec -e`。
- 剩余风险：`AIMAIL_ATTESTATION_TRUST_ROOT` 是进程级变量。多 profile 使用不同 chain-owner 时，native 发信可能与当前 ServiceConfig 的 pin 不一致；建议后续把 trust root 也作为 Send 的显式参数，或保证同一宿主只有一个 chain-owner。该风险已在评审项中保留。

## 4. 路径、标识与附件（H-04 / H-05 / H-06）

### H-05：外部字符串进入路径前必须校验

- Rust：`aimail-ident` 现在是 `system_id`、client reference、email、address 目录名与 Message-ID sanitize 的单一规则源；`BindingFile::valid_system_id`、`BindingFile::dir_name`、`aimail-client::bind::valid_email` 全部委托它。system id 不再 trim，拒绝 `..`、首字符非字母数字；email 采用 TS dot-atom/DNS-label/长度规则。
- Python：`_is_safe_system_id`、`_is_safe_email`、`_is_safe_client_ref`、`_clean_agent_dir_name`、`_sanitize_message_id` 走新 FFI（`_sanitize_message_id` 空串保持空、纯点串为 `unnamed`）；路径 containment 仍由 `_assert_contained` 承担。
- TS：`com/identifiers.ts` 与 `sanitizeMessageId`/`cleanAddr` 改为调用 kernel FFI；`assertPathWithin` 的 realpath containment 仍留在宿主。新增 `test/core/meta.test.ts` 的空串/纯点串覆盖。
- Provider/activation 行为：`saveAgentConfig`/`save_agent_config` 校验 `agent_system_id`、`system_id`、email；activation response 的不安全值在落 binding 前失败。V2 的 `did_api` 现与 `did_mail` 一样是 admission 必填字段（TS/Python/Rust 三方一致）。
- 回归：`aimail-ident` 的 canonical identifier/email/dir 单测与 store containment/点串测试；Python `test_identity_isolation_h08_h05.py`、`test_binding_provenance.py`；TS `identifiers-containment.test.ts`、`meta.test.ts`；Python/Node core smoke 断言 ABI 1.25 的新导出；新增 `test_m2_bind.py::test_bind_refuses_an_unsafe_system_id_from_the_gateway` 证明恶意 `../../escape` 不产生 systems 目录/越界目录。
- 剩余：审计 H-05 还建议“首次绑定不接受任意模型提供的 gateway_url 或要求可信列表”；owner 2026-12-18 决定不做可信清单，按“prompt 由用户手输、gateway_url 视为用户确认”接受该风险。如后续引入预置检测，另立项处理。

### Binding admission：三方策略归一（baseline B）

- 复核发现 Python reconcile 的 `iter_active(include_paused=True)` 只查 V2/`did_mail`/ASID，能绕过 provenance 与 gateway-refusal；TS 已有检查。现由 kernel `BindingDoc::groupable`（V2 + `did_mail` + `did_api` + ASID + not refused + provenance，忽略 paused）与 `armable`（再加 paused）统一：Rust `BindingFile::active(include_paused=true)`/`groupable`、Python `iter_active`/`is_groupable`/`is_armable`、TS `v2Pool` 对齐。
- `did_api` 纳入 V2 必填字段（三语）；`aimail-engine::reconcile` 中陈旧的 `api_key` has-key 检查改为 DID keys。
- `fresh_target`/`freshDeliveryTarget` 对 gateway-refused 或未 proven 的 V2 返回 skip `unproven`（Python 之前缺失）；Python 保留 gateway-mismatch 检查，TS 仍依赖内核路由层，其既有差异不在本轮扩大。
- ABI 1.26 新增 `binding_verdict_json`，统一 scope/provenance/groupable/armable verdict；refused 集合与拒绝日志文案仍由宿主持有。回归：Rust binding tests、Python `test_binding_provenance.py`/`test_v2_binding_and_identity.py`、TS `binding-provenance.test.ts`/`poll-entry.test.ts`。

### H-06：附件根与 symlink

- `resolve_attachments` 要求根目录内普通文件；绝对/相对路径都先 `canonicalize` 再 `starts_with(root)`；拒绝逃逸 symlink，扫描命名附件时跳过 symlink；附件根不再包含 `$HOME`/`AIMAIL_HOME`。
- TS：`workspaceRoots(cfg)` 只使用绑定的 workspace，缺省 cwd；Python：cwd + 当前 config workspace，过滤 home 与 AIMAIL_HOME 子树。
- 回归：`an_absolute_path_outside_the_workspace_root_is_refused`、`a_symlink_inside_the_workspace_is_not_an_attachment`、TS `send-workspace-roots.test.ts`。

## 5. 宿主身份与 PI-Desktop（H-07 / H-08 / H-09）

### H-08：Python 多 profile / 多地址 / MCP

- `_load_profile_config` 优先级改为 `config_scope` > `_CONFIG_RESOLVER` > `_CONFIG_LOADER`；binding/activation 不再安装全局 loader 或身份 env。
- Hermes 使用 per-turn resolver，按 `(email, system_id)` 精确查绑定；多匹配时拒绝；工具 wrapper 用 `config_scope(cfg)`，无映射 fail-closed（仅首次无绑定 bind 例外）。
- DeerFlow 增加进程内 thread_id → cfg/email 账本；`runtime.deliver` 记录 thread，`tools._invoke` 从 ToolContext 取 thread_id，查不到映射不执行工具；映射存在时 scoped。
- MCP 忽略调用方传入的 `_agent_ctx`；`tools/call` 的 `agentId` 与连接身份不一致直接 -32000；pinned system 查询失败 RuntimeError；连接 env 身份解析后 `config_scope`，无映射 fail-closed。
- 回归：新增 `tests/L0/pysdk/test_identity_isolation_h08_h05.py` 26 项；Hermes/DeerFlow/MCP/activation/pull 定向通过。
- 剩余：DeerFlow thread 账本是进程内内存，重启后旧 thread 调用会 fail-closed 直到新投递写入（代码注释已说明）；MCP 未 pin system 时保留连接身份下的 legacy agent_id 扫描，调用方不能控制该身份。

### H-09：生命周期只允许持有者操作

- DSH：`MailHub` 改由当前 profile 的 `getAgentSystemId()` 决定分组，不取全局首条 V2；无码 `bind` 已有 binding 返回 `re-activation-required`，不再改 workspace/anchor；`pause/resume/unbind/move` 校验当前 session 的 workspace 是绑定 workspace、binding 属于当前 host AGENT_SYSTEM_ID；`findBinding` 只暴露本 host 的绑定。
- DSH 的共享入口对齐：`MailHub` 现在把已分组 members 交给 `startAgentPull({ pool })`，不再绕过共享 binding provenance / gateway-refusal / `AIMAIL_PULL` / interval / limit 设置；共享选项新增可选 `signal`、`onAuthFailure`（不改变其他宿主默认行为）。详见 [DSH MailHub 差异核验](./aimail-dsh-mailhub-parity-2026-12-18.md)。
- openclaw/pi：新增 `host-anchor.ts` 统一 action 大小写并在 bind 时删除模型提供的 workspace_path/workspacePath；新增 `host-ownership.ts` 在调用内核生命周期前按 host `agent_system_id` 校验目标 binding。OpenClaw 另按 owner 决策 A 传入 host-computed workspace，要求与目标 binding 的 `workspace_path` canonical 相等；pi 保持单地址 host 的 agent_system_id-only 校验。
- owner 2026-12-19 澄清：一个 workspace（canonical workspace path）只能有一个 active mailbox binding，因此 workspace 成为真正的 per-agent anchor，不再允许共享 workspace 的多邮箱 agent。实现：`aimail-store::binding::BindingFile::workspace_use` 统一做 canonical 比较；`aimail-tools::lifecycle` 在 Mode ①（同地址幂等）之后、archive restore 与 cloud activation 之前拒绝，`aimail-client::bind` 在绑定层再做一次 fail-closed 校验；DSH `runAddressTool` 在 preflight/activation 前做同语义宿主检查（DSH 直接调用激活原语，必须自己提前挡住，宿主错误码沿用本宿主的小写约定 `workspace_in_use`），`resolveByWorkspace` 对迁移遗留的同 workspace 多地址 fail closed；OpenClaw 走 kernel lifecycle，因此由同一守卫覆盖。空 workspace 视为未声明 anchor，不冲突；另一条 active binding 的 `workspace_path` 非空但无法 realpath 时新 bind fail closed。
- 回归：TS `mail-hub-host-isolation.test.ts`、`address-ownership.test.ts`、`host-anchor-injection.test.ts`。
- 回归（2026-12-19）：Rust `lifecycle.rs` 的 workspace 唯一性单测（第二地址拒绝且不消费 code、不同 workspace 放行、paused 仍占用、archived 不占用、canonical/symlink、同地址不冲突、空/不可解析 workspace、free archive restore）与 `aimail-client::bind` 绑定层单测；TS `dsh/address-ownership.test.ts`（宿主拒绝且无 gateway 请求/激活）、`dsh/mail-service-workspace.test.ts`（多地址 fail closed）、`hosts/workspace-unique.test.ts`（OpenClaw 经 kernel 拒绝且无 gateway 请求）。
- 剩余/迁移：同一 OpenClaw 安装中的多个 agent 仍可能共享一个 AgentSystemId，生命周期归属仍依赖 AgentSystemId + host workspace；但一个 workspace 现在只能有一个 active mailbox binding，不存在两个邮箱共用同一 workspace 的合法场景，因此不再需要 `owner_agent_id`。升级前已存在的同一 workspace 多条 active binding 不会被自动修复：新的 bind 会被拒绝，DSH `resolveByWorkspace` 对该数据 fail closed；需人工 unbind/归档其中一条（或重新激活迁移）后再使用该 workspace。DSH 的 workspace 校验未放宽，pi 为单地址 host。

### H-07：方案 A 已实现（broker pull）

- 新增 `aimail-transport::broker`：`HostHttp` seam、`BrokerLink`、`BrokerAttachments`、`BrokerProfiles`。`BrokerLink` 复用与 `HttpLink` 相同的路径/请求体/签名/应答解释，但只做 poll/ack/send；probe/SSE 永不接触宿主。`PullService`、`PullRegistry`、`HttpLink`、Python PullService 的旧接口与行为未改；HTTP 的共享请求/应答 helper 仅提为内部复用。详见 [H-07 方案 A](./aimail-h-07-desktop-fix-proposal.md)。
- 新增独立 Node 导出 `BrokerPullService`（ABI 1.28）：构造强制 `mode: poll`；内部 worker 线程运行 `PullService<BrokerLink>`，通过 ThreadsafeFunction 以 JSON 消息/请求 id 与宿主往返；`start/resolve/stop/stats`。HTTP 应答支持 base64，附件并行请求按 id 关联；`stop` 立即唤醒 pending HTTP/verdict/idle。没有直接 socket fallback。
- verifier 也通过同一 broker：`HttpDidVerifier` 可注入 `HostHttp`，anchor 读取（主源与 `anchor_sources`）、sender KeyEncryption 查询与 sealed failure receipt POST 都走该 seam；trust root/nonce/anchor/签名语义不变。没有 host 的旧 verifier 仍走原 socket 路径。
- 插件 `aimail-desktop-plugin/src/main.ts` 已恢复收信：`startDesktopBrokerPull` 管理内核 worker，`pi.net.fetch` 仅搬运一次 HTTP 请求；verified delivery 交给 `createDesktopInbox/createDesktopDelivery`，宿主接受后才回 `accepted`，拒绝/异常回 `skipped/failed`，不 ack。`tests/L2/plugin/gate-pi-desktop-plugin.sh` 与 `scripts/smoke.mjs` 已改为 broker-path 断言（401 fatal、无 session I/O、无 JS pending/ack 循环）。
- 测试：Rust `broker.rs` 14 项（poll-only、401/403、ack only after accepted、skip/failure/transport failure、attachments/profiles）；engine `broker_pull.rs` 4 项（真实 verifier/home/binding：有效签名 + broker anchor lookup 成功交付并 ack；tampered/invalid DID 不交付、N33 审计后由内核 ack；paused/unbound 不交付不 ack；host 网络腿）；Node 9 项（真实 addon 回调/stop/并行附件/有效签名与 anchor broker 路径/非 desktop 宿主隔离）。N33 语义未被 H-07 改变：被 verifier drop 的邮件不交给宿主，内核按既有规则落审计副本并 ack；paused/unbound 仍不 ack。
- 验证：插件 build/typecheck/smoke 与 L2 gate 步骤 1～5 通过；步骤 6 打包因工作树未提交被设计性拒绝。真实 PI-Desktop 宿主安装、权限/沙箱/服务守护与真实网关 L2 仍需宿主/发布环境执行。

## 6. 资源、发布、证据与许可（H-10 / H-11 / M-03 / M-04 / M-05）

### H-10：board 资源升级不覆盖用户文件

- 内容哈希 + `.aimail-resources.json` manifest 算法已下沉 `aimail_store::resources::release_dir`（ABI 1.27）；TS `release-resources.ts` 与 Python `_resources_release.py` 只保留资源根/目录映射/缺失断言与系统枚举，逐目录调用同一 kernel。目标缺失则复制；内容相同跳过并回填 baseline；等于上次发布哈希才升级；用户修改或不存在的记录不覆盖。
- 回归：kernel `resources.rs` 单测、TS `release-resources.test.ts`、Python `test_private_writes_and_release.py`（含 Python 之前未做的 baseline backfill 对齐）。

### H-11：生成资源与 L0

- `git rm -r --cached pysdk/aimail/resources`，`.gitignore` 覆盖生成资源；maturin `include` 修正为 `**/*` 并保留 staging；CI path filter 覆盖 `pysdk/**`、`resources/**`、`tssdk/**`、`rust/**`、`tests/**`、工作流与脚本。
- L0 当前通过；`test_wheel_layout` 与资源单源测试通过。

### M-03：当前树凭据清理与扫描

- 删除 85 个证据文件：system key、admin key、SQLite/WAL/SHM、60 个日志；4 个 binding.json 的明文 api_key 脱敏为 `<redacted>`；结构文件保留。
- 新增 `tests/L0/contract/check-no-secrets.py`，扫描 git 索引/未忽略文件，禁止 key/DB/log 扩展名并检测高信号密钥；`.gitignore` 覆盖 key/db/wal/log；`tests/evidence/README.md` 更新。
- **owner 决策（2026-12-18，选项 A）**：不做历史重写，保留历史并接受剩余风险；必须先轮换/撤销相关 fixture 凭据。以后如需清理历史，再协调 `git filter-repo`/强制推送窗口。当前树的删除与 secret scan 保持。

### M-04：发布门禁与供应链

- 发布顺序：平台 npm 包先发 → 主包 `npm-main` 最后发；PyPI publish 依赖 npm/npm-main 与 pypi-build；`registry-ready` 依赖全部；`plugin-release`/plugin 产物也受 gate 结果约束。
- PyPI 构建不再用步骤名冒充 pytest：bump 后由 `gate-bumped` 在 bump commit 重跑完整 L0；`pypi-build` 明确只做 pyflakes/py_compile。`bump=none` 时 gate 已判断同一 commit。
- `check-version-consistency.sh` 纳入 4 个平台包版本，校验主包 optionalDependencies 与平台包版本一致；npm 发布脚本目标改为 5 包并注明平台先于主包。
- 所有第三方 Actions 固定 40 位 SHA；本次用 `git ls-remote` 实测核对（checkout/setup-python/pnpm/setup-node/rust-cache/upload/download/gh-action-pypi-publish/cache）。`dtolnay/rust-toolchain` 无 release tag，固定为当日 `master` commit 并注明，建议后续评审跟进。
- 当前树未重新触发真实发布；发布作业的真实 registry/TLS 行为仍需要一次 dry-run 或授权窗口验证。

### M-05：统一 Apache-2.0

- 根 `COPYING` 删除，新增根 `LICENSE`（Apache-2.0）；`pyproject.toml` 的 license/license-files/classifier 与 sdist/wheel include 对齐；Rust workspace 继承 Apache-2.0；npm 5 个发布包、desktop plugin、workspace root、资源/插件 metadata 统一。
- 新增 `tests/L0/contract/check-license.py`，校验根 LICENSE、无旧许可证文件、pyproject/Rust/npm metadata、逐包 LICENSE 字节一致、资源 license metadata、maturin resources include；wheel/sdist/npm tarball 的 LICENSE 检查通过。
- Owner 选最小 NOTICE：根 `NOTICE` 只写 did-sdk（Apache-2.0）真实归属；副本纳入 `pyproject` 的 `license-files`/`sdist-include`、4 个平台 npm 包与主包 `files`、plugin 构建产物；`check-license.py`、wheel/sdist、npm tarball 与 plugin L2 检查均纳入。`docs/aimail-core-acceptance.md` 的对应项已勾选；`.github/workflows/gate.yml` 的 paths 已加入 `NOTICE`。

## 7. 门禁与测试基础设施变更（需评审）

这些不是业务功能，但改变了门禁基线/行为，必须显式评审：

1. **Adapter 大小 ratchet（owner 选 B 后，2026-12-19 接受最终值）**：先做通用逻辑下沉，再按实测收紧/更新基线：
   - 进入本轮前（安全修复后）为 py-core 6008、py-plugins 1472、ts-core 7866、ts-hosts 4801（相对审计前 HEAD 的 5774/1318/7420/4636 已是一次安全成本上调）。
   - 本轮 B 下沉：identifier/message-id/address-dir FFI（ABI 1.25）、binding admission verdict（ABI 1.26）、H-10 board 资源算法（ABI 1.27）；同时修正 did_api/groupable/fresh target 三方策略漂移。
   - 2026-12-19 H-09 唯一 workspace 约束与 H-07 broker 落地的实测为 py-core 6003、py-plugins 1472、ts-core 7859、ts-hosts 5139。相对 B 后值，ts-core +20 是 Node `BrokerPullService` 的必要类型面；ts-hosts +302 包含 H-09 唯一 workspace 的 DSH 宿主前置守卫（+66）及 H-07 PI-Desktop broker wrapper/inbox kernel-id 适配（约 +236）。
   - 续作 L-02（TS 日志私有权限）使 ts-core 再 +28；当前最终值为 py-core 6003、py-plugins 1472、ts-core 7887、ts-hosts 5139。日志目录使用 kernel `ensurePrivateDir`，文件 open/chmod 0600 的少量适配代码是这次增量；已按 owner 接受 adapter baseline 的原则写入 `tests/L0/contract/core-boundary-baseline.json`，后续仍按 only-decrease 收紧。
2. **File-ownership 逃逸口修复**：`check-file-ownership.py` 先剥离 TS 注释再找 `file-ownership-allowed:`，导致文档化的逃逸口在 TS 中不可用。已改为保留带 marker 的行；新增的测试 fixture 写 `aimail_gateway.json` 用 marker 标注为临时测试 home。
3. **Carrier/boundary marker**：H-10 的本地资源哈希/manifest 写已下沉 kernel，适配器中的旧 marker 随重复实现删除；其余带理由的 `carrier-allowed`/`boundary-allowed` 计数仍由门禁打印。
4. **macOS L0 PyO3 链接**：`tests/L0/run.sh` 在 Darwin 给 `cargo test`/`cargo build -p aimail-py` 加 `-undefined dynamic_lookup`，解决已知的本地 PyO3 测试链接失败；Linux 不受影响。
5. **TS poll-entry 测试隔离**：测试 ④～⑦ 补脚本化 `PullService`，不再因本机 38080 有无关进程返回 401 而误报“绑定被网关拒绝”。断言没有放宽。
6. **ABI additive minor**：1.25（标识符/消息 ID/地址目录）、1.26（binding verdict）、1.27（H-10 release_resource_dir）、1.28（Node broker pull 类面；没有新增 Python pyfunction，Python FFI 导出集不变）。未改枚举、工具 JSON、审计行模板或冻结的协议键名，freeze 7 面保持。

## 8. 已执行验证

- `bash tests/L0/run.sh`：**PASS — all gates green**
  - Rust：fmt/clippy/workspace test 全绿（32 个 test result 合计 595 passed，含 doctest；307 个 conformance vectors）
  - Python：346 passed（41 suites；含 `attestation-root.py` 的 4 项发版门禁回归）
  - TS：72 个测试文件逐文件独立进程通过（直接跑包内 vitest 为 72 files / 460 passed / 2 skipped）
  - contract/license/secrets/zero-bridge/file-ownership/boundary/carrier 门禁全部通过
- 插件（ABI 1.28）：`pnpm --filter @aimail/desktop-plugin build`、plugin typecheck、`scripts/smoke.mjs` 与 L2 gate 步骤 1～5 通过（smoke：kernel broker poll → 401 fatal → 无 session 读写/无 ack）。步骤 6 因工作树未提交按设计拒绝打包（`PACK FAIL: working tree has uncommitted changes…`）；提交后即可打包，H-03 `check-release` 当前只会警告使用测试根，不阻断。`dist` 同时携带 LICENSE/NOTICE。
- H-07 broker 专项：Rust `broker.rs` 14、engine `broker_pull.rs` 4、Node `broker-pull.test.ts` 9 通过；覆盖 poll-only、401/403、ack only after accepted、broker failure、附件/联系人/anchor/sender/receipt 网络腿、有效签名、tampered/invalid DID 不交付、paused/unbound 不交付且不 ack、宿主隔离。
- L2/L3 脚本已过 `bash -n`；信任根已接入 L2 宿主 `docker run -e`/`docker exec -e` 与 L3 宿主命令及 fixture。未在本机执行真实 L2/L3（需要 Docker 宿主镜像、发布版网关、真实 LLM）。
- L-04 加固：时间窗口溢出与 verifier/status URL 注入已修复并有回归；L-02 日志权限、L-01 README 对齐、L-03 脚本可移植性复核通过。kernel 临时上限为 HTTP 响应 64 MiB、SSE 帧 16 MiB、入站附件 20 MiB，并覆盖 direct HTTP、H-07 broker、SSE 与附件路径；网关默认 32 KiB 仍只是 SSE 批处理预算（非硬帧上限），附件单件 20 MiB/最多 5 个，SMTP 整封 10 MiB。
- L-04 上限回归：新增 limits 常量、HTTP 响应默认/调用方限额（含 `Content-Length` 提前拒绝与分块累加）、SSE 超限关闭、直接及 broker 的 20 MiB 附件下载拒绝，以及 verifier/status URL 编码回归；全量 Rust 测试 595。
- 发布相关：release-fix 执行过资源 staging、wheel/sdist 的 LICENSE/resources 检查、npm tarball 检查、`check-version-consistency.sh` 以及工作流 YAML 解析；本次修复后未再触发真实 GitHub Actions 发布。

## 9. 需要人类/下一轮决定的事项

1. **H-07 发布**：方案 A 已实现，插件收信不再 fail-closed，代码侧无 hold。提交工作树后运行 L2 plugin gate 第 6 步打包，并按需要走新的 plugin 版本/宿主真实网关 L2。H-03 生产常量未定版时 `check-release` 只警告并回退测试根。本机会话未提交、未触发真实 GitHub Actions 发布。
2. **M-03 历史**：owner 已接受保留历史；轮换/撤销 fixture 凭据作为后续运维动作，只有发现某凭据仍被可达系统信任时才升级为 `git filter-repo` 窗口。
3. **H-03 生产根值（非阻断、待定版）**：`PRODUCTION_ATTESTATION_TRUST_ROOT` 当前留空，发布物使用测试根 `did:key:z6MktULudTtAsAhRegYPiZ6631RV3viv12qd4GQF8z1xB22S`；`check-release` 会警告但不阻止发布。chain-owner 定版后执行 `python3 attestation-root.py set <value>` 并提交，可按需用 `check-release --strict` 改为硬校验。多 profile/多 chain-owner 的进程级 env 风险仍保留，未来可走 Send 显式参数。
4. **H-05 gateway_url**：owner 决定不做可信清单；prompt 由用户手输，`gateway_url` 视为用户确认，本项风险接受。若后续需要预置检测，按新的技术方案单独立项，不在本轮加 allowlist。
5. **H-09 OpenClaw per-agent（2026-12-19 澄清后关闭）**：owner 明确一个 workspace 只能有一个 active mailbox binding；kernel 生命周期/绑定层与 DSH/OpenClaw 宿主已在消费 activation code 前拒绝第二个地址（`WORKSPACE_IN_USE` / `WORKSPACE_UNVERIFIABLE`），不再需要 `owner_agent_id`。迁移遗留的同 workspace 多条 active binding 需人工清理，DSH 读取侧 fail closed。
6. **Adapter baseline**：owner 2026-12-19 已接受基线；L-02 后续 +28，当前为 py-core 6003、py-plugins 1472、ts-core 7887、ts-hosts 5139。该例外已记录，后续仍按 only-decrease 收紧。
7. **PI-Desktop 发布状态**：收信已恢复，H-07 代码阻塞解除；当前 manifest 仍是 0.4.0，H-03 生产常量未定版只警告并回退测试根，不阻断发布；按仓库的 bump/release 流程确定新版本与 tag（本会话没有触发发布）。

完整剩余项（含 H-07 真实宿主 L2/二进制响应能力、H-09 迁移、M-03 轮换、L-04 临时上限修订）见 [剩余未决事项](./aimail-remaining-items-2026-12-19.md)。

---

**评审建议：** 当前树可合并 H-01～H-11、M-01～M-05 的修复；H-07 方案 A 已实现并可在提交后按发布流程发布新的 plugin 版本。发布说明仍需保留 M-03 历史凭据已按决策轮换/保留的限制，以及 H-03 默认根与部署覆盖方式的说明。
