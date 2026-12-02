# L2-ts — 绑定读取与扫描交给内核

判据：ts `loadAgentConfig` 改调 `kernel().readBindingJson(...)`，`listAgentConfigs` 改调
`kernel().scanBindingsJson(...)`；「缺失」仍是 `undefined`、「损坏」仍抛错——这个区别是调用方需要的（在坏文件上
重建会丢掉旧 key）。tssdk 522 例、L0 全绿。层 2 命中 34 → **32**、ts-core 行数 7721 → **7710**（都只降）。

**一个操作层面的坑**：第一次跑 vitest 有 120 例失败，报 `scanBindingsJson is not a function` —— 因为改了
Rust 侧但没重建 addon，测试加载的是旧库。重建后全绿。这与 S7 前置那次的教训同源：改内核后必须重建扩展
（L0 的顺序天然满足，手工运行时不满足）。

```text
=== L2-ts 第二刀：loadAgentConfig / listAgentConfigs 改调内核 — evidence (2026-12-02T17:27:12Z) ===
--- 1) 读与扫描来自内核；「缺失 vs 损坏」的区别保留在返回语义里
77:    text = kernel().readBindingJson(AIMAIL_HOME(), systemId, email)
152:  const docs = JSON.parse(kernel().scanBindingsJson(home, systemId)) as AgentConfig[]
149:pub fn read_binding_json(
166:pub fn scan_bindings_json(home: String, system_id: String) -> String {
--- 2) 棘轮：层 2 34→32、ts-core 7721→7710（都只降）
  ✓ layer 2 [L2 store (aimail-store)]: 32 hit(s) (baseline)
[carrier] PASS (ratchet holds) — D1/D2 NOT met: 150 hit(s) left; they must reach 0 by R5's last layer before R7 re-signs
  ✓ ts-core: 7710 lines (baseline)
--- 3) tssdk 522 例 + L0
      Tests  522 passed | 3 skipped (525)

═══ [L0] PASS — all gates green ═══
```
