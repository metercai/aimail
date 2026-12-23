# 新宿主接入 L3：适配清单（Checklist）

本清单由 `docs/l3-loop-checkpoints.md` 的 C0–C13 反推得到。**每一项都必须能在 L3 里被
证据证明**；无法证明的项，等于没适配。

> 判定标准永远是：在同一套夹具下，agent 从"贴激活 prompt"到"批准身份卡"全程自己完成，
> 夹具只做用户会做的事（贴、重启、回批准邮件）。

## 1. 适配面总览

| # | 适配面 | 对应检测点 | 交付物 |
|---|---|---|---|
| A | 分发与安装 | C0 | `tests/env/prepare.sh` 的 `install_<host>()`、`pins.env` 版本 |
| B | 插件入口契约 | C6 | 宿主适配器的导出（`default`/`apply`/`register`） |
| C | 注册与状态锁 | C6/C7 | 注册命令/配置写法、重启语义 |
| D | 工具注册与命名 | C6/C8 | 工具名、参数 schema、toolset 门控 |
| E | 技能目录与语义 | C2/C11 | `resources/skills/<dir>` 的 name/description、安装路径 |
| F | LLM 配置形态 | C0/C11 | `tests/env/lib/llm-config.py` 的 writer/verifier |
| G | 会话与重启 | C7 | 如何强制新 session、进程模型 |
| H | 拉取与入站 | C9/C10/C12 | SSE/长轮、入站分发路径 |

## 2. 逐项清单

### A. 分发与安装

- [ ] 官方分发形态确定：npm 包 / PyPI wheel / 官方镜像（**只走官方渠道**，不自造安装器）
- [ ] 在 `tests/env/pins.env` 增加 `<HOST>_VERSION`（或镜像 digest）
- [ ] `prepare.sh` 增加 `install_<host>()`：安装 + 只做环境准备，**不预装 agent-aimail**
- [ ] 平台差异：Windows 需 `winpath()`/`cygpath`；macOS 无 GNU `timeout`

### B. 插件入口契约

- [ ] 确认宿主的插件 ABI：函数？`{apply}`？`{register(api)}`？`export default`？
- [ ] 适配器导出满足该 ABI（参考：dsh 需 `apply`，openclaw 需 `export default { id, register }`）
- [ ] **入口必须能在宿主进程内被调用**，而不是只导出工具函数（dsh 曾因行指向无 `apply` 的模块，
      插件永远不加载）

### C. 注册与状态锁

- [ ] 明确"谁持有状态锁"（dsh：无；openclaw：常驻 Gateway；hermes：`hermes_cli.main gateway run`）
- [ ] 夹具的重启（C7）= 停掉**持锁进程** + 清理 session 账本 + 让宿主重新启动
- [ ] 注册失败的判定：日志里出现 host 自己的错误串（如 openclaw 的
      `exclusive offline state ownership`）→ 走重启分支，不要重装
- [ ] 需要时写入"按路径加载"的配置（openclaw: `plugins.load.paths`）
- [ ] 注册后必须**等到工具注册日志出现**（openclaw: `[agent-aimail] mail tools: 14`）再进绑定轮
- [ ] platform 型插件（Hermes）要区分“插件入口已加载”和“gateway platform 已启用”：用户必须在宿主
      配置里启用该平台（`platforms.aimail.enabled: true`）并重启 gateway；热 reload 只重挂已有
      adapter 的 handler，不会构造新的 platform adapter
- [ ] C6 检测要能看到 user entry-point 插件（Hermes 用 `plugins list --user --plain`）；宿主 registry
      展示滞后时，以宿主 `agent.log` 中插件注册/工具数日志为加载证据，不要把真实加载误记成 SKIP

### D. 工具注册与命名

- [ ] 14 个工具的**名称与 schema** 由共享 registry 提供，不允许宿主各自改名（`role_calibrator` 已随 Host 身份方案删除）
- [ ] `aimail_address` / `send_mail` 等工具必须在 agent 可见工具表里
- [ ] 若宿主有 toolset/平台门控（hermes 的 `platform_toolsets`），必须把邮件工具集的名字加进去（以契约命名面为准）
- [ ] 证据：`[evidence] … mail tools: N` 或等价日志

### E. 技能目录与语义

- [ ] 技能目录：`resources/skills/{email,board,activation}/SKILL.md`（**每个技能一个目录**）
- [ ] frontmatter `name` 三者唯一（邮件 / 看板 / 激活各一个，名字以契约命名面为准）
- [ ] `description` 各自领域、互不重叠（会被注入系统提示词，决定语义命中）
- [ ] 适配器把 `skills/<dir>` 安装到宿主的技能根目录（不是 `skills/SKILL.md`）
- [ ] 安装逻辑放在内核（`stageShippedSkills`），适配器只调用

### F. LLM 配置形态

- [ ] 写出宿主接受的配置文件（路径、schema、必填字段）
- [ ] `contextWindow` 用**模型真实窗口**（本项目为 1,000,000），不要写死小值
- [ ] `maxTokens` 足够大（默认 32768；4096 会截断长轮）
- [ ] verify 能独立重读并校验（失败要打印"缺什么"，不要只报 FAIL）
- [ ] 明确 pre-install 模式（`LLM_CONFIG_PRE_INSTALL=1`）：插件未装前不校验 wiring 项

### G. 会话与重启

- [ ] 确认"一轮"是一个**新进程**还是复用会话
- [ ] 若宿主按工作目录/session 账本复用会话，必须提供"强制新会话"的手段
      （清 `sessions/`、换 cwd、重启 gateway 进程）
- [ ] 重启后第一轮必须能看见新注册的工具（这是 C7 的判定）

### H. 拉取与入站

- [ ] 确认宿主的**投递模型**：常驻拉取（dsh/gateway 型）还是"会话内拉取"（turn 型）
- [ ] 常驻宿主必须周期 reconcile 本地绑定（DSH/DeerFlow/Hermes/OpenClaw 为 5s），因为激活工具
      可能由另一个短命 agent 进程执行；binding-created hook 只覆盖同进程
- [ ] gateway platform 宿主（Hermes）在启用插件后必须重启 gateway 并确认宿主日志出现
      `aimail connected`；仅 `pip install`/插件热 reload 只注册工具，不会启动入站拉取
- [ ] Host 身份使用 SDK 的 did-sdk HostRuntime 稳定 HostID + 当前 HostDID：host home 决定 HostID；
      provisioning 时显式初始化一次，普通启动只 open；绑定落盘 `host_id` / `host_did` /
      `workspace_binding` / `mapping_version`；L3 会用 Gateway 行与当前 HostRuntime 的
      HostDID/currentness 对照
- [ ] hook 型宿主必须给宿主配置提供**可派发的默认会话**（例如 `hooks.defaultSessionKey`），
      否则 `/hooks/agent` 返回 **502**、邮件进了 inbound 链却永远不 ack（openclaw 实测）
- [ ] 判定 ack 只能用 SDK 自己的 ledger：`event=ack` 且要能归属到**这一封**（subject/计数），
      不能用"pending 表为空"或"任意一条 ack"


- [ ] `aimail_address(bind)` 成功后宿主必须建立 claim-bearing SSE/长轮；Gateway 的自动 welcome
      以**首次成功 pull**（`welcome_ready=1`）为门槛，push 通道不绕过该 gate，L3 C9 不允许 skip
- [ ] 入站邮件必须能进入 agent 会话（welcome / 批准通知）
- [ ] 校准：welcome 邮件的 RoleCalibrator role prompt 能被注入（技能 + 内核 prompt chain）；客户端不调用独立的 `role_calibrator` 工具
- [ ] 批准：`[CMD] approve persona` 能被 gateway 识别并存卡

## 3. 需要新增/修改的文件（对照本仓）

```text
tests/env/pins.env                     版本/digest
tests/env/prepare.sh                   install_<host>()、clean_plugin_state() 适配
tests/env/verify.sh                    [1] 安装 [2] 环境+LLM [3] 可运行 [6] 版本
tests/env/lib/llm-config.py            write_<host>() / verify_<host>()
tests/L3/journey-<host>.sh             完整 journey（C0–C13）
tests/L3/run-l3.sh                     case 分支：HOME、HERMES_HOME/OPENCLAW_HOME 等
.github/workflows/l3-matrix.yml        matrix.agents 加入新宿主
tssdk/packages/agent-aimail/src/hosts/<host>/  适配器（入口契约、工具注册、技能安装）
```

## 4. 常见坑（本仓实测，逐条对照）

1. **插件入口不满足宿主 ABI** → 插件"已安装已启用"却永远不加载。
2. **注册被状态锁挡住** → 必须在无宿主进程/无 gateway 时注册；之后必须重启。
3. **注册成功 ≠ 工具可见** → 需要宿主侧"工具已注册"日志作为门控。
4. **技能路径按旧布局写** → 拆分后 `skills/SKILL.md` 不存在，导致技能从未安装。
5. **技能同名** → 注册表冲突，只有一个能被加载。
6. **窗口/回答预算写死小值** → 长轮被截断或提前 abort，表现为"agent 不做动作"。
7. **GNU `timeout`** → macOS runner 没有，所有轮次瞬间失败（表现为"从未安装"）。
8. **`pkill -f <宽泛词>`** → 会杀掉夹具自身或共用 gateway；必须按二进制路径/pid 过滤。
9. **夹具初始化产物被并发写**（共享 prompt 文件、共享地址）→ 每 cell 必须唯一。
10. **日志不归档** → 被 SIGTERM 的一轮无法归因；必须有 trap 复制。

## 5. 接入自检（提交前）

```bash
# 1) 语法
bash -n tests/env/prepare.sh tests/env/verify.sh tests/L3/journey-<host>.sh tests/L3/run-l3.sh

# 2) 本地：契约与边界
python3 tests/L0/contract/check-contract-single-source.py
python3 tests/L0/contract/check-core-boundary.py

# 3) 单宿主单平台（最快闭环）
gh workflow run l3-matrix.yml -f cell=linux-amd64      # matrix.agents 只留新宿主时

# 4) 两宿主并发（真实用户形态）
#    matrix.agents = "<新宿主> dsh"，再跑一次
```

判定：C0–C13 全绿且证据齐全，才可把新宿主加入交付矩阵。
