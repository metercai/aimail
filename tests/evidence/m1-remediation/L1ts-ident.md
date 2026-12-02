# L1-ts — anchor 与 threadRoot 改调内核

判据：`anchorId`/`anchorHeader`（`core/anchor-id.ts`）与 `threadRoot`（`runtime/session-router.ts`）改调 `kernel()`；层 1 命中 9 → **6**；ts-core 7748→7730、ts-runtime 475→473、ts-hosts 4548→4547（三组都只降，基线已锁定）；tssdk 522 例通过、L0 全绿。

**自失效设计的第一次实战**：`ident.json#11/#12` 两条「声明式偏差」在 `threadRoot` 改调内核后自动匹配，测试随即报错要求删除声明——这正是当初写它们的目的（偏差不许腐烂成注释）。两条声明已删。

**一个必须保留的宿主差异**：desktop 的 `mailThreadRoot` 需要**带尖括号**的值（它匹配宿主会话标题 `AIMail <root@x>` 与导入时写的 `externalId`）。这不是第二份路由规则，而是该宿主的呈现选择：值来自内核，空的仍然是空。实现上只加一行 `root ? \`<${root}>\` : ''`，并把注释压到一行——因为 ts-hosts 的行数棘轮只许降。

```text
=== L1-ts：anchorId / anchorHeader / threadRoot 下沉 — evidence (2026-12-02T16:23:24Z) ===
--- 1) 三处改调内核（ts 侧不再有实现）
tssdk/packages/agent-aimail/src/core/anchor-id.ts:31:  kernel().anchorId(String(email ?? ''), String(anchor ?? ''))
tssdk/packages/agent-aimail/src/core/anchor-id.ts:36:  kernel().anchorHeader(
tssdk/packages/agent-aimail/src/runtime/session-router.ts:17:  kernel().threadRoot(JSON.stringify(payload ?? {}), JSON.stringify(headers ?? {}))
--- 2) I5 的两条「声明式偏差」由测试自己要求删除（自失效设计）
12: * deviation is listed in `DECLARED_CASE_GAPS`. A new file or a new case fails this suite until
13- * someone decides, and a declaration that starts passing fails too (it must be deleted, not
14- * left rotting).
15- */
16-import { readFileSync, readdirSync } from 'node:fs'
--
--- 3) 棘轮：层 1 9→6；行数三组都只降
  ✓ layer 1 [L1 ident/auth (aimail-ident + aimail-auth)]: 6 hit(s) (baseline)
[carrier] PASS (ratchet holds) — D1/D2 NOT met: 164 hit(s) left; they must reach 0 by R5's last layer before R7 re-signs
  ✓ ts-core: 7730 lines (baseline)
  ✓ ts-runtime: 473 lines (baseline)
  ✓ ts-hosts: 4547 lines (baseline)
--- 4) tssdk 522 例 + L0
 Test Files  65 passed (65)
      Tests  522 passed | 3 skipped (525)

═══ [L0] PASS — all gates green ═══
```
