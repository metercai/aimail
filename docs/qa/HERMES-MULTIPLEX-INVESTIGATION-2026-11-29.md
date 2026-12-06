# hermes 多 profile 架构调研：一条 SSE 能否路由到多个 profile（2026-11-29，修正版）

问题（owner）：hermes 现在是**一个网关 multiplex 多 profile**。需要确认：

1. 建立在网关上的**一条 SSE**，能否基于 multiplex 把入站消息送到**不同 profile 的 session**？
2. 地址从 profile A 迁到 B：单 SSE 是"直接改路由"，多 SSE 是"把那条 SSE 切到新 profile"。是哪种？

**结论：能路由，是单 SSE。** 网关有一个显式的"入站事件重定宿主"机制（`gateway.profile_routes`），
可以把**一个**适配器（= 我们的一条 SSE）收到的消息，交给**另一个** profile 去执行。所以
"AgentSystemId 按 profile 派生"不是结构限制，而是我们自己把它做成了每 profile 一套（果，不是因）。

---

## 证据 1：网关为每个入站事件冻结一份路由身份（transport ≠ runtime）

`/opt/hermes/gateway/session_identity.py`（模块 docstring + `RoutingIdentity`）：

```
A multiplexed gateway answers three questions about every event…
WHICH bot received it (_transport_owner), WHO may admit it (_authorization_home_for_source)
and WHERE the turn runs (_resolve_profile_home_for_source / _session_key_profile).
resolve_identity answers all three once and pins the result on the source…

transport_profile  owns the receiving adapter (its credential and allowlist);
runtime_profile    is the profile that executes the turn — the same name unless a
                   profile_routes entry re-homed the event.
```

同一份代码里还有一条 fail-closed 规则：*"an explicit `profile_routes` entry targets a profile this
gateway does not serve ⇒ Callers drop the event; it must never fall through to the default profile."*

## 证据 2：profile_routes 的匹配面足够承载"按地址路由"

`/opt/hermes/gateway/profile_routing.py`：

```
"""Profile-based routing: route senders/locations to different profiles.
Matching is conjunctive; the highest additive specificity wins
(gateway.profile_routes in config.yaml): user_id 16, thread_id 8, chat_id 4, guild_id 2,
else the default profile."""
```

```python
@dataclass(frozen=True)
class ProfileRoute:
    name: str
    platform: str
    profile: str                 # ← 目标 profile
    guild_id / chat_id / thread_id / enabled / bot_profile / user_id: Optional[str]

    def matches(self, platform, guild_id=None, chat_id=None, thread_id=None,
                parent_chat_id=None, adapter_profile=None, user_id=None) -> bool:
        if not self.enabled or self.platform != platform: return False
        if _bot_profile_key(self.bot_profile) != _bot_profile_key(adapter_profile): return False
        if self.user_id is not None and self.user_id != user_id: return False
        ...
```

⇒ 一条规则可以是 `{platform: aimail, bot_profile: default, user_id: "<地址>", profile: "l2b"}`：
**同一个 aimail 适配器（同一条 SSE）收到的、属于该地址的邮件，被执行在 profile l2b 里。**

## 证据 3：turn 在目标 profile 的作用域内执行（配置/技能/凭据都切过去）

`/opt/hermes/gateway/run.py:1782`：

```python
def _profile_runtime_scope(profile_home, prepared_secret_scope=None, *, hydrate_secrets=True, ...):
    """Scope config/skills/memory AND credentials to a profile for one turn (multiplexed path only).
    set_hermes_home_override is a contextvar …; set_secret_scope makes the profile .env the
    credential source without mutating os.environ…"""
```

`gateway/hooks.py:130` 也说明：*"Every hook emit already runs inside the routed profile's
`_profile_runtime_scope` (message handlers, /new, turn wiring)"*。

⇒ 入站事件被 re-home 后，**turn 确实在目标 profile 的 workspace/凭据作用域里跑**，session 也按
runtime profile 记账。

## 证据 4：适配器仍然按 profile 各有一套，但那是"每个 profile 自己也有入站通道"，不是"必须如此"

`gateway/run_adapters.py:984`（`_start_secondary_profile_adapters`）与
`gateway/authz_mixin.py:224`（`_adapters_for_profile`）说明：每个 profile 会起**自己的** platform
adapter（用于各 profile 自己的 bot 凭据/白名单），投递/授权时按 profile 取对应 adapter，且
fail-closed 不借用别人的 bot。

这与证据 1-3 不冲突：一个事件可以**由默认 profile 的 bot（也就是我们那条 SSE）接收**，然后由
`profile_routes` 决定它在哪个 profile 执行。两条路径都由网关自己保证。

---

## 对两个问题的回答

**Q1：一条 SSE 能否把入站投到不同 profile 的 session？→ 能。**
路径 = `gateway.profile_routes`（按 `user_id` / `chat_id` / `thread_id` 匹配 → 目标 `profile`），
事件在目标 profile 的 `_profile_runtime_scope` 里执行。因此**单 SSE 成立**：
`agent 系统 = 机器（一个 AgentSystemId、一条聚合 SSE）`，`profile = 工作区`（乙）。

**Q2：迁移时谁动？→ 单 SSE，改路由即可。**
地址 A→B 的迁移 = 把该地址的 `profile_routes` 目标从 A 改成 B（或改它的绑定 workspace）。
同一条 SSE 继续拉这封邮件，只是 turn 落到 B 的 workspace/session。**不需要切流、不需要第二条 SSE。**

---

## 我们当前实现与之的差距（全部是"我们把乙做成了甲"造成的）

| 现状 | 位置 | 为什么会挡住乙 |
| --- | --- | --- |
| AgentSystemId 由 **profile home** 派生 | `pysdk/hermes_plugin/identity.py:50` → `com/agent_system_id.py:39` | 每个 profile 得到不同 asid ⇒ 每个 profile 一条 SSE。若按"机器 home"派生，则一个网关只有一条 SSE |
| `workspace_path`（锚点）在 `register(ctx)` 时**一次性**解析 | `pysdk/hermes_plugin/__init__.py:141`、`runtime.py:70` | re-home 之后 turn 跑在 B 的 scope 里，但插件仍拿 A 的 home 作为锚点 ⇒ 记录/锚点都会错。必须**按事件**解析（`get_hermes_home()` / ctx 作用域） |
| 入站事件 `user_id = chat_id = aimail:<thread hash>` | `pysdk/hermes_plugin/adapter.py:160-172` | `profile_routes` 需要能按**地址**匹配；地址没出现在任何可匹配字段里 ⇒ 无法按地址路由。地址应放在 `user_id`（服务型入站的"sender"），`chat_id` 保留线程键 |
| C1 单地址检查读整个 `AIMAIL_HOME` | `pysdk/aimail_tools.py` | multiplex 网关下"一个 agent 系统多地址"是常态；该检查应只在**非 multiplex（单 profile）**时生效 |
| `HOST_ADDRESS_MODEL=single` 写死 | `tests/L2/hosts/hosts/hermes.sh:29` | 这是**网关属性**（`gateway.multiplex_profiles`），不是宿主常量：单 profile 网关是 S，multiplex 网关是 M |
| 插件 pull/reconcile 遍历 home 里所有 binding；`_ADAPTERS` 模块级 | `hermes_plugin/__init__.py`、`com/system_pull` | 单 SSE 下这反而是对的（一条流拉全部 ASID 内的地址）；但 binding 变化的重挂要按 **ASID** 作用域，避免多 gateway 场景互相影响 |

## 建议的落地顺序（乙）

1. **身份**：AgentSystemId 改为"机器级"（网关 launch home），使一个网关 = 一个 asid = 一条 SSE。
2. **事件字段**：入站 `user_id` = 邮箱地址；`chat_id` 继续承载线程键（C8 语义不变）。
3. **锚点按事件解析**：投递时用当前 runtime scope 的 home（= 路由目标 profile 的 workspace）作为锚点，
   与 `com/thread.py` 里已实现的"每 thread 记录锚点 + 失配则 `anchor-moved`"配合，C16 自动成立。
4. **C1 与能力位**：按 `gateway.multiplex_profiles` 决定 S/M；multiplex 时 hermes 是 M（多地址）。
5. **夹具**：S8 的"迁移"改成**改一条 `profile_routes` 规则**（地址 user_id → 新 profile），
   断言同一封回信在 B 的 session 里被处理、旧 thread 记 `anchor-moved`；不再起第二条流。
6. 契约附录 E 的 hermes 行改写：「profile = 工作区，agent 系统 = 网关；地址由 `profile_routes` 归属」。

> 修正记录：本文上一版（同日更早）曾据"适配器按 profile 存在"得出"必然多 SSE"的结论，方向错了：
> 适配器按 profile 存在，只说明每个 profile **也可以**有自己的入站通道；**一条通道收进来再由
> `profile_routes` 分发**同样是这个网关支持的路径，而后者才是 multiplex 的意义所在。


---

## 实测补充（同日，L2 hermes 单流 + profile_routes）

在真实 hermes 镜像上按乙跑了两轮，**路由本身已被实证**：

```
routes: [('s8mux@test.local', 'l2b')] multiplex: True          # 夹具写入 gateway.profile_routes
profile_bound: true                                            # 第二个邮箱绑在同一个 agent 系统里（multi 生效）
default_new=[agent:l2b:aimail:dm:aimail:dad5fb910c8e]           # ← 一封发到 s8mux 的信，会话键带 agent:l2b:
multiplex_b_delivered: true
```

也就是说：**同一条 SSE 收到 s8mux@test.local 的邮件 → 网关把该事件 re-home 到 profile l2b → 会话键
变成 `agent:l2b:…`**。这印证了 Q1（不是"必然多 SSE"）与乙的方向。

路由要成立，路由条目必须满足网关的 "shared bot satellite" 规则
（`gateway/authz_mixin.py: `_is_shared_bot_satellite`）：

* 条目里 **不能写 `bot_profile`**（None = 用默认 profile 的 bot）；
* 目标 profile **自己不能持有该平台的 bot**（否则它是独立的凭据边界）。

### 仍未通的两点（产品侧）

1. **被路由的 profile 回信失败**：网关日志
   `[Aimail] Send failed: aimail not configured for this profile` /
   `Fallback send also failed: aimail not configured for this profile`。
   入站已经送到 l2b，但 l2b 的 outbound 找不到 aimail 适配器——说明该 plugin 平台还没被
   "共享 bot 借用"（`_routed_primary_adapter`）识别。要么插件声明自己可被借用，要么网关侧对
   plugin 平台放开这一条。
2. **`anchor-moved` 未产出**：该次投递的会话键已经是 `agent:l2b:`（说明 product 侧路由成功），
   但 SDK 的每 thread 锚点记录没有触发失配分支——需要看 `mail/anchor/*.json` 里那次 thread 的记录
   写的是哪个锚点（夹具已加 `s8_anchor_records.txt` 归档）。两种可能：记录里的锚点与路由后的
   工作区相同（说明首投时就已经按路由算过），或记录目录按 sid 解析到了不同位置。

### 夹具侧同时修掉的坑（都已提交）

* `docker exec` 无 `-i` 时 heredoc 进不了容器 → 脚本改走已挂载的 `/out`；
* 镜像的 `python3` **没有 PyYAML**，宿主用的是 vendored `hermes_yaml`（插件与夹具都改为回退 import）；
* 申请邮箱 ≠ 网关分配的地址：绑定和路由都必须用 `apply` 返回的 `address`（否则
  `CODE_ADDRESS_MISMATCH`）；
* 路由目标 profile 的会话在**传输 profile 的 store** 里、键为 `agent:<profile>:…`（不是独立文件）；
* 适配器崩溃（`unbound variable` 之类）以前会"零断言 = PASS"，现在零行结果一律记 GAP。
