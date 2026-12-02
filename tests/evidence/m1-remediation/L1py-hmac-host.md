# L1 收尾 — 宿主 webhook 签名被定性为宿主接线

判据：层 1 命中 10 → **9**，`hmac-sign` 4 → **3**；443 pytest 与 L0 全绿。

**这一处不是漏做的迁移，而是被误判的命中**：`replay_pulled_delivery` 用 `hmac.new(secret, body)` 签的是**宿主自己的入站 webhook**（宿主用自己路由表里的 secret 验签），网关永远看不到这个签名——它是宿主接线，不是契约传输。网关那一侧的 v1 签名已经是内核的（`_ffi.compute_api_signature`）。因此用 `carrier-allowed:` 行内豁免，并把理由写在紧邻的注释里（豁免必须可见，不能静默丢弃）。

判定依据是调用链：`resolve_inbound_replay_target` + 这次 POST 构成「拉到的信交回宿主的入站端点」，和已退役的 v1 push 是两件事——所以不能按「随 v1 删除」处理。

```text
=== L1 收尾：给「宿主 webhook 签名」定性 — evidence (2026-12-02T16:04:28Z) ===
--- 1) 这一处 hmac 是宿主自己的入站 webhook 签名（网关看不到），不是契约传输
2382:    sig = hmac.new(str(secret).encode(), body, hashlib.sha256).hexdigest()  # carrier-allowed: host webhook, not gateway
    # This signs the *host's* own inbound webhook (the host verifies it with its own secret); the
    # gateway never sees it, so it is host wiring, not contract transport. The gateway-facing v1
    # signature is the kernel's (`_ffi.compute_api_signature`).
    sig = hmac.new(str(secret).encode(), body, hashlib.sha256).hexdigest()  # carrier-allowed: host webhook, not gateway
--- 2) 门禁据此下降（marker 是显式豁免，不是删除证据）
  ✓ hmac-sign: 3 hit(s) (baseline)
  ✓ layer 1 [L1 ident/auth (aimail-ident + aimail-auth)]: 9 hit(s) (baseline)
[carrier] PASS (ratchet holds) — D1/D2 NOT met: 167 hit(s) left; they must reach 0 by R5's last layer before R7 re-signs
8
--- 3) 443 pytest 与 L0
...........                                                              [100%]
443 passed in 47.12s

═══ [L0] PASS — all gates green ═══
```
