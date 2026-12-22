# 本次工作移交目录（M1 / L2 五宿主门禁）

本目录只放**移交需要的那一份文档**：

- **[aimail-l2-handoff.md](./aimail-l2-handoff.md)** —— 唯一交接文档。目标与发版条件、七条架构不变量、已交付内容、当前门禁状态、卡住原因、三步方案、待 owner 决策三点、十个坑、仓库状态、文档阅读顺序、接手第一步（可直接复制的命令）。

## 为什么其它文档没搬进来

契约与设计文档仍留在 `docs/` 根目录，因为 **L0 门禁和构建脚本按原路径引用它们**（例如 `rust/xtask/src/freeze.rs`、`tests/L0/run.sh`、`tools/check-carrier.py` 会读 `docs/aimail-protocol-spec.md` 等）。搬动会让冻结与契约校验失效，风险大于收益。

## 需要时按这个顺序去 `docs/` 读

1. 判断标准：`aimail-core-master-plan.md` → `aimail-core-acceptance.md` → `aimail-protocol-spec.md` → `aimail-host-sse-contract-v2.md`
2. 谁该实现什么：`aimail-core-rust-design.md`（§6.0 分组不变量）→ `aimail-core-rust-inventory.md` → `aimail-m1-carrier-migration.md` → `aimail-m1-remediation.md` → `aimail-m1-freeze.md`
3. 夹具为何长成这样：`v2-gap-and-implementation-plan.md` → `pysdk-v2-sse-refactor-plan.md` → `tssdk-sse-unification-plan.md` → `TSSDK-L2-FIX-PLAN.md`
4. 按宿主：`pi-host-integration-plan.md`、`dsh-mail-architecture-v2.md` + `dsh-sse-bridge-revision-plan.md`、`hermes-multiplex-v2-refactor-plan.md` + `hermes-aimail-session-routing-plan.md`、`deerflow-single-sse-multi-address-plan.md`、`host-capability-matrix.md`
5. 做法与经验：`agent-adapter-playbook_zh.md`、`agent-host-integration-playbook.md`、`v2-l2l3-test-handoff.md`

**已失效，不要作为依据**：`tssdk-v2-revision-plan.md`（首行注明被合并取代）、`aimail-resident-pull-fix-plan.md`（结论已被交接文档与代码覆盖）。
