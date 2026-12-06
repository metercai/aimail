# K1 修复 + thread_root 下沉

判据：`cargo xtask vectors`（ident.json 20 例，含新增两条字符串形态）+ 全 pytest 443 + L0 全绿；层 1 命中 17 → 15 → 11 → **10**。

K1 修法：`aimail_ident::thread_root` 的 `first_ref` 对**字符串**按空白取首项并去 `<>`（与 Python `_first_ref` 同义），两条新向量把「单引用 / 多引用字符串」钉住；`com/thread.py` 的 `thread_root` 随后才改调内核。

**过程中暴露的一个脚手架缺陷**：`core_stage.py` 只在 cdylib 比 staged 副本**更新**时才复制，而 `cargo test -p aimail-ident` 并不会重建 cdylib —— 于是第一次跑全 pytest 时用的是**旧内核**，两条新用例红。重跑 `cargo build -p aimail-py` 后全绿。L0 的顺序（先 build 再 pytest）掩盖了这一点，单文件跑 pytest 时更明显。教训：改内核后必须重建扩展再跑 SDK 侧测试，这条已写进本节，下一轮可考虑让 `core_stage` 用 `cargo build` 的产物指纹而不是 mtime。

```text
=== K1 修复 + thread_root 下沉 — evidence (2026-12-02T15:58:04Z) ===
--- 1) 内核修好：字符串形态 references 切分并去尖括号（两条新向量钉住）
[vectors] ident.json: 20 case(s) pass
[vectors] PASS — 253 case(s) across 9 file(s) (--check is the default verdict; writing is not a thing here)
--- 2) 三条形态的一致性（内核 / Python 侧调用点 / 向量期望）
  {"references": "<root@x> <second@x>"} → 'root@x'
  {"references": "<only@x>"} → 'only@x'
  {"references": ["<r1>", "r2"]} → 'r1'
--- 3) 层 1：17 → 15 → 11 → 10
  ✓ layer 1 [L1 ident/auth (aimail-ident + aimail-auth)]: 10 hit(s) (baseline)
[carrier] PASS (ratchet holds) — D1/D2 NOT met: 169 hit(s) left; they must reach 0 by R5's last layer before R7 re-signs
--- 4) 全 pytest（443）与 L0
...........                                                              [100%]
443 passed in 47.14s

═══ [L0] PASS — all gates green ═══
```
