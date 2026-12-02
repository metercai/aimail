# S5a — 富化纯核：策略下沉，取值仍留宿主

判据：`preprocess_enrich.json` 的 29 例期望值由**已发布的 Python** 生成（`parse_aimail_persona` / `_recipients_text` / `fill_template` / `build_ctx`），Rust 移植体复算同一批；把 `build_ctx` 的一个 fallback 期望改错后执行器必须红（本次证据里注入并重新生成撤销）；py 侧用同一批函数复算（真 I5），ts 侧以声明式缺口登记（其管线仍内联）。范围：这是 S5 的**纯核**（persona 数学 / recipients 展平 / `{{KEY}}` 模板 / ctx 九键与未注入兜底）；联系人批量、附件下载、role 文件读取是 I/O，仍在 S5 的剩余部分。

```text
=== S5a — 富化纯核（persona / recipients / template / ctx）— evidence (2026-12-02T14:27:52Z) ===
--- 1) 向量的期望值由**已发布的 Python** 生成（不是由移植体生成）
wrote rust/crates/aimail-conformance/vectors/preprocess_enrich.json with 29 case(s)
--- 2) Rust 移植体对同一批向量复算（29 例）
[vectors] preprocess_enrich.json: 29 case(s) pass
[vectors] PASS — 251 case(s) across 9 file(s) (--check is the default verdict; writing is not a thing here)
--- 3) 向量必须能红：把 build_ctx 的一个 fallback 期望改掉，执行器必须抓出来
[vectors] preprocess_enrich.json build_ctx: got {"AGENTMAIL_ADDRESS": "", "BOARD_ID": "", "BOARD_ROLE": "", "FROM_ROLE": "", "INQUIRY_SENDER": "", "INQUIRY_SUBJECT": "", "SKILLS_LIST": "", "SOUL_MD_CONTENT": "", "TOOLSET_LIST": ""}, table says {"AGENTMAIL_ADDRESS": "", "BOARD_ID": "", "BOARD_ROLE": "", "FROM_ROLE": "", "INQUIRY_SENDER": "", "INQUIRY_SUBJECT": "", "SKILLS_LIST": "not-empty", "SOUL_MD_CONTENT": "", "TOOLSET_LIST": ""}
[vectors] FAIL: 1 failing case(s)
--- 4) 撤销注入（重新生成）→ 回绿
wrote rust/crates/aimail-conformance/vectors/preprocess_enrich.json with 29 case(s)
[vectors] preprocess_enrich.json: 29 case(s) pass
[vectors] PASS — 251 case(s) across 9 file(s) (--check is the default verdict; writing is not a thing here)
--- 5) 两侧：py 用同一批函数复算（6 套 40 例），ts 声明式缺口
......                                                                   [100%]
6 passed in 0.03s
      Tests  4 passed (4)
--- 6) 冻结面：向量清单 9 个
[freeze] 7 向量文件命名与结构: holds
[freeze] PASS — 7 frozen surface(s) hold; only additive changes go to abi minor
```
