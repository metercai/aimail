# L2 — 绑定字段策略下沉

判据：`write_binding_config` 的**字段策略**下沉到 `BindingDoc::persistable`——「`_` 前缀是调用方的记账，永不落盘」
与「`webhook_secret` 紧跟 `api_key`」都是**绑定格式**的一部分，不是某个语言的实现细节；py 侧只剩一行调用。
443 pytest 与 L0 全绿；层 2 命中 22 → **21**；py-core 行数 7872 → **7859**（只降）。

**这一刀之后 L2 的剩余**（21）已经基本不是"重复实现"，而是：`binding_config_path`（纯 cfg 访问器）、
`append_private` 之外的零散路径字面值、以及 ts `address-code.ts` 的 archive/restore 写盘。也就是说 L2 已从
"两套存储实现"变成"两套外壳"。

```text
=== L2：字段策略下沉（write_binding_config）— evidence (2026-12-02T17:55:49Z) ===
--- 1) 策略（丢 _ 前缀、webhook_secret 跟着 api_key）现在在 BindingDoc::persistable
296:    pub fn persistable(&self) -> Self {
2036:    _ffi.write_binding_config_json(str(path), json.dumps(dict(cfg or {}), ensure_ascii=False))
--- 2) 棘轮：层 2 22→21；py-core 7872→7859
  ✓ layer 2 [L2 store (aimail-store)]: 21 hit(s) (baseline)
[carrier] PASS (ratchet holds) — D1/D2 NOT met: 139 hit(s) left; they must reach 0 by R5's last layer before R7 re-signs
  ✓ py-core: 7859 lines (baseline)
--- 3) 443 pytest + L0
...........                                                              [100%]
443 passed in 53.07s

═══ [L0] PASS — all gates green ═══
```
