# 作用域先定，再谈工具：`webhook_secret` 退役

日期：2026-12-03 · py-core **7097 → 6969** · ts-core 7046 → **7042** · pytest 377 → 371

## 1. 作用域（owner ruling，本轮确认的口径）

**D1「内核拥有 HTTP」管的是契约运输：网关、以及契约规定的资源。**
宿主自己的投递 API（DeerFlow 的 `/api/threads/*`、OpenClaw 的 `/hooks/agent`）属于
**「把预处理好的载荷放进对应会话」**——这件事依赖宿主环境与会话模型，本就该在宿主侧完成。
所以门槛不是「所有 HTTP 都要走 Rust」，而是：

| 作用域 | 归谁 | 判据 |
|---|---|---|
| 契约运输（网关 REST、附件、联系人、SSE/长轮询） | **内核** | 签名、错误封套、超时、客户端 id 全在一处 |
| 宿主投递（把载荷交给宿主会话：thread/run、hooks、pi.sendUserMessage） | **宿主** | 会话模型、幂等键、启动窗口、读回语义只有宿主知道 |
| 宿主本地资源（发行缓存、profile 根、日志出口、配置/凭据） | **宿主** | 与宿主布局绑定 |

上一轮 deerflow 的四行 `carrier-allowed:` 按这个口径判为**宿主投递**——迁到内核客户端属于
"可以但不是必须"，代码保留（socket 共用、语义仍在宿主），但不再当作 D1 的缺口。
剩下的唯一 `carrier-allowed:` 行是 OpenClaw 的 `/hooks/agent` POST，同一作用域，同一处理。

## 2. `webhook_secret` 退役（owner ruling：CLI/bridge 已废）

这个字段存在只为一条已死的路：网关 push ⇒ 宿主入站端点验签。它带着
`webhook_url` 一起，属于「binding 里记录自己的入站端点」这件事，现在已经没有意义：
没有 push、没有监听器、内核的 pull service 直接把载荷交给宿主回调。

删掉的东西（四处，含冻结面）：

| 位置 | 删了什么 |
|---|---|
| `python/aimail/aimail_tools.py` | activation 时的本地生成（`existing_binding_webhook_secret() or new_webhook_secret()`）、`activate_address_code_persist` 往网关同步 secret 的整段（约 68 行，含两条诊断路径）、只服务该同步的 `list_system_domains` / `update_system_domain` 两个客户端方法、docstring 里那段说明 |
| `python/aimail/aimail_base.py` | `WEBHOOK_SECRET_HEX_BYTES`、`new_webhook_secret`、`existing_binding_webhook_secret`、`import secrets` |
| `rust/crates/aimail-store/src/binding.rs` | `persistable()` 里「`webhook_secret` 紧跟 `api_key`」的特例。现在只剩一条规则：`_` 前缀是调用方簿记、不落盘，其余字段按键序原样保留。**旧文件若仍带该字段，位置不变**（内核不再认识这个名字，也不会丢它） |
| `tssdk/.../src/core/types.ts` | `AgentConfig.webhook_url` / `webhook_secret` 两个可选字段 |
| 测试 | 删 `test_activation_secret_converges.py`（整份，主题就是那个同步）、`test_reactivation_reuses_the_landed_secret…`、provision/replay 相关的 6 条；`test_activate_address_code_persist.py` 改为断言**绑定里没有任何 `webhook*` 字段**、网关只被调用一次；`test_address_lifecycle.py` 的 fixture 去掉该键 |

冻结面与字节一致性没有受影响：`cargo xtask freeze` 7 面全 hold，
`compare-binding-bytes.py` 仍是 442 B 逐字节一致（golden 本来就不含该字段，
所以那个排序特例从来没有被 golden 覆盖——它只在真实旧文件上生效）。

## 3. 现在的计数

| 计数 | 之前 | 现在 |
|---|---|---|
| `carrier-allowed:` 行 | 1 | 1（OpenClaw `/hooks/agent`，宿主投递作用域） |
| `http-client` / `sse-parse` / `hmac-sign` / `fts-index` | 0 / 0 / 0 / 0 | 不变 |
| legacy L1 / L2 / L3 / L4 / L5 | 2 / 6 / 2 / 47 / 11 | 不变 |
| py-core | 7097 | **6969** |
| ts-core | 7046 | **7042** |
| pytest | 377 | 371（删的都是被删行为的用例） |

## 4. 下一步（等共识后执行）

按第 1 节的作用域，剩下的 68 个 legacy 命中里**全部属于内核**，没有一条属于宿主作用域：

1. 内核 preprocess 补齐（联系人注入、入站 meta/快照/索引、`direct_message`/`mentioned`），
   route 补 E1；
2. 三个宿主回调（dsh / pi / openclaw）删掉自己的预处理与路由，只保留「映射到会话 + 投递」；
3. 删 `preprocess.ts`(857 行) / `runtime/routing.ts` / `session-router.ts` / py `preprocess_inbound`
   / `v2/thread.py::resolve_session` 与 deerflow·hermes 的内联路由（L4 的 22+16）；
4. 内核导出 reconcile/ledger 行渲染，删宿主措辞模板（L4 的 9）；
5. L5：每个工具一个导出，宿主只留胶水。
