# M2 契约锁定（wire schema / 规范化 / 版本 / 向量）

状态：M2.0 冻结记录 v1（2026-12-14）。
上位：[`aimail-m2-execution-plan.md`](aimail-m2-execution-plan.md) §4（裁决）、[`aimail-protocol-spec.md`](aimail-protocol-spec.md)（字节规范）。
本文件把"两边各写一版就会漂移"的部分钉成**可执行**的契约：网关的 JSON、SDK 的规范化、reason 的优先级、版本线和向量。改这里等于改协议，必须同时抬版本。

---

## 1. 网关 → SDK 的 `did` 载荷（唯一线名）

只对带 `DID-Signature` 的记录追加；**载荷里不出现任何哈希**（A2）。

```json
{
  "did": {
    "signature": "DID-Signature: v=1; did=\"did:key:…\"; t=1765144656; s=…; vc=\"chain:…\"; bh=\"sha256:…\"; rh=\"sha256:…\"",
    "body_signed": "<发送方哈希过的精确 UTF-8 文本>",
    "rcpt_to_raw": ["alice@test.local"],
    "rcpt_cc_raw": ["bob@test.local"],
    "attachments": [{ "id": "att_1", "filename": "q3.pdf" }],
    "gateway_time": 1765144660,
    "results": "result=unknown; integrity=delegated; address=verified"
  }
}
```

| 字段 | 类型 | 限制 | 缺失/超限的判定 |
|---|---|---|---|
| `signature` | string | unfold 后 ≤ 998 octets | 缺失 ⇒ `did_absent`；解析失败 ⇒ `signature_invalid` |
| `body_signed` | string (UTF-8) | ≤ 1 MiB | 缺失/超限 ⇒ `not_verifiable` |
| `rcpt_to_raw` / `rcpt_cc_raw` | array[string] | 原样信封值 | 缺失 ⇒ `not_verifiable` |
| `attachments` | array[`{id, filename}`] | 不含哈希 | 取不回字节 ⇒ `attachment_fetch_failed` |
| `gateway_time` | integer (unix s) | — | 缺失 ⇒ `not_verifiable` |
| `results` | string / object | 只记录 | **永不参与判定**（N10） |

Rust 侧 `aimail-types::DidEnvelope` / `AttachmentRef` 必须用 `#[serde(rename)]` 对齐上表，旧字段名保留为 `alias`；**不得**在 SDK 侧另起一套线名。

## 2. 规范化（强制，没有"可选"）

| 对象 | 规则 | 违反 |
|---|---|---|
| `from` | 去显示名/尖括号 → 去空白 → 小写 → 恰好一个 `@`；发送与接收用同一个 `canonical_from()` | `not_verifiable` |
| `subject` | unfold 后的头值；不得含 CR/LF | `not_verifiable` |
| `body` | `\r\n`/`\r` → `\n`；每行去行尾空白；去末尾空行；有内容时末尾补一个 `\n`；空正文规范化为空串 | 由 `body_hash` 直接体现 |
| `rcpt_*` | 原样数组；`rh` 的规范化（去显示名、addr-spec、小写、去重排序、`\n` 拼接）在 SDK 内完成 | `rcpt_hash_mismatch` |
| `attachments` | `filename` 按 UTF-8 哈希；`file_hash` 由 SDK 下载字节后自己算 | `attachment_fetch_failed` / `body_hash_mismatch` |
| `gateway_time` | 网关接收时刻（秒）；只作时钟基准 | 缺失 ⇒ `not_verifiable` |

## 3. 七行对象与头

```text
DID-Signature-v1\n
{did}\n
{from}\n
{t}\n
{vc}\n
{bh}\n
{rh}\n
```

- `bh` = `sha256:<64hex>` of the **whole `Content-v1` projection**（R24）；`rh` = 收件人集合哈希；`vc` = `chain:<anchor_id>`；每行含末行都以 `\n` 结尾（N1）。投影里的 `sha256:<body_hash>` 是嵌套的正文哈希，`bh` 覆盖它 + subject + 附件行。
- 头：`DID-Signature: v=1; did="…"; t=…; s=…; vc="…"; bh="…"; rh="…"`；参数顺序由 `DID_SIGNATURE_PARAMS` + `rh` 决定。
- 解析（N5）：先 unfold；unfold 后 > 998 拒绝；重复参数拒绝；未知参数保留；缺 `rh` 不是解析失败（后续 `signature_invalid`）。
- 归因顺序：先比对回显（`bh`/`rh`），再验签；验签始终权威（N8）。

## 4. reason 优先级（一条一测）

| 序 | 条件 | reason | Verdict |
|---|---|---|---|
| 1 | 无头 | `did_absent` | Absent（照收） |
| 2 | 版本/方法不支持 | `did_unsupported` | AcceptWarn |
| 3 | 头解析失败 / 缺必填参数 / 缺 `rh` | `signature_invalid` | Reject |
| 4 | 缺 `body_signed` / 超 1 MiB / 未知 `enc=` | `not_verifiable` | AcceptWarn |
| 5 | 附件取不回 | `attachment_fetch_failed` | AcceptFlag（跳过 `bh`） |
| 6 | 本地 `bh` ≠ 头 `bh` | `body_hash_mismatch` | Reject |
| 7 | 本地 `rh` ≠ 头 `rh` | `rcpt_hash_mismatch` | Reject |
| 8 | 七行验签失败 | `signature_invalid` | Reject |
| 9 | `t` 与 `gateway_time` 差 > ±300s | `timestamp_out_of_window` | Reject |
| 10 | 锚定不存在 / 代理超时 | `anchor_not_found` / `chain_unavailable` | Reject / AcceptFlag |
| 11 | 类型 / 重建哈希不符 | `anchor_type_mismatch` / `anchor_hash_mismatch` | Reject |
| 12 | 已撤销 / 已过期（撤销优先） | `anchor_revoked` / `anchor_expired` | Reject |
| 13 | 全过 | — | Accept（`verified`） |

实现：`aimail-engine::verify`（纯函数，anchor 由 `AnchorAnswer` 注入）；`issuer_did` 从锚定记录的 `extra` 读取（网关代理原样返回）。

## 5. `body_signed` 的边界

- 由**发送方**给出，网关**原样携带，不从 body 重建**。
- 同网关直投：直接进 `did` 对象；外部投递：写成 MIME 部件 `application/vnd.aimail.body-signed`，入站解出后进载荷。
- > 1 MiB 不带 ⇒ `not_verifiable`；缺失 ⇒ `not_verifiable`。
- 为什么需要它：两条投递路径的 body 都经过处理（内部 `bodyproc`、外部 MIME→Markdown），交付的 body 不等于签署字节（见执行计划 §2.5）。

## 6. agent 签名的内存语义

- 签名**只在 SDK 进程内存**，按地址键；不落盘、工具/FFI 无签名参数。
- 缓存只区分"未取过"与"已取（含空）"：
  - 未取过 ⇒ `GET /api/v1/whoami`，成功则写缓存（NULL/空记为已取空）；
  - **whoami 失败 ⇒ 保持未取**，本次不加尾，下次发信重拉；
  - 已取空 ⇒ 不加尾，不重拉；
  - `[AIMail] Persona applied`、`aimail_address(bind)` 成功、进程重启 ⇒ 清空。
- 尾部：`body + "\n\n-- \n" + signature`（空则不加），**先拼尾、再哈希**（N3）。
- 网关删除自己的追加逻辑，`whoami` 的 `agent_signature` 仍保留（唯一来源）。

## 7. 版本线与抬版规则

| 线 | 当前值 | 位置 | 何时抬 |
|---|---|---|---|
| abi | `1.19` | `aimail-contract` | 新增 FFI/可选字段/枚举变体（minor）；破坏性改（major） |
| 邮件协议 | `mailproto 0.1` | `MAIL_PROTOCOL_VERSION` | `Content-v1` / 七行 / 头语法不兼容变化 |
| 锚定协议 | `anchorproto 0.1` | `ANCHOR_PROTOCOL_VERSION` | 三种 preimage / `payload_hash` 规则变化 |
| 产品 | pyproject 版本 | `pyproject.toml` + `pysdk/aimail/__init__.py` | 发行 |

`cargo xtask freeze` 现在真的检查这两个常量（不再只检查规范文件存在）。

## 8. 向量与门禁

| 文件 | 钉住什么 | 执行 |
|---|---|---|
| `mail_content_v1.json` | 正文规范化、`bh`、附件行、0/1/2 附件 | `cargo xtask vectors` |
| `mail_sign_v1.json` | 七行字节、unfold/998/重复/未知参数、缺 `rh`、v2 拒绝、render 回环、`from` 与 `rh` 规范化 | 同上 |
| `anchor_binding_v1.json` | 三种 preimage、BLAKE2b-256、生命周期与检查顺序 | 同上 |

- 期望字节由 `rust/crates/aimail-conformance/scripts/gen_m2_vectors.py` 用 Python `hashlib` 独立生成，不由被测 Rust 实现生成。
- Python / TypeScript 侧在 `DECLARED_GAPS` 里声明（M2.1 是 kernel-only；两端经内核消费，不重写第二份字节实现）。
- 门禁：`cd rust && cargo test -p aimail-protocol && cargo xtask vectors && cargo xtask freeze && cargo xtask gen --check`。

---

改本文件的任何线名、规范化或优先级，都视为协议变更：先改向量，再改实现，最后抬 `mailproto`/`anchorproto`（必要时同时抬 abi）。


## 9. 绑定发行（M2.5 网关侧已落地）

激活请求 `/api/v1/activate-address-code` 新增三个字段（均为可选；不带 DID 时保持 M1 行为）：

| 字段 | 含义 |
|---|---|
| `did` | `did:key:z…`（Ed25519） |
| `proof_ts` | Unix 秒，±300s |
| `proof_signature` | base64url(no padding)，对下面四行签名 |

```text
AimailBind-v1
{code}
{email}          # 小写、去空白
{proof_ts}
{did}
```

每行含末行都以 `\n` 结尾。网关校验 `did` 控制权、时间窗、地址码后可重复提交（同 `did+address` 返回既有锚定）。响应新增：

```json
{ "did_anchor_id": "<64 hex>", "did_state": "bound", "issuer_did": "did:web:<host>" }
```

锚定记录由网关保存：`did_bindings(did,address,purpose,anchor_id)` + `did_anchors(anchor_id,anchor_type,issuer_did,payload_hash,revoked,valid_until)`。`payload_hash` = `blake2b:` over `EmailBinding-v1\n{did}\n{email}\n{issuer_did}\n`。

只读代理：`GET /api/v1/did/anchor/{anchor_id}` → `{anchor_id,anchor_type,issuer_did,payload_hash,revoked,valid_until}`；404 = `anchor_not_found`。

网关仓已通过 `aimail-protocol` 路径依赖复用 `AimailBind-v1` 与 `EmailBinding` preimage/哈希（本地为 sibling path；发版前改为 pin 的 git rev 或发布 crate）。

同网关投递的 `did` 对象已由网关 `to_webhook_payload` 生成（`signature`/`body_signed`/`rcpt_*_raw`/`attachments`/`gateway_time`/`results`，无哈希）。M2.4b 入站顺序：`DeliveryVerifier` 在路由/宿主之前调用纯 `verify`；所有裁决都写 `did verify …`（接受也写 `accept reason=… anchor=…`），`Reject` 额外写 `anchor …`/`did rejected copy …`/`did dropped …`，`Reject` 也 ack（N33），只留 `did/rejected/<message_id>.json`，不进宿主、不进索引。`gateway_time` 必须由网关按 RFC 3339/SQLite 两种 `created_at` 形状解析为 Unix 秒。`ServiceConfig.hold_ms` 可缩短 aggregate long-poll（默认 50s）；Reject 的 e2e 证据是 `did/rejected/<id>.json` + `pending_acked acked=1`。

外部投递的锚定发现已落地：SDK 在签名的 `vc` 里写 `chain:<anchor_id>@<gateway_base_url>`（issuer 在签名对象内，不可篡改）；`verify` 只取 anchor id，`HttpDidVerifier` 仅当 issuer 精确命中 `ServiceConfig.anchor_sources`（JSON 数组，默认空）时才去该网关取锚定，否则只用本地代理。网关的 `GET /api/v1/did/anchor/{id}` 改为**公开只读**，跨网关不需要共享 API key。安全边界：`anchor_sources` 是运营方显式信任列表；不配置就没有跨网关发现。

外部投递的 `body_signed` 已由网关用 MIME 部件 `application/vnd.aimail.body-signed` 承载（inline、无文件名，接收端抽出后回填隐藏头；`DID-Signature` 同时保留），不再是邮件头。

网关依赖：`chain-sdk` + `aimail-protocol`。`aimail-protocol` 提供 preimage/哈希；`chain-sdk` 已升级到 did-sdk/keyvault-core `c2c69ce`（0.3.0），并公开 `resolve_did_key` / `verify_ed25519` / `verify_did_key_signature`，网关不再直接依赖 keyvault 或自带 did:key 解码。chain-sdk 的 subxt 已收进 `ChainProvider`（默认 `SubxtProvider`），可通过 `build_chain_mode_sdk_with_provider` 注入其他链 SDK。

---

