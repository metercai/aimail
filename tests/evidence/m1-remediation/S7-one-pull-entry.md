# S7 — one host-visible pull entry (`startAgentPull`)

日期：2026-12-03 · 契约面：pull（入站传输） · 影响：`tssdk/packages/agent-aimail`

## 1. 问题：三个入口，宿主各挑一个

`core/index.ts` 曾经同时导出三个「拿邮件」的入口：

| 入口 | 层 | 调用者 |
|---|---|---|
| `startPolling` | 单连接循环（transport 之上的最后一段胶水） | 仅内核内部 |
| `startSystemPull` | 一个已解析的 (AgentSystemId, Gateway) 聚合组 | pi、openclaw 的 tier-2 分支 |
| `startAgentPullEntries` / `startAgentSystemGroups` | 按 profile 枚举 + 分组 | pi、openclaw 的 no-pointer 分支、`agentLevel` |

同一个内核、同一个 transport，但宿主选不同入口就走不同代码路径。直接后果：账行（`event: inbound` /
`event: ack`）写在一个上层入口里时，走另一条入口的宿主（pi）**静默缺失**——这正是 L2 里 pi
「邮件进了链但没有账行」的形态。入口多于一个，宿主就有机会绕过一层。

## 2. 改法：一个入口，两种真实的问法

`startAgentPull(opts): Promise<AgentPullHandle[]>`，判别式是 `'gatewayUrl' in opts`：

| 宿主要问的事 | 传什么 | 内部落到 |
|---|---|---|
| 「武装这个已解析的组」（hub/代表地址） | `SystemPullOptions` 形状（`gatewayUrl`/`apiKey`/`systemId`/`agentSystemId?`/`members?`…） | `startSystemPull` |
| 「武装这个 profile 拥有的」（`pool` 显式给出，或由 `systemId`/`onlyEmail` 枚举） | `StartAgentPullEntriesOptions`（含可选 `pool`） | `startAgentPullEntries` → `startAgentSystemGroups` |

两种问法都返回 `AgentPullHandle[]`，宿主不需要知道哪一层跑过。

### 「半个参数」收进 options

- `logEmail`：原本是 `system-pull.ts` 里 `const logEmail = opts.systemId` 的局部量（调用方无法指定）。
  现在是 `SystemPullOptions.logEmail?`，缺省仍是 `systemId`。理由：账行要落在它所描述的那封信旁边，而 hub
  的代表地址未必就是它记账的地址——这正是「一个裸参数」逼出来的错误形状。
- `serviceFor`：本来就是 options 字段（测试接缝），现在两种形状都收它，不再有「一个入口收不到」的岔口。
- 顺带删除 `StartAgentSystemGroupsOptions`（6 个字段里 5 个与 `StartAgentPullEntriesOptions` 重复），
  组形状直接复用 `SystemPullOptions`。

### 公开面收缩

`core/index.ts` 现在**只**导出 `startAgentPull`（+ 类型）。`startPolling`、`startSystemPull`、
`startAgentPullEntries`、`startAgentSystemGroups` 仍是模块级函数（测试按源码路径 import），但不再是宿主可见面。

## 3. 宿主迁移

| 宿主 | 迁移前 | 迁移后 |
|---|---|---|
| pi `startInboundPullInner` | `startAgentSystemGroups(pool, …)`、`startSystemPull(…)`+手搓 handle、`startAgentPullEntries(…)` | 三处都是 `startAgentPull({ pool \| 组 \| 枚举 })`；tier-2 的 handle 包装删除 |
| openclaw `startInboundPullInner` | 同上三处 | 同上三处 |
| `agentLevel` 热加挂 | `startAgentPullEntries(entryOpts)` ×2 | `startAgentPull(entryOpts)` ×2 |
| dsh `MailHub` | 自己一套 loop（见 §5） | `startAgentPull({ pool 分组结果 })` |

## 4. 门禁数字

| 计数器 | 迁移前 | 迁移后 |
|---|---|---|
| `ts-core`（boundary (b)） | 5991 | **5985** |
| `ts-hosts` | 4418 | **4343** |
| `py-core` | 5728 | 5726（未动） |
| carrier D1/D2 | PASS | PASS（6 条 `carrier-allowed:`、14 个 glue 定义不变） |
| L5 | 0 | 0 |

`ts-core` 中途涨到 6060 是**真账**（新增入口+类型+文档）。按「只降不升」，靠删重复还：删掉被新入口
文档取代的 30 行旧块、删掉重复的 `StartAgentSystemGroupsOptions`、组形状复用 `SystemPullOptions`。
没有为过门禁改名或挪代码。

## 5. dsh 的 `MailHub`：从「第三套 loop」改到同一入口

`dsh/mail-hub.ts` 原先自己枚举绑定、按 `(AgentSystemId, Gateway)` 分组，再对每组跑一个 `startStream`
——即 `advance()`/`feed()` 的第三份 driver（py/ts 的 `startPolling` 是另一份）。它不 import 任何入口，
所以「三处改为调这一个入口」在 dsh 上不是改调用，而是**删掉一份实现**：

| 删除 | 替身 |
|---|---|
| `startStream()`（自建 `PullService` + `advance/feed` 循环 + abort 接线） | `startAgentPull({ …, serviceFor, signal, onEmail })` |
| `interface StreamHandle` | `AgentPullHandle`（新增可选 `gatewayUrl`：`status()` 每网关一行需要它） |
| `sleep()`（自造 pacing） | 内核的 `idle` 节奏（本来就是内核的事实） |
| `handleDelivery` 的自造词表 `accepted/failed/skipped` | 内核词表 `accepted` / `rejected` / `skip{reason}` |

最后一行是**真缺陷**，不是风格问题：`feed()` 只认内核词表，而 dsh 一直喂 `skipped`/`failed` —— 宿主拒绝了
这封信，内核却收到一个它没见过的词。多一套实现的代价就是词表也会分叉。`logAimailEvent(…, 'ack', …)`
同时删除：`event: ack` 已由内核写（v71），宿主再写一条就是两行说一件事。

佐证：本轮 L2 单波次里 dsh 是唯一没有产出 `results.txt` 的宿主（S3 报「邮件没进链」），而同一波里
pi/openclaw/hermes/deerflow 都有结果。差异不在内核，在 driver。

## 6. 仍未同构：py 的入口还是 pre-V2

`python/aimail/aimail_base.py::start_agent_pull_entries` 与 ts 的 `startAgentPull` **不是同一套逻辑**：它对
每个 binding 起一条 `start_agent_pull_entry`（`_GatewayClient.start_polling`，`identity=email`），而 ts 侧按
`(AgentSystemId, Gateway)` 分组合并成一条聚合流。py 缺的、ts 有的：

1. 分组（一地址一条流 vs 一组一条流）+ §7.1 anchor 全量认领；
2. binding provenance 拒收（未盖章/被网关拒过 ⇒ 不武装）；
3. V1 binding 的「按地址 pull 已退役，请重新激活」判定；
4. 投递级 fresh lookup（运行中 pause/archive 立刻生效）；
5. A' 审计行（members + rep）。

要让「入口同构、底层同源」真成立，正确做法不是把这 5 条在 py 里再抄一遍（两份逻辑、两份漂移），而是把
**武装决策**下沉到内核 `aimail-transport`（`plan_pull(json) → groups + refusals + audit lines`），py/ts 两个
入口都只剩「调它 + 把投递交给宿主」。这需要新 FFI 出口、ABI 1.20、`cargo xtask gen/freeze` 重签与两侧绑定
改造——单独立项，不在本轮硬塞。

## 7. 验证

```
pnpm exec tsc -b packages/agent-aimail    # clean
pnpm exec vitest run                      # 57 files, 378 passed, 2 skipped
bash tests/L0/run.sh                      # PASS — all gates green（pytest 339、freeze 7/7、ABI 1.19）
python3 tools/check-carrier.py --check    # PASS — D1/D2 met，L5 = 0
python3 tests/L0/contract/check-core-boundary.py .   # PASS（基线按收缩后数值重写）
```
