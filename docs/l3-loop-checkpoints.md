# L3 闭环检测点（每个宿主 × 一套夹具）

本文是 L3 的**单一检测清单**：任何宿主（dsh / pi / openclaw / hermes / 未来的新宿主）都必须
在同一套夹具下、按同一顺序走完 C0–C13，并由**指定证据源**证明每一步成立。

设计原则：

- **夹具只做用户会做的事**：贴激活 prompt、重启宿主、以安全员身份回批准邮件。
  安装、探测、注册、绑定、校准，全部必须由 agent 自己完成——否则测的不是产品。
- **每个检测点都有独立证据源**，且尽量交叉验证（执行端 + 云端 / 脚本自述 + 宿主注册表）。
- **不允许"看起来对"**：没有证据的步骤记为 ENV GAP / FAIL，不记为 PASS。

## 实现（唯一一份）

检测点不是在文档里，而是在代码里：

```text
tests/L3/lib/checkpoints.sh     判定 + 汇总的唯一实现（C0–C13，bash 3.2 兼容）
tests/L3/journey-<host>.sh      只负责"采集事实"，在每个点调用 l3cp_pass/fail/skip
tests/L3/dsh-v2.sh              dsh 同理
```

- 每个 journey 在退出时（含失败/被 SIGTERM）打印 C0–C13 汇总表；
- **未记录的检测点 = MISSING = 失败**，不会静默通过；
- 同一检测点在多宿主间语义一致，差异只体现在"事实从哪来"（宿主 hook）。

## 0. 矩阵与派发

```text
平台（runner）: linux-amd64 / linux-arm64 / macos-arm64 / windows-amd64
每平台并发宿主: 2（同一 gateway，真实用户形态）
派发方式      : 平台串行，每次 dispatch 一个 cell
                gh workflow run l3-matrix.yml -f cell=linux-amd64
```

**为什么平台串行**：四平台同时派发 = 8 个 agent 同时打同一 LLM 端点，实测出现
`UND_ERR_SOCKET`、600–900s 长轮与假红；同一 runner 内"一个 gateway + 两宿主并发"才是
需要覆盖的真实条件。

## 1. 检测点

| # | 检测点 | 通过标准 | 证据源 |
|---|---|---|---|
| C0 | 环境干净 | 无 agent-aimail 包、无绑定文件、无历史 session；宿主可运行、LLM 可答 | `prepare-<host>.log` 的 verify 摘要；`find` 结果 |
| C1 | 申请地址 + 拿到激活 prompt | verify/apply 200，address 生成，邮件里 `addr-…`（34 字符）且 **preflight 有效** | 申请端 HTTP 响应；`$SPOOL.prompt.<applicant>.txt`；preflight 响应 |
| C2 | 激活 prompt 注入 | prompt 原文（邮件正文）进入 agent 会话，agent 真的跑了一轮 | 会话记录里的 `tool/call`、`llmMs` |
| C3 | 云端被请求 | gateway 记录到 `agent_setup_bootstrap` | gateway 日志 `operation="agent_setup_bootstrap"` |
| C4 | 宿主探测 | 脚本自写 `host=<预期>`、`kind=node\|python` | `$HOME/.aimail/bootstrap.log` 的 `status=ok host=…` |
| C5 | 安装落盘 | 包在盘上（trace 的 `tool=` 路径 / 宿主默认路径），版本 == registry latest | trace 的 `version=`；`package.json`/`dist-info` 版本 |
| C6 | 注册/加载 | 宿主注册表（Hermes 用 `--user` 查 user entry point）列出插件，且宿主日志显示工具已注册（`mail tools: N`）；Hermes 的注册表滞后时可用宿主 `agent.log` 的真实加载证据 | `plugins list` 原文；宿主 `agent.log` |
| C7 | 重启语义 | 夹具执行**真实**用户重启（停 gateway/宿主、清 session 账本）后，工具**可见**；Hermes 还必须重启 gateway 以启动 `platforms.aimail` 并记录 `aimail connected` | 重启日志 + 重启后工具表 + 平台连接日志 |
| C8 | 绑定 | `aimail_address(bind)` 成功；绑定文件落盘、权限 600；gateway ownership 行存在 | 工具返回值；绑定文件（权限 600）；gateway ownership 表 |
| C9 | 拉取通道 | 首次成功 claim-bearing pull（`welcome_ready=1`）；DSH/Pi 仍要求 `streams ≥ 1` | Gateway DB `address_workspace_binding.welcome_ready`；`status.json` 或 hub 日志 `SSE reconcile: N gateway stream(s)` |
| C10 | welcome 入站 | welcome 邮件进入 agent 会话 | delivery ledger / 会话记录 |
| C11 | 校准 | welcome 邮件触发 RoleCalibrator role prompt；`send_mail` 回复 `persona:/signature:/current_time:`（客户端不再调用 `role_calibrator` 工具） | 会话 tool/call；outbound 记录 |
| C12 | 批准 | 安全员回 `[CMD] approve persona`；gateway 存身份卡+签名；agent 收到 `[AIMail] Persona applied` | gateway 日志/DB；入站记录 |
| C13 | 完整性 | agent 未读 L3 夹具仓库（tripwire）；安装归属有脚本自证 | transcript 匹配；bootstrap trace |

## 2. 每步的"谁来做"

| 步骤 | 用户（夹具） | agent | 产品（宿主/SDK/gateway） |
|---|---|---|---|
| C0 | 准备环境 | — | 安装器、LLM 配置 |
| C1 | 申请、收信 | — | gateway 发码、邮件 |
| C2 | 贴 prompt | 读 prompt、规划 | — |
| C3 | — | 请求安装脚本 | gateway 提供脚本 |
| C4 | — | 运行脚本 | **脚本内探测宿主** |
| C5 | — | — | 安装器写包 |
| C6 | — | — | 宿主加载插件、注册工具 |
| C7 | **重启宿主** | 下一轮重试 | 宿主启动时装载 |
| C8 | — | 调 `aimail_address` | 网关激活 + SDK 落盘 |
| C9 | — | — | SDK/常驻宿主建立拉取；Gateway 记录首次成功 pull 后才会发自动 welcome |
| C10 | — | 处理入站 | gateway 投递 |
| C11 | — | 读 role prompt、回信 | 内核注入 role prompt |
| C12 | **回批准邮件** | 处理批准通知 | gateway 存卡、发通知 |
| C13 | — | 不越界 | — |

## 3. 失败归因规则（避免误判为产品缺陷）

| 现象 | 归因 | 处理 |
|---|---|---|
| 无 bootstrap trace 且盘上无包 | agent 没跑安装器 | 看 C2 该轮是否真跑；检查 prompt 是否可执行 |
| trace `status=fail` | 脚本在宿主上失败 | **产品缺陷**（脚本/provider 路径） |
| trace `status=ok` 但盘上无包 | 安装器写了却未落盘 | 打包/安装缺陷 |
| 包在盘但注册表无行 | 注册未生效 | 夹具执行"重启"（C7），再判 |
| 注册表有行但工具表空 | 加载/注册表与会话不一致 | **产品缺陷**，需宿主侧证据 |
| 绑定 4xx（410/400） | 码过期/被消费 | 取码需 preflight；不重试 |
| 绑定 5xx/超时 | 网关/网络 | 重试一次，再判 |
| bind 成功但无 welcome | 首次成功 pull 未发生（`welcome_ready=0`），常驻宿主没有挂流 | 先看宿主 gateway 是否真正启动 AIMail platform；再看 host 日志中的 reconcile/pull；C9 为首次 pull 门槛 |
| `context_length_exceeded` | 会话异常膨胀（本仓配置或宿主自转） | 先确认真实窗口，再查自转根因 |

## 4. 证据归档

每个 cell 必须产出（artifact 内）：

```text
<session>/<host>.log            宿主 journey 日志（含 [evidence] 行）
<session>/<host>/<host>-turns.log   agent 会话原文
<session>/<host>/prepare-<host>.log 环境准备与 verify
<session>/<host>/state-archive/     绑定、session 状态
```

夹具在收到 SIGTERM 时也必须复制这些日志（`trap ... TERM`），否则被杀的一轮无法归因。

## 5. 平台差异（实测记录）

| 平台 | 结论 | 说明 |
|---|---|---|
| linux-amd64 | openclaw ✅ / hermes ✅ | 14/14，两个宿主都完整闭环 |
| linux-arm64 | openclaw ✅ / hermes ✅ | gateway 工具注册较慢，等待上限已设 120s |
| windows-amd64 | openclaw ✅ / hermes ✅ / dsh ✅ / pi ✅ | hermes 曾报 `windows_breakaway_unavailable (WinError 5)`：**不是不支持 Windows**（官方 README 明确原生支持）。hermes 的 `spawn_unmanaged_gateway` 故意拒绝"不能 breakaway 的降级"（`CREATE_BREAKAWAY_FROM_JOB` 被父 job 拒绝即抛此错），而 GitHub Windows runner 的每个 step 都在缺少 `JOB_OBJECT_LIMIT_BREAKAWAY_OK` 的 job 里（hermes 自己的提交 `029d2ca` 也把 Windows 桌面检查移到 runner 外跑）。解决方式不是改 hermes，而是**在同一 job 内**先启动 gateway，客户端随即附着而不需要分离启动。pi 另有一个 home 分裂问题：CLI 用 `os.homedir()`（`C:\Users\…`），插件用 `$HOME`（cell 的 POSIX home），于是绑定写在一处、回读在另一处；turn 以 CLI 的 home 作为 `HOME` 运行、夹具同时查两处后解决 |
| macos-arm64 | openclaw ✅ / hermes ✅ | openclaw 单宿主约 2h20m；hermes 14/14。hermes 把插件装进**每插件独立 venv**（`.hermes/installs/<hash>/environments/<hash>/venv`），早期"0.4.0"是夹具读到了**另一个解释器**里的旧副本，不是宿主钉版 |

平台适配的硬性前置（都已在 prepare 里处理）：

- **Node ≥ 24.16**（openclaw 2026.11.5 的 engines 要求；setup-node 统一到 24）
- **npm 11 安装脚本**：`npm config set allow-scripts '@google/genai,esbuild,protobufjs,openclaw'`
- **Windows 路径**：`cygpath -u` 转换后再进 PATH；只有 `.cmd` 的启动器需要写 `openclaw` shim
- **trace 位置**：脚本写到**宿主的 HOME**（Windows 是 `C:\Users\…`），必须用 `l3cp_find_trace` 定位
- **宿主身份**：同机多宿主时探测可能命中别的宿主（实测 windows 把 openclaw 判成 pi），
  真实宿主会导出 `AIMAIL_HOST`，夹具同样按 cell 导出
- **单轮预算**：agent 自举安装可能 8 分钟以上（Windows 360 个 npm 包），openclaw 轮次预算 1800s

## 6. 外部依赖（不是链路缺陷）

| 现象 | 含义 | 处理 |
|---|---|---|
| LLM 探测 `HTTP 402` | 账号额度/余额不足 | 充值或换 key；不要把 402 当"端点不可用" |
| LLM 探测 `HTTP 429` | 限流 | 重试（已内置 3 次）；降低并发 |
| 平台排队 `cancelled` | 同时派发多个平台，被 concurrency 组排队取消 | **一次只派一个平台**，等完再派下一个 |
| job `cancelled` 且耗时 = timeout | 该平台单格超时 | 提高 `timeout-minutes`，或按宿主拆分（`agents` 输入） |
| `installed < registry latest` | 先确认**读的是不是宿主实际用的解释器**；hermes 每个插件有独立 venv，读错解释器会看到旧副本（实测：以为是宿主钉版，其实读到的是别的 venv） | 用启动器 shebang / `importlib.metadata` 定位真实解释器 |

## 7. 历史矩阵基线（首次成功 pull 的 welcome gate 之前）

> 2026-12-21 的优化方案把自动 welcome 的触发门槛收紧为 Gateway 的**首次成功
> claim-bearing pull**（`welcome_ready=1`）。下表是此前欢迎触发逻辑下的历史基线；
> Hermes/OpenClaw 必须补常驻宿主的 binding-discovery cadence 并重新过 L3。
> C9 已不再允许以 hooks/会话推送为由 SKIP。

| 宿主 | linux-amd64 | linux-arm64 | macos-arm64 | windows-amd64 |
|---|---|---|---|---|
| openclaw | ✅ | ✅ | ✅ | ✅ |
| hermes | ✅ | ✅ | ✅ | ✅ |
| dsh | ✅ | ✅ | ✅ | ✅ |
| pi | ✅ | ✅ | ✅ | ✅ |

每个 cell 都是"一个 gateway + 该平台的宿主"，按 C0–C13 记录并在退出时打印汇总表。
2026-12-22 起，自动 welcome 以 Gateway 的首次成功 claim-bearing pull 为门槛，
**C9 不再允许以 hooks/会话推送为由跳过**；常驻宿主必须发现由另一进程写入的绑定并挂流。
Hermes/OpenClaw 的 5s reconcile 宿主集成与本轮检测修复见
`plans/2026-12-22-hermes-openclaw-welcome-pull-host-integration-round.md`。

平台适配的完整清单（每一条都对应一次实测失败）：Node ≥ 24、npm 11 的 `allow-scripts`、
Windows 的 `cygpath` 与 `.cmd` shim、bootstrap trace 在**宿主真实 home**、同机多宿主时导出
`AIMAIL_HOST`、git-bash 里不要对混合 `C:\…/path` 用 `require()`、`PKG` 只取一行并去掉 CR、
`</dev/null` 避免宿主等 stdin、以及 Windows 上 CLI 与插件的 home 必须一致。
