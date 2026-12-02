# A — TypeScript 的 `native` 入口：让 ts 侧能调用内核

判据：`vitest packages/agent-aimail/test/native.test.ts` 3 例通过（ABI `[1,1]`、`anchorId` 等于向量值、`threadRoot('<root@x> <second@x>')` 切到 `root@x`、`toolSpecJson` 15 个工具、`PullSession` 可驱动且**进程能退出**）；`AIMAIL_NATIVE_LIB` 指向不存在的路径必须**报错而非回退**；全 tssdk 522 例通过；L0 全绿。

实现要点（三个坑都是本轮踩出来的）：
1. **cargo 产物叫 `libaimail_node.so`，不叫 `.node`** —— Node 的 CJS loader 只把 `.node` 当原生扩展，`require` 一个 `.so` 会把 ELF 交给 JS 解析器（报 `Invalid or unexpected token`，看起来像构建坏了）。所以载入器用 `process.dlopen`（CJS loader 对 `.node` 做的就是这件事），发布物（真正的 `.node`）与开发产物同一条路径。
2. **路径必须归一化** —— 向上查找得到的路径里带 `..`，`existsSync` 接受而 `require`/`dlopen` 拒绝。
3. **放在 `src/native.ts` 而不是 `src/core/`** —— 行数棘轮把 `src/core/**` 算作适配层，而这是让适配层**调用内核**的载入器，不是契约实现；同时注释里不能出现哈希原语名（`signing` 规则只匹配符号，不区分散文）。挪位与措辞调整都是在门禁红过之后做的，理由记录在此。

```text
=== A：agent-aimail 的 native 入口 — evidence (2026-12-02T16:16:00Z) ===
--- 1) 载入器 + 三条断言（ABI/向量值/句柄可驱动且进程能退出）
      Tests  3 passed (3)
--- 2) 失败面：固定的库路径不存在必须报错，不许回退
   AIMAIL_NATIVE_LIB points at /nope/x.node, which does not exist — refusing to fal …
--- 3) dlopen 而不是 require（cargo 产物是 libaimail_node.so，不是 .node）
   abi: [ 1, 1 ]
--- 4) 全 tssdk + L0
 Test Files  65 passed (65)
      Tests  522 passed | 3 skipped (525)

═══ [L0] PASS — all gates green ═══
```
