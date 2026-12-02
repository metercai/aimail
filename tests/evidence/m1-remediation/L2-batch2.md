# L2 批量推进 — py 日志追加 + ts meta 路径与写入

判据（一批四件事，一次验证）：
1. py `append_private` 改调 `_ffi.append_private_text`——日志不能原子替换，所以内核只提供 append，
   但模式仍在创建时设定；
2. ts `localMetaPath` 的分片规则改调 `kernel().metaRelPath(...)`（`aimail-tools::ids`，也是 `tools.json` 钉的那条）；
3. ts `meta.ts` 三处"写私有文件"改调 `kernel().writePrivateText(...)`，顺带把 `mkdir(0700)` + `writeFile(0600)` +
   `chmod(0600)` 的"先写后改权限"窗口去掉；
4. 两侧棘轮都只降：层 2 命中 32 → **27**、py-core 7875 → **7872**、ts-core 保持 7710。

443 pytest、522 vitest、L0 全绿。

**为什么能一次走四步**：这四处的判据互不重叠（各自的测试套件 + 两个棘轮），改动都只是"把机制换成内核的"，
没有跨语义的重构；而且每个内核导出都先单独编译通过再接线，出错面被限制在"接线"这一层。

```text
=== L2 批量推进（py append + ts meta）— evidence (2026-12-02T17:36:12Z) ===
--- 1) py：日志追加改调内核；ts：meta 路径分片来自内核、写入走私有文件
619:    _ffi.append_private_text(str(path), text, bool(ensure_dir_mode))
42:  return path.join(agentMailDir(email), kernel().metaRelPath(messageId)!)
117:    kernel().writePrivateText(tmp, JSON.stringify(payload, null, 2), false)
248:    kernel().writePrivateText(tmp, JSON.stringify(payload, null, 2), false)
294:    kernel().writePrivateText(tmp, JSON.stringify(payload, null, 2), false)
--- 2) 棘轮：层 2 32→27；py-core 7875→7872；ts-core 7710
  ✓ layer 2 [L2 store (aimail-store)]: 27 hit(s) (baseline)
[carrier] PASS (ratchet holds) — D1/D2 NOT met: 145 hit(s) left; they must reach 0 by R5's last layer before R7 re-signs
  ✓ py-core: 7872 lines (baseline)
  ✓ ts-core: 7710 lines (baseline)
--- 3) 443 pytest / 522 vitest / L0
...........                                                              [100%]
443 passed in 53.12s
      Tests  522 passed | 3 skipped (525)

═══ [L0] PASS — all gates green ═══
```
