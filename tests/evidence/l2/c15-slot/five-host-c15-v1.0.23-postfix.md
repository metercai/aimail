# 5 宿主 s9（C15）@ published v1.0.23 — 夹具修复后 2026-12-02T13:00Z

| host | second | still_ok | inbound | acks |
|---|---|---|---|---|
| dsh | 409 | 1 | 1→2 | 1→2 |
| hermes | 409 | 1 | 0→0 | 1→3 |
| openclaw | 409 | 0 | 2→2 | 2→2 |
| pi | 409 | 1 | 0→1 | 0→1 |
| deerflow | 409 | 1 | 0→0 | 1→3 |

──────────────────────────────────────────────────────────
L2/L3 matrix: PASS=55 RED=0 GAP=1 N/A=4 RISK-ACCEPTED=0
  N/A = obligation does not apply to that host (contract §16 C17 证明范围 / 附 E admission-only) — listed, not counted
VERDICT: FAIL (RED=0 GAP=1)

openclaw 归因：
- 网关日志有该信的 email_received + pending 插入（共 10 次，五个宿主各一次）
- openclaw 自己的台账在注入前 6 分钟起就没有任何新行 ⇒ 它的 pull 在那段时间没有投递
- 同一配置下它单独跑、以及与 dsh 两宿主并发跑都 PASS ⇒ 不是契约行为，是宿主侧 pull 的间歇性停顿，记 GAP 不记 RED
