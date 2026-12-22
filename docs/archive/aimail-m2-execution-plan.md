# M2 执行计划：事实核对 → 决策 → 逐项步骤 → 证据

状态：执行计划 v2（2026-12-14，含 D-1/D-3/D-4/D-5/D-6 裁决）。
契约锁定：[`aimail-m2-contract-lock.md`](aimail-m2-contract-lock.md)（wire schema / 规范化 / 版本 / 向量）。
进度（2026-12-14）：**M2.0 完成**（契约锁定 + `mailproto/anchorproto 0.1` + freeze 检查）；**M2.1 完成**（`mail`/`anchor` + 3 个向量共 34 case、五处注册；Python/TS 声明为 kernel-only gap）；**M2.2 完成**（`FileKeystore`：`did/keys` 冻结布局、0600/0700、`did:key`、轮换保留旧钥）；**M2.3 完成**（内存签名缓存 + SDK 拼尾 + `Content-v1`/七行/头 + `body_signed`；无本地 DID 身份即 `did_unavailable`）；**M2.4a 完成**（`aimail-engine::verify` 纯裁决 + 11 条反向矩阵单测）；**M2.5 网关侧完成**（发行/代理/`did` 载荷/头白名单/删追加）；**M2.5 绑定内核化完成**（`~/.aimail/pending/<email>/` → `AimailBind-v1` 证明 → 激活 HTTP → 迁入叶目录 → 写绑定，全部在 `aimail-client::bind`（transport 回到纯 I/O）；仅 1 个 FFI 导出 `bind_address`；Python/TS 已接；网关已改为依赖 `chain-sdk`（DID 原语）+ `aimail-protocol`（preimage/hash）；chain-sdk 的 subxt 已解耦为 `ChainProvider`）。外部 `body_signed` MIME 载体已完成；M2.4b 内核半程已完成（`DeliveryVerifier` 钩子、`HttpDidVerifier` 1.5s 锚定查询、Reject→ack+`did/rejected/<id>.json`+`did verify`/`anchor`/`did dropped` 审计行，py/node 生产构造器安装）。真实端到端 `verified` 已完成（本地网关 + 新 SDK）：`bind → send → pull → did verify … accept reason=accept anchor=found`，随后 `pending_acked acked=1`。审计行通过 `drain_ledger()` 暴露；`ServiceStats.dropped` 可断言拒绝。Reject e2e 也已完成：篡改 `did.body_signed` 后，`did/rejected/<id>.json` 落盘（`verdict=reject reason=body_hash_mismatch`），网关 `pending_acked acked=1`，`pending_deliveries` 清空（N33：拒绝也 ack）。外部收件链路已实测（两网关 A→relay→B）：A 的 MIME 带 `DID-Signature` + `application/vnd.aimail.body-signed`，B 接收端抽出后 `did verify <id> accept reason=accept anchor=found`，`body_signed` 完整。**跨网关锚定发现已实现**：签名 `vc` 带 issuer 网关 URL，B 的 `anchor_sources` 显式允许 A 后，B 在**本地没有 A 锚定行**的情况下从 A 的公开代理取到记录，台账 `accept reason=accept anchor=found`。跨语言侧也已补：Python 发送 → Node（napi）PullService 拉取外部邮件，同样 `accept`。A3 已实测完整：0 附件、单附件、双附件均 `accept reason=accept anchor=found`；双附件跨 A→relay→B，SDK 下载两个文件。篡改 B 端存储的附件字节后，`did verify … reject reason=body_hash_mismatch`，`did/rejected/<id>.json` 落盘，`pending_acked acked=1`。A4 已实测：把 B 端锚定行 `revoked=1` 后拉取 → `reject/anchor_revoked`；重置后 `valid_until=1` → `reject/anchor_expired`；两次都写入 `did/rejected` 且 pending 清空（acked）。C3 四类结论也已 e2e 区分：`accept reason=accept`（verified）、`reject reason=body_hash_mismatch`（failed）、`accept_warn reason=not_verifiable`、`absent`。L2 六宿主（pre-release）已在 192.168.9.241 用现有干净 image 跑通：五宿主 quick 矩阵 `PASS=74 RED=0 GAP=0 N/A=4`（dsh/pi/openclaw/hermes/deerflow），PI-Desktop 插件 gate `GATE PASS`（bundle 0.2.9，40 tests，smoke 含拒绝不 ack）。完整 stage（含 s9/C15）拆跑：四宿主（dsh/pi/hermes/deerflow）`PASS=63 RED=0 GAP=0 N/A=3`，openclaw 单独 `PASS=16 RED=0 GAP=0 N/A=1`，合计 `79/0/0`。五宿主同网关并发跑时 openclaw S9 仍会 `503 admission timeout`（agent runner 资源竞争），因此 C6 证据按“四宿主矩阵 + openclaw 单独”记录；正式发布门禁应尽量用同一矩阵，或在 owner 同意下按宿主能力记录。openclaw S3 首次 hook 502 由“warmup 邮件 + ack baseline”夹具修复；S9 用 180s settle 单独通过。gateway **v1.1.0** 已发布（四平台资产，pins 更新为 `v1.1.0`/sha256），正式 L2 quick 用 **published v1.1.0**（不设 `GW_BIN`）在五宿主上 `PASS=74 RED=0 GAP=0 N/A=4`（TOTAL 含 lease 80/0/0 N/A5）。SDK 随后发布：`agent-aimail 0.7.0`（npm）与 `agent_aimail 0.5.0`（PyPI）；publish 的 L3 正在跑。pre-release 证据仍在 `tests/evidence/l2/m2-20261214/`。
基线：**tag `M1` = `ba4f704f`**（本仓 `main` 同点）；分支 `M1` 是后续 M1 bug 修复线，`main` 继续 M2。
规范：以 [`aimail-m2-trust-loop.md`](aimail-m2-trust-loop.md) 为准；索引：[`aimail-m2-handoff.md`](aimail-m2-handoff.md)。
本文只写交接文档**没写、写错、或必须先拍板**的部分，不重复规范条文。

> 行号均以 `ba4f704f` 为基准；网关侧以 `metercai/aimail-gateway@6c5b85d`（v1.0.26，与 `tests/env/pins.env` 一致）为基准。

---

## 0. 五条结论（先读这一节）

1. **M2 的主体是"接线"，不是重写。** 类型（`DidEnvelope` / `InboundEnvelope` / `OutboundMessage` / `Verdict` / `DeliverOutcome` / `AnchorRecord`）、端口（`Keystore` / `AnchorResolver`）、目录（`did/keys` / `did/rejected`）、常量、reason 词表、向量执行器、L0/L2/L3 骨架，M1 都已铺好；**它们目前没有任何生产调用者**。缺口集中在协议字节、密钥实现、出站拼装、入站裁决、网关四件事 + 三项配套（`body_signed` 载体、尾部停写、命名改名）。
2. **8 个跨仓/产品决策全部裁决。** `body_signed` 随邮件走；尾部由 SDK 拼、签名只在内存；载荷键名与 `from` 必须规范化；DID anchor 换新名；删除 `AIMAIL_DID`、100% 签名、失败即不发；原语用 did-sdk 0.3.0；`did sign`/`did status` 不进 M2。
3. **三个隐藏依赖不在交接文档的排期里**：网关先发版（独立仓，M1 基线 = `6c5b85d`）、did-sdk 0.3.0 依赖（本地 checkout 仍是 0.2.1，含旧邮件层，不能用）、签名文本的内存缓存与 whoami 来源（当前只在网关，见 §2.6）。
4. **A2 的验收边界是"同一网关内的跨机跨宿主"，但机制不欠账。** `body_signed` 由发送方显式给出并随邮件走（D-1），跨网关在机制上成立；M2 只实测同网关，跨网关留给 M3 首测——转发逻辑不需要改。
5. **关键路径**：`M2.0 契约锁定 → M2.1 协议字节 → M2.3 出站 → M2.5 网关（并行）→ M2.4 入站 → M2.8 门禁`；M2.2 / M2.7 可并行插入。

---

## 0.5 背景：M2 解决什么、不解决什么（5 分钟版）

| 问题 | M2 的答案 | 不成立的读法 |
|---|---|---|
| 这封邮件是不是这个地址发的？ | 收件方 SDK 用 `did:key` 验七行对象 + 用集中式锚定重建 `EmailBinding` 的 `payload_hash` | "网关说 verified" 不算；"有签名头" 也不算 |
| 内容有没有被改？ | 收件方对**本地字节**重算 `Content-v1` 的 `bh`（以及附件的 `name_hash`/`file_hash`） | 采信网关给的哈希（A2 禁止） |
| 收件人有没有被改？ | 重算 `To ∪ Cc` 的 `rh` 并与回显比对 | 绑定信封收件人（密码学上没有答案） |
| 是否过期/被撤销？ | 查锚定的 `valid_until` / `revoked`（撤销即时生效） | 只看 VC 的 `expirationDate` |
| 网关坏了/超时？ | `chain_unavailable`：**收下 + 标记**，不拒 | 把不可用当"不可信"拒收 |
| 旧客户端没签名？ | `did_absent`：**照收**（无策略开关） | 把未签名当失败拒收 |
| 网关能不能骗我？ | **能**（信任根是集中式）。M2 只保证"可验证、可归因、可留证" | "无需信任服务商"——**禁止这样宣传** |

**威胁模型（M2 覆盖的）**：改正文/改头/改附件、只改回显、换签名、搬别人的签名、改时间、伪造 `vc`、锚定超时、旧客户端、载荷缺字段、伪造 `DID-Auth-Results`。
**明确不覆盖（M3/M4）**：加密、网关侧 MTA 地址检查（mode B）、HTTP DID 鉴权、DNS 自动化的域控制、链节点、`recipient_binding` 非默认档。

一句话：**M1 证明"邮件能到"，M2 证明"到了之后收件方自己能判断真假"**——判据来自收件方本地复算 + 集中式锚定，不来自网关的结论头。

---

## 1. 里程碑基线（本次已建立的 git 事实）

| 项 | 值 | 说明 |
|---|---|---|
| M1 提交 | `ba4f704f` | 含 M1 完成报告与 M2 交接文档的最后一笔 |
| 标签 | `M1`（annotated，tag 对象 `dfec29e8`） | 指向 `ba4f704f` |
| 修复分支 | `M1` | 与标签同点创建；不要在它上面做 M2 |
| `main` | M1 点在 `ba4f704f`；M2 文档提交已在其上，**领先 `origin/main` 200+ 个提交** | M1 的 L2/L3/文档修复都还没推远端 |
| 网关仓 | `~/Desktop/chains/aimail-gateway`：tag `M1` = `6c5b85d`（v1.0.26），分支 `M1` | 与 `tests/env/pins.env` 的 `GATEWAY_VERSION` 一致；`main` 已 fast-forward 到同点，未推送 |
| 未跟踪 | `pysdk/aimail/resources/` | 构建期资源副本，按 `.gitignore` 语义**不应提交** |
| 远端 | `https://github.com/metercai/aimail.git` | 本机无 `gh` CLI；标签/分支目前**只在本地** |

命令口径（同名标签与分支会产生 ambiguous 警告，这是预期的）：

```bash
git switch M1                 # 走分支（会警告 refname 'M1' is ambiguous）
git rev-parse 'M1^{}'         # 提交 ba4f704f
git rev-parse refs/heads/M1   # 分支
git rev-parse refs/tags/M1^{} # 标签指向的提交
```

> 若后续觉得警告碍事，最省事的做法是保留分支 `M1`、把标签改名为 `M1.0`。当前按需求保持同名。

---

## 2. 事实核对：交接文档 vs 代码（9 处需要修正）

### 2.1 需要修正或补充的条目

| # | 交接文档的说法 | 代码事实 | 执行影响 |
|---|---|---|---|
| 1 | "锚定查询端口 `trait AnchorLookup { fn lookup(...) }`（`aimail-host:204`），M2 由网关 HTTP 实现" | 实际 trait 名是 **`AnchorResolver`**（`aimail-host/src/lib.rs:202`），且**已有** `DelegatedAnchorResolver`（`lib.rs:341`）。trait 形状被 `cargo xtask freeze` 用编译期实现冻结（`xtask/src/freeze.rs:209-284`） | **不要新增 `AnchorLookup` trait**。新增同名概念会同时破坏冻结与制造第二份端口；M2 是给 `AnchorResolver` 写一个 HTTP 实现 |
| 2 | "网关仓库里 `anchor` / `did_bindings` 零命中" | `anchor` 有命中，但**是另一个概念**：网关的"地址绑定锚"（`address_anchor` 表、激活响应里的 `anchor_id`、拉取时的 `X-Aimail-Anchor`）。DID 确实零命中 | 直接按设计加 `anchor_id` / `GET /anchor/{id}` 会与既有字段**同名不同义**。必须先改名（见 D-4） |
| 3 | "判据：`cargo test -p aimail-protocol` 的向量用例" | 向量由 **`cargo xtask vectors`** 执行（`xtask/src/main.rs:271-357`）；`aimail-conformance` 根本没有 crate（只有 `vectors/*.json`） | 验收命令要写对；CI 入口是 L0 的 `cargo xtask vectors --check`（`tests/L0/run.sh:71`） |
| 4 | "向量文件命名遵循 M1 冻结命名（§7，6 个文件）" | 实际是 **9 个**（`freeze.rs:669-683`）；冻结文档 §7 仍写 6，属文档滞留 | 新增一个向量要改 **5 处**（见 §6 M2.1）；只加 JSON 会被判"no executor registered" |
| 5 | "出站拼装（尾部归客户端 → Content-v1 → 七行 → 头）无" | 更准确：**尾部现在归网关**——`send.rs:96-102` 在发信时追加 `\n\n-- \n{agent_signature}`；SDK 侧完全不追加（全仓 0 命中），**且没有本地保存签名**（见 2.6）。`OutboundMessage::signed_body()` 存在但无调用者，且其字段注释（`types:184`，尾已含前缀）与实现（`types:199`，再加一次前缀）**自相矛盾** | M2.3 的第一件事不是"加签名"，是"把签名放进内存 + 把拼尾搬回 SDK"：SDK 从 whoami 缓存拼尾后再哈希，网关删除追加（D-3；旧 SDK 下线，无兼容分支） |
| 6 | "审计行 `did sign` / `did verify` / `did dropped` / `anchor` 四类" | `AUDIT_TEMPLATES_DID` 只有 6 条，**没有 `did sign`**（`contract:187-194`）；且它们是纯字符串，**从未被渲染**（渲染走 `LedgerTemplate`）。`ledger_line` 的 FFI 只认 `pull.*`（`bindings/aimail-py/src/lib.rs:1013-1029`） | D-7 裁决：`did sign` 不做；M2.7 只接 `verify`/`dropped`/`anchor` 三条已有模板 |
| 7 | 冻结文档："加枚举变体 ⇒ 编不过" | 实际是**数组逐项比对**（`freeze.rs:413` 的 `[(Reason, &str); 18]`），加变体**不会**编译失败，只会静默漏检 | 若 M2 新增 reason（当前 18 个已够用，建议不加），必须手动改数组；否则冻结形同虚设 |
| 8 | 隐含"裁决结果落到 `DeliverOutcome` 三态" | `DeliverOutcome` 定义完整（`types:463`，含 `requires_ack`），但**投递链里完全没用到**；现行链只用 `HostVerdict`（`types:663`），且 `PullService::feed` 只在 `Accepted/Unconfirmed` 时 ack（`service.rs:908-925`） | M2.4 必须新增"裁决 → `DeliverOutcome` → ack/不 ack"的映射点。**Dropped 要 ack 这一条不会自动成立** |
| 9 | "默认 `Record`" | `VerdictPolicy` 的 `#[default]` 是 **`Off`**（`types:497-505`），且 `Stage::DidVerdict` 在 `Off` 下完全不跑（`preprocess/src/lib.rs:67-72`） | 设计要"默认 Record"、代码默认 Off，两边都不采用：D-5 已裁决**取消 Off/Record 开关**，入站永远验；枚举保留但 `Off` 不可达 |

### 2.2 另外三处契约漂移（不修正就会在联调时才炸）

| 项 | 现状 | 影响 |
|---|---|---|
| 载荷键名 | 规范 §3.6 写 `signature` / `attachments[{id,filename}]`；`DidEnvelope` 字段是 `header_raw` / `attachments[name,fetch_ref]`，**没有 serde rename**（`types:100-138`） | 网关按规范发、SDK 按类型收 ⇒ 全部 `not_verifiable`。必须在 M2.0 锁一份 JSON Schema，二选一并写进向量 |
| 签名对象里的 `from` | 规范只规定 `rh` 的大小写/去重，**没规定 `from` 的规范化**；发送侧用绑定地址，接收侧用载荷 `from` | 显示名、大小写、Persona 任一不同都会 `signature_invalid`。必须钉死为"小写裸 addr-spec"并进向量 |
| 反向矩阵条数 | 交接 §6.2 说"12 条"，B 表只列 10 行；规范 §5.2 列 12 行 | 10 行覆盖 12 用例（B4 合并了"改 did / 换签名 / 搬签名"三例）。验收时按**用例**计数，不按行数 |

### 2.3 已存在、**不要重写**的资产（比交接文档列的更多）

| 资产 | 位置 | 现状 |
|---|---|---|
| 入站/出站/裁决类型 | `aimail-types`：`DidEnvelope:100`、`InboundEnvelope:145`、`AttachmentRef:126`、`OutboundMessage:181`、`Reason:295`、`Verdict:393`、`verdict_of:449`、`DeliverOutcome:463`、`VerdictPolicy:497`、`AnchorRecord:554`、`KeyRef:531`、`PublicKey:543` | 形状齐全，**零生产调用者**；M2 是第一个用户 |
| 绑定 DID 字段 | `Binding.did_mail:266` / `did_api:269` / `did_mail_primary:272` / `key_encryption_ref:275` / `did_binding_id:278` | 全部 `skip_serializing_if = "Option::is_none"`，写新字段不破坏旧绑定文件 |
| 密钥存储与目录 | `aimail-store`：`key_dir:160`、`primary_path:166`、`put_key:174`、`read_seed:186`、`read_meta:196`、`primary:208`、`set_primary:218` | **M1 已做文件落盘**（0600/0700）；M2 只差 `FileKeystore` 的实现来调用它们 |
| 拒收审计副本 | `Store::rejected_dir:305`、`write_rejected:310`、`has_rejected:321` | 已实现且做了路径穿越测试；**无生产调用者** |
| 端口 | `Keystore:178`、`AnchorResolver:202`、`RecipientKeyResolver:215`、`Confirm:224`；`MemoryKeystore:239`、`DelegatedAnchorResolver:341`、`AlwaysConfirm:390` | 冻结面；M2 只新增实现，不改 trait |
| 入站阶段位 | `aimail-preprocess::Stage::DidVerdict`（`preprocess:37`）、`is_active:67`、`run:105` | 顺序已声明（SystemMail → PingPong → DidVerdict → Enrich），但 `PullService` 没用 `Stage::run`；M2 决定"接线到该阶段"还是"在 `advance` 里独立调用" |
| 契约常量/端点/模板 | `contract`：`ABI 1.19:24-26`、`DID_SIGNATURE_*:37-46`、`codes:68-119`、`naming:127`、`CAPABILITY_BITS:180`、`AUDIT_TEMPLATES_DID:187` | 只差协议版本第三线（冻结记录 §6 已登记为 GAP） |
| 向量执行器 | `xtask/src/main.rs:271`、`freeze.rs:669` | 每个文件名一个执行器；新增文件必须注册（见下） |
| 测试骨架 | L0（`tests/L0/run.sh`）、L2（`tests/L2/hosts/run-matrix.sh`）、L3（`tests/L3/lib/checkpoints.sh`） | 可扩展；L2/L3 的 DID 覆盖为 0 |

### 2.4 真正缺失的（M2 的工作量）

| # | 缺口 | 证据 |
|---|---|---|
| 1 | `aimail-protocol::mail` / `::anchor` 模块、七行对象、`bh`、参数化头解析 | `aimail-protocol` 只有 `lib.rs`；文件头明写"M2 再来"（`protocol:12-14`） |
| 2 | Ed25519 / `did:key` / VC 的**任何**实现或依赖 | 本仓 0 命中（`rust/**/Cargo.toml` 无 `ed25519`/`bs58`/`blake2`）；上游 did-sdk **0.3.0** 有原语（D-6） |
| 3 | `FileKeystore` | 只有 `MemoryKeystore`（测试替身，`sign` 返回 `material‖input`） |
| 4 | 出站拼装与签名调用 | `send.rs` 无 `Content-v1`、无七行、无头 |
| 5 | 入站裁决与三态编排 | `PullService` 无 `Reason` / `Verdict` / `DeliverOutcome` |
| 6 | 锚定 HTTP 实现（1.5s 超时、负缓存） | 只有 `DelegatedAnchorResolver`（本地 seed） |
| 7 | 网关四件事 + `body_signed` 载体 + 尾部停写 + 命名改名 | 网关仓 DID 0 命中；`anchor` 同名不同义 |
| 8 | 审计行接线（`did verify`/`did dropped`/`anchor`） | 三条模板已在 `AUDIT_TEMPLATES_DID`，但 `ledger_line` 无 `did.*` 映射；`did status` 不做（D-8） |
| 9 | 协议版本第三线 | 冻结记录 §6 明写 GAP |
| 10 | SDK 内存缓存 agent 签名 + 拼尾 | `pysdk`/`tssdk` 源码 0 命中 `agent_signature`；绑定键里没有签名；`send.rs` 无 `-- `；网关 `send.rs:96-102` 独自追加 |

### 2.5 网关的"内部投递"与"外部投递"不是同一条字节路径（D-1 的事实基础）

- **同网关**：`send.rs` 的 7b 段直接为内部收件人 `create_inbound`（`src/core/api/send.rs:934-993`），**入站记录的 body 就是发信时的 `markdown_body`，逐字节精确**。
- **但交付前还会再处理一次**：`to_webhook_payload` 调 `process_email_body`（`src/core/email/records.rs:107-119`），做分层、签名块提取/重排、引用标记；`payload.body` 因此**不一定**等于签署时的那串字节。
- **外部**：`deliver_smtp`（`scheduler/deliver.rs:26`）→ SMTP → `receiver.rs` 解析 MIME（`receiver.rs:939` / `:1168`）→ `create_inbound`，再多一层 HTML→Markdown 重建，**更可能不等长**。
- 结论：两条路径都**不能依赖交付的 body**；`body_signed` 必须是独立字段，且由发送方给出，不能由网关重建。

### 2.6 agent 签名文本的现状与新策略（D-3 的事实基础）

- **未 bind 不能发信**：`send()` 在 `configured` / `api_key` / `base_email` 任一缺失时直接拒绝（`aimail-tools/src/send.rs:687-707`）。welcome 是网关的 `create_inbound`（`welcome.rs:423`），不是 SDK 发送；角色校准的回复才是 send。所以"首封"只能是 **bind 之后、批准之前**。
- **当前唯一持有者是网关**：`domain_addr_meta.agent_signature`。管理员发 `[CMD] approve persona` 后由 `webhook.rs` 写入，并通过 `notify_agent_persona_applied` 给 agent 发 `[AIMail] Persona applied`，正文含 `signature  : {signature}`（`src/core/api/webhook.rs:1445-1458`）。
- **网关在发信时拼尾**：`send.rs:96-102` 追加 `\n\n-- \n{agent_signature}`。
- **SDK 侧没有本地保存**：`pysdk` / `tssdk` 源码 0 命中 `agent_signature`；绑定写入只有 `agent_id/email/gateway_url/...`（`pysdk/aimail/tools/aimail_tools.py:421-448`）；真实绑定文件与 L2 evidence 的键里也没有签名。
- **SDK 也没有拼尾**：`aimail-tools/src/send.rs` 无 `-- ` 字面量；`OutboundMessage::signed_body` 有实现但无调用者。
- **新策略（2026-12-14 裁决）**：签名**只在 SDK 进程内存**，不落盘：
  1. 缓存**未取过** ⇒ 通过已认证的 `GET /api/v1/whoami` 取 `agent_signature`，按地址存入内存（成功但为空也记为已取）；
  2. 收到 `[AIMail] Persona applied`（新签名被批准）⇒ 删除该地址缓存，下一次发信重新 whoami；
  3. send 用内存值拼尾；**工具参数与 FFI 都不提供"设置签名"入口**，SDK 无法自行改写；
  4. whoami **成功但返回 NULL / 空** ⇒ 记为"已取的空签名"（不加尾，不重试）；whoami **失败**（网络/超时/401）⇒ **保持"未取"**，本次不加尾，**下一次发信重新拉取**。无 TTL。
- 落盘方案被否：落盘会产生一份可被编辑的副本，违背"SDK 不能自行修改签名"。

---

## 3. 关键语义（执行时最容易做错的 11 点）

1. **`body_hash` 的规范化是逐字节契约**：`\r\n`/`\r` → `\n`、每行去行尾空白、去末尾空行、末尾补一个 `\n`，再 SHA-256。不是"对原文哈希"。
2. **`Content-v1` 投影的五段**：首行（`enc=` 缺省不写）、`{subject}`、`sha256:<body_hash>`、`{attachment_count}`、按提交顺序从 1 连续的附件行 `{i}\tsha256:<name_hash>\tsha256:<file_hash>`；每行含末行都带 `\n`。
3. **七行对象每行（含末行）都带 `\n`**（N1）：`DID-Signature-v1` / `{did}` / `{from}` / `{t}` / `{vc}` / `{bh}` / `{rh}`。`bh`/`rh` 是 `sha256:<64hex>`，`vc` 是 `chain:<anchor_id>`。
4. **头解析 N5**：先 unfold，unfold 后 > 998 octets 拒绝，重复参数拒绝，未知参数容忍。缺 `rh` 不是解析失败而是 `signature_invalid`（contract 注释已钉死）。
5. **归因顺序**：先比对回显（内容/收件人）再验签。只改 `bh` 回显必须得到 `body_hash_mismatch` 而不是 `signature_invalid`；只改 `did` 才落到 `signature_invalid`。顺序写进向量，不靠实现者记忆。
6. **`rh` 绑定的是"提交的 To ∪ Cc"**：去显示名、取 addr-spec、小写、去重排序、`\n` 拼接。**Bcc 不参与**，信封收件人也不参与——所以"收件人能否证明自己被授权"在密码学上没有答案，这是语义不是缺陷。
7. **附件导致的 reason 有两种**：取不回字节 ⇒ `attachment_fetch_failed`（降级，收+标记）；取回但哈希不符 ⇒ `body_hash_mismatch`。因此**必须先取附件再算 `bh`**，否则无法区分。
8. **锚定原语分层**：`payload_hash` 用 BLAKE2b-256（`blake2b:`），邮件摘要用 SHA-256（`sha256:`）。`EmailBinding` preimage 四行、`issuer_did` **进** preimage、`submitter_id` 不进。撤销即时生效、不受 `valid_until` 约束；`valid_until` 是有效期权威，VC 的 `expirationDate` 只是客户端约束。
9. **`verified` = 七项全做且全过**；任何一项没做只能 `not_verifiable`。降级不是第四态：一律 `Delivered` + reason。`chain_unavailable` / `attachment_fetch_failed` / `not_verifiable` **绝不拒收**。
10. **三态与 ack**：`Delivered` ack；`Dropped{reason}` **必须 ack**（审计副本算落地）；`Refused` 不 ack。现行 `HostVerdict::Skipped` 也不 ack，且必须从去重集合里放回（否则暂停恢复后永远收不到那封）。
11. **没有运行时策略开关（D-5）**：入站永远验；只对证据确凿的失败拒收（`Dropped` + ack），`did_absent` / `not_verifiable` / `chain_unavailable` / `attachment_fetch_failed` 一律照投 + 标记。`VerdictPolicy::Off` 留在冻结枚举里但不可达。

### 3.1 建议钉死的 reason 优先级（B 矩阵的判据依赖它）

| 序 | 条件 | reason | Verdict |
|---|---|---|---|
| 1 | 无头 | `did_absent` | Absent（照收） |
| 2 | 方法/头形状不支持 | `did_unsupported` | AcceptWarn |
| 3 | 头解析失败 / 缺必填参数 / 缺 `rh` 声称值 | `signature_invalid` | Reject |
| 4 | 缺 `body_signed` / 超 1 MiB / 未知 `enc=` | `not_verifiable` | AcceptWarn |
| 5 | 附件字节取不回 | `attachment_fetch_failed` | AcceptFlag（**跳过 bh 比对**） |
| 6 | 本地算的 `bh` ≠ 头 `bh` | `body_hash_mismatch` | Reject |
| 7 | 本地算的 `rh` ≠ 头 `rh` | `rcpt_hash_mismatch` | Reject |
| 8 | 七行对象验签失败 | `signature_invalid` | Reject |
| 9 | `t` 与 `gateway_time` 差 > ±300s（或缺 `gateway_time`） | `timestamp_out_of_window` | Reject / `not_verifiable`（缺时钟基准，见 D-2） |
| 10 | 锚定查不到 / 代理超时 | `anchor_not_found` / `chain_unavailable` | Reject / AcceptFlag |
| 11 | 类型不符 / 重建哈希不符 | `anchor_type_mismatch` / `anchor_hash_mismatch` | Reject |
| 12 | 已撤销 / 已过期（撤销优先） | `anchor_revoked` / `anchor_expired` | Reject |
| 13 | 全过 | — | Accept（`verified`） |

> 这张表要变成 `aimail-engine::verify` 的**一张测试表**（每条一行），而不是散落在各函数里。

---

## 4. 决策：全部裁决（2026-12-14 更新）

### 4.1 裁决表

| # | 裁决 | 实现要点 | 影响 |
|---|---|---|---|
| D-1 | **`body_signed` 由发送方显式给出，并沿"发送 → 网关 → 收件方"传递**；同网关直投与跨网关外部投递用同一个字段 | SDK 在 `/api/v1/send` 里带 `body_signed`；网关**原样携带、不从 body 重建**（内部直投直接进 `did` 对象；外部写成 MIME 部件 `application/vnd.aimail.body-signed` 并在入站解出）；>1 MiB 不带 ⇒ `not_verifiable` | M2.3/M2.5 各加一处；转发逻辑不变，M3 跨网关不需要改 |
| D-2 | **载荷键名与 `from` 必须规范化，没有"可选"** | 线名以规范 §3.6 为准，`DidEnvelope`/`AttachmentRef` 加 `#[serde(rename)]` 并把旧名留作 `alias`；`from` 统一"小写裸 addr-spec"，两侧同一个 `canonical_from()`；边界各一条向量 | 不做 ⇒ 全量 `not_verifiable` 或假 `signature_invalid`，M2 达不到 |
| D-3 | **agent 签名只在 SDK 内存；唯一来源是 whoami；批准即失效重取；不落盘、不提供写入口** | 内存按地址缓存；**未取过**才 `GET /api/v1/whoami`（成功但 NULL/空记为空；失败保持未取，下次重拉）；收到 `[AIMail] Persona applied` 清缓存；send 用内存值拼尾后再哈希；网关删 `send.rs:96-102` 追加 | 网关少一段；SDK 无法自行改写签名；旧 SDK 下线，无兼容分支 |
| D-4 | DID anchor **必须换新名**，与既有地址锚定区隔 | 新表 `did_anchors`、路由 `/api/v1/did/anchor/{id}`、激活响应 `did_anchor_id`；既有 `address_anchor` / `anchor_id` 不动 | 两个"锚"不再同名；SDK 绑定字段用 `did_binding_id` |
| D-5 | **删除 `AIMAIL_DID` 与 Off 档**；M2 SDK 100% 签名，不提供运行时选择 | 出站：无 key/VC ⇒ **发送失败**（`did_unavailable`），不回退到未签名；入站：永远验，`did_absent`（外部/历史）照收，`chain_unavailable` 收+标记，其余按证据拒收；`VerdictPolicy::Off` 保留在冻结枚举里但不可达 | C4 取消、C5 改写；回滚靠回退版本，不靠逐封开关 |
| D-6 | Ed25519 / `did:key` / BLAKE2b **用上游 did-sdk `keyvault-core`**；邮件/锚定字节仍归 `aimail-protocol` | 依赖 `keyvault-core`（did-sdk **0.3.0**，无邮件层；未上 crates.io，按 git rev 钉）：`crypto::ed25519::{sign_with_seed,verify}`、`crypto::{encode_did_key,decode_did_key_pubkey}`、`crypto::blake2::blake2b256`；**不用** `keyvault-core::FileKeystore` | 不新增 ed25519-dalek/bs58 直接依赖；本地 `~/Desktop/chains/did-sdk` 仍是 0.2.1（含旧邮件层），不能用 |
| D-7 | **`did sign` 不进 M2** | M2 没有"收件方验签失败 → 通知发件方"的通道；发送侧审计没有消费者。A1 的证据用发送端返回的头 dump + 收件端台账 | 不加第 7 条模板、不为此抬 ABI |
| D-8 | **`did status` 不作为 M2 的 agent 工具** | 没有"发件方何时知道没 verified"的场景；收件侧原因已在台账/`did/rejected`。若运维要，做 CLI 本地诊断（读绑定/台账），不进 16 个工具面 | 不动 `tool-spec.json`、四端注册与 skill 文档 |

### 4.2 D-2 的规范化清单（强制，M2.0 落成 schema）

| 字段 | 规范形式 | 失败处置 |
|---|---|---|
| `signature` | 头原文，unfold 后逐字节保留（不重新序列化） | 缺失 ⇒ `did_absent`；解析失败 ⇒ `signature_invalid` |
| `body_signed` | UTF-8 字符串，发送方哈希过的**精确字节**，≤1 MiB | 缺失/超限 ⇒ `not_verifiable` |
| `rcpt_to_raw` / `rcpt_cc_raw` | 字符串数组，信封原文；SDK 自己按 `rh` 规则规范化 | 缺失 ⇒ `not_verifiable` |
| `attachments` | `[{id, filename}]`；`filename` 按 UTF-8 哈希，字节由 SDK 下载后算 | 取不回 ⇒ `attachment_fetch_failed` |
| `gateway_time` | Unix 秒整数 | 缺失 ⇒ `not_verifiable`（没有时钟基准） |
| `results` | 原样记录，**永不参与判定**（N10） | 忽略 |
| `from` | 去显示名/尖括号 → 去空白 → 小写 → 必须恰好一个 `@`；发送与接收用同一个 `canonical_from()` | 规范化失败 ⇒ `not_verifiable` |
| `subject` / `body` | subject 为 unfold 后的头值（不得含 CR/LF）；body 按 §3.1 规范化后再哈希 | 违反 ⇒ `not_verifiable` |

向量必须覆盖：带显示名、带 Persona、CRLF、重复收件人、Unicode subject、多行 agent 签名。

### 4.3 为什么这样裁决

**D-1：选的是"收件方从哪拿到发送方哈希过的字节"，不是转发路径。**

- 事实：同网关投递是 `send.rs` 直接 `create_inbound`（记录 body 精确），但交付前 `to_webhook_payload` 还会做一次 body 处理（`records.rs:107-119`），`payload.body` 不保证是签署字节；外部投递再加一层 SMTP/MIME 重建。
- 三条路：信任网关交付的 body（两条路径都可能误报）；同网关查 outbound 表（只对同网关切效，M3 要重做）；发送方显式交出、随邮件走。
- 选第三条：转发逻辑不变，只增加一个"随行的原文"；M3 的另一个网关按同一规则解出即可。

**D-3：拼尾是共识，争的是"谁在哈希前拼、签名文本从哪来"。**

- 拼尾内容就是 agent 签名块：`body + "\n\n-- \n" + signature`；签名必须覆盖最终正文。
- 今天网关在 SDK 之后拼（`send.rs:96-102`），SDK 签的正文不含尾 ⇒ 收件方复算必然不一致。
- 签名文本当前只在网关（`domain_addr_meta`），SDK 没有副本（见 §2.6）。新策略：**只在内存缓存，来源永远是 whoami**；批准通知到达时失效重取。不落盘，工具参数也不暴露签名，SDK 无法自行改写。
- 旧 SDK 下线后没有兼容包袱：网关直接删除追加逻辑。

**D-5：`AIMAIL_DID` 是设计文档里的开关，不是代码。**

- 来源：`docs/aimail-core-rust-design.md:958`（`AIMAIL_DID=off|record|enforce`），代码从未实现，全仓只在文档命中。
- 它把"验不验/拒不拒"和"签名能力是否可用"混在一起；后者不该由运行时选。
- 裁决后：SDK 100% 签名、没 key/VC 就不发；入站永远验；`Off` 不可达但枚举保留（删变体 = ABI breaking）。

**D-6：原语用上游，邮件/锚定字节不交出去。**

- did-sdk 0.3.0 已有 Ed25519/`did:key`/BLAKE2b 纯 Rust 原语；自己再引一套 = 两份实现。
- 但 spec §0.4 明确邮件层与锚定 preimage 归 `aimail-protocol`，因为网关也要同一份字节；放进 did-sdk 会变成两处实现、必然漂移。
- 不用 `FileKeystore`：要密码、async、`chain-account/participant-did/client-did` 命名空间 + `index.json`，与冻结布局和无密码 UX 不兼容。

**D-7/D-8：为什么不做。**

- M2 没有"收件方验签失败 → 发件方收到通知"的链路；发件方永远不会自动知道自己的邮件被判 `failed`。所以"发件方查状态/查签名记录"没有真实场景。
- 收件方要解释"为什么这封没 verified"，依据是台账里的 `reason` 与 `did/rejected/<mail_id>.json`，是**按邮件**的，不是"我的账号状态"。
- 因此：发送侧 `did sign` 不做（无消费者、且要抬 ABI）；`did status` 不做成 agent 工具（无用户场景、要动四端工具面）。若运维需要排障，M3 再加一个只读 CLI，读本地绑定/台账即可。

### 4.4 执行前置（不是决策）

- **协议版本第三线**：冻结记录 §6 明确 GAP，M2 必须新增 `mailproto` / `anchorproto` 常量并让 `cargo xtask freeze` 真的检查（`freeze.rs:566-572`）。
- **did-sdk 0.3.0 打 tag**：上游 `main` 已是 `c2c69ce`（无邮件层），但远端还没有 `v0.3.0` tag；先按 `rev = c2c69ce` 钉，或让上游补 tag。
- **网关 M1 基线**：tag `M1` = `6c5b85d`（v1.0.26）、分支 `M1`；两条都只在本地，未推送。

---

## 5. 跨仓依赖与关键路径

### 5.1 两个仓

| 仓 | 角色 | 本计划的改动 |
|---|---|---|
| `metercai/aimail`（本仓） | SDK 内核 + 四端 + L0/L2/L3 | M2.0–M2.4、M2.7–M2.9 |
| `metercai/aimail-gateway`（独立仓，Rust/axum/lettre/SQLite） | 透传、载荷、`body_signed` 载体、锚定代理、发行 | M2.5；基线 tag `M1` = `6c5b85d`（v1.0.26）、分支 `M1`；**先发版**，本仓再把 `tests/env/pins.env` 的 `GATEWAY_VERSION`/四个 sha256 抬上去 |

网关侧现状（v1.0.26 实测）：

- 出站自定义头有白名单 `OUTBOUND_PASSTHROUGH_HEADERS`（`src/core/smtp/mx_deliverer.rs:26`，两个 MIME builder 共用），只有 4 个名字 → **加 `DID-Signature` 就是这一处 + 两个投递器复用**。
- `SendEmailRequest.headers` 已存在（`types.rs`），SDK 可以通过 `payload["headers"]` 带签名头。
- 尾部在网关追加（`send.rs:96-102`）；`whoami` 是 agent 签名的**唯一来源**，M2.3 在缓存空/失效时调用它（§2.6、D-3）。
- 入站载荷在 `to_webhook_payload`（`webhook.rs:109`）构造，拉取响应在 `group_pending_batches`（`http.rs:3166`）组装。
- 激活响应里的 `anchor_id` 是地址绑定锚（`activation.rs:861-1006`、`storage.rs:448`）→ D-4。
- 没有任何 DID 路由、表、依赖（`blake2`/`ed25519` 均无）。

### 5.2 关键路径

```text
D1  M2.0 契约锁定（8 项裁决落地 + 协议版本常量 + 向量骨架）
     │
D2  M2.1 mail/anchor 字节 + 向量 N1–N8 ─────────────┐
     │                                              │
D4  M2.2 FileKeystore + did:key（不参与发信）        │
     │                                              │
D5  M2.3 出站签名（本地两实例 verified）             │
     │                                              │
     ├── 并行：M2.5 网关（W1–W2，先发 v1.1.x）───────┤
     │                                              │
W3  M2.4 入站裁决 + 锚定代理 + 三态 + ack ───────────┤
     │                                              │
W3  M2.7 审计行（可并行）                            │
     │                                              │
W4  M2.8 回滚/门禁 + L2 s10 + L3 C14–C18 + C5 改写 ─┘
     │
W4  M2.9 发行与证据包
```

**最早能证明方向对的里程碑**：M2.3 完成时，同一网关内 A→B 本地两实例应能 `verified`（不算 M2 出口，但能证明字节与签名对象是对的）。**真正的出口**在 M2.8。

### 5.3 外部闸门（会卡住排期）

| 闸门 | 影响 | 应对 |
|---|---|---|
| 网关发版（四平台资产 + sha256） | 没有新网关，M2.4 只能对 mock 验；L3 无法证明 A1 | 网关 W2 末出 **staging tag**，本仓先用本地二进制跑；正式 tag 再抬 pins |
| `gh` CLI 缺失（本机） | 不能本地派 L3 | 用 GitHub UI/API 或装 `gh`；L2/L3 本就要 CI（docker/bash5） |
| L2 的 gate/rustup 遗留 | M1 报告 §5.2 的修复是否已进 CI，需要复核 | W1 先确认 `l2-matrix.yml` 能绿；否则 M2 的 C6 没有基线 |
| LLM 额度（402） | L3 中途断 | 跑矩阵前确认额度；402 不是链路缺陷 |

---

## 6. 逐项执行步骤

> 每项都写"改动面 / 实现要点 / 验收 / 证据"。验收命令以本仓根目录为工作目录。

### M2.0 契约锁定与版本线（0.5–1 天，阻塞后续）✅ 2026-12-14

- **产出**：`docs/aimail-m2-contract-lock.md`（或并入本文附录）：8 项裁决的落地、载荷 JSON Schema、`from`/`subject`/`body` 规范化清单、reason 优先级表、`body_signed` 边界声明；协议版本常量（`mailproto` / `anchorproto`）与冻结检查。
- **改动面**：文档 + `aimail-protocol` 常量 + `xtask/src/freeze.rs`（把"规范文件存在"升级为"常量存在且匹配"）。
- **验收**：`cd rust && cargo xtask freeze` 仍 PASS 且**新增一条协议版本检查**；Schema 能被网关/SDK 双方各写一个"最小样例"通过。
- **证据**：决策记录（谁、何时、为什么）；两端的样例 JSON 进向量目录。
- **风险**：D-1 若拖到 W2，M2.4 会返工；因此设 **D1 18:00 硬截止**，未拍板则按建议值执行并记录为"临时裁决"。

### M2.1 协议层 `mail` + `anchor` + 向量（2.5–3 天）✅ 2026-12-14

- **产出**：`aimail-protocol::mail`（`body_hash`、`ContentProjection`、`content_v1_bytes`、`SigningObject`、`signing_preimage`、`parse_header`/`render_header`）、`aimail-protocol::anchor`（三种 preimage、`payload_hash`、生命周期判定）。
- **实现要点**：
  - `body_hash` 严格按 §3.1 规范化；`content_v1_bytes` 的每行含末行都带 `\n`。
  - `signing_preimage` 七行、每行含末行 `\n`；`bh`/`rh` 由调用方传入**同一个** String（N6 同源，函数签名上避免二次计算）。
  - 头解析：先 unfold；`\n`/`\r` 注入拒绝；>998 拒绝；重复参数拒绝；未知参数保留。
  - `anchor`：`EmailBinding-v1\n{did}\n{email}\n{issuer_did}\n`，email 去空白小写，字段含 `\n`/`\r` 拒绝；BLAKE2b-256（不是 512 截断）。
- **API 草案**（名字可调，语义不可调）：

```rust
// aimail-protocol::mail
pub struct ContentProjection { pub subject: String, pub body: String,
                               pub attachments: Vec<AttachmentDigest> }
pub fn body_hash(body: &str) -> String;                  // §3.1 规范化后 sha256:
pub fn content_v1_bytes(p: &ContentProjection) -> Vec<u8>; // 每行含末行 \n
pub struct SigningObject<'a> { pub did: &'a str, pub from: &'a str, pub t: i64,
                               pub vc: &'a str, pub bh: &'a str, pub rh: &'a str }
pub fn signing_preimage(o: &SigningObject<'_>) -> Vec<u8>;  // 七行，每行含末行 \n
pub struct DidSignature { pub v: u8, pub did: String, pub t: i64, pub s: Vec<u8>,
                          pub vc: String, pub bh: String, pub rh: String,
                          pub extra: BTreeMap<String, String> }
pub fn parse_header(raw: &str) -> Result<DidSignature, HeaderError>; // unfold/998/dup/unknown
pub fn render_header(sig: &DidSignature) -> String;

// aimail-protocol::anchor
pub enum AnchorType { EmailBinding, DomainControl, KeyEncryption }
pub fn email_binding_preimage(did: &str, email: &str, issuer: &str) -> Result<Vec<u8>, AnchorError>;
pub fn payload_hash(t: AnchorType, preimage: &[u8]) -> String; // "blake2b:" + BLAKE2b-256
```

- **向量（先写向量再写实现）**：
  - `mail_content_v1.json`：N2/N3/N4（含/不含尾、0/1/2 附件、`enc=` 缺省与 `none` 同字节、`sealed-v1` 拒绝）。
  - `mail_sign_v1.json`：N1/N5/N6/N8（七行字节、unfold、998、重复参数、未知参数、只改 `bh` 回显的归因）。
  - `anchor_binding_v1.json`：三种 preimage + 生命周期字段。
  - 每个 case 固定输入与**期望字节**（`bytes_hex`）；Ed25519 确定性签名可用固定 seed 钉死 `signature_hex`。
- **注册（5 处，缺一即红）**：
  1. `rust/crates/aimail-conformance/vectors/<name>.json`（带 `why` + 非空 `cases`）；
  2. `xtask/src/main.rs:320-334` 加 dispatch 分支 + 执行器函数；
  3. `xtask/src/freeze.rs:669-683` 的 `VECTOR_FILES` 加名字（数组长度也要改）；
  4. `tests/L0/pysdk/test_conformance_vectors.py` 的 `COVERED` 或 `DECLARED_GAPS`；
  5. `tssdk/packages/agent-aimail/test/conformance-vectors.test.ts` 同上。
  另：更新冻结记录 §7 的文件数与名字（文档滞留）。
- **验收**：`cd rust && cargo test -p aimail-protocol && cargo xtask vectors && cargo xtask freeze`；L0 全绿。
- **证据**：向量 diff + `cargo xtask vectors` 的 PASS 行；网关 CI 跑**同一批文件**（跨仓共享机制尚未存在，见风险 R-6）。
- **依赖**：M2.0。**红线**：理解错了要改向量，说明回到规范，不是改判据。

### M2.2 `FileKeystore` + DID 生成 + 落盘（2 天，**不参与发信**）✅ 2026-12-14

- **产出**：`aimail_host::Keystore` 的薄文件实现（`FileKeystore`）：**原语来自 did-sdk `keyvault-core`，文件布局仍用 aimail 冻结路径**；两地址互不覆盖；权限 700/600。
- **实现要点**：
  - 依赖钉 `keyvault-core`（did-sdk **0.3.0**，commit `c2c69ce`；未上 crates.io，按 git rev 钉），用 `crypto::ed25519::{sign_with_seed, verify}`（确定性）、`crypto::{encode_did_key, decode_did_key_pubkey}`、`crypto::blake2::blake2b256`；**不新增** `ed25519-dalek` / `bs58` 直接依赖。
  - **不用** `keyvault-core::FileKeystore`：它要求密码（`new(path, password)`）、async，并按 `chain-account/`、`participant-did/`、`client-did/` 命名空间 + `index.json` 存；与冻结的 `did/keys/<keyid>/{seed,meta}` 和无密码 UX 不兼容。
  - seed 32B 来自 OS RNG；`did/keys/<keyid>/{seed,meta.json}` `0600`，目录 `0700`；`keyid` 由公钥派生；`primary.json` 按 purpose 指针。
  - `sign` 只接受 `MailSigning` 用途（N30）；`rotate` 只换指针，旧 key 仍可读。
  - **不改变发信行为**：M2.2 不接签名调用（M2.3 才接）。
- **验收**：往返单测（生成→落盘→重读→签名→验签，固定 seed 的签名逐字节可复现）；`ls -l` 断言 600/700；同一根下两地址 key 不同；`cargo xtask freeze` PASS。
- **证据**：单测输出 + 权限日志；`git diff` 证明 `send.rs` 未动。
- **依赖**：M2.1。

### M2.3 出站签名（3 天）✅ 2026-12-14

- **产出**：SDK 内存缓存 agent 签名（唯一来源 whoami、批准即失效）；SDK 拼尾 → `Content-v1` 投影 → 七行 → `DID-Signature` 头；`body_signed` 随发送请求交给网关；无 key/VC 时发送失败。
- **插入点**：`aimail-tools/src/send.rs` 的 `send()`，在 `to_payload()` 调用（`:794`）之后、POST 循环（`:814`）之前——body、subject、header map、附件 `(name, bytes)` 唯一同时在作用域的位置。
- **实现要点**：
  - **签名来源与缓存**（新增 `aimail-host::signature_cache`，进程全局、按地址键；`aimail-tools` 增加 `aimail-host` 依赖）：
    - 缓存只区分"未取过"与"已取（含空）"：已取 ⇒ 直接用（空则不加尾）；未取过 ⇒ 通过 `Sender::get("/api/v1/whoami")` 取 `agent_signature` 并写入。
    - **不做 TTL**：whoami **成功但 NULL / 空** ⇒ 写为"已取空"（之后不加尾，不重试）；whoami **失败** ⇒ 保持"未取"（本次不加尾，下次发信再拉）。失效（新批准 / bind）或重启会清空。
    - 只存内存：**不写绑定、不写文件**；工具 schema 与 FFI **不增加签名参数**，SDK 无法自行改写。
  - **失效点**：入站预处理识别 `[AIMail] Persona applied`（系统邮件）⇒ `invalidate(收件地址)`；`aimail_address(bind)` 成功后也 `invalidate`；进程重启自然清空。
  - **端口**：`Sender` 增加 `fn get(&self, path: &str) -> Reply`；py/node 的 `HttpSender` 用同一个 `signed_headers_for(..., "GET", ...)` 实现；whoami 路径放 `contract::endpoints::WHOAMI`。
  - **拼尾**：`signed = raw_body + "\n\n-- \n" + cached_signature`（缓存为空则不加尾）；然后算 `bh`/`rh`、签七行、发头。修正 `OutboundMessage` 注释/实现矛盾，并给它第一个生产调用者。
  - **`body_signed`**：把 `signed` 原样放进 `/api/v1/send` 的新字段；>1 MiB 不带（收件方 `not_verifiable`）。
  - 失败路径：whoami 成功但为空 ⇒ 无尾照发、不重试；whoami 失败 ⇒ 无尾照发、**下次发信重试**（agent 签名是展示层，不阻塞 DID）；无 key / 无 VC / 权限不足 ⇒ **发送失败**（`did_unavailable`）。
- **验收**：缓存 miss → whoami 一次；`[AIMail] Persona applied` → invalidate → 下一封重新 whoami；whoami 失败 → 无尾；下一次发信再次 whoami，成功后才缓存；多行签名/无签名/CRLF 三种字节正确；工具 schema 无签名参数；网关收到的正文只有一个 `--`。
- **证据**：whoami 调用计数 + 缓存失效日志 + 拼尾字节向量 + 头 dump + 发送失败用例。
- **依赖**：M2.2。
- **集成状态（2026-12-14）**：M2.5 的发行还没有写 `did_anchor_id`，所以现有绑定全部返回 `did_unavailable`。这是 D-5 的预期 fail-closed 状态；端到端要等 M2.5 落地。

### M2.4 入站：复算 → 验签 → 锚定 → 裁决 → 三态 + ack（4–5 天，**核心裁决 ✅ 2026-12-14；接线待做**）

- **产出**：`aimail-engine::verify`（纯裁决，依赖 protocol/host/types）+ `HttpAnchorResolver`（1.5s 硬超时、负缓存、限流）+ 投递链接线 + 审计副本 + ack。
- **实现要点**：
  - **输入**：`InboundEnvelope`（从 `RawDelivery.payload` 解析；`did` 对象里的 `body_signed`、`rcpt_*_raw`、附件描述、`gateway_time`）；附件字节通过注入的 fetch 闭包取。**不采信网关给的任何哈希**（载荷里本来也没有）。
  - **裁决**：按 §3.1 的 13 步顺序产出 `(Verdict, Option<Reason>, facts)`；`facts` 含 7 项检查的中间值（台账/证据可复现）。
  - **接线**：`PullService::advance` 在 `preprocess()`（`service.rs:1044`）之后、`router.route()`（`:789`）/返回 `Step::Deliver`（`:819`）之前调用；**无开关，永远验**。
  - **三态映射**：证据确凿的失败（`Reject`）⇒ 写 `did/rejected/<mail_id>.json`（含 reason、header、facts）→ 不交宿主 → **ack** → 台账 `did dropped` → 进 `seen`；降级（`AcceptWarn`/`AcceptFlag`：`did_absent`/`not_verifiable`/`chain_unavailable`/`attachment_fetch_failed`）⇒ 照投 + reason；全过 ⇒ 照投。
  - **ack 不能依赖 `HostVerdict`**：`feed()` 现在只对 `Accepted/Unconfirmed` ack（`service.rs:908-925`）。Dropped 需在 `finish_round`（`:1602`）前把 id 放进 `landed`，并保留在去重集合（审计副本算落地）。
  - **锚定**：`vc` → `GET /api/v1/did/anchor/{id}`；超时/不可用 ⇒ `chain_unavailable`（收+标记，不拒）；撤销优先于过期；类型不符先于哈希不符。
  - **附件**：先取再算；取不回 ⇒ `attachment_fetch_failed` 并跳过 `bh` 比对；取回后替换一字节必须落 `body_hash_mismatch`。
- **验收**：12 条反向用例逐条落 reason；拒收有审计副本 + 已 ack + 下一轮 pending 归零；台账能区分 `verified`/`failed`/`not_verifiable`/`absent`；`chain_unavailable` 不拒。
- **证据**：每条用例的台账行 + 审计副本 + pending 查询；`verify` 的单测表（一条一测）。
- **依赖**：M2.3、M2.5（载荷要带 `did` 与 `body_signed`）。
- **已完成（M2.4a）**：`aimail-engine::verify`（纯函数；`AnchorAnswer` 注入；11 条反向用例已过）。剩余：`HttpAnchorResolver`、`PullService` 接线、`did/rejected` 审计副本、Dropped 的 ack 编排。

### M2.5 网关（独立仓，5–8 天，W1–W2 并行）**网关侧已落地（2026-12-14）：发行/代理/载荷/头/删追加；SDK 绑定与外部 `body_signed` 载体待做**

基线：tag `M1` = `6c5b85d`（v1.0.26），分支 `M1`；M2 在 `main`。

| # | 事项 | 落点（v1.0.26） | 验收 |
|---|---|---|---|
| 1 | 头白名单透传 `DID-Signature`（字节不变、缺失照发） | `src/core/smtp/mx_deliverer.rs:26` 白名单；`sender.rs:329`、`mx_deliverer.rs:270` 复用 | 单测：带/不带头各一封，收件方 dump 与发送值逐字节相同 |
| 2 | 载荷 `did` 对象（`signature`/`body_signed`≤1MiB/`rcpt_*_raw`/`attachments[{id,filename}]`/`gateway_time`/`results`） | `webhook.rs:109` `to_webhook_payload`；`http.rs:3166` 批次组装 | JSON 断言：**禁止字段名 `bh`/`rh`/`hash`**；超 1 MiB ⇒ 不带 `body_signed`（SDK 判 `not_verifiable`） |
| 3 | **`body_signed` 载体**：网关把 SDK 随 send 请求带来的 `body_signed` 原样带出；内部直投直接进 `did` 对象，外部写成 MIME 部件 `application/vnd.aimail.body-signed`，入站解出后进载荷 | `send.rs` 7b 段（内部直投）+ `smtp/sender.rs` / `mx_deliverer.rs`（写部件）+ `smtp/receiver.rs`（解出） | 内部/外部两条路径拿到同一份字节；替换一字节 ⇒ `body_hash_mismatch` |
| 4 | `GET /api/v1/did/anchor/{id}` 只读代理（≤1.5s、负缓存、限流） | 新路由 + 新表 `did_anchors` | 契约测试 + 超时用例（SDK 侧 `chain_unavailable`） |
| 5 | 最小发行（绑定+激活合并一次请求；幂等；结构化错误） | `activation.rs`（新字段 `did` + `proof_signature`；返回 `did_anchor_id` + 内联 VC） | 幂等用例（同 did+address 返回既有）；错误码表；**fail-closed** |
| 6 | 尾部停写：网关不再追加 agent 签名（D-3） | 删除 `send.rs:96-102` 的 `agent_signature` 追加 | 新客户端不双尾；未签名请求不再被网关补尾 |
| 7 | 命名改名（避开既有 `anchor_id`，D-4） | 表/路由/响应字段 | 同一响应里不再出现两个 `anchor_id` |

- `whoami` 是 agent 签名的**唯一来源**，M2.5 必须保留该字段与路由；SDK 只在缓存空/失效时调用。
- **硬约束**：网关是**独立仓**，按 M1 既定顺序**网关先发版**；本仓随后抬 `tests/env/pins.env`（`GATEWAY_VERSION` + 4 个 sha256）。网关侧任何 DID 行为不得在旧 tag 上"顺手带出"。
- **证据**：网关单测/集成测试 + 新 tag 的四平台资产 + 本仓 pins diff。

### M2.6 `did status`（取消，0 天）

- **理由**：见 D-8。没有"发件方何时知道没 verified"的场景；收件侧原因在台账与 `did/rejected` 里，是按邮件的。
- **替代**：若运维需要，M3 做一个只读 CLI（读绑定与台账），不进 agent 工具面、不动 `tool-spec.json`。

### M2.7 审计行与证据（1 天）

- **产出**：收件方 `did verify` / `did dropped` / `anchor` 三类行，字节与常量表一致；`did dropped` 行能唯一定位审计副本。
- **实现要点**：
  - 三条模板都已在 `AUDIT_TEMPLATES_DID` 里，**不新增模板、不为模板抬 ABI**；`did sign` 不做（D-7）。
  - 渲染走 `LedgerTemplate`（构造器私有，只能在 `contract/src/ledger.rs` 新增常量并扩 `ALL`）；
  - `ledger_line` 的 FFI 映射加 `did.*` 名字（`bindings/aimail-py/src/lib.rs:1013`），TS 侧同步；
  - capability 置真（`did-sign`/`did-verify`）会改 `capabilities()` 的返回值；四端同发，是否抬 ABI 由发布评审定（值不在冻结面上，但行为变了）。
- **验收**：行字节逐字一致；L0 的 `gen --check` 与 `freeze` 绿；四端同版本包。
- **证据**：审计日志样本 + 常量表对照 + `cargo xtask abi` 输出。

### M2.8 回滚演练与门禁（3–4 天）

- **产出**：回滚演练记录（回退版本 = 回滚，不是逐封开关）；L2 签名 stage；L3 C14–C18。
- **实现要点**：
  - **没有运行时策略开关**（D-5）：`Off` 档不可达，`Record` 不作为可选档；拒收只发生在证据确凿的失败，降级照投。
  - 回滚演练：把 M2 SDK 回退到 tag `M1` 的构建，确认旧版本仍能收发（`did_absent` 入站照收），且网关新版本不因旧 SDK 未签名而拒发（网关只在有签名头时处理 DID）。
  - L2：新增 `tests/L2/hosts/cases/s10_signing.sh` 并在 `run-matrix.sh:218-232` 的 `case` 里注册（**不注册 = 静默跳过**），宿主 hook 产出 `s10_signing.json`，archive 进 `EV_DIR`，并在 `GATE.md` 加 stage 行。
  - L3：`tests/L3/lib/checkpoints.sh:18` 的 `L3CP_IDS` 追加 `C14 C15 C16 C17 C18`，`l3cp_title:22-40` 加标题，**每个 journey 都要记录**（缺记录 = MISSING = 失败）；`docs/l3-loop-checkpoints.md` 同步。
- **验收**：§7 的 A/B/C 三组全绿（C4 已取消，C5 改写）；C6 六宿主 L2（当前 L2 覆盖 4 宿主，口径按 M1 报告）。
- **证据**：回退演练日志；L2 `results.txt`（PASS/RED/GAP）；L3 的 `checkpoints summary` 与运行 ID。

### M2.9 发行与证据包（2 天）

- **顺序**：网关 tag → 本仓平台包/主包 → PyPI → 抬 pins → L3 矩阵 → 证据包。
- **证据包**：每格 A/B/C 的台账、审计副本、pending 查询、头 dump、向量对照、L2/L3 运行 ID。
- **红线**：证据至少两个来源（执行端 + 台账/云端）；单侧证据不算。

---

## 7. 验收映射（A/B/C → 任务 → 测试 → 证据）

### 7.1 正向闭环

| # | 用例 | 任务 | 怎么测 | 证据 |
|---|---|---|---|---|
| A1 | A 签 → 网关纯转发 → B 独立 `verified` | M2.3/M2.4/M2.5 | 同一网关，A→B 两实例；网关不写结论头 | B 侧台账（7 项中间值）+ A 侧头 dump |
| A2 | 跨机跨宿主（dsh→hermes） | M2.8 | L3 双宿主；不同 runner | 两侧台账 + 运行 ID |
| A3 | 0/1/2 附件；替换一字节 | M2.1/M2.3/M2.4 | 向量 + 三封真实邮件 + 一份替换字节 | 每种情形台账 + 哈希中间值 |
| A4 | 撤销/过期 | M2.4/M2.5 | 手工撤销后新邮件；`valid_until` 过期 | 锚定记录 + 台账 reason |

### 7.2 反向矩阵（12 用例，B1–B10）

| 用例 | 期望 | 主要落点 |
|---|---|---|
| 改正文一字节 | `body_hash_mismatch` | M2.4 verify |
| 改头 `To` | `rcpt_hash_mismatch` | M2.4 |
| 只改 `bh` 回显 | `body_hash_mismatch`（归因到回显） | M2.4 顺序 |
| 改 `did` / 换签名 / 搬别人签名 | `signature_invalid`（三例） | M2.4 |
| 改 `t` 超 ±300s | `timestamp_out_of_window` | M2.4 |
| 伪造 `vc` | `anchor_not_found` | M2.4 + 代理 |
| 未签名（外部/历史） | `did_absent` → 照收（无策略开关） | M2.4 |
| 载荷缺 `body_signed` | `not_verifiable` → 收 + 告警 | M2.4/M2.5 |
| 伪造 `DID-Auth-Results` | 不影响 SDK 判定（只记录） | M2.4 |
| 锚定代理超时 | `chain_unavailable` → 收 + 标记，**不拒** | M2.4/M2.5 |

### 7.3 语义门禁

| # | 判据 | 任务 | 证据 |
|---|---|---|---|
| C1 | 每次 Enforce 拒收都有 `did/rejected/<mail_id>.json` | M2.4 | 文件 + 内容 |
| C2 | 拒收已 ack，下一轮 pending 归零 | M2.4 | 台账 + pending 查询 |
| C3 | 台账能区分 `verified` / `failed` / `not_verifiable` / `absent`（无 Record 档） | M2.4 | 四条台账 |
| C4 | ~~`Enforce → Record` 立即生效~~ **已取消（D-5：无运行时策略开关）** | — | 改为版本回退演练 |
| C5 | 新 SDK 无未签名发送路径（无 key/VC ⇒ 发送失败）；未签名入站按 `did_absent` 照收 | M2.3/M2.4 | 发送失败用例 + 未签名入站台账 |
| C6 | 六宿主 L2 全绿 | M2.8 | 运行 ID + 证据目录 |

> C5 不再是 M1 diff：`AIMAIL_DID` 已取消（D-5）。`tag M1` 仍有用——用于 `did_absent` 入站路径的字节对照，以及回退演练（回退 = 回退版本，不是逐封开关）。

---

## 8. 四周排期（按依赖，不按日历硬凑）

假设 D1 = 2026-12-14（周一），单人主线 + 网关并行；若人力不同，按"完成判据"而不是日期挪。

| 周 | 主线（本仓） | 并行（网关） | 周末出口 |
|---|---|---|---|
| W1 12-14 → 12-18 | D1 M2.0 决策/契约/版本线；D2–D3 M2.1 向量 + 实现；D4 M2.2；D5 M2.3 本地闭环 | M2.5 事项 1/6/7（头、尾部、命名） | 本地 A→B `verified`；向量全绿；L0 绿 |
| W2 12-21 → 12-25 | M2.4 骨架（verify + 三态 + 审计副本 + ack） | M2.5 事项 2/3/4/5（载荷、`body_signed` 载体、代理、发行）；**staging tag** | 12 条反向矩阵对 mock 全绿；网关 staging 可用 |
| W3 12-28 → 01-01 | M2.4 联调真实网关；M2.7 收口；capability 置真 | M2.5 正式 tag + 四平台资产 | pins 抬完；拒收 + ack 成立 |
| W4 01-04 → 01-08 | M2.8 回滚/门禁 + L2 s10 + L3 C14–C18；M2.9 发行 | 观察/热修 | A/B/C 三组证据齐全；M2 出口评审 |

> 元旦在 W3，已按"W3 只排联调与收口"留了缓冲；如果网关发版滑到 W3，M2.8 顺延、W4 只做门禁。

---

## 9. 风险登记

| # | 风险 | 触发信号 | 处置 |
|---|---|---|---|
| R-1 | `body_signed` 只走同网关捷径 | 外部/跨网关联调时 SDK 只拿到 `not_verifiable` | D-1 已裁决随邮件走；M2.5 必须同时做内部直投与 MIME 部件两条路径 |
| R-2 | 网关先发版滑期 | staging 二进制没有 DID | 本仓 M2.4 用本地二进制/录制载荷跑；L3 顺延 |
| R-3 | 尾部双重追加 | 收到正文带两个 `-- ` | D-3：网关删除追加（不是"有头才停"），并发版测试 |
| R-4 | 命名冲突 | 同一激活响应两个 `anchor_id` | D-4 改名；代码审查加 grep 检查 |
| R-5 | capability 置真导致四端不一致 | L0 `gen --check` 红；ABI 不匹配 | `capabilities()` 四端同改；是否抬 ABI 由发布评审定，不新增工具/模板 |
| R-6 | 向量跨仓共享机制不存在 | 网关自己写一份判断 | M2.0 定"vendored + 同文件"或 git submodule；两条 CI 都跑同一批文件 |
| R-7 | 旧地址重新激活的产品口径 | 用户升级后 `did_absent` | 对外文档写清楚；`did_absent` 的解释写进台账/支持手册（不做工具） |
| R-8 | did-sdk 依赖漂移 | 本地 checkout 0.2.1 仍含旧邮件层，误用会把 `DID-Signature-v1.` 带回来 | 依赖钉 0.3.0 的 rev `c2c69ce`；评审时 grep 旧邮件层 0 命中 |
| R-9 | L2/L3 夹具漂移 | 默认宿主不一致（workflow `openclaw hermes` vs 脚本 `dsh pi`） | M2.8 前统一默认值，写进 GATE |
| R-10 | 冻结面被"顺手改" | `cargo xtask freeze` 红 | 改冻结面 = ADR + abi；M2 不允许 |
| R-13 | whoami 持续失败 ⇒ 每封发送都重试一次 | 网关不可达时每封多一次 GET | 失败不缓存（保持未取），只有成功才写缓存；这是 D-3 的取舍：失败时重试，成功空值不重试 |
| R-11 | 内部直投绕过 MIME，外部走 MIME | 两条路径的 body 字节不一致 | D-1 的 `body_signed` 是唯一判据；两条路径各写一条用例 |
| R-12 | 网关本地仓落后于 origin | 用旧 commit 打基线 | 已 fast-forward 到 `6c5b85d`；M1 标签就钉在这个点 |

---

## 10. 开工清单（D1 照着做）

```text
[ ] 复核 tag/branch：git rev-parse 'M1^{}' == ba4f704f；git switch M1 能切（有 ambiguous 警告属正常）
[ ] 复核 8 项裁决（D-1..D-8）并写进契约锁定文档（含 D-2 的规范化清单）
[ ] 确认网关仓能拉、能本地跑测试；确认 M1 基线 tag = `6c5b85d`（v1.0.26）与 pins 一致
[ ] 建三个向量文件骨架（mail_content_v1 / mail_sign_v1 / anchor_binding_v1），先只放 why + 一个必然失败的 case
[ ] 把 M2.1 的 5 处注册清单贴进 PR 模板（漏一处就红）
[ ] 确认 did-sdk 依赖钉在 0.3.0 的 rev `c2c69ce`（本地 `~/Desktop/chains/did-sdk` 是 0.2.1，含旧邮件层，不能用）
[ ] 跑一次 L0 基线：bash tests/L0/run.sh（需要可写 cargo registry 与网络；受限环境改用 CI）
[ ] 确认 `GET /api/v1/whoami` 的 `agent_signature` 字段和认证头在 py/node 两个 `Sender` 实现里都能拿到
[ ] 确认 L2 的 gate/rustup 遗留已修（M1 报告 §5.2）
[ ] 确认缓存语义：未取（含失败）vs 已取（NULL/空=空签名），无 TTL；失败下次重拉，成功空值不重拉；失效点 = `[AIMail] Persona applied` 与 bind 成功
[ ] 给 M2.4 写 12 条反向用例的空壳（每条一个 `#[test]`，先红）
[ ] 给 C5 准备 `git worktree /tmp/aimail-m1 'M1^{}'`
[ ] 把本文 §3.1 的 reason 优先级表变成 verify 的测试表（一条一测）
```

**不要做的事**（违反任何一条，M2 不算完成）：

1. 不要新增 `AnchorLookup` 之类的第二个端口；实现 `AnchorResolver`。
2. 不要为了"跑通"而把 `not_verifiable` 记成 `verified`，或把 `chain_unavailable` 当拒收。
3. 不要在载荷里放任何哈希（`bh`/`rh`/`hash` 字段名都不许出现）。
4. 不要二次计算 `bh`/`rh`（N6）：对象与回显必须同一个变量。
5. 不要把 `did_absent` / 未验证当"已验证"；台账必须能区分四种结论。
6. 不要在网关里复用 `anchor_id` 表达 DID 锚定。
7. 不要给 `DeliverOutcome` 加第四态；降级走 `Delivered` + reason。
8. 不要在未签名的正文上盖签名头；失败就不签、照发、留 `did_unavailable`。
9. 不要改工具名/参数面、激活流程、welcome 链路。
10. 不要在没有 ADR 的情况下改冻结面（类型/枚举/模板/布局/端口）；`abi minor` 只允许加法。

---

## 附录 A：命令速查

```bash
# 本仓
cd rust && cargo test -p aimail-protocol -p aimail-engine
cd rust && cargo xtask vectors && cargo xtask freeze && cargo xtask gen --check
bash tests/L0/run.sh

# L2（CI，需 docker + bash5）
bash tests/L2/hosts/run-matrix.sh --host dsh --sdk ts --stages "s1 s2 s10"

# L3（CI；本机无 gh 时用 UI）
gh workflow run l3-matrix.yml -f cell=linux-amd64 -f agents="dsh pi"

# 网关
cd /path/to/aimail-gateway && cargo test && cargo build --release
# 发版后：改 tests/env/pins.env 的 GATEWAY_VERSION 与四个 sha256

# 网关 M1 基线（本地）
cd ~/Desktop/chains/aimail-gateway && git show-ref | grep -E 'refs/(heads|tags)/M1'

# C5 的字节对照（did_absent 入站路径 / 回退演练）
git worktree add /tmp/aimail-m1 'M1^{}'
```

## 附录 B：文件索引（M1 基线，按改动概率排序）

| 文件 | M2 角色 |
|---|---|
| `rust/crates/aimail-protocol/src/lib.rs` | 新增 `mail` / `anchor` 模块（当前仅 Content-v1 头 + `rh`） |
| `rust/crates/aimail-host/src/lib.rs` | `FileKeystore`、`HttpAnchorResolver` 实现；`signature_cache`（进程内存、按地址） |
| `rust/crates/aimail-tools/src/send.rs` | 出站尾部 + 投影 + 七行 + 头（`:687`/`:794`/`:814`） |
| `rust/crates/aimail-transport/src/service.rs` | 入站裁决接线 + ack（`:789`/`:819`/`:908`/`:1602`） |
| `rust/crates/aimail-engine/src/` | 新增 `verify`（纯裁决，可单测） |
| `rust/crates/aimail-store/src/lib.rs` | 已有 `put_key`/`write_rejected`，M2 首次调用 |
| `rust/crates/aimail-types/src/lib.rs` | 载荷 serde rename/alias（D-2）；`OutboundMessage` 注释修正 |
| `rust/crates/aimail-contract/src/{lib,ledger}.rs` | 协议版本常量、`did.*` ledger 模板名 |
| `rust/xtask/src/{freeze,main}.rs` | 向量注册、枚举数组、abi、协议版本检查 |
| `rust/bindings/aimail-py/src/lib.rs`、`aimail-node/src/lib.rs` | `capabilities` 置真（`did-sign`/`did-verify`）；如需新 FFI 导出再加 |
| `tests/L0/pysdk/test_conformance_vectors.py`、`tssdk/.../test/conformance-vectors.test.ts` | 新向量的两端执行器 |
| `tests/L3/lib/checkpoints.sh`、`docs/l3-loop-checkpoints.md` | C14–C18 |
| `tests/L2/hosts/run-matrix.sh`、`cases/s10_signing.sh`、`GATE.md` | 签名 stage |
| `tests/env/pins.env` | 网关版本与 sha256 |

## 附录 C：本文与交接文档的差异摘要（给评审用）

1. 端口名纠正（`AnchorResolver`，且已有 Delegated 实现）。
2. 网关"anchor 零命中"纠正为"同名不同义"，并要求改名。
3. 向量入口/注册从 1 处变 5 处。
4. 尾部归属从"无实现"纠正为"网关在拼"，并升级为跨仓决策。
5. `did sign` 模板缺失（裁决不做）、枚举冻结不编译这两个"文档与代码不一致"。
6. `DeliverOutcome` 未接入、ack 只认 `HostVerdict` 的实现级事实。
7. 策略默认值冲突 → 已裁决删除 `AIMAIL_DID`/Off（D-5）；`body_signed` 载体 → 已裁决随邮件走（D-1）。
8. 增加 M2.0（契约锁定）与 M2.9（发行证据）两个交接文档没有的阶段。
9. 原语依赖纠正为 did-sdk 0.3.0 `keyvault-core`（D-6）；本地 did-sdk 是 0.2.1，含旧邮件层。
10. 网关基线补记：tag `M1` = `6c5b85d`（v1.0.26），分支 `M1`。


> M2 收口：见 `docs/aimail-m2-summary.md`（发布物、六宿主证据、openclaw 修复、L3 不在范围）。
