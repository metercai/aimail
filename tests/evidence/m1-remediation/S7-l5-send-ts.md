# L5 第五刀（下半）：ts `sendMail` 也只剩宿主那半

日期：2026-12-03 · vitest **375**（+0，同 14 skip）· L0 PASS · ABI 1.17

## 1. 改了什么

`sendMail` 在 ts 里原本把同一套 compose-retry-record 又写了一遍（sender 推导、线程头、`buildMessageId`、
`storeMessageMeta`、重试阶梯、duplicate 判定、GUARDRAIL 措辞、线程摘要 bootstrap）。现在这些都在
`aimail-tools::send::send`，ts 只保留两件宿主业务：

| 保留在 `tools.ts` | 为什么 |
|---|---|
| 附件解析 + 尺寸检查 + 上传 | 「裸文件名指向哪个文件」是工作区问题，不是邮件契约；上传端点仍是 `GatewayClient.uploadAttachment` |
| outbox 快照 / session 戳 / `agentmail.log` | 都是本机的文档与日志，位置由宿主决定 |

删掉的：`buildMessageId`、`storeMessageMeta`、`loadMessageMeta`（连同它们的 import 与 `randomUUID`）、
`_MAX_ATTEMPTS`/`RETRYABLE`/`GUARDRAIL`/`sleeper` 那一整套重试代码（约 60 行）。

内核在成功封套里多返回 `in_reply_to`/`references`/`cc`，因为宿主仍要写自己的 outbox 快照——让快照去猜
「这封信在哪个线程」等于对同一个问题给第二个答案。

## 2. 测试换了接缝，但没降低要求

`sendmail.test.ts` 原来用 `stubKernel` 伪造 `httpRequest`。内核自己发请求之后，这个桩**根本不会被调用**，
13 个用例全部挂起直到 5 s 超时——不是断言失败，是「在等一个永远不会有人接的 socket」。

改成：**本进程起一个真网关**（`node:http`，临时端口），`gateway_url` 指向它，内核真的把请求发出去。
于是断言反而更硬了：线包（`to` 逗号拼接、`cc` 数组、`Message-ID`、`X-AIMail-Agent`）、本地 meta
（在请求之前写、32 hex、`direction=outbound`、API 返回的 id 不被回写）、outbox 快照（含附件复制与 id）、
线程头（回复沿用 meta 里的 persona 与 reference 链）、终态不写快照不写日志、duplicate 不进日志、
新邮件 bootstrap 线程摘要并写 `agentmail.log`。

**重试阶梯不再在 ts 里测**：真内核的退避是 1/2/4/8 秒，测它就等于让用例睡 15 秒。阶梯与终态判定在
`crates/aimail-tools/src/send.rs` 用脚本化 `Sender` 断言（同一个文件里还有 4xx 终态、409 两种含义、
payload 字段选择）。ts 这边只保留第一发就能定论的终态与 duplicate。

`contacts.test.ts` 的 D4 组（`X-AIMail-Agent` 而非旧写法 `X-Aimail-Agent`）同理改成「适配层把 identity
交给内核」，网线上的拼写由 `sendmail.test.ts` 真发一次来证明。

## 3. 判据

| 项 | 值 |
|---|---|
| `pnpm exec vitest run` | **375 passed / 14 skipped**（56 文件） |
| `pnpm exec tsc -b` | 干净 |
| pytest `tests/L0/pysdk` | **339 passed**（下半不含 py 改动；上半提交里由 341 → 339 是三个 helper 用例合并为一个反向断言） |
| `python3 tools/check-carrier.py --check` | PASS；L5 **4**（py 2 / ts 2）；胶水 9 |
| 边界 | ts-core 6366 → **6271**（已 `--update-baseline`） |
| `bash tests/L0/run.sh` | **PASS — all gates green** |
