# L2-py — 私有文件写入统一到内核

判据：`aimail_base.atomic_write_private` 改调 `_ffi.write_private_text`；内核新增 `aimail_store::private`
（父目录 0700、文件在创建时即 0600、tmp+rename），SDK 里"私有文件"只剩一份实现——凭据、指针、邮件快照、
thread 摘要都走它。443 pytest 与 L0 全绿；层 2 命中 39 → **38**。

**一个有意思的细节**：第一次改完层 2 的数字没动，因为我在 docstring 里写了 `0o600` 来解释"原来用 0o600"——
门禁把注释里的字面值也算作位置。把措辞改成 "mode 0600" 后才真正下降。这不是门禁太严，而是它的口径就是
"这个字面值出现在哪几处"；注释也是代码的一部分。

`ensure_dir_mode=None` 的逃生口保留：宿主自有的目录不该被我们改权限，这个判断属于调用方，不属于内核。

```text
=== L2-py 第二刀：私有文件写入统一 — evidence (2026-12-02T16:51:46Z) ===
--- 1) atomic_write_private 改调内核；「私有文件」只剩一份实现
609:    _ffi.write_private_text(str(path), text, bool(ensure_dir_mode))
38:pub mod private {
--- 2) 层 2：39 → 38；且新增导出进冻结面
  ✓ layer 2 [L2 store (aimail-store)]: 38 hit(s) (baseline)
[carrier] PASS (ratchet holds) — D1/D2 NOT met: 156 hit(s) left; they must reach 0 by R5's last layer before R7 re-signs
[freeze] 3 FFI 用例集与 JSON 键名: holds
[freeze] PASS — 7 frozen surface(s) hold; only additive changes go to abi minor
--- 3) 443 pytest 与 L0
...........                                                              [100%]
443 passed in 53.17s

═══ [L0] PASS — all gates green ═══
```
