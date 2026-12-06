# L1-py（ident）— 三个纯派生下沉，thread_root 因内核偏差回退

判据：`anchor_id`、`anchor_header`、`chat_id_for`、`derive_agent_system_id` 改由内核派生（本模块不再有 hashlib 实现），443 个 pytest 与 L0 全绿；层 1 命中 17 → 15 → **11**（两次各自 `--update` 锁定）。

**一个内核偏差被这次替换抓出来**（这是本轮最重要的产出）：`aimail_ident::thread_root` 对**字符串形态**的 `references`（`"<root@x> <second@x>"`）没有按空白切分，返回 `'root@x> <second@x'`；Python 的 `_first_ref` 会切分并去尖括号，期望 `'root@x'`。后果：网关用字符串形态时，每封回信都会落进新线程。已在 `com/thread.py` 回退该函数并写明原因，同时登记为 GAP（修内核 + 给 `ident.json` 加一条字符串形态用例，然后才能改调用）。

另一个小坑：`chat_id` 的内核签名要求两个参数，而 Python 侧有 `anchor=""` 默认值 —— 直接用 `_ffi.chat_id` 赋值会让 39 个用例 报 `TypeError: chat_id() missing 1 required positional argument`；已用一行 lambda 补默认值（边界适配，不是契约逻辑）。

```text
=== L1-py（ident 半边）— anchor / chat_id / asid 下沉，thread_root 因内核偏差回退 — evidence (2026-12-02T15:52:18Z) ===
--- 1) 三个纯派生改调内核（本模块不再有 hashlib 实现）
pysdk/aimail/com/anchor.py:48:anchor_id = _ffi.anchor_id
pysdk/aimail/com/thread.py:80:chat_id_for = lambda root, anchor="": _ffi.chat_id(root, anchor)  # noqa: E731
pysdk/aimail/com/agent_system_id.py:46:derive_agent_system_id = _ffi.derive_agent_system_id
--- 2) 层 1：17 → 15 → 11
  ✓ layer 1 [L1 ident/auth (aimail-ident + aimail-auth)]: 11 hit(s) (baseline)
[carrier] PASS (ratchet holds) — D1/D2 NOT met: 170 hit(s) left; they must reach 0 by R5's last layer before R7 re-signs
--- 3) 发现的**内核偏差**：字符串形态的 references 未按空白切分（Python 会切）
  kernel thread_root: 'root@x> <second@x'
  python  期望值    : 'root@x'
--- 4) 全 pytest（443）与 L0 仍绿
...........                                                              [100%]
443 passed in 47.15s

═══ [L0] PASS — all gates green ═══
```
