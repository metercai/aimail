# L2-ts — 绑定路径与写入交给内核

判据：ts `agentConfigPath` 改调 `kernel().bindingPath(...)`，`saveAgentConfig` 改调
`kernel().writeBindingJson(...)`——路径（净化名 + 文件名）与写入（`0700` 父目录、创建即 `0600`、原子 rename）
都来自内核；tssdk 522 例、py 443 例、L0 全绿。层 2 命中 36 → **34**、ts-core 行数 7725 → **7721**（都只降）。

`saveAgentConfig` 省掉的正是那些"看起来无害"的细节：先 `writeFile` 再 `chmod` 会留下一个权限窗口，
而内核是在 `open` 时就设 `0600`。两边现在走同一份实现，也就是字节等价脚本所对比的那一份。

```text
=== L2-ts 第一刀：agentConfigPath / saveAgentConfig 改调内核 — evidence (2026-12-02T17:17:56Z) ===
--- 1) 路径与写入都来自内核（0700 父目录 / 0600 创建 / 原子 rename）
65:  return kernel().bindingPath(AIMAIL_HOME(), systemId, email)
212:  return kernel().writeBindingJson(AIMAIL_HOME(), systemId, cfg.email, JSON.stringify(rest, null, 2))
137:pub fn binding_path(home: String, system_id: String, address: String) -> String {
--- 2) 棘轮：层 2 36→34、ts-core 7725→7721（都只降）
  ✓ layer 2 [L2 store (aimail-store)]: 34 hit(s) (baseline)
[carrier] PASS (ratchet holds) — D1/D2 NOT met: 152 hit(s) left; they must reach 0 by R5's last layer before R7 re-signs
  ✓ ts-core: 7721 lines (baseline)
--- 3) tssdk 522 例 + py 443 + L0
      Tests  522 passed | 3 skipped (525)
...........                                                              [100%]
443 passed in 53.13s

═══ [L0] PASS — all gates green ═══
```
