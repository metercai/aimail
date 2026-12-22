# M1 完成报告（载体迁移 + 地基冻结）

> 范围：本报告只覆盖 **M1**（换载体 + 铺完地基并冻结、对外协议零变化）。
> M2 的执行交接见 [`aimail-m2-handoff.md`](aimail-m2-handoff.md)。
> 判定基准：master plan §8 的 M1 出口条件；证据只收录**可复现的运行 ID 与日志行**，不含"看起来对"。

---

## 1. 结论

| M1 出口条件（master plan §8） | 状态 | 依据 |
|---|---|---|
| 六宿主可用 | **部分达成（4/6 已被 L3 实证）** | dsh / pi / openclaw / hermes × 4 平台 = **16/16 全绿**；deerflow 与 PI-Desktop 不在 L3 范围（见 §5.1） |
| L2 零 assertion 改动全绿 | **达成（4/4 宿主绿）** | gate 双绿（`49131135169` @ `d4c12292`）；L2 首次有 CI 入口（`l2-matrix.yml`）：dsh `PASS=13`、pi `PASS=12`、hermes(py) `PASS=12`、openclaw `PASS=12`，全部 `RED=0 GAP=0`，见 §5.2 |
| 可发含原生库的 SDK | **达成** | npm `agent-aimail@0.6.9` + 4 个平台包；PyPI `agent-aimail 0.4.9` |
| 24 项地基落地并冻结 | **达成（冻结记录在案）** | [`aimail-m1-freeze.md`](aimail-m1-freeze.md) 逐条对 diff；本轮未触碰 §5.3/§5.4 冻结对象 |

**放行结论**：M1 的**端到端可用性**已经用一套统一的、可证伪的检测点证明（16 个 cell，每个 14 个检测点，0 failed / 0 missing）；
**L2 的回归确认**与**两个未纳入 L3 的宿主**是明确的遗留项（不阻塞 M2 开工，但必须在 M2 的中期检查前补齐，见 §5）。

---

## 2. 交付物

### 2.1 统一闭环检测点（C0–C13）

L3 的判定从"各宿主各写一套"收敛为**唯一实现**：

```text
tests/L3/lib/checkpoints.sh       判定 + 汇总（bash 3.2 兼容，macOS runner 直接可跑）
tests/L3/journey-openclaw.sh      \
tests/L3/journey-hermes.sh         > 只采集"事实"，在每个点调用 l3cp_pass / l3cp_fail / l3cp_skip
tests/L3/journey-pi.sh            /
tests/L3/dsh-v2.sh                /
```

| 检测点 | 内容 |
|---|---|
| C0 | 环境干净：无插件、无绑定、宿主可运行、LLM 可答 |
| C1 | 申请地址并拿到有效激活 prompt（preflight 通过） |
| C2 | 激活 prompt 原文注入，agent 真实跑了一轮 |
| C3 | 云端被请求：gateway 记录 `agent_setup_bootstrap` |
| C4 | 宿主探测：脚本自写 `host=<预期>` |
| C5 | 安装落盘且版本 == registry latest |
| C6 | 宿主注册表列出插件且工具已注册 |
| C7 | 重启语义：夹具重启后工具可见 |
| C8 | 绑定成功、绑定落盘、ownership 存在 |
| C9 | 拉取通道（hooks/会话推送型宿主为**带理由的 SKIP**，传输由 C10 证明） |
| C10 | welcome 入站进入 agent 会话 |
| C11 | 校准：role prompt 注入并由 `send_mail` 回复 |
| C12 | 批准：身份卡 + 签名生效，agent 收到通知 |
| C13 | 完整性：未读夹具仓库、安装归属可证 |

三条硬规则（已固化进代码）：

1. **未记录 = MISSING = 失败**，不允许"没实现就默认通过"；
2. 每个 journey 在**任何退出路径**（含 SIGTERM/中途 die）都打印 C0–C13 汇总表；
3. 允许 `SKIP`，但**必须带理由**，且理由要指向替代证据（如 C9→C10）。

### 2.2 平台适配（每条都对应一次真实失败）

| 适配点 | 触发平台 | 现象（原文） |
|---|---|---|
| Node ≥ 24（`setup-node`） | arm64 / windows | `openclaw@2026.11.5 requires Node >=24.16 … detected Node 22.23.5` |
| npm 11 `allow-scripts` 一次性清单 | windows | `install-scripts … allow-scripts=pnpm`、`dsh profile warmup failed` |
| `cygpath -u` + `.cmd` shim | windows | `openclaw found in C:\… (PATH repaired)` 之后仍 `not present` |
| bootstrap trace 在**宿主真实 home** | windows | agent 说 `AIMAIL_BOOTSTRAP ok`，夹具却 `no bootstrap trace` |
| 同机多宿主导出 `AIMAIL_HOST` | windows | `detected host=pi but expected openclaw` |
| 混合 `C:\…/path` 不用 `require()` | windows | 包路径正确却 `cannot read the installed SDK version` |
| `PKG` 只取一行、去 CR | windows | `ls` 报错里同一路径出现两次（多行拼接） |
| `</dev/null` | windows | 两轮各空转 20 分钟（宿主等 stdin） |
| CLI 与插件的 home 必须一致 | windows（pi） | `no binding for pointer …/home/.pi/<绑定指针>`（agent 原文） |
| hermes 在同 job 内启 gateway | windows | `Gateway inaccessible: windows_breakaway_unavailable (WinError 5)` |
| 可移植 `timeout`、按 pid 过滤 kill、平台/宿主错峰、job 超时 150min | 全平台 | macOS 无 GNU timeout；宽泛 `pkill` 曾杀共享 gateway |

平台差异与外部依赖（LLM 402/429、并发派发被队列取消、job 超时）已写入
[`l3-loop-checkpoints.md`](l3-loop-checkpoints.md) §5–§7。

### 2.3 发行记录（本轮）

| 产物 | 版本 | 说明 |
|---|---|---|
| npm `agent-aimail` | **0.6.9** | 含 4 个平台原生包：`@aimail/agent-aimail-{linux-x64,linux-arm64,darwin-arm64,win32-x64}@0.6.9`（optionalDependencies） |
| PyPI `agent-aimail` | **0.4.9** | hermes / deerflow 侧 |
| gateway | **v1.0.26** | 激活 prompt 文案、`agent_setup_bootstrap` 取证、4 平台 sha256 pin |
| 宿主 pin | dsh `0.2.2-rc.5`、pi `1.6.1`、openclaw `2026.11.5`、hermes `0.23.4` | `tests/env/pins.env` |

---

## 3. 矩阵结果（16/16，每格 14 个检测点、0 failed / 0 missing）

| 宿主 | linux-amd64 | linux-arm64 | macos-arm64 | windows-amd64 |
|---|---|---|---|---|
| openclaw | ✅ `48707840279` | ✅ `48765325921` | ✅ `48936549219` | ✅ `48893243595` |
| hermes | ✅ `48707840279` | ✅ `48765325921` | ✅ `48970704840` | ✅ `48980364168` |
| dsh | ✅ `48987065008` | ✅ `48992273519` | ✅ `49006464582` | ✅ `49029501419` |
| pi | ✅ `48987065008` | ✅ `48992273519` | ✅ `48997858768` | ✅ `49072950314` |

- 运行形态：**每个 runner 一个 gateway + 该平台 2 个宿主并发**（真实用户形态）；平台之间**串行派发**（避免并发组取消与端点过载）。
- 每格的日志里有完整的 `checkpoints summary (<host>)` 表；C9 在两型宿主上是带理由的 SKIP（`hooks` / `session push`，传输由 C10 证明）。

---

## 4. 本轮修掉的真实缺陷（按层次）

1. **产品/适配器**：dsh 插件行指向无 `apply` 的模块（插件永不加载）；技能三名字拆分（邮件 / 看板 / 激活各一个唯一名）；适配器从 `skills/<dir>` 安装；`@aimail` 作用域原生包。
2. **宿主装配**：openclaw 需 `plugins.load.paths` + 等 `mail tools: 15` 再现新进程；hermes 的 gateway 是**长驻共享**（不能杀）+ `plugins enable` 顺序；pi/ dsh 的进程模型差异。
3. **夹具正确性**：C5 版本解析、C6 的 `grep -q "a|b"`（BRE 字面量）、C7 证据归属、C9 的 hooks 型宿主、pi 编造的日志模式、dsh/pi 的 C3–C5 兜底（曾把缺失 trace 判成通过）。
4. **环境**：`PIP_USER=1` 直接导致 agent 自己的 pip 安装失败；`HERMES_HOME` 路径加倍；npm 全局前缀不在 PATH；Windows 路径/CR/多行 `PKG`/stdin。

> 原则：**没有把产品语义改成"能在测试里变绿"**；所有改动要么是适配器事实、要么是夹具正确性。

---

## 5. 遗留项（必须显式，不藏在结论里）

### 5.1 两个未纳入 L3 的宿主

| 宿主 | 现状 | 建议 |
|---|---|---|
| deerflow | 代码注释明确"不在 L3 范围"；L2 侧有插件 | 若要进 L3，按 [`new-host-adaptation-checklist.md`](new-host-adaptation-checklist.md) 补 A–H 八个适配面 |
| PI-Desktop | 无 CLI 自举路径（L3 的前提是"宿主能自己装 SDK"） | 保持 L2 覆盖；L3 不纳入，报告中明确写"L3 不覆盖桌面形态" |

### 5.2 gate 已绿；L2 首次有 CI 入口，3/4 宿主绿

**gate**（两层原因，依次修掉）：

1. `dtolnay/rust-toolchain` 每次下载并校验 `rustup-init`，CDN 返回截断体时五连重试后 exit 1 —— **一个断言都没跑就红**。
   改为用 runner 自带的 rustup 只装 pinned 1.98.1（三次重试 + 打印 `rustc -V`）。
2. rustup 修好后 gate 立刻报出真问题：我这轮文档**逐字复制了契约值**（skill 名、指针文件、绑定文件），
   触发字面量棘轮 5 处。已改成语义描述，唯一引用宿主原文的那行加 `contract-allowed:` 并写明理由。
3. 结果：`sdk-gates` 与 `plugin-artifact` **双绿**（run `49112127125` @ `a91dfa21`）。

**L2**：本机跑不了（`declare -A` 需要 bash ≥ 4；宿主适配器全部是容器驱动，本机无 docker），
因此新增 `l2-matrix.yml`（ubuntu-latest：bash 5 + docker + pinned rust），构建 pinned 宿主机镜像后跑矩阵。

| 宿主 | 结果 | 运行 |
|---|---|---|
| dsh | ✅ `PASS=13 RED=0 GAP=0` | `49112045771` |
| pi | ✅ `PASS=12 RED=0 GAP=0 N/A=1` | `49113067872` |
| hermes (py) | ✅ `PASS=12 RED=0 GAP=0 N/A=1` | `49113095574` |
| openclaw | ✅ `PASS=12 RED=0 GAP=0 N/A=1` | `49131138341` |

`N/A=1` 是 dsh 专属的"composed profile 携带 tool-mail 行"一项，其余宿主没有这个概念（不是跳过，是该项不适用）。

openclaw 走过的四个夹具缺陷（**全部是夹具/宿主配置，不是 SDK 逻辑**，且没有给它单独的投递路径）：

1. 插件"已安装已启用"但**没加载** → 写 `plugins.load.paths`（与 L3 同一机制）；
2. 容器以非 runner uid 运行，`/out` 全部 `Permission denied` → 运行前 `chmod 777 /out`（此前表现为"没绑定也没报错"的假 RED）；
3. `/hooks/agent` 返回 **502**：没有可派发的默认会话 → `hooks.defaultSessionKey=agent:main:main`（与 `hooks.enabled`/`token` 同属宿主配置）；
4. 取证缺口：`gw2.log` 里没有 dispatch 细节，verdict 行又把 JSON 的 `error` 字段截断在 140 字符 → 改为输出 ledger 的 dispatch 行、并把 verdict 放宽到 600 字符。

> 方法上的一句话：**先让失败自证，再改**。这四步里有三步是在"让证据落到日志"，只有第 1、3 步才是真正的修复。

openclaw 的 RED 已收口，成因逐条如下（现已全部修复）：

- 已修①：插件"已安装已启用"但**没加载** → 写 `plugins.load.paths`（与 L3 同一机制）；
- 已修②：容器以非 runner uid 运行，`/out` 全部 `Permission denied`，导致"没绑定也没报错"的假 RED → 运行前 `chmod 777 /out`；

### 5.3 其它

- **LLM 额度**：本轮两次被 `HTTP 402` 打断（已充值恢复）；矩阵复跑前需确认额度。
- **macos 单格耗时**：openclaw 单宿主约 2h20m；job 上限已提到 150min，必要时按 `agents` 拆分。
- **windows hermes**：依赖"同 job 内启动 gateway"的夹具动作；该限制的成因与出处已写入文档（hermes `spawn_unmanaged_gateway` + GitHub runner 的 job object）。

---

## 6. 证据索引

| 内容 | 位置 |
|---|---|
| 检测点规范（C0–C13 + 平台差异 + 外部依赖） | [`l3-loop-checkpoints.md`](l3-loop-checkpoints.md) |
| 新宿主接入清单（8 个适配面 + 10 个坑） | [`new-host-adaptation-checklist.md`](new-host-adaptation-checklist.md) |
| 地基冻结记录 | [`aimail-m1-freeze.md`](aimail-m1-freeze.md) |
| L3 运行入口 | `.github/workflows/l3-matrix.yml`（`cell` / `agents` / `welcome_timeout` 输入）、`tests/L3/run-l3-matrix.sh` |
| 版本 pin | `tests/env/pins.env` |
| 矩阵运行 | 见 §3 表中的运行 ID（artifact 内含每个宿主的 `checkpoints summary`） |

---

## 7. 放行建议

- **M2 可以开工**：M2 需要的地基（`did_binding_id` 字段已存在、`DeliverOutcome` 三态、审计行模板、向量命名）都在冻结面上，本轮未触碰。
- **但两条前置必须先排期**：§5.2 的 gate/L2 修复（一周内），以及 §5.1 的宿主范围口径（对外文档要写"L3 覆盖 CLI 形态的 4 宿主 × 4 平台"）。
- **M2 的验收不能沿用 M1 的 14 个检测点**：M2 需要新增签名/验签/锚定/拒绝四类检测点，见交接文档 §6。
