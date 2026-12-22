# AIMail H/M 评审决策选项与影响

- 日期：2026-12-18
- 关联：[修复方案与变更评审](./aimail-hm-remediation-review-2026-12-18.md)、[H-07 方案 A/B](./aimail-h-07-desktop-fix-proposal.md)
- 目的：列出 H-07、M-03、H-03、H-05、H-09、adapter ratchet、NOTICE 的可选路径、影响和建议；本文只做决策分析，不改代码。

## 2026-12-18 owner 决策结果

| 议题 | 决策 | 后续处理 |
|---|---|---|
| H-07 | **方案 A** | 硬约束已写入 [H-07 方案 A](./aimail-h-07-desktop-fix-proposal.md) §4；2026-12-19 已实现 broker pull、PI-Desktop 恢复收信；DSH MailHub 差异见 [DSH MailHub 核验](./aimail-dsh-mailhub-parity-2026-12-18.md) |
| M-03 | **A：轮换/撤销，保留历史** | 当前树保持清理；历史重写推迟；轮换/撤销与风险接受作为后续运维事项 |
| H-03 | 预置信任根，不信任 gateway 提供的 root；activation response 只可能是代理数据 | 已删除“activation response 自动写 binding pin”；2026-12-19 生产根走编译常量，chain-owner 定版前可留空并使用当前测试根（仅警告）；env/config 可覆盖；activation response 不构成 pin |
| H-05 | **不做 gateway_url 可信清单** | 接受 prompt/用户输入的 gateway_url；不实现 allowlist；如以后需要，可按“预置检测手段”另行评估 |
| H-09 | **A：workspace anchor**；2026-12-19 澄清为 **一个 workspace 至多一个 active mailbox binding** | OpenClaw 生命周期校验已使用调用者 workspace 与 binding workspace 的 canonical 比较；2026-12-19 起第二个地址在同一 canonical workspace 的 bind/restore/re-activation 在消费 code 前被 kernel 生命周期/绑定层与 DSH/OpenClaw 宿主拒绝，不再接受同 workspace 多邮箱共享 |
| Adapter baseline | **B：重构下沉 kernel；2026-12-19 owner 接受基线** | 已完成 identifier/message-id/address-dir、binding verdict、H-10 资源算法下沉；H-07/H-09 后为 6003/1472/7859/5139，L-02 私有日志权限后续 +28，当前 ts-core 7887 |
| NOTICE | **A：最小 NOTICE** | 根 NOTICE + Python/npm/plugin 分发物 + 许可门禁（已完成） |

## 结论速览

| 议题 | 建议 | 最小动作 |
|---|---|---|
| H-07 方案 A | 接受“加法式”方案 A：新增 broker link + 单独的异步 NAPI 入口，不改现有 `PullService`/`advance` | 在评审中把“旧 API 零行为变化”写成硬约束 |
| M-03 历史清理 | 先轮换/撤销，再做一次全历史 secret 扫描；确认全是本地测试凭据后，可接受保留历史；否则做 `filter-repo` | 先分类是否 live，再决定是否重写历史 |
| H-03 pin 入口 | 2026-12-19 owner 选编译预置根（仿 advanced license）；activation response 不能充当信任源 | 生产编译常量 + 测试根回退 + 发版 check-release（未定版只警告）；显式配置/env 可覆盖；activation 自动 pin 已删除 |
| H-05 gateway_url | owner 不做可信清单；prompt 由用户手输，gateway_url 视为用户确认 | 记录风险接受，不加 allowlist |
| H-09 OpenClaw | 先用现有 workspace anchor 做 per-agent 归属；owner 2026-12-19 明确不允许一个 workspace 多邮箱共用，改为绑定层唯一性约束 | 在 kernel 生命周期/绑定层与 DSH/OpenClaw 宿主拒绝同 workspace 的第二地址并补测试；不再需要 `owner_agent_id` |
| Adapter ratchet | owner 选 B：先重构下沉 kernel，尽可能通用 | 先做标识符/消息 ID/资源发布等通用逻辑下沉 |
| NOTICE | 加最小根 NOTICE，只写 did-sdk 的真实归属，并随所有分发物发布；或由法务明确判定“无需 NOTICE” | 需要 owner 确认文本后改打包清单与 license 门禁 |

---

## 1. H-07 方案 A 是否影响其他宿主

### 短答案

**按“新增入口”的方式实现，其他宿主的 pull 行为不受影响。** 会共享的只有仓库、内核编译产物、ABI minor/版本号和测试；不会改变它们的拉取协议、流式模式、配置格式或现有 FFI 调用。

### 为什么可以不影响

方案 A 是让 PI-Desktop 通过 `pi.net.fetch` 代理 HTTP，再由内核决定验签、路由和 ack。它不需要重构现有宿主使用的 `PullService`：

- 为 broker 增加独立的 Link/桥接实现；
- 为它增加独立的 Node/NAPI 入口（例如 `BrokerPullService`），保留现有 `PullService` 的同步构造与 `advance()`；
- 只在 desktop 路径选择 broker；DSH/Pi/OpenClaw/Hermes/DeerFlow 继续用 `HttpLink`。
- Python 侧不需要 broker，也可以继续用现有 PyO3 `PullService`。

### 影响清单

| 方面 | 影响 |
|---|---|
| 现有宿主行为 | 无：流式、poll、ack、暂停/解绑路由、验签策略均不变 |
| 现有配置 JSON | 无：新字段若有，必须可选/有 default；不改已有的 `base_url`、`home`、`attestation_trust_root` 等字段含义 |
| 现有 TS/Python API | 无：不修改 `PullService.advance`、`PullRegistry` 的签名；不把同步 API 改成全局异步 |
| Python 宿主 | 无运行时变化；如果 `Link` 新增的是带默认实现的方法或独立实现，PyO3 仍走 `HttpLink` |
| NAPI ABI | 需要新增导出；按项目“additive change = abi minor”的规则，可能需要一次 minor 升级和能力位更新，所有宿主会看到新版本号但不改变旧调用 |
| 原生构建/发布 | 所有平台 addon 需要重编、重打包，体积可能略增；旧 ABI 调用仍兼容 |
| 测试 | 现有宿主/L0 必须全部重跑；新增 broker 的 poll/ack/refusal 测试，但不能删旧流式测试 |
| 失败面 | 新增复杂度主要在 Electron/NAPI 的异步回调桥；不会触及既有 `HttpLink` 的 reqwest 路径 |

### 会让其他宿主受影响的实现方式（应避免）

1. 直接把 `PullService::advance()` 改成 async，或让它依赖 JS 回调——会迫使所有宿主改循环。
2. 把所有 `Link` 方法改成必须由宿主实现，或让 `AnyLink` 的既有分支走新的桥接状态。
3. 给 `ServiceConfig` 增加必填字段，或改变 `home`/`base_url` 的已有语义。
4. 把 broker 的 `Stream` 语义混入现有 SSE 流解析。

### 建议

接受方案 A 时，把以下作为硬性设计约束写进评审：

- 独立 broker 类型和独立 NAPI 入口；
- 现有 `PullService`、`PullRegistry`、`HttpLink`、Python `PullService` 的契约不变；
- broker 不支持 SSE，固定 `mode: poll`；
- 全量 L0 + 现有宿主测试通过后再合并。

---

## 2. M-03 历史清理

### 当前事实

- 当前树已经删除了 85 个证据凭据/数据库/日志文件，4 个 binding 的 `api_key` 已脱敏；当前树有 secret scan。
- **历史仍然包含这些对象**。4 个旧 binding 的 `gateway_url` 是 `http://127.0.0.1:18590`，邮箱为 `@test.local`，看起来是 L2 本地 fixture；其他 system key/admin key/DB/log 也位于 `tests/evidence` 的 L2/L3 证据目录。
- 这降低了“这些 key 现在能登录真实生产网关”的可能性，但**不能仅凭路径证明它们从未被复用或从未指向可达网关**。

### 可选路径

| 选项 | 做法 | 优点 | 代价/残险 |
|---|---|---|---|
| A. 只轮换/撤销，保留历史 | 分类所有暴露 key，全部撤销/重生成；保留 git 历史，记录风险接受 | 不破坏 SHA、tag、PR、CI 和历史审计；成本最低 | 旧 key/DB/log 永久可被 clone；若任何 key 仍被信任，风险不消失；合规扫描仍可能报历史泄漏 |
| B. 轮换 + `git filter-repo` 重写历史 | 删除 evidence 路径，替换 4 个旧 `api_key` 字符串，重建 tag/release，强制推送所有 ref | 当前公开历史变干净；适合合规要求 | 所有旧 SHA 改变；协作者必须重新 clone；PR/fork/缓存仍可能保留旧对象；已发布包的 provenance 仍指向旧提交；需要维护窗口和 GitHub 清理 |
| C. 轮换 + 新建干净仓库 | 用清理后的树新建仓库，旧仓库归档/设为私有 | 历史从零开始，不强制改写现有 clone | 仓库 URL、issues/releases、Actions trusted publisher、PyPI/npm provenance 配置全部要迁移；用户/星标/链接损失；对当前发布链路影响最大 |
| D. 只把仓库设为私有/删除旧仓库 | 不重写历史，限制访问 | 快速降低未来暴露 | 已经公开过的对象可能已被缓存/复制；不解决历史中的凭据本身 |

### 无论选哪个都必须做

1. 按“可撤销性”分级：生产 key、测试网关 admin key、fixture 生成 key、纯日志/DB。
2. 轮换或撤销所有可能被信任的 key；即使选择重写历史也不能跳过轮换。
3. 用 `gitleaks`/同类工具对 **整个历史** 做一次扫描，不只看当前树；目前门禁只覆盖当前树。
4. 保持当前树的 secret scan，并要求 future evidence 只存脱敏结构。

### 建议

- **先做全历史扫描和 key 分类。**
- 如果确认全部是本地 L2 fixture、没有 live trust、仓库风险可接受：选 **A（轮换 + 风险接受）**，把“历史凭据仅测试、已撤销”的结论写进评审记录。
- 如果任何一个 key 可能被可达网关信任，或 owner/合规要求公开历史干净：选 **B**，在冻结窗口执行，并接受 SHA/tag/CI provenance 影响。
- 不建议把 **C（新仓库）** 当作默认方案；当前 npm/PyPI trusted publisher 绑定和发布证据都依赖这个仓库身份。
- 我可以先准备 filter-repo 的 dry-run 命令清单和历史扫描报告，不直接改历史。

---

## 3. H-03 生产 pin 的配置入口

### 当前实现的事实

- **2026-12-19 owner 决策：把信任根编译进 SDK 二进制**，仿 advanced standalone license 的“内置 root + 部署/测试 override”模式。`aimail-transport::attestation` 的 `PRODUCTION_ATTESTATION_TRUST_ROOT` 是发版注入的生产常量，`DEVELOPMENT_ATTESTATION_TRUST_ROOT` 是当前测试 fallback `did:key:z6MktULudTtAsAhRegYPiZ6631RV3viv12qd4GQF8z1xB22S`；显式 pin > 非空 `AIMAIL_ATTESTATION_TRUST_ROOT` > 编译默认。发版用 `attestation-root.py set` 写入；chain-owner 未定版时 `check-release` 对空/fixture 只警告，显式非法根失败，`--strict` 可在定版后改硬校验。
- 入站 `HttpDidVerifier`、`from_service_config`、Node/Python Send FFI 都使用 effective root；无 pin 时不再 drop 签名邮件或写启动 warning。per-source `anchor_source_trust_roots` 仍由部署按源提供，不套用编译默认。
- TS 仍按 binding 字段 > 系统 `aimail_gateway.json` > 环境变量解析后传入；Python 仍主要从 binding/当前配置/环境变量解析。显式配置可覆盖编译默认。
- H-03 owner 澄清：trust root 是 chain-owner/attestation signer 的公钥，不是网关生成的密钥；网关只代理 attested anchor。SDK 的 `verify_attested_anchor` 校验 `proof.signer == pin` 与签名。**activation response 不得成为 pin 的来源**：`bind_address` 已不再把 activation response 的 `attestation_trust_root` 写进 binding；该字段即使出现也不参与信任。
- 生产 chain-owner signer 与测试 fallback 分离；chain-owner 定版前该常量可留空，构建使用当前测试根，`check-release` 只警告；定版后设置 `PRODUCTION_ATTESTATION_TRUST_ROOT`，可用 `--strict` 改为硬校验。

### 可选入口

| 入口 | 谁写/谁可信 | 优点 | 缺点/影响 |
|---|---|---|---|
| **编译进 SDK 二进制（2026-12-19 已选）** | SDK 构建；env/config 可覆盖 | 不依赖 gateway 响应、开箱即用；与 advanced standalone license 同模式 | chain-owner 未定版时使用测试根；定版后需回填常量；不同部署必须覆盖；env 仍是进程级 |
| **系统 gateway config** `aimail_gateway.json` | operator/CLI 写；SDK 只读 | 每个 system 独立、Host 已读、无进程 env 竞争、独立于 gateway 响应 | 需要 CLI/部署层真正写入；Python 要补直接读取（不能只靠 env 同步）；现有测试/激活流程要保证该字段存在或明确缺失 |
| **专用 CLI trust store**（按 gateway origin 索引） | operator/CLI 写；SDK 只读 | 同一 gateway 多 system 可共享；与连接配置解耦；适合多 gateway | 新增 CLI/文件/权限/读取路径；需要迁移和门禁；目前仓库没有这个入口 |
| **binding 字段** | bind 过程/activation response 或 operator 手工写入 | 随地址走；宿主自动读到 | 如果来自 activation response，pin 仍由被验证的 gateway 提供，存在“信任源循环”；已绑定地址需要回填/重新激活；多地址可能重复 |
| **环境变量** | operator/容器/测试 | 所有 host 通用；当前实现完整；测试方便 | 进程级，多 profile/多 chain-owner 会互相覆盖；宿主写 `process.env` 对 native 发信有竞态；不适合作为唯一生产来源 |
| **宿主/FFI 显式参数** | 调用方传解析后的 pin | 每次调用显式、可多租户、无 env 竞态；适合发件 | 需要 ABI/FFI 变更，所有宿主发信调用点要同步；可以作为系统配置的传输方式，而不是独立配置来源 |
| **activation response 自动 pin** | gateway/activation 响应 | 接入最少、无需 CLI 配置 | 对“网关不可信”的威胁模型是循环信任：恶意/被攻陷 gateway 可返回自己的 root；已移除该自动写入，不作为生产 pin |

### 当前策略与建议

- H-03 的默认行为已按 2026-12-19 owner 决策确定：使用编译 production root（未设置时开发 fallback）；显式 binding/system config/env 可覆盖；不再需要“无 pin 时 drop/warning”或“无 pin 阻止启动”的二选一。activation response 仍不构成 pin。
- 发版不再要求先有生产 did:key：chain-owner 定版前可留空并使用当前测试根，`check-release` 警告但不阻断；定版后写入编译常量，可启用 `--strict`。部署若使用不同 chain-owner signer，仍需显式环境/配置覆盖（或更新常量）。多 profile 共享进程 env 的冲突仍是发件显式 pin 参数方向的风险；是否改 Send FFI 是后续兼容性工作。
- per-source `anchor_source_trust_roots` 继续由部署按源配置，不默认套用单一编译 root。

---

## 4. H-05 `gateway_url` 可信清单

### 当前事实

- `aimail_address`/激活工具允许模型/调用方传入 `gateway_url`；没有可信列表。
- 这个 URL 决定 activation code 发往哪里、后续绑定到哪个 gateway。它可以被 prompt injection 利用来做“把激活码/身份带到错误的地址”。
- 只校验 URL 形式（HTTPS、无 userinfo、无内网地址）只能降低 SSRF 风险，不能解决“模型选择了一个恶意但格式合法的网关”。

### 可选策略

| 选项 | 做法 | 优点 | 影响/缺点 |
|---|---|---|---|
| A. 仅使用 host/operator 配置 | 忽略模型传入的 `gateway_url`；必须从 host 配置/当前 system 取得；没有配置则报错 | 最符合“模型不能改变信任边界”；最容易审计 | 所有绑定必须先配置 gateway；多 gateway 用户需要 per-agent/workspace 配置；L2/L3 和工具文档要改 |
| B. 允许列表 + 默认值 | 模型可传 URL，但必须精确命中 operator 配置的 origin 列表；否则使用默认值或拒绝 | 保留多 gateway 灵活性和向后兼容路径 | operator 必须维护列表；仍有“列表内被选错”的问题；要做规范化比较（大小写/端口/trailing slash/重定向） |
| C. 首次绑定后 sticky gateway | 已绑定的地址只能继续用绑定时的 gateway；新地址首次绑定仍可传 URL | 防止后续切换；改动较小 | **不能防住首次绑定的恶意 URL**；必须和 A/B 组合 |
| D. 变更 gateway 需宿主确认 | 新 origin 弹出宿主 UI/人工确认，或 CLI 命令确认 | 保留灵活性，用户参与信任决定 | 各 host 的 UI/权限支持不一致，PI-Desktop/CLI 需要额外实现；prompt injection 仍可能诱导用户点击 |
| E. 只做 URL 格式校验 | HTTPS、无 userinfo、禁内网、禁重定向 | 容易实现，可作附加防线 | 不能阻止模型把激活码发到恶意公网网关；不能单独关闭 H-05 的建议项 |

### 建议

- 生产建议选 **A 或 B + C**：
  - 对 `aimail_address action=bind`：模型传入的 `gateway_url` 不再成为新的信任决定。要么只允许 host/operator 配置值（A），要么只允许命中显式 allowlist（B）。
  - 已存在 binding 的后续操作必须严格使用该 binding 的 gateway（C），不能因参数改名/别名切换。
  - 在任何选项下都保留 `https` + origin 精确匹配 + 禁跨 origin 重定向的附加校验；localhost 仅允许显式测试模式。
- 实施位置建议在 host 层提供 allowlist/default，同时在 kernel 绑定时校验传入的已解析 gateway（防止某个 adapter 绕过）。这不是仅改一句参数校验。
- 影响面：L2/L3 的真实宿主步骤、SKILL/工具说明、各 host 的设置页/配置文件、多个 gateway 的部署说明；现有“模型直接传 gateway_url”的测试会变成负例或需要 fixture 配置。

---

## 5. H-09 OpenClaw per-agent

> **2026-12-19 owner 澄清**：一个 workspace（canonical workspace path）只能有一个 active mailbox binding。该约束已落到 kernel 生命周期/绑定层与 DSH/OpenClaw 宿主：第二个地址的 bind/restore/re-activation 在消费 activation code 前拒绝。因此下表选项 A 里“共享同一 workspace 的多个 agent 仍无法区分”的风险已被消除——不是靠加强归属识别，而是禁止共享 workspace；选项 B 的 `owner_agent_id` 不再需要。

### 当前事实

- 已实现的是按 `agent_system_id` 的跨 host/profile 校验；同一 OpenClaw 安装下多个 agent 可能共用一个 AgentSystemId。
- 地址级 binding 的 `agent_id` 目前承载的是地址语义，OpenClaw 的 inbound dispatch 还依赖它来解析 dispatch 目标；不能直接把它改成宿主 agent id。
- 地址级绑定在 OpenClaw 激活时已经写入 `workspace_path`（该 agent 的 workspace/anchor）；DSH 也使用 workspace 做类似校验。

### 可选项

| 选项 | 做法 | 能防什么 | 影响 |
|---|---|---|---|
| A. 用 workspace anchor 做归属 + 一个 workspace 至多一个 active mailbox binding（已实现，2026-12-19） | 在 pause/resume/unbind/move 时要求调用者当前 workspace 与 binding.workspace_path 规范化相等；在 bind/restore/re-activation 前拒绝任何其他 active binding 使用同一 canonical workspace | 不同 workspace 的 OpenClaw agent 之间不能互操作；同一 workspace 不能绑定第二个邮箱；现有 binding 无需新字段 | 需要 openclaw adapter 把当前 workspace 传入归属检查；agent 换 workspace 后旧地址需重新激活（pull anchor 本来也会失效）；同 workspace 多邮箱的迁移数据需人工 unbind/归档，DSH 读取侧 fail closed |
| B. 新字段 `owner_agent_id` | 激活时写入当前 OpenClaw agentId；生命周期校验相等 | 连共享 workspace 的多个 agent 也能隔离；语义清晰 | 需要新增/保留字段、写在 binding、迁移存量绑定（重新激活或回填），并改测试与文档；只影响 OpenClaw/相关工具 |
| C. 复用现有 `agent_id` 字段写入宿主 agentId | 在 OpenClaw 激活时写入 host agentId | 无需新字段 | 与地址级语义和 inbound dispatch 冲突，不能安全直接改；需要重新定义字段语义 |
| D. 接受剩余风险 | 只保留现有 AgentSystemId 校验 | 跨 host/profile 已防住 | 同一 OpenClaw 安装内可跨地址；审计 H-09 不闭合 |

### 建议

- **先做 A**：OpenClaw 工具上下文已有 `agentId`/`workspaceDir` 或可解析出 agent workspace；用 binding 的 workspace anchor 做与 DSH 同构的校验。这是最小、无新字段、与现有 pull anchor 一致的方案。
- 2026-12-19 owner 已澄清不支持“多个 OpenClaw agent 共用同一 workspace”：一个 workspace 至多一个 active mailbox binding，因此不追加 B（`owner_agent_id`），也不走 C。
- 2026-12-19 owner 已确认不允许共享；不再需要追加 `owner_agent_id`。

---

## 6. Adapter baseline 上调

### 当前数字

`core-boundary-baseline.json` 已调整为：

| 组 | 旧基线 | 当前 | 增量 |
|---|---:|---:|---:|
| py-core | 5774 | 6008 | +234 |
| py-plugins | 1318 | 1472 | +154 |
| ts-core | 7420 | 7866 | +446 |
| ts-hosts | 4636 | 4801 | +165 |

这些增量主要来自 H-05 标识符/containment、H-03 trust root 解析、H-08 per-turn 身份隔离、H-09 host/workspace 归属，以及 H-10 内容哈希 manifest。`check-core-boundary.py` 是“只减不增”的棘轮，这次上调已经打破了原来的下降趋势，必须显式接受。

### 选项

| 选项 | 内容 | 影响 |
|---|---|---|
| A. 接受（当前树） | 将基线固定为新高点 | 立即恢复 L0；安全修复不延迟；代价是永久允许这些 adapter 行数，后续容易以“安全”为由继续增长 |
| B. 先回退增量，再重构到内核 | 把 H-05 通用标识符/路径校验、H-10 哈希等下沉 Rust kernel，adapter 只调用 FFI；H-08/宿主身份相关仍无法全部下沉 | 基线可下降；需要新内核 API、FFI/ABI、Python/TS 同步和完整测试；周期更长；H-08、H-03 配置读取仍有适配器代码，不能保证回到原基线 |
| C. 增加“安全例外预算”而非普通基线 | 基线仍记录原值，另设可审计的安全例外额度，按 release 到期 | 保留“正常增长为红”的语义；但改门禁脚本和治理流程，增加复杂度和被滥用的可能 |
| D. 把代码移到门禁不统计的目录 | 例如放在未纳入 group 的新顶层模块 | 数字上变绿，但绕过了设计意图；不建议，应该当作技术债 |

### 建议

- 若目标是尽快发布安全修复：**选 A，但把它登记为一次性安全例外，不作为默认通道**；在评审记录中写明安全项对应增量，排期做 B。
- 若组织要求严格维持 ratchet 下降：选 B，先只下沉最容易的 H-05 通用校验与 H-10 哈希，再评估 H-03/H-08 是否值得/能否下沉。
- 不建议 C/D，除非有明确的长期门禁治理设计。
- 当前树已经按 A 通过 L0；如果评审选择 B，需要我再做一轮 kernel/FFI 重构并重跑全部宿主测试。

---

## 7. NOTICE

### 当前事实

- 根仓库/包统一为 Apache-2.0，`LICENSE` 已随 Python wheel/sdist、npm tarball 检查。
- `did-sdk` 的 upstream 仓库有 `LICENSE`（Apache-2.0），**没有 NOTICE 文件**（已检查本地 cargo checkout）。
- 项目内部 `docs/aimail-core-acceptance.md` 仍列有“did-sdk 归属写入 NOTICE”的待办。

### 可选项

| 选项 | 做法 | 优点 | 影响/缺点 |
|---|---|---|---|
| A. 最小 NOTICE | 根仓库加 `NOTICE`，只写 did-sdk 的名称/URL/license；各分发物带同一份 | 满足内部归属要求，文本小、可审计 | 需要在 wheel/sdist/npm/平台包和门禁中纳入 NOTICE；依赖/版本变化时需维护；文本需 owner/法务确认 |
| B. 完整第三方 notices | 用 cargo-about/cargo-deny 等生成全部依赖的 notices 与许可证集合 | 长期最完整；方便合规审查 | 文件大、生成工具/版本治理复杂；Python/npm 依赖也要覆盖；会显著扩大本次范围 |
| C. 不加 NOTICE，更新内部勾选项 | 依据“upstream 没有 NOTICE、Apache-2.0 已随 LICENSE 分发”的结论，记录法务判定并删除/关闭该待办 | 不改包内容，零打包风险 | 需要 owner/法务明确认可；部分审计/客户仍可能要求第三方归属声明 |
| D. 第三方目录放 did-sdk LICENSE | 把 upstream LICENSE 文本放到 `third_party` 并随分发物 | 对上游许可证文本有明确副本 | 与根 Apache-2.0 文本重复，包体更大；仍需要分发清单维护 |

### 建议

- 推荐 **A**：使用事实性、无额外版权声明的文本，例如：
  > This product includes software from did-sdk (https://github.com/metercai/did-sdk), licensed under the Apache License, Version 2.0.
- 若要采取 A，需要同步更新 Python `license-files`/sdist include、npm 各包 `files[]` 与包内文件，以及 `check-license.py`、wheel/sdist/tarball 检查。
- 若 owner/法务认为 Apache-2.0 的 LICENSE 分发已足够且不会影响客户/合规审查，可选 C；不建议在没有明确审查的情况下继续保留一个未关闭的验收勾选项。
- 这不是法律意见；最终文本/是否需要 NOTICE 应由项目 owner/法务确认。

---

## 已完成决策与仍待确认项

已完成：H-07 方案 A（broker pull 已于 2026-12-19 实现，PI-Desktop 恢复收信）、M-03 保留历史/风险接受、H-03 编译常量与发版检查（生产未定版时警告并使用测试根）、H-05 不做 gateway_url allowlist、H-09 一个 workspace 至多一个 active mailbox binding、Adapter B 与基线接受、最小 NOTICE。

仍待确认/运维：
1. H-07：代码侧已无 hold；提交后按发布流程打包/选择新 plugin 版本并执行真实宿主 L2；H-03 生产常量未定版只警告并回退测试根，不阻断。
2. M-03：若仍存在可达的 fixture 凭据，按选项 A 执行轮换/撤销；历史重写推迟。
3. H-03：chain-owner 定版后提供生产 did:key，执行 `python3 attestation-root.py set <value>` 并提交；未定版时留空，使用当前测试根，发布检查只警告。多 profile 不同 chain-owner 时进程级 env 的冲突仍可在 Send 显式参数方向后续处理。
4. H-09：2026-12-19 owner 已澄清不需要 `owner_agent_id`；一个 workspace 至多一个 active mailbox binding 已落地，迁移遗留的同 workspace 多条 active binding 需人工 unbind/归档（DSH 读取侧 fail closed）。
5. Adapter baseline：owner 已接受基线；L-02 后当前为 py-core 6003 / py-plugins 1472 / ts-core 7887 / ts-hosts 5139，文件已更新；后续按 only-decrease 收紧。
6. PI-Desktop：收信已恢复，可由发布流程决定新版本/tag；H-03 生产常量未定版只警告并回退测试根，不阻断；本次会话没有触发真实发布。

完整剩余项（包括 H-07 真实宿主 L2、H-09 迁移、M-03 轮换、L-04 上限阈值）见 [剩余未决事项](./aimail-remaining-items-2026-12-19.md)。
