# L1 收尾 — ts asid 下沉 + 入站验签定性

判据：ts `deriveAgentSystemId` 改调 `kernel().deriveAgentSystemId(...)`（宿主仍提供 home 与指纹，派生在内核）；
ts `verifySignature` 的 `createHmac` 行加 `carrier-allowed:` 并写明理由（宿主自己进程内的入站路由，网关看不到）。
层 1 命中 4 → **2**；`hmac-sign` 家族 1 → **0**；522 vitest、L0 全绿。

**两件曾经说错、这轮纠正的事**：
1. 上一轮我说"2 已定性豁免 + 2 属 L5 导出面"——不准确。实测那 4 处是：py `_signed_headers`（客户端外壳，属 L3）、
   py `thread_id_for`（DeerFlow 宿主会话键，D-4 留适配层）、ts `deriveAgentSystemId`（当时可下沉但没做）、
   ts 入站验签（当时可豁免但没做）。现在后两个已处理，只剩前两个。
2. 上一轮我说"py 侧有同样的入站验签"——**不成立**。py 里已经没有验签函数（grep `def verify_signature` 为空，
   只剩 `replay_inbound_delivery` 里**签**名的那一处）；网关 push 确实已退役，但 ts 的 `verifySignature` 是
   openclaw/dsh **进程内**入站路由用的，属于"宿主把信交给 SDK"这条活路径。

```text
=== L1 收尾：ts asid 下沉 + ts 入站验签定性 — evidence (2026-12-02T22:54:00Z) ===
--- 1) ts asid 派生改调内核，宿主只提供 home/fingerprint
25:  kernel().deriveAgentSystemId(inputs.agentHome, inputs.hardwareFingerprint)
--- 2) 入站验签行内豁免（宿主自己的 in-process 路由，网关看不到）
868:  const expected = createHmac('sha256', secret).update(rawBody).digest('hex')  // carrier-allowed: host's own inbound route
--- 3) 层 1：4→2；hmac-sign：1→0
  ✓ hmac-sign: 0 hit(s) (baseline)
  ✓ layer 1 [L1 ident/auth (aimail-ident + aimail-auth)]: 2 hit(s) (baseline)
[carrier] PASS (ratchet holds) — D1/D2 NOT met: 127 hit(s) left; they must reach 0 by R5's last layer before R7 re-signs
   layer1 remaining: {'ident:python/aimail/v2/thread.py': 1, 'auth:python/aimail/aimail_tools.py': 1}
--- 4) 522 vitest / L0
      Tests  522 passed | 3 skipped (525)

═══ [L0] PASS — all gates green ═══
```
