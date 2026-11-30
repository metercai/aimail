# hermes 多 profile：被路由 profile 的回信（2026-11-30）

承接 `HERMES-MULTIPLEX-INVESTIGATION-2026-11-29.md`（结论：一条 SSE 可路由到不同 profile）与
`e185c6ce`（按乙实现）。这一轮把 S8 从"能进不能出"收到全绿，并修掉三处夹具**判据**缺陷。

## 1. 产品缺陷：被路由的 profile 回不了信

现象（L2 实测，`/tmp/gw.log`）：

```
WARNING gateway.platforms.base: [Aimail] Send failed: aimail not configured for this profile
ERROR   gateway.platforms.base: [Aimail] Fallback send also failed: aimail not configured for this profile
```

**入站是通的**（会话确实开在被路由的 profile 里，`agent:l2b:aimail:dm:…`），失败的是**出站**。

根因：`aimail_tools.send_mail` 走 `aimail_base._load_profile_config()`，它只能回答两种问题——
"本进程被激活成的那个地址"（`_CONFIG_LOADER`）或"当前正在执行哪个 profile"（`_CONFIG_RESOLVER`，
读 `hermes_constants.get_hermes_home_override`）。而网关的**回复路径不在 profile 作用域内**运行，
两个问题都没有答案 ⇒ 返回 `None` ⇒ 那句错误。这一处**不是**"profile 启动时没注入"，是"问错了对象"。

修法（"信一处就要始终信一处"：一次回复属于一个**已知地址**，不需要推断）：

| 位置 | 改动 |
|---|---|
| `pysdk/aimail_base.py` | 新增 `config_scope(cfg)` 上下文管理器（`contextvars`，绝不进程级），`_load_profile_config()` 的**第一优先级**；`_CONFIG_LOADER` 返回空时也回落到 `_CONFIG_RESOLVER` |
| `pysdk/hermes_plugin/adapter.py` | 投递时记 `chat_id → 地址`（`_chat_address`）；`send()` 用 `identity.config_for_address(地址)` 拿到该邮箱的绑定，包在 `config_scope` 里发 |
| `pysdk/hermes_plugin/identity.py` | 新增 `config_for_address()`：按**精确地址**在 `AIMAIL_HOME` 里找绑定，不看路由、不看当前 profile |
| `pysdk/hermes_plugin/identity.py` | `binding_for_profile()` / `mail_dir_for()` 改用 `aimail_base.aimail_home()` 作为唯一根（原来自己拼 `machine_home()/../.aimail`，是猜） |

线程关系（§6.6）未变：回信仍带被回复那封的 `Message-ID`。

## 2. 夹具判据缺陷（都是"看起来红、其实是夹具"）

1. **`multiplex_b_delivered: false`** —— 轮询循环在命中 A 时 `break 2` 直接跳出外层，**B 从来没被问过**。
   证据是同一份 `s8_mux_where.txt` 里 `profile_new=[agent:l2b:aimail:dm:aimail:dad5fb910c8e]` 明明在。
   ⇒ 改成每轮分别检查两侧，两边都到才退出。
2. **`moved: false`** —— s8 的 move 探针复用了 `<s6-a@example.com>` 作为线程根，但 **s6 在 phase 3 里跑，
   排在 s8 之后**：那次投递时根本没有既有锚点记录，产品判定为 `new` 是**正确**的，`anchor-moved` 无从产生。
   ⇒ move 前先用**自己的** `Message-ID` 在默认工作区建线（`pre_move_session` 已进证据），再改路由、再回信。
3. **s6 GAP（sessions1=7, key=-）** —— 同一根因的后果：s8 的 move 已经用 `s6-a` 开过会话，s6 再发自然"没有新会话"。
   ⇒ 由 2 自然解决；另外 s8 收尾把 addr1 的路由恢复回默认工作区，后续阶段不在本次实验的状态里被审判。
4. **`_keys_for default` 永远为空** —— 宿主给**启动 profile** 的会话键是历史命名空间 `agent:main:`，
   不是 `agent:default:`。⇒ 查询时把 `default` 译为 `main`。

## 3. 结果

`run-matrix.sh --host hermes --sdk py --stages "s1 s6 s8"`：

```
PASS=18 RED=0 GAP=0 N/A=4
VERDICT: PASS
```

关键三条：

* `S8 … one gateway multiplexes both profiles (each delivered mail for its own address)`
* `S8 … the reply was delivered in the profile the address now lives in`
* `S8 … the abandonment is recorded as 'anchor-moved' (edge=thread, from=f0818e7301613832)`

`/tmp/gw.log` 中 `not configured for this profile`：**0** 次（修前 4 次）。

L0：454 pytest + tssdk vitest 全绿（新增 `test_reply_answers_as_the_mailbox_that_received`、
`test_config_scope_pins_one_call_only`、`test_a_binding_is_found_by_its_exact_address`）。
