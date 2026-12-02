# L2 收尾 — 目录与写盘统一

判据（一批八处，一次验证）：py `_ensure_private_dir` 与 ts `meta.ts` 的三处 `mkdir(0700)`、
`address-code.ts` 的指针目录与两处写盘、`meta.ts` 的一处写盘，全部改调新的 `ensure_private_dir` /
`writePrivateText`。层 2 命中 21 → **12**；py-core 7859 → **7854**；ts-core 7696 保持。443 pytest、522 vitest、L0 全绿。

**L2 从 42 到 12**，性质也变了：剩下的是 `binding_config_path` 这类 cfg 访问器、宿主身份里各自的 home 约定
（`openclaw/identity.ts`、`pi/identity.ts`），以及 `_resources_release.py` 的安装落点——都不是"两份存储实现"，
而是"两套外壳围着一份实现"里外壳必须知道的事。

```text
=== L2 收尾：目录与写盘统一（py 私有目录 + ts meta/address-code）— evidence (2026-12-02T22:02:49Z) ===
--- 1) 新导出 ensure_private_dir（两侧），调用点改用它
python/aimail/aimail_base.py:591:def _ensure_private_dir(d: Path, mode: Optional[int]) -> None:
python/aimail/aimail_base.py:595:    _ffi.ensure_private_dir(str(d))
tssdk/packages/agent-aimail/src/core/meta.ts:212:      kernel().ensurePrivateDir(attchDir)
tssdk/packages/agent-aimail/src/core/meta.ts:246:    kernel().ensurePrivateDir(snapshotDir)
tssdk/packages/agent-aimail/src/core/meta.ts:292:    kernel().ensurePrivateDir(snapshotDir)
tssdk/packages/agent-aimail/src/core/address-code.ts:1151:    kernel().ensurePrivateDir(path.dirname(ptr))
--- 2) 棘轮：层 2 21→12；py-core 7859→7854；ts-core 7696
  ✓ layer 2 [L2 store (aimail-store)]: 12 hit(s) (baseline)
[carrier] PASS (ratchet holds) — D1/D2 NOT met: 130 hit(s) left; they must reach 0 by R5's last layer before R7 re-signs
  ✓ py-core: 7854 lines (baseline)
  ✓ ts-core: 7696 lines (baseline)
--- 3) 443 pytest / 522 vitest / L0
...........                                                              [100%]
443 passed in 53.20s
      Tests  522 passed | 3 skipped (525)

═══ [L0] PASS — all gates green ═══
```
