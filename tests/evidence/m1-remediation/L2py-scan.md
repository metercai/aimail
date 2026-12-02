# L2-py — binding 查找与 agent-scope 扫描交给内核

判据：`load_agent_config` 与 `list_agent_scope_bindings` 改调内核——扫描（`BindingFile::scan_with_system`，
含"目录名即 system_id"的补全与 `_config_path` 戳）与"是否入站材料"谓词（`BindingDoc::is_agent_scope`）都在内核；
443 pytest、freeze（19 个 py 导出）、L0 全绿。层 2 命中 38 → **36**；py-core 行数 7876 → **7875**（只降）。

**门禁又教了一次**：这一刀第一次提交时 py-core 行长到 7881（+5），因为我把两处注释写得比省下的代码还长——
行数棘轮不认"这是在解释下沉"，它只看适配层有没有变胖。把注释压到两行、去掉多余的中间 helper 后，
净降到 7875。这也说明为什么 §16 写着"先删后修，别顺手加注释"。

```text
=== L2-py 第三刀：binding 查找与 agent-scope 扫描 — evidence (2026-12-02T17:07:37Z) ===
--- 1) 两处改调内核（扫描 + 「是否入站材料」谓词都在内核）
540:    text = _ffi.find_binding_by_agent_id(str(aimail_home()), str(agent_id or ""), str(system_id or ""))
1962:    _ffi.scan_agent_scope_bindings(str(aimail_home()), str(system_id or "")))
421:    pub fn scan_with_system(&self, system_id: &str) -> Vec<(String, PathBuf, BindingDoc)> {
--- 2) 层 2：39 → 38 → 36；py-core 行数只降
  ✓ layer 2 [L2 store (aimail-store)]: 36 hit(s) (baseline)
[carrier] PASS (ratchet holds) — D1/D2 NOT met: 154 hit(s) left; they must reach 0 by R5's last layer before R7 re-signs
  ✓ py-core: 7875 lines (baseline)
--- 3) 443 pytest + freeze(19 导出) + L0
...........                                                              [100%]
443 passed in 53.14s
[freeze] 3 FFI 用例集与 JSON 键名: holds
[freeze] PASS — 7 frozen surface(s) hold; only additive changes go to abi minor

═══ [L0] PASS — all gates green ═══
```
