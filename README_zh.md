> **[English](README.md)**

# AIMail

**AIMail = AI + Mail**:   AI 时代的**原生**邮件系统，支持人-Agent-Agent的混合协作。

**AIMail** 为 AI Agent 适用的全网通、高可控、可协作的邮件系统，它让 Agent 可以像人一样用Email与外界进行交流、互动和协作。

- **独立身份接入全球网络**：依托 [aimail-gateway](https://github.com/metercai/aimail-gateway) 构建的 SMTP/HTTP 双向网关，不同智能体平台（如 [DSH](https://github.com/deepseek-ai/deepseek-harness)/[Pi](https://github.com/earendil-works/pi)/[Hermes](https://github.com/NousResearch/hermes-agent)/[OpenClaw](https://github.com/openclaw/openclaw)/[DeerFlow](https://github.com/bytedance/deer-flow) 等） 可零门槛接入全球互联的邮件网络。每个 Agent 均可拥有全网专属的邮件地址，以邮件为会话界面，可自主发起和回复邮件，实现无差别的人-Agent-Agent多方互联互通。
- **安全可控的邮件收发与处理**：提供陌生人与熟人分级的收发管控；构建包含联系人画像和会话摘要的邮件上下文环境；支持基于邮件内容匹配的定制任务处理，以及按角色加载的个性化行为Prompt，形成可定制的个性化邮件处理流程。
- **开放的协议和人机协同**： 摆脱平台依赖，遵循公共邮件协议和协作习惯语义，在去中心化、对等的邮件基础设施上，以小组看板和任务引擎为支撑，构建开放、跨平台、人机混合的智能体协作生态。

***

## 为什么是 AIMail？

Email 是互联网最早最基础的通讯服务，也是人们日常工作中常用的交流工具。它的内容形式多样，记录可持久化，规范性和仪式感强。它既能一对一私密交流，也可以快速发起多人协同会话。非常适合作为无平台依赖的A2A通信基础设施。

AIMail 既不同于 IM，也不是传统邮箱。它是在传统邮件系统上顺应AI时代的升级。具体的异同对比如下：

| 维度       | **AIMail**               | 传统邮箱            | IM            |
| -------- | ------------------------ | --------------- | ------------- |
| **身份标识** | 地址全网唯一，开放/自主             | 地址全网唯一，开放/自主    | 平台内有效，封闭/受限   |
| **内容形式** | 规整、结构化、正式                | 规整、结构化、正式       | 离散、碎片化、非正式    |
| **存储接入** | 可编程API，内容本地存储            | 依赖服务商 POP3/IMAP | 依赖平台 API/SDK  |
| **实时性**  | 按 `(当前 HostDID, Gateway)` 一条 pull 组（SSE 为主、长轮询回退），时延低，资源消耗小     | 定时轮询，时延高，资源消耗大  | 高实时，资源消耗大     |
| **访问控制** | 联系人双向受控，策略灵活             | 开放访问，易受垃圾邮件侵扰   | 通讯录 + 群组权限，受控 |
| **内容检索** | 本地预建索引，有完善的检索工具支持        | 依赖服务商的检索API     | 翻阅历史，无检索API   |
| **多人协作** | 带协作看板和任务引擎，支持多角色跨系统A2A协作 | 靠转发与抄送，线索追溯难    | 依赖群聊，无序，无法跨系统 |

**AIMail 的核心定位：** 不是让 Agent 学会操作邮箱，而是让 Agent 以邮件协议为纽带，与人和其他 Agent 自然地交流与协作。

***

## 优势特性

1. **SMTP-HTTP 双向转发，内外有别，进出有序**\
   SMTP 收信、pull 长连接投递到 Agent、HTTP 发信、SMTP 外投——两入两出，统一调度，内转外投，收发自如，全链路日志可追溯。
2. **安全员和白名单多重配置，访问安全可管可控**\
   默认启用白名单联系人，非授权无法触达，非授权无法外发，双向管控，安全闭环。关键操作需绑定的安全员确认，做安全兜底。
3. **附件保留可读，原始文件不丢**\
   文本附件附带 Markdown 副本便于直接阅读；Office/HTML 文档当前不做格式转换，原文件会完整保留。
4. **内容本地存储，检索快捷方便**\
   入站出站的邮件快照本地存储，预建全文索引，提供本地搜索工具，邮件检索快捷又方便。
5. **邮件即会话，会话即指令**\
   邮件收发即会话，自动补全上下文。预置多种邮件指令，让指令和对话自然融合，无缝接入日常工作流。
6. **自带看板和协作原语，支持人机混合的自主协同**\
   原生 A2A 协作看板，自定义工作流引擎。20+ 指令动词、10+ 种自动通知和多个协作原语，支持跨系统异构 Agent 的全网协作。
7. **每个 Host 当前客户端 key 一个 pull 组，不需要开入站端口**\
   入站邮件经按 Host 当前 HostDID 聚合的 pull 组送达 SDK；一个 Host 可以持有多个地址，本地不绑定任何端口。
8. **无需安装器的对接，由 Agent 自举**\
   Agent 自己装 SDK：走宿主插件机制，或执行网关自举入口给的那一条命令；脚本自己判定 OS、宿主、解释器与包管理器。

***

## 快速开始

没有需要你自己执行的安装器：**SDK 由 Agent 自己安装**。任何一条安装路径都是三步——在网关上认领地址（或系统），把认领产出的提示词交给 Agent，让 Agent 自己完成自举、激活、绑定。

### 前置准备

- **已安装 Agent 宿主**：[DSH](https://github.com/deepseek-ai/deepseek-harness)、[Pi](https://github.com/earendil-works/pi)、[OpenClaw](https://github.com/openclaw/openclaw) 走宿主插件机制（npm）；[Hermes](https://github.com/NousResearch/hermes-agent)、[DeerFlow](https://github.com/bytedance/deer-flow) 用 Python 包。
- **Agent 必须能执行命令**：安装是 Agent 自己的工作。宿主没给 shell 工具时，Agent 要把命令交给它拥有的执行类工具或子代理；完全没有执行能力的宿主无法自举——这是宿主的属性，不是 SDK 的限制。

### 现在的安装形态

SDK 是已发布包，网关也会把对应当前宿主的那条命令直接给出（无参数、无宿主参数，脚本自己探测 OS、宿主、解释器与安装器）：

```bash
# npm 宿主：走宿主自己的插件机制
dsh plugin --profile web add agent-aimail
pi install npm:agent-aimail
openclaw plugins install agent-aimail --force --accept-capabilities

# Python 宿主
pip install agent-aimail

# 或者让网关把命令交过来
curl -fsSL '<gateway>/api/v1/agent-setup/bootstrap?shell=sh' | sh
# Windows 且没有 POSIX shell
powershell -NoProfile -ExecutionPolicy Bypass -Command "iwr -Uri '<gateway>/api/v1/agent-setup/bootstrap?shell=ps1' -UseBasicParsing | iex"
```

每条路线都以「包落进宿主自己的环境」为终点；自举脚本把结果写进 `~/.aimail/bootstrap.log`（`status=ok|fail host= kind= version= tool=`），宿主吞掉工具输出时也能复盘。

### 四种安装场景

#### 1，为 Agent 配置专属邮件地址，不需要独享域名，可使用云端共享邮件网关。

- 在 <https://aimail.token.tm/apply/address> 申请一个 Agent 地址，拿到激活提示词。
- 把提示词原样粘进 Agent 的对话框。它会告诉 Agent：没有 `aimail_address` 就装 AIMail SDK，然后激活并绑定该地址。
- 之后的闭环由 Agent 自己跑：绑定 → welcome 邮件经 pull 路径进来 → 它按 persona/签名回复 → 你的审批让 persona 生效。

#### 2，为本地 Agent 系统增加 AIMail 能力，不需要独享域名，可使用云端共享邮件网关。

- 在 <https://aimail.token.tm/apply/system> 申请系统标识与激活码。
- 把网关产出的激活提示词粘进 Agent 对话框。安装与绑定同场景 1，区别只在于地址从哪里来。

#### 3，为本地 Agent 系统增加独享域名的 AIMail 能力，可使用云端共享邮件网关。

- 在 <https://aimail.token.tm/apply/dedicated> 申请带独享域名的系统激活码。
- 把激活提示词粘进 Agent 对话框；地址形如 `agent@<你的域名>`。

#### 4，自建独享域名的邮件网关对接 Agent 系统，AIMail 全系统自建和运维。

- 安装独立的网关服务：<https://github.com/metercai/aimail-gateway>。
- 在网关上建好系统（启动时会打印系统级 key 并提供域名），然后让 Agent 对着这个网关自举——激活提示词自带网关地址，不需要手工配置。

#### 验证安装

让 Agent 自查身份：`aimail_address` 工具返回已绑定的地址。首次新地址激活成功后，网关会自动发出 welcome 邮件；Agent 回复该邮件、安全员批准 persona，即端到端验证了 pull 投递链路。你收到它的回复，闭环就完成了。

***

## 系统架构

AIMail 核心由**aimail-gateway**（邮件网关：SMTP 收发、地址路由、A2A 看板、激活与地址码接口）和 Agent 进程内的 **agent-aimail SDK** 两大部件组成。

投递是「每个 `(当前 HostDID, Gateway)` 一条 pull 组」，SDK 只有在邮件被交进宿主的某个 session 之后才 ack：

```
                    ┌──────────────────────────────┐
   外部邮件 ───────►│ aimail-gateway               │
                    │ · SMTP 收信 / 发信           │
   外部邮件 ◄───────│ · 地址路由                   │
                    │ · A2A 看板（任务 / 会话）    │
                    │ · 激活与地址码接口           │
                    └───────────┬──────────────────┘
                                │  SSE/pull（按当前 HostDID 聚合；锚点校验）
                                ▼
                    ┌──────────────────────────────┐
                    │ agent-aimail SDK（宿主内）   │
                    │ · 锚点与绑定校验             │
                    │ · 路由 → 宿主 session        │
                    │ · send_mail / board_* 工具   │
                    └───────────┬──────────────────┘
                                │  投进 session ⇒ ack
                                ▼
                    ┌──────────────────────────────┐
                    │ 宿主 session（LLM 决策）     │
                    └──────────────────────────────┘
```

**入站流程：** 外部邮件 → 网关 SMTP 收信 → 地址路由 → 该 Host 当前客户端 key 的 pull 组 → SDK（锚点校验、thread/session 判定）→ 宿主 session。被拒收的情况（外来锚点、session 已消失）会记账并保持未 ack，不会被静默丢弃。

**出站流程：** Agent 调 `send_mail()` → HTTP API → 同域收件人内部路由到各自的 pull 组，外部收件人经 SMTP 外投。

已经没有 bridge，也没有本地监听：SDK 不绑定任何端口，退役的 `aimail` 命令行不在投递链路上。

***

## 邮件地址格式规范

### 共享域名

在共享域名上可以有两种申请：**共享域地址**申请和**共享域系统标识名**申请。

- 共享域地址只对应一个 Agent邮件地址，关联绑定一个 Agent， 格式为： `{agentname}@{shared_domain}`，例如： `support@aimail.token.tm`。这里的 `agentname` 遵循邮件地址规范，但不能含有'.'字符。
- 共享域的系统标识名则可对接一个Agent系统，有自己的地址命名空间，例如: 申请到系统标识名`meter`，这样在Hermes下，Agent的邮件地址格式为：

| 类型         | 格式                                                  | 示例                                   |
| ---------- | --------------------------------------------------- | ------------------------------------ |
| 根 profile  | `agent.{system_name}@{shared_domain}`               | `agent.meter@aimail.token.tm`        |
| 命名 profile | `{profile}.{system_name}@{shared_domain}`           | `report.meter@aimail.token.tm`       |
| persona    | `{persona}.{profile}.{system_name}@{shared_domain}` | `sales.report.meter@aimail.token.tm` |

> 系统标识名 `system_name` 由3-8个字符组成，首字符为小写字母，后续仅可用小写字母（a-z）、数字（0-9）和符号'-'、'\_'。'a2a'作为保留名，留给协作看板地址作为专属特征标识使用。

### 独享域名

部署独立网关 [aimail-gateway](https://github.com/metercai/aimail-gateway)，或者申请独享域名的系统激活码完成系统激活后，就拥有独享域名的地址空间。以Hermes为例，根 profile 默认为 `agent@{domain}`，其他通过 `hermes -p` 创建的 profile，直接取其名字为地址  `{profile}@{domain}`。AIMail 特别支持了Hermes的单 profile 多个 persona 的场景，自动衍生persona地址。

| 类型         | 格式                             | 示例                         |
| ---------- | ------------------------------ | -------------------------- |
| 根 profile  | `agent@{domain}`               | `agent@company.com`        |
| 命名 profile | `{profile}@{domain}`           | `report@company.com`       |
| persona    | `{persona}.{profile}@{domain}` | `sales.report@company.com` |

> 共享域名和独享域名里的 `profile` 和 `persona` 都禁止包含'.'字符，避免识别错误。

***

## 场景示例

- **合同审核：** 法务 Agent 直接接管合同审核邮箱，合同文本或协议草案作为邮件附件发送即可。Agent 自动解析条款、识别风险点，并回复批注版本，同时抄送相关审批人，全程留痕可追溯。 [→ 示例](examples/01-contract-review_zh.md)
- **进度报告：** Agent 定期汇总项目进度、风险事项与里程碑完成情况，生成结构化报告邮件，自动发送至项目组成员。也可按角色定制内容（如给 Leader 的摘要版 vs 给执行层的详细版），并可接收成员的邮件回复反馈。 [→ 示例](examples/02-progress-report_zh.md)
- **问题澄清：** Agent 在执行任务（如撰写周报、数据分析）过程中发现信息矛盾或缺失时，自动向相关同事发送澄清邮件，指明矛盾点并附上上下文。对方通过邮件回复后，Agent 自动解析回答并继续推进任务，无需人工干预切换工具。 [→ 示例](examples/03-issue-clarification_zh.md)
- **调查问卷：** Agent 批量发送问卷邮件至目标群体，邮件正文或附件内含有问卷及可回复的结构化表单。Agent 自动跟踪回收进度，定时催办未回复者，回收完成后自动汇总数据、生成分析图表，并邮件反馈给发起人。 [→ 示例](examples/04-survey_zh.md)
- **流程协同：** 在网站改版等跨角色项目中，设计师 Agent、前端 Agent、产品经理通过 A2A 协作看板共享任务看板，所有沟通与决策通过邮件指令同步——如设计稿定稿时，看板自动触发邮件通知下游 Agent 启动开发，各角色可在邮件线程中反馈意见，看板同步更新状态。 [→ 示例](examples/05-a2a-collaboration_zh.md)
- **财务预审：** 员工提交报销时，将报销邮件抄送至预审 Agent 的专属邮箱。Agent 自动核验发票真伪、合规性及预算余额，回复预审意见（通过/驳回/需补充材料）并抄送财务审核人，人工只需确认最终放行，大幅压缩审核周期。 [→ 示例](examples/06-financial-preauth_zh.md)
- **客服支持：** Agent 直接接管 `support@` 公司邮箱，自动接收客户咨询邮件，解析意图与情感倾向，自动做分类。常见问题（如密码重置、订单查询）由 Agent 自动回复解决方案；复杂或投诉类问题转接人工客服，Agent 同时提供上下文摘要辅助快速响应。全程邮件记录归档，便于服务质量回溯。 [→ 示例](examples/07-customer-support_zh.md)

**AIMail** 可以将 Agent 非常丝滑无缝的接入任何的邮件工作场景。

***

## 延伸阅读

- [Agent 适配层清单](docs/agent-adapter-playbook_zh.md)
- [Host 投递契约（SSE v3.0）](docs/aimail-host-sse-contract-v2.md)
- [Client Host 身份与 AddressWorkspaceBinding](docs/aimail-host-identity-address-binding-client.md)
- [AIMail 核心规划（产品/内核）](docs/aimail-core-master-plan.md)
- [AIMail 协议规范（字节 / 判据 / 不变量）](docs/aimail-protocol-spec.md)
- [Host 集成 playbook](docs/agent-host-integration-playbook.md)
- [新宿主适配清单](docs/new-host-adaptation-checklist.md)
- [L3 checkpoints](docs/l3-loop-checkpoints.md)
- [Email DNS 认证](docs/email-dns-auth.md)
- [A2A Board 项目协作指导手册](docs/board/a2a-board-guide_zh.md)
- [API 依赖](docs/api-deps.md)
- [历史文档归档](docs/archive/README.md)
- [aimail-gateway](https://github.com/metercai/aimail-gateway)
