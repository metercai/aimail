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

- `logEmail`：原本是 `system-pull.ts` 里 `const logEmail = opts.systemId` 的局部量（调用方无法指定）。现在是
  `SystemPullOptions.logEmail?`，缺省仍是 `systemId`。理由：账行要落在它所描述的那封信旁边，而 hub 的
  代表地址未必就是它记账的地址——这正是「一个裸参数」逼出来的错误形状。
- `serviceFor`：本来就是 options 字段（测试接缝），现在保持在 options 里，随两种形状一起传；不再有
  「一个入口收不到它」的岔口。
- 顺带把 `StartAgentSystemGroupsOptions`（6 个字段里 5 个与 `StartAgentPullEntriesOptions` 重复）删除，
  统一用后者。

### 公开面收缩

`core/index.ts` 现在**只**导出 `startAgentPull`（+ 类型）。`startPolling`、`startSystemPull`、
`startAgentPullEntries`、`startAgentSystemGroups` 仍作为模块级函数存在（测试直接按源码路径 import），
但不再是宿主可见面。

## 3. 宿主迁移

| 宿主 | 迁移前 | 迁移后 |
|---|---|---|
| pi `startInboundPullInner` | `startAgentSystemGroups(pool, …)`（pointer paused 分支）、`startSystemPull(…)`+手搓 handle（tier-2 分支）、`startAgentPullEntries(…)`（no-pointer 分支） | 三处都是 `startAgentPull({ pool \| 组 \| 枚举 })`；tier-2 分支的 handle 包装删除（入口返回同形状） |
| openclaw `startInboundPullInner` | 同上三处 | 同上三处 |
| `agentLevel` 热加挂 | `startAgentPullEntries(entryOpts)` ×2 | `startAgentPull(entryOpts)` ×2（同一入口，无需 cast） |
| dsh | **没有**三个入口中任何一个的调用 | 未改动，见 §5 |

## 4. 门禁数字

| 计数器 | 迁移前 | 迁移后 |
|---|---|---|
| `ts-core`（boundary (b)） | 5991（= 基线，一度被本次改动顶到 6060） | **5990**（< 5991） |
| `ts-hosts` | 4418 | **4398** |
| `py-core` | 5728 | 5726（未动） |
| carrier D1/D2 | PASS | PASS（6 条 `carrier-allowed:`、14 个 glue 定义不变） |
| L5 | 0 | 0 |

`ts-core` 中途涨到 6060 是**真账**：新增入口 + 类型 + 文档。按「只降不升」的棘轮，靠删重复还：
删掉被新入口文档取代的 30 行旧块、删掉重复的 `StartAgentSystemGroupsOptions`、把组形状复用
`SystemPullOptions`（−22 行）、把两段 doc 压到必要事实。没有为过门禁改名或挪代码。

## 5. 遗留：dsh 的 `MailHub` 不是这三个入口的调用者

`dsh/mail-hub.ts` 自己枚举绑定、按 `(AgentSystemId, Gateway)` 分组、再对每组开一条流（`startStream`），
即它在宿主侧**复制**了 `startAgentPullEntries` 的分组决策。它今天不 import 任何入口，所以「三处改为调
这一个入口」在 dsh 上无从改起。要真正收敛，需要 `AgentPullHandle` 携带 `gatewayUrl` 与
`lastEventAt`/`lastError`（`status()` 的契约 §8.4 形状依赖后者），否则换过去会丢掉 status 遥测。
本轮不做——不在没把握的情况下把一棵绿着的宿主改成红。

## 6. 验证

```
pnpm build                     # tsc -b + gen-tool-spec + build-native: ok
pnpm exec vitest run           # 57 files, 378 passed, 2 skipped
bash tests/L0/run.sh           # PASS — all gates green（pytest 339、freeze 7/7、ABI 1.19）
python3 tools/check-carrier.py --check   # PASS — D1/D2 met，L5 = 0
python3 tests/L0/contract/check-core-boundary.py .   # PASS（基线已按收缩后数值重写）
```
