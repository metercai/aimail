# L2 收尾批量 — ts 生命周期写盘 + py 归档名

判据（一批四处写盘 + 一处命名规则，一次验证）：
1. ts 激活路径的网关配置写盘 → `kernel().writePrivateText(..., false)`（`0600` 在创建时设定）；
2. ts 发现指针 → `writePrivateText(..., true)`（父目录 `0700` + 原子 rename 由内核做）；
3. ts pause/resume 切 → `writePrivateText(cfgPath, ..., false)`，**去掉了 rename 之后再 `chmod` 的那一步**；
4. py `archived_binding_path` → 内核 `BindingFile::archived_path(path, suffix)`；后缀仍留在 py（读侧找的是同一个值，
   复制到内核就是第二份会漂移的常量）。

层 2 命中 27 → **22**；ts-core 7710 → **7696**；py-core 保持 7872。443 pytest、522 vitest、L0 全绿。

**批量边界在哪里**：这四处都是"同一类机制（私有写）在不同调用点"，判据相同（权限/窗口/原子性 + 两个测试套件），
所以可以一起改一次验；不做的是"顺手把 `write_binding_config` 的字段过滤也搬进内核"——那是策略，风险不同，应当单独一刀。

```text
=== L2 收尾批量：ts 生命周期写盘 + py archived — evidence (2026-12-02T17:46:59Z) ===
--- 1) ts：activate/pause 的四处写盘改走内核私有写（去掉 write-then-chmod 窗口）
341:    kernel().writePrivateText(
358:      kernel().writePrivateText(ptrPath, JSON.stringify({ system_id: sid, email }, null, 2) + '\n', true)
994:    kernel().writePrivateText(cfgPath, JSON.stringify(d, null, 2) + '\n', false)
--- 2) py：归档名规则来自内核（后缀仍是本模块常量，读侧看同一个值）
2108:archived_binding_path = lambda path: Path(
--- 3) 棘轮：层 2 27→22；ts-core 7710→7696；py-core 7872
  ✓ layer 2 [L2 store (aimail-store)]: 22 hit(s) (baseline)
[carrier] PASS (ratchet holds) — D1/D2 NOT met: 140 hit(s) left; they must reach 0 by R5's last layer before R7 re-signs
  ✓ py-core: 7872 lines (baseline)
  ✓ ts-core: 7696 lines (baseline)
--- 4) 443 pytest / 522 vitest / L0
...........                                                              [100%]
443 passed in 52.89s
      Tests  522 passed | 3 skipped (525)

═══ [L0] PASS — all gates green ═══
```
