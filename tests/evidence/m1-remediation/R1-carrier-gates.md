# R1 — carrier 门禁（D1/G-I2 + D2/G-CARRIER）红一次再回绿

判据：`python3 tools/check-carrier.py --check` 绿；注入 SSE 符号变红；撤销回绿；`--update` 拒收上升。原始输出见下（同时保留同名 `.log`，`.log` 被 `.gitignore` 忽略，故这里落一份可提交的副本）。

```text
=== R1 carrier gates — red once, then green again (2026-12-02T13:44:19Z) ===
--- 1) green baseline
[carrier] symbols (D1 / G-I2) — the kernel owns HTTP, SSE, HMAC, FTS
  ✓ http-client: 16 hit(s) (baseline)
  ✓ sse-parse: 17 hit(s) (baseline)
  ✓ hmac-sign: 18 hit(s) (baseline)
  ✓ fts-index: 10 hit(s) (baseline)
[carrier] legacy (D2 / G-CARRIER) — old implementations left per layer
  ✓ layer 1 [L1 ident/auth (aimail-ident + aimail-auth)]: 17 hit(s) (baseline)
  ✓ layer 2 [L2 store (aimail-store)]: 42 hit(s) (baseline)
  ✓ layer 3 [L3 transport (aimail-transport)]: 12 hit(s) (baseline)
  ✓ layer 4 [L4 route/engine (aimail-route + aimail-engine)]: 47 hit(s) (baseline)
  ✓ layer 5 [L5 tools (aimail-tools)]: 11 hit(s) (baseline)
[carrier] 6 line(s) exempted with `carrier-allowed:` (counted, never silent)
  (pass --show-diff to print them)
[carrier] PASS (ratchet holds) — D1/D2 NOT met: 190 hit(s) left; they must reach 0 by R5's last layer before R7 re-signs
rc=0
--- 2) inject a contract symbol into the SDK (SSE probe) — must go red
[carrier] symbols (D1 / G-I2) — the kernel owns HTTP, SSE, HMAC, FTS
  ✓ http-client: 16 hit(s) (baseline)
  ✗ sse-parse: 18 hit(s) > baseline 17 — incremental frame parsing is aimail-transport::sse's; a second parser is a second contract
      python/aimail/aimail_tools.py: 7
      python/aimail/v2/events.py: 1
      tssdk/packages/agent-aimail/src/core/address-code.ts: 1
      tssdk/packages/agent-aimail/src/core/gateway.ts: 8
      tssdk/packages/agent-aimail/src/core/index.ts: 1
  ✓ hmac-sign: 18 hit(s) (baseline)
  ✓ fts-index: 10 hit(s) (baseline)
[carrier] legacy (D2 / G-CARRIER) — old implementations left per layer
  ✓ layer 1 [L1 ident/auth (aimail-ident + aimail-auth)]: 17 hit(s) (baseline)
  ✓ layer 2 [L2 store (aimail-store)]: 42 hit(s) (baseline)
  ✓ layer 3 [L3 transport (aimail-transport)]: 12 hit(s) (baseline)
  ✓ layer 4 [L4 route/engine (aimail-route + aimail-engine)]: 47 hit(s) (baseline)
  ✓ layer 5 [L5 tools (aimail-tools)]: 11 hit(s) (baseline)
[carrier] 6 line(s) exempted with `carrier-allowed:` (counted, never silent)
  (pass --show-diff to print them)
[carrier] FAIL: 1 regression(s) — the SDK grew a contract behaviour back
rc=1 (expect 1)
--- 3) revert — must go green again
Updated 1 path from the index
[carrier] symbols (D1 / G-I2) — the kernel owns HTTP, SSE, HMAC, FTS
  ✓ http-client: 16 hit(s) (baseline)
  ✓ sse-parse: 17 hit(s) (baseline)
  ✓ hmac-sign: 18 hit(s) (baseline)
  ✓ fts-index: 10 hit(s) (baseline)
[carrier] legacy (D2 / G-CARRIER) — old implementations left per layer
  ✓ layer 1 [L1 ident/auth (aimail-ident + aimail-auth)]: 17 hit(s) (baseline)
  ✓ layer 2 [L2 store (aimail-store)]: 42 hit(s) (baseline)
  ✓ layer 3 [L3 transport (aimail-transport)]: 12 hit(s) (baseline)
  ✓ layer 4 [L4 route/engine (aimail-route + aimail-engine)]: 47 hit(s) (baseline)
  ✓ layer 5 [L5 tools (aimail-tools)]: 11 hit(s) (baseline)
[carrier] 6 line(s) exempted with `carrier-allowed:` (counted, never silent)
  (pass --show-diff to print them)
[carrier] PASS (ratchet holds) — D1/D2 NOT met: 190 hit(s) left; they must reach 0 by R5's last layer before R7 re-signs
rc=0
--- 4) --update refuses an increase (the ratchet may only go down)
[carrier] REFUSED --update: a ratchet may only go down
  ✗ symbols.sse-parse: 17 > 16
rc=1 (expect 1: refused)
baseline regenerated rc=0
?? tools/carrier-baseline.json
--- 5) per-layer zero gate (R5 will run this per layer; layer 3 today is not zero yet)
      loop-ts:tssdk/packages/agent-aimail/src/core/gateway.ts: 2
      loop-ts:tssdk/packages/agent-aimail/src/dsh/mail-hub.ts: 1
      loop:python/aimail/aimail_tools.py: 6
[carrier] FAIL: 1 regression(s) — the SDK grew a contract behaviour back
rc=1 (expected 1 until R5-L3 lands)
```
