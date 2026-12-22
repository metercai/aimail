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

---

# 附录：发版（0.6.2 / 0.4.2）与 L3 CI 现状

## 已发布

| 产物 | 版本 | 证据 |
|---|---|---|
| npm `agent-aimail` | **0.6.2** | `registry.npmjs.org/agent-aimail` `dist-tags.latest = 0.6.2` |
| PyPI `agent-aimail` | **0.4.2** | `pypi.org/pypi/agent-aimail/json` `info.version`，tag `pysdk-v0.4.2` |

流程：`publish.yml` dispatch `release-target=sdk` `bump=patch`（run 46331361839）→ gate/version/npm/pypi/
registry-ready 全绿，bump 提交 `f522fa1d`、tag `pysdk-v0.4.2`。

## 发版流程里发现并修掉的两个真缺陷

1. **npm job 发的是 bump 前的树**（`4eaf…`→`c1b234ae`）：`pypi-build` / `plugin` 都钉
   `needs.version.outputs.sha`，**npm 没钉**，于是读到 bump 前的 `0.6.1`、判"已在注册表"→ `SKIP` 并把 job 记绿，
   而 PyPI 真发了 0.4.2（npm latest 停在 0.6.1）。已修：npm 的 checkout 钉到 bump 后的 sha。
2. **bump 没同步 L0 的版本棘轮**（`8d5d1a4f`）：`tests/L0/pysdk/test_v2_contract_surface.py` 硬断言
   `pkg["version"] == "0.6.1"`，bump 只改 pyproject / `__version__` / package.json ⇒ bump 提交把**下一次**的
   gate 弄红（run 46334395417 挂在 gate，npm 0.6.2 根本没出去）。已修：断言更新为 0.6.2，并让
   `publish.yml` 的 "Resolve versions" 一并改写这条棘轮。

## L3（GitHub runner）已修 / 仍红

修掉：
* **judge 编码崩溃**（`13a68cea`）：Windows runner 的 cp1252 stdout 打不出 `✓/✗`，异常抛在**判定器内部**，
  于是 cell 以 rc=1 结束却没有任何结论。两个入口脚本导出 `PYTHONIOENCODING=utf-8 PYTHONUTF8=1`。
  （同一次改动我误删了 `HERE=`，四个 cell 立刻全红 —— 已由 `493754dc` 复原。）
* **并发下的前置检查污染**（`b54c2d5d`）：只搬 HOME 不够，npm 的**全局前缀**在 CI 上跟着 node 安装走（共享），
  于是 pi 一装公开包，dsh 的"环境里没有我们的东西"就判红
  （`✗ tssdk present: agent-aimail@0.6.1`，而 pi 是 PASS）。现每宿主 `NPM_CONFIG_PREFIX=…/agent-<host>/npm-global`
  + 其 bin 进 PATH。**本机复现验证**：本机共享前缀里确实有 `agent-aimail@0.6.1`，改后 dsh cell 打印
  `✓ no @aimail/* npm package installed globally` / `AGENT-ENV VERIFY: PASS`。

仍红（run 46335575853，4/4 cell），两个症状都指向**共享资源竞争**，非产品判定：

* **pi**：`manager [CMD] approve persona SMTP send failed: port 12526 not accepting after 20s (listening: 1)`。
  pi 本身已经通过到"binding landed + welcome queued"，倒在网关 SMTP 端口探活。
* **dsh**：`the agent never bound: no complete agentmail.json within 300s (llmMs: 188069)`；宿主侧<!-- contract-allowed: 逐字引用 L3 判定器输出，字面值来自判定器日志而非契约表 -->
  `[agent-aimail] mail tools: 15`、`SSE reconcile: 0 gateway stream(s) from 0 binding(s)` —— 插件正常加载，
  是那一轮模型在 188s 里没有调用 bind。

对照：上一轮（`dsh` 在 verify 阶段早死后）pi **单独 PASS**；两个宿主真正并跑时 pi 才倒在 12526 —— 
"一个宿主先把机器占满/先失败" 与 "两个都跑" 之间差的是共享端口与时钟。下一步应先查 12526 的监听地址
（`listening: 1` 与 connect 失败并存）与 `lib/gateway-session.sh` 写 `[relay]` 的那侧，再决定 dsh 的 bind 预算
（300s 对 188s 的模型耗时太紧，且是"等 LLM"不是"等产品"）。

## 追加（同日）：L3 夹具在"共享 runner"上的四处真缺陷

按"两个宿主并跑 = 矩阵的常态"在本机复现（`--agents "dsh pi"`），逐个定位：

1. **`HERE` 被误删**（我自己的改动，已复原）：`set -u` 立刻报 `HERE: unbound variable`，四个 cell 一秒全红，
   而产品完全没被试到。
2. **共享 npm 全局前缀**：见上文（`✗ tssdk present: agent-aimail@0.6.1` 与 pi 的 PASS 并存）。
3. **验证信的 IP 冷却 429**：两个宿主共用 `127.0.0.1`，网关按 IP 限流
   （`429 cooldown — retry in 120s`），夹具把它报成 `sink/relay broken?`。现按产品给的窗口等待（有界）。
4. **验证码取错**：正文里可能有多段 6 位数字（TTL/时间戳），重试发送还会留两封信。网关自己会说
   `N attempt(s) left`，所以改为**按新到旧逐个试**，不再对"第一个匹配"下断言。
5. **审批失败不吐原因**：`manager [CMD] approve persona SMTP send failed` 对任何异常都打同一句；
   现在会重试并把 SMTP 的真实回复打出来（dsh/pi/hermes/openclaw 同一段逻辑）。

**当前状态（本机，双宿主并发）**

* **pi：整格 PASS**（`L3 PASS: linux-amd64 / pi`），persona 与签名回读都真通过；
* **dsh：走到 turn 2 / bind turn 后仍未绑定** —— `llmMs: 328770`（两轮窗口）、宿主侧
  `mail tools: 15`、`SSE reconcile: 0 streams from 0 bindings`：插件加载正常，是那一轮模型**不调用工具**。
  已加"一次用户式催促"（窗口是等待预算，不是断言），仍不够。

结论：L3 剩下的红**不是产品判定**，是"同一 IP 上两个宿主 + 该模型在 dsh 上不肯调用工具"。
下一步应（a）把 verify 步骤在宿主间**串行化**（`flock`，一份共享 IP 就一个申请在飞），
（b）给 dsh cell 换更强的模型或把 turn-2 的指令写得更硬（当前 prompt 是"用户说装好了，继续"）。

## 追加 2：按 owner 口径（1 网关多宿主并发 / 不换模型 / 同一激活 prompt / 无额外交互）后的结果

**约束落地**

* 网关仍是一条会话、多宿主并发（生产形态）；
* dsh 模型不变，四宿主的**第二句话统一为一份** `tests/L3/lib/activation.sh`
  （"Continue with the activation I sent you earlier — here is the activation prompt again:" + 激活邮件正文逐字），
  dsh 那句 "I restarted the app after your setup step." 已删除——重启是机械动作，不该由用户说出来；
* 我之前加的 bind 催促**已删除**（那是额外交互）；
* 申请步骤（`/public/email-verify` send+check）在宿主之间用文件锁**串行化**：一台 runner 就是一个公网 IP，
  网关按 IP 限流，两个宿主同时申请会让对方的验证码失效。锁在 harness 内部，模型看不到，不改交互。

**本机（1 网关，dsh+pi 并发）**：pi **整格 PASS**（绑定 → welcome 校准 → persona/签名回读）。

**CI（run 46354792877，四平台）**：两个 cell 都红，且都**不是夹具**：

* **pi**：`❌ role_calibrator — not present`，而同一次 `✅ aimail_address — present`、`✅ normal mail tools — present`。
  模型的反应是正确且克制的（拒绝伪造校准、要求通过宿主正常插件机制补全）。**同一个流程本机是通的**，
  说明**工具集在不同环境下不一致** —— 这是产品侧要查的（工具集暴露/门控），不是判据问题。
* **dsh**：与 pi **同一句 prompt、同一模型**，插件已加载（`mail tools: 15`）、`SSE reconcile: 0 streams from 0 bindings`、
  `llmMs: 82427`（300s 窗口内只用了 82s 就结束）——那一轮模型**没有调用任何工具**。
  turn-2 是**新会话**，旧归档的 transcript 属于 turn 1（那里有 4 次 tool/call），所以我加了"绑定未落地时保留
  turn-2 transcript"的证据步骤，下一次运行可以直接读到模型看到了什么。

结论：L3 剩下的红已经从"夹具读不懂"收敛到**两个产品侧问题**（角色校准工具的暴露一致性、dsh 新会话里模型不调工具），
判据本身（绑定落地、welcome 入账、persona/签名回读）没有放宽，也没有为了变绿而加交互。
