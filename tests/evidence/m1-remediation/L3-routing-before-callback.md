# L3-routing — 回调宿主之前先做路由（合并已有内核逻辑）

日期 2026-12-02。动机：`Deliver` 对应的是"内部地址路由"，而路由判断在内核里**早就有了**却没被任何 SDK 调用过——
这正是共享 Rust 底座该拿掉的重复。

## 内核里本来就有、但没人调的三件

| 能力 | 位置 | 此前调用方 |
|---|---|---|
| `delivery_binding(group, address, candidates) -> Result<&BindingDoc, Skip>`（成员校验 / paused / gateway 归属） | `aimail-engine::arm` | 无 |
| `Store::resolve_thread(root, anchor, fresh_session) -> SessionChoice`（new / followup / anchor-moved） | `aimail-store::thread_ledger` | 无（只有自己的单测） |
| `aimail_ident::thread_root(payload, headers)` | `aimail-ident` | 仅 FFI 导出给 smoke 用 |

两侧 SDK 一直在 Python/TypeScript 里各自重算这三件事（legacy L4 routing 47 命中即此）。

## 现在合并进 `PullService`

`advance()` 在把信交给宿主**之前**先完成路由：

```rust
Step::Deliver { delivery: Box<(RawDelivery, DeliveryRoute)> }
DeliveryRoute { address, binding_path, thread_root, session_id, resolution, moved_from }
```

- `LocalRouter`（`config.home` 有值时启用）：按地址在 `BindingFile` 里找绑定 → 校验 gateway 归属 →
  `paused` 即 `RouteSkip::Paused`；再用 `Store::resolve_thread` 得出 `new` / `followup` / `anchor-moved`。
- **拒绝不再是一次宿主往返**：paused / 未知地址在核内直接记 `skip paused|unknown` + ledger，不 ack（下轮重投）。
- 会话**创建**是宿主的事（只有它知道自己的 session），所以 `fresh_session` 返回空串：
  `resolution=new` 让宿主建会话，`followup` 直接复用 `session_id`，`anchor-moved` 另带 `moved_from`；
  宿主拿到真实 id 后调 `record_session(route, id)`，由内核写 thread ledger（anchor/root 取自 route，
  调用方无法记到别的 anchor 下）。

## 新增用例（累计 9 条场景）

- `a_paused_address_is_skipped_without_asking_the_host`：真实 store + `paused: true` 的绑定 →
  宿主一次都没收到 `Deliver`，`skipped=1`，**不 ack**，ledger 有 `paused`。
- `a_known_thread_is_routed_to_its_recorded_session`：先写 thread edge（`s-42`），再投一封
  `references: <root@test.local>` → `resolution=followup`、`session_id=s-42`、`thread_root=root@test.local`，
  宿主**不需要重算**。

## 验证

```
cargo test -p aimail-transport   # 80 + 5 passed
cargo clippy --all-targets       # 0 warning
bash tests/L0/run.sh             # PASS — all gates green（SDK 仍未改）
```

## 对迁移的影响

迁移后两侧各少两类代码：路由（paused/未绑定/会话选择）与 session 记账。
`legacy L4 routing 47` 这一组也随之有了落点——先随 `PullService` 一起走，另一部分属于工具层（L5）。
