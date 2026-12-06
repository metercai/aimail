# R1 — I5 三语言向量执行器（py pytest / ts vitest）红一次再回绿

判据：两侧各一次「绿 → 改坏一个向量期望值 → 红 → 还原 → 绿」；新增向量文件无执行器必须红；覆盖率缺口逐条打印（`[I5-py] GAP` / `[I5-ts] GAP`）。

```text
=== R1 I5 — three-language vectors: red once each side, then green (2026-12-02T13:44:26Z) ===
--- 1) python executor: green
.....                                                                    [100%]
5 passed in 0.03s
--- 2) python executor: one vector expectation corrupted -> must go red
E       Failed: ident.json case #0 (anchor_id): expected 'deadbeefdeadbeefdeadbeefdeadbeefdeadbeefdeadbeefdeadbeefdeadbeef', got 'dd1281b184059ce1a45a7f0d1dd490d659d9576ac0d8ac1cb7ec447d7e0c7337'

tests/L0/pysdk/test_conformance_vectors.py:81: Failed
=========================== short test summary info ============================
FAILED tests/L0/pysdk/test_conformance_vectors.py::test_ident_vectors - Faile...
1 failed, 4 passed in 0.06s
Updated 1 path from the index
--- 3) python executor: restored -> green
.....                                                                    [100%]
5 passed in 0.03s
--- 4) ts executor: green

 Test Files  1 passed (1)
      Tests  4 passed (4)
   Start at  21:44:30
   Duration  778ms (transform 158ms, setup 0ms, collect 178ms, tests 21ms, environment 0ms, prepare 117ms)

--- 5) ts executor: one hmac expectation corrupted -> must go red
   × I5 conformance vectors (TypeScript side) > hmac_v1.json — v1 signature recomputed by src/core/api-signature.ts 16ms
     → hmac_v1.json case #0: expected {"timestamp":"1765144656000","signature":"deadbeefdeadbeefdeadbeefdeadbeefdeadbeefdeadbeefdeadbeefdeadbeef"}, got {"timestamp":"1765144656000","signature":"830931c09eaad5d1417f9c964ccb908fbce8da57105bcb0fbf53921fd87ed1d8"}: expected { timestamp: '1765144656000', …(1) } to deeply equal { timestamp: '1765144656000', …(1) }
   ✓ I5 conformance vectors (TypeScript side) > ident.json — identity recomputed by the TS implementations 3ms
 FAIL  packages/agent-aimail/test/conformance-vectors.test.ts > I5 conformance vectors (TypeScript side) > hmac_v1.json — v1 signature recomputed by src/core/api-signature.ts
AssertionError: hmac_v1.json case #0: expected {"timestamp":"1765144656000","signature":"deadbeefdeadbeefdeadbeefdeadbeefdeadbeefdeadbeefdeadbeefdeadbeef"}, got {"timestamp":"1765144656000","signature":"830931c09eaad5d1417f9c964ccb908fbce8da57105bcb0fbf53921fd87ed1d8"}: expected { timestamp: '1765144656000', …(1) } to deeply equal { timestamp: '1765144656000', …(1) }
    125|         `hmac_v1.json case #${i}: expected ${JSON.stringify(want)}, go…
 Test Files  1 failed (1)
      Tests  1 failed | 3 passed (4)
Updated 1 path from the index
--- 6) ts executor: restored -> green
 Test Files  1 passed (1)
      Tests  4 passed (4)
   Start at  21:44:36
   Duration  712ms (transform 120ms, setup 0ms, collect 155ms, tests 18ms, environment 0ms, prepare 99ms)

--- 7) declarations are printed, never silent (coverage gap list)
.[I5-py] GAP entry_results.json: M2: entry-side header parsing is DID mail-layer behaviour; no SDK implementation exists before the M2 trust loop
[I5-py] GAP sealed_refuse.json: M2: sealed-v1 refusal is DID mail-layer behaviour; no SDK implementation exists before M2
[I5-py] GAP slot_policy.json: L3: the slot decision table belongs to aimail-transport::slot; the Python side has the backoff numbers but no slot state machine, so a recomputation today would assert against a different implementation than the one that will ship
[I5-py] GAP tools.json: L5: the 15 tool semantics still live in pysdk/aimail/aimail_tools.py; the Python side recomputes them here once R5-L5 moves the semantics behind the kernel
[I5-ts] GAP entry_results.json: M2: entry-side header parsing is DID mail-layer behaviour; no SDK implementation before the M2 trust loop
[I5-ts] GAP ident.json#11 (thread_root): thread_root with payload.in_reply_to empty and only an "In-Reply-To" HEADER: com/thread.py and the kernel read headers case-insensitively; runtime/session-router.ts reads the lower-case key only. Fixed by deleting threadRoot in R5-L1 (the SDK calls the kernel instead), not by growing the adapter now — the ts-runtime size ratchet only allows decreases
[I5-ts] GAP ident.json#12 (thread_root): thread_root with empty References and only a "Message-ID" header: same root cause as #11 — the TS rule has no Message-ID header fallback. Same owner: R5-L1
[I5-ts] GAP ident.json (kind chat_id): the hermes host session key is derived in com/thread.py only (deerflow/desktop use their own ids); no TypeScript implementation exists, so nothing can be recomputed on this side
[I5-ts] GAP sealed_refuse.json: M2: sealed-v1 refusal is DID mail-layer behaviour; no SDK implementation before M2
[I5-ts] GAP slot_policy.json: L3: the slot decision table belongs to aimail-transport::slot; the TS side has the backoff numbers (core/pull-contract.ts) but no slot state machine
[I5-ts] GAP tools.json: L5: the 15 tool semantics still live in src/core/tools.ts; the TS side recomputes them here once R5-L5 moves the semantics behind the kernel
--- 8) a NEW vector file with no executor must go red (gate cannot be fooled by silence)
tests/L0/pysdk/test_conformance_vectors.py:88: AssertionError
=========================== short test summary info ============================
FAILED tests/L0/pysdk/test_conformance_vectors.py::test_every_vector_file_has_an_executor_or_a_declared_gap
1 failed, 4 passed in 0.06s
 ❯ packages/agent-aimail/test/conformance-vectors.test.ts (4 tests | 1 failed) 30ms
⎯⎯⎯⎯⎯⎯⎯ Failed Tests 1 ⎯⎯⎯⎯⎯⎯⎯
    100|     const unknown = files.filter((f) => !(f in COVERED) && !(f in DECL…
```
