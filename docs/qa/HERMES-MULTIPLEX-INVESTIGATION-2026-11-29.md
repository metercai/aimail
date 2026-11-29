# hermes 多 profile 架构调研：一条 SSE 还是每 profile 一条 SSE（2026-11-29）

问题来源（owner）：hermes 现在是**一个网关 multiplex 多 profile**。站在 SSE 角度像单地址，站在
agent 角度是多地址。需要确认：

1. 在这个模式下，网关的一条 SSE 能否把投递路由到**不同 profile 的 session**？
2. 地址从 profile A 迁到 profile B 时，单 SSE 是"直接改路由"，多 SSE 是"把对应的那条 SSE 切到
   新 profile"。到底是哪种？

结论先用一句：**这个 hermes 版本是"每 profile 一条 SSE"（多 SSE），一条 SSE 无法路由到别的
profile**；而且 **AgentSystemId 也是按 profile 派生的**，所以 profile 之间是"不同 agent 系统"，
不是"同一系统的多个工作区"。下面给出代码证据。

## 证据 1：适配器（也就是插件、SSE）是按 profile 逐个建的

`/opt/hermes/gateway/run_adapters.py:984-1031`

```python
async def _start_secondary_profile_adapters(self) -> int:
    """Bring up adapters for every non-active profile (multiplex only)…
    Each profile connects under its own HERMES_HOME + secret scope…"""
    ...
    for profile_name, profile_home in profile_homes:
        if profile_name == active:
            continue  # handled by the primary startup loop
        connected += await self._start_one_profile_adapters(profile_name, profile_home, claimed)
```

`/opt/hermes/gateway/run.py:3400`

```python
self._profile_adapters: dict[str, dict[Platform, BasePlatformAdapter]] = {}
```

`/opt/hermes/gateway/authz_mixin.py:224-231`

```python
def _adapters_for_profile(self, profile):
    """The live adapter map *profile* may deliver through: ``_profile_adapters[p]`` for a
    secondary, ``self.adapters`` only for the primary/default. …
    A named profile with no map gets ``{}`` — fail closed: a secondary whose adapter failed to
    connect must NOT fall back to the default profile's adapter"""
```

> 也就是说：**每个 profile 有一套自己的 platform adapter**，投递只能走"该 profile 自己的那个
> adapter"。一条 SSE（= 一个 adapter 的 runtime）只属于一个 profile，无法把消息交给另一个
> profile 的 adapter/session。这正是当初"一条 SSE 投不到多个 profile"的成因——不是 bug，是结构。

## 证据 2：我们的插件是 `kind: platform`，随 adapter 每 profile 实例化一次

`pysdk/hermes_plugin/plugin.yaml` → `kind: platform`；
`pysdk/hermes_plugin/__init__.py:133 register(ctx)` 调用
`ctx.register_platform(name=PLATFORM_NAME, adapter_factory=_factory, …)`，而 `_factory` 里：

```python
agent_home = _identity.resolve_agent_home(ctx)
adapter.runtime = HermesRuntime(adapter, ctx=ctx, agent_home=agent_home, log=log)
```

`agent_home` 来自**该 profile 的 ctx**（每 profile 一次 register），因此每 profile 一个 runtime、
一个 pull loop、一条 SSE。

## 证据 3：AgentSystemId 按 profile home 派生 ⇒ profile 之间是不同 agent 系统

`pysdk/hermes_plugin/identity.py:50`：

```python
def agent_system_id(ctx=None, explicit_home=""):
    home = resolve_agent_home(ctx, explicit_home)   # = profile home
    return _asid.get_agent_system_id(home)
```

`pysdk/v2/agent_system_id.py:39`：

```
AgentSystemId = "asid_" + sha256("aimail-agent-system-v1\0" + home + "\0" + fp)[:32]
```

⇒ profile A 和 profile B 是**两个不同的 asid_**。它们各自占一条网关聚合流槽位（单槽锁是
`(AgentSystemId, Gateway)` 粒度），彼此不会 409。

## 证据 4：运行时新增 profile 会被自动纳管（不需要重启网关）

`/opt/hermes/gateway/run_profile_reconcile.py:112`：

```python
async def _profile_reconcile_watcher(self, interval=_PROFILE_RESCAN_INTERVAL_SECS):
    """…rescan ``profiles/`` when multiplexing (creators signal the control socket for an
    immediate rescan); a gateway standalone only because the host had one profile starts
    multiplexing here once a second one exists."""
```

`_PROFILE_RESCAN_INTERVAL_SECS = 30.0`；`hermes profile create` 的原文也是
"served now by the running multiplexed gateway"。

## 对两个问题的回答

**Q1：一条 SSE 能否路由到不同 profile 的 session？**
不能。适配器（含 SSE）按 profile 隔离，投递只走本 profile 的 adapter；且 ASID 按 profile 派生。
所以是 **多 SSE：一个网关 N 条 SSE，一条 SSE 对应一个 profile**。一条 SSE 只覆盖本 profile 的
地址。

**Q2：地址从 profile A 迁到 B，谁该动？**
必须"把对应的那条 SSE 切到新 profile"——即：
1. 目标 profile（B）的 adapter/SSE 要**接管**这个地址（开始拉它）；
2. 源 profile（A）的 adapter/SSE 要**放手**（停止拉、不再投递）；
3. 因为 ASID 不同，这在契约语义上是**跨 agent 系统的重激活**（C13），而不是"同一系统内换工作区"。

## 当前实现与之的差距（今天实测到的）

| 现象 | 位置 | 含义 |
| --- | --- | --- |
| 第二个 profile 绑定自己的地址被拒：`SINGLE_ADDRESS_HOST`, `failed=wake`, "this is a single-address host and it already carries another mailbox (l2hermes@test.local)" | `pysdk/aimail_tools.py`（C1 单地址检查）读的是**整个 `AIMAIL_HOME`** | 检查粒度错了：应为"**本 profile** 已有一个地址"，而不是"这个 home 里已有一个地址"。否则多 profile 网关下每个 profile 都凑不齐自己的地址 |
| 插件的 pull/reconcile 遍历 `AIMAIL_HOME` 里**所有** binding | `pysdk/hermes_plugin` → `v2/system_pull.start_reconcile` | 每个 profile 的 SSE 都会去拉**别人**的地址：要么抢网关槽位（409），要么重复投递。必须按 `binding.workspace_path == 本 profile home` 过滤 |
| `_ADAPTERS` 是模块级列表，binding 变化时对所有 adapter 重挂 | `pysdk/hermes_plugin/__init__.py:109-130` | 同一个进程里多个 profile 的 adapter 会互相影响：A 的新绑定会让 B 也重扫。应按 profile scope 分离 |
| C16 的"这条 thread 曾在 A" 记录写在 SDK home 里 | `pysdk/v2/thread.py`（新加的 anchor 记录） | 若 `AIMAIL_HOME` 共享 ⇒ B 能看到，能记 `anchor-moved` ✓；若未来改成 per-profile home ⇒ B 看不到，需要把该事实放到共享层（网关见证或共享状态）|

## 需要 owner 拍的一个分叉

产品的现状 = **profile 即 agent 系统**（ASID 按 profile home）。而"一个 agent 系统多地址"的
说法要求 ASID 跨 profile 一致。两者不能同时成立：

* **方案甲（保持现状：profile = agent 系统）**：每个 profile 内部仍然是"单地址"（C1 正确，只是
  检查要按 profile 作用域）；地址跨 profile 迁移 = 跨系统重激活（C13），`anchor-moved` 记录需要
  放在共享层（今天靠共享 `AIMAIL_HOME` 恰好可行）。
* **方案乙（按 owner 的说法：agent 系统 = 机器，profile = 工作区）**：ASID 不能按 profile 派生；
  一条 SSE 需要能路由到任意 profile 的 session —— 这与该版本网关"adapter 按 profile 隔离"的
  结构冲突，要么改网关（让聚合流按 profile 二次分发），要么接受"每 profile 一条 SSE，各自一个
  ASID"。

无论哪个方案，**下面三件事都要改（产品侧）**，否则多 profile 永远凑不齐：

1. 单地址检查（C1）按 **profile 作用域**判，不是按 home；
2. pull/reconcile 按 `binding.workspace_path == 本 profile home` **过滤**；
3. binding 变化只重挂**本 profile** 的 runtime（`_ADAPTERS` 按 profile 分组）。

夹具侧对应的改法：**保持共享 `AIMAIL_HOME`**（这样 C16 的跨 profile 记录可见），S8 场景按
"多 SSE：B 的流接管、A 的流放手"来断言，而不是等一条流自己跨过去。
