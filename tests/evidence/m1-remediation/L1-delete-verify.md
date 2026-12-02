# 删除 verifySignature — 无调用方的死代码

判据：`verifySignature` 及其 6 个单测、`core/index.ts` 的再导出、以及 `openclaw/inbound.ts` 里描述它的**陈旧注释**
一并删除；仓内引用数 0；516 vitest（原 522）、L0 全绿；ts-core 7693 → **7674**、ts-hosts 保持 4547。

**为什么是删除而不是豁免**：上一轮我给它打了 `carrier-allowed:`，那是错的。查调用方发现它没有任何仓内调用者——
只有再导出和自己的测试；`openclaw/inbound.ts` 的头注释还写着"→ verifySignature"，但那个 HTTP 路由正是随 v1 push
一起退役的东西，pull 循环是**进程内**直接调 `deliverInbound`。也就是说：它验证的那条路径已经不存在，
"宿主自己的入站路由"这个理由在 ts 侧不成立（成立的是 py 侧的 `replay_inbound_delivery`，它确实在签名并 POST 给宿主）。

这类"注释还在、路由没了、函数还导出着"的残留，比重复实现更难发现——因为门禁只数命中，不读注释的真假。

```text
=== 删掉 verifySignature（无调用方的死代码 + 陈旧注释）— evidence (2026-12-02T23:07:32Z) ===
--- 1) 仓内已无引用（src/test 全扫）
0
--- 2) hmac-sign 家族仍为 0；ts-core 7693→7674；ts-hosts 4547
  ✓ hmac-sign: 0 hit(s) (baseline)
  ✓ layer 1 [L1 ident/auth (aimail-ident + aimail-auth)]: 2 hit(s) (baseline)
[carrier] PASS (ratchet holds) — D1/D2 NOT met: 127 hit(s) left; they must reach 0 by R5's last layer before R7 re-signs
  ✓ ts-core: 7674 lines (baseline)
  ✓ ts-hosts: 4547 lines (baseline)
--- 3) 516 vitest（删了 6 个 verifySignature 用例）与 L0
      Tests  516 passed | 3 skipped (519)

═══ [L0] PASS — all gates green ═══
```
