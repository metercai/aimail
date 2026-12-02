# L2-py — 绑定写入交给内核，字节已证等价

判据：`aimail_base.save_agent_config` 现在只保留 Python 独有的两件事（`agent_id` 戳、dict→文本），
路径 / `0700` 父目录 / `0600` 文件 / 原子 rename 全部由 `aimail-store::binding` 做；同一份文档双写比较
（`compare-binding-bytes.py`）路径、442 字节、权限、读→写往返四项全等；443 pytest 与 L0 全绿。

层 2 命中 42 → **39**（少了 `def save_agent_config`、`os.open(..., 0o600)` 与 tmp+rename 三段各一）。
新导出 `write_binding_json`（py + napi 两侧同形状）已进冻结面清单，ABI 仍 1.2——因为它属于同一批
additive export，不单独抬 minor（下一步改 ts `saveAgentConfig` 时一并复核）。

```text
=== L2-py 第一刀：绑定写入改调内核 — evidence (2026-12-02T16:41:26Z) ===
--- 1) save_agent_config 现在只做「agent_id 戳 + dict→文本」，路径/权限/原子写是内核的
556:    return Path(_ffi.write_binding_json(str(aimail_home()), str(system_id), address, text))
--- 2) 字节等价（同一份文档，python vs 内核：路径/字节/0600+0700/往返）
  ✓ bytes identical (442 B) — indent, key order, escapes, trailing newline
  ✓ permissions identical (file 0o600, dir 0o700)
  ✓ read → write round trip is byte-stable (order preserved, nothing normalized)
[binding-bytes] PASS — the kernel writes exactly what the SDK writes
--- 3) 层 2：42 → 39
  ✓ layer 2 [L2 store (aimail-store)]: 39 hit(s) (baseline)
[carrier] PASS (ratchet holds) — D1/D2 NOT met: 157 hit(s) left; they must reach 0 by R5's last layer before R7 re-signs
--- 4) 443 pytest + L0
...........                                                              [100%]
443 passed in 47.81s

═══ [L0] PASS — all gates green ═══
```
