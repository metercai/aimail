# L1-py（auth）— 签名改调内核，旧实现删除

判据：`aimail_base.compute_api_signature` 现在是 `_ffi.compute_api_signature`（内核 `aimail-auth::sign_v1` 的包装形态），本模块里再无签名实现；443 个 pytest 与 L0 全绿。

**门禁本身修了一处盲点**：`hmac-sign` 家族原来把 `compute_api_signature` 的**调用点**也算命中，于是删掉实现后数字不变（18 → 18）——门禁看不见自己的成功。改成只数**定义形态**后真实实现是 4 处：py 入站 webhook 验签 1、ts `api-signature.ts` 2、ts `preprocess.ts` 1。这不是「一夜之间删掉 14 处」，而是把口径改对：旧的 18 里有 14 个是调用点。

层 1 从 17 降到 15；剩下的是 ident 半边（`anchor_id`/`thread_root`/`chat_id_for`/`thread_id_for`/`derive_agent_system_id`）、py 入站 hmac 验签（随 v1 退役删除）、以及 ts 侧（需先有 `native` 入口）。

```text
=== L1-py（auth 半边）— SDK 改调内核、旧实现删除 — evidence (2026-12-02T15:38:55Z) ===
--- 1) compute_api_signature 现在是内核的；本模块不再有 hmac/hashlib 实现
46:compute_api_signature = _ffi.compute_api_signature
1
--- 2) 门禁把「调用点」和「实现」分开计数后，真实实现只剩 4 处
  ✓ hmac-sign: 4 hit(s) (baseline)
      python/aimail/aimail_base.py: 1
      tssdk/packages/agent-aimail/src/core/api-signature.ts: 2
      tssdk/packages/agent-aimail/src/core/preprocess.ts: 1
  ✓ fts-index: 10 hit(s) (baseline)
      python/aimail/aimail_tools.py: 5
--- 3) 层 1 从 17 降到 15（剩下的是 ident 半边 + 入站 hmac + ts 侧）
  ✓ layer 1 [L1 ident/auth (aimail-ident + aimail-auth)]: 15 hit(s) (baseline)
[carrier] PASS (ratchet holds) — D1/D2 NOT met: 174 hit(s) left; they must reach 0 by R5's last layer before R7 re-signs
--- 4) 全 pytest（443）与 L0 仍绿
...........                                                              [100%]
443 passed in 47.12s

═══ [L0] PASS — all gates green ═══
```
