# S6c — aimail-node：同一份内核的 Node 出口

判据：`node tests/L0/node/core-smoke.mjs`（已接进 L0，`node` 不存在时打印 SKIPPED 而不是假绿）——把 cdylib 复制成 `.node` 后 `createRequire` 加载，断言 `abiVersion()==[1,1]`、`anchorId` 等于 `ident.json` 向量、`signV1` 等于 `hmac_v1` 向量、`toolSpecJson()` 15 个工具、`PullSession` 可从 JS 驱动（probe→stream→三次降级→stop）。`ThreadsafeFunction` **本轮没有引入**：它只在「内核线程回调 JS」时需要，而我们已经选择宿主驱动循环；真要用时的规则（运行中 `ref`、退出路径 `unref`、并加一条「进程能退出」的测试）写在模块文档里。平台子包命名属 §10 D-1，留给 S8 的打包矩阵，避免现在把错的包名烘进 CI。

```text
=== S6c — aimail-node（napi）+ node 冒烟 — evidence (2026-12-02T15:24:07Z) ===
--- 1) addon 能 require，ABI 与向量值都对，句柄可驱动
  ✓ abiVersion() = [1, 1]
  ✓ anchorId() matches the conformance vector
  ✓ threadRoot() reduces the reference to its bare id
  ✓ toolSpecJson() parses and carries 15 tools
  ✓ signV1() matches the hmac_v1 vector
  ✓ PullSession: probe → stream → three drops demote → stop
[L0] node smoke: ok
--- 2) 新增 crate 与 ABI/冻结面一致
[freeze] 3 FFI 用例集与 JSON 键名: holds
[freeze] 6 版本三线: holds
[freeze] PASS — 7 frozen surface(s) hold; only additive changes go to abi minor
--- 3) 全 workspace + clippy + L0 全套（含 py 与 node 两个冒烟）
workspace: no failures
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 0.23s
   Duration  22.18s (transform 23.53s, setup 0ms, collect 56.91s, tests 57.96s, environment 20ms, prepare 8.23s)

═══ [L0] PASS — all gates green ═══
```
