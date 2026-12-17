# Client DID 变更场景评估

日期：2026-12-17  
状态：评估已完成，后续决定**不拆分 ClientID/ClientDID**，保持现状。  
背景：讨论是否把客户端改成“稳定 `AimailClientId` + 独立 `AimailClientDID`”。当前实现是
`AimailClientId = 裸 did:key`，且该 DID 由 client key 推导。先列出所有会让当前 Client DID
变化的场景，再评估是否值得拆分。

## 0. 当前机制

当前客户端身份链路：

```text
client key seed
   → did:key（即 AimailClientId）
   → clients/<did>/did/keys/
   → clients/current
   → clients/.hosts/<selector-hash>

selector = derive_agent_system_id(agent_home, hardware_fingerprint)
```

`ensure_client_identity_for(home, selector)` 的行为：

1. 读取 selector 对应的 `.hosts/<hash>` 指针；
2. 指针存在且能加载对应 client key → 返回该 Client DID；
3. 否则生成新的 client key/DID，并写入 `current` 和 selector 指针。

选择器来自 agent home + hardware fingerprint。**selector 变化、client key 更换、或
selector 指针丢失，都会导致新的 Client DID。**

## 1. 会让当前 Client DID 变化的场景

| # | 场景 | 当前结果 | 说明 |
|---|---|---|---|
| 1 | 首次运行，无 client identity | 新 Client DID | `generate_client` |
| 2 | 正常重启，home/selector/key 不变 | DID 不变 | 读取 selector 指针 |
| 3 | selector 对应指针丢失/损坏，但 key 仍在 | 新 Client DID | 不会自动回退到 `current`；需要 `activate_client_identity` 或手工恢复指针 |
| 4 | `current` 丢失，使用无 selector 的 `ensure_client_identity` | 可能从目录扫描恢复；有 selector 时仍按 selector 指针 | Host 通常走 selector 路径 |
| 5 | agent home 改变（profile 改名、迁移 home） | 新 Client DID | selector 改变；旧地址/成员仍绑定旧 DID |
| 6 | hardware fingerprint 改变（hostname、OS、machine-id、测试覆盖） | 新 Client DID | selector 改变；容器/VM 迁移、主机改名常见 |
| 7 | `AIMAIL_HOME` 改变/换目录 | 新 Client DID | 除非复制/恢复 `clients` 和指针 |
| 8 | 客户端 key 被轮换（当前通过 Client Rebind） | 新 Client DID | 旧成员关系被迁移到新 ClientID |
| 9 | 多系统 Client Rebind（平台批准） | 新 Client DID | 旧/新 proof + membership 迁移 |
| 10 | 旧 client key 丢失，走管理员 Rebind/恢复 | 新 Client DID | 旧 key 不再可用；管理员审批 |
| 11 | 旧 client key 丢失且无备份，重新安装 | 新 Client DID | 旧成员关系需要恢复/迁移 |
| 12 | client key backup 恢复到原 home/原 selector | DID 不变 | 恢复同一个 seed |
| 13 | client key backup 恢复到新机器/新 selector | 可能新 Client DID | 备份包含旧 selector 指针；新 selector 不匹配，不能自动选中旧 DID |
| 14 | 复制整个 `clients` 目录/current/selector 到另一个 home（selector 匹配） | DID 不变 | 用户需要显式保证 selector 匹配 |
| 15 | host 重装/重建 AIMAIL_HOME，无备份 | 新 Client DID | 无 client key |
| 16 | 客户端 leave 后用同一 client key 重新激活 | DID 不变 | 重新加入需新的激活码/授权，不是新 DID |
| 17 | 地址转移到另一个客户端 | 目标客户端有自己的 Client DID | 若使用新客户端，则目标 DID 是新的；旧客户端成员关系按 leave/迁移处理 |
| 18 | Gateway ServiceDID / ServiceID 改变、HA 实例切换 | Client DID 不变 | 这是客户端到 Gateway 的服务绑定变化，不是 Client DID 变化 |
| 19 | Gateway/地址 `did_mail`、`did_api` 轮换 | Client DID 不变 | 地址 DID 和 Client DID 正交 |
| 20 | `AIMail_AGENT_SYSTEM_ID` 测试覆盖 | 可能返回非 DID/固定值，不生成真实 client key | 仅 test/fixture seam，非生产路径 |
| 21 | Client key seed 文件丢失但仍有点/current | 新 Client DID | `load_client` 失败后生成新 key |
| 22 | 只改变 AIMAIL_HOME/selector 指针但保留 seed | 取决于指针 | 可通过 `activate_client_identity` 显式选择已有 DID |

## 2. 这些场景是否需要“稳定 ClientID”

### 2.1 不依赖稳定 ClientID 的场景

- 正常重启、相同 home/selector；
- 同环境备份/恢复；
- Gateway ServiceDID/HA 切换；
- 地址 DID 轮换；
- 客户端 leave/重新加入（同一 key）；
- 首次运行。

这些场景当前已经正常，不需要拆分 ClientID。

### 2.2 可能从稳定 ClientID 获益的场景

- 客户端 key 定期轮换或安全事件后主动换 key；
- 希望换 key 后仍保留同一个 ClientID，从而不迁移成员/外部引用；
- 多设备/多 host 希望共享一个逻辑客户端身份（需要额外设备绑定）；
- 硬件/agent home 改变但业务希望保持客户端身份；
- 备份恢复到新机器/新 selector，希望保留原 ClientID（仍需能证明旧 key 所有权/授权）。

但这些收益都附带前提：

- 仅有稳定 ClientID 不能解决“没有 key”的问题；丢失 key/新设备仍需管理员/授权恢复；
- 需要 ClientID ↔ ClientDID 的注册/委托、撤销、首次绑定和跨 Gateway 一致性；
- 客户端 key 轮换不再产生新 ClientID，但需要新的 key-rotation 证明；
- 运行环境/选择器变化仍需要稳定的本地映射，不能仅靠 DID 推导。

### 2.3 当前已经能做的替代

- **Client Rebind**：已有单系统/多系统、旧/新 proof、平台批准、管理员恢复；它当前同时
  改变 ClientID 并移动成员关系。
- **备份/恢复**：同 DID 恢复，不迁移成员；可作为客户端 key 备份方案。
- **`activate_client_identity`**：可显式把 selector/current 指向已有 key（手工/工具）。
- **ClientServiceBinding（建议新增）**：可独立表达客户端与 Gateway ServiceID/实例的
  绑定，不要求改变 ClientID。
- **pointer 修复**：selector 指针丢失时，可从 `current`/目录恢复，不必换 client key；
  这是可改进的运维能力，和 ClientID 拆分是不同问题。

## 3. 初步评估

- 当前绝大多数正常场景不涉及 Client DID 变化；
- Client DID 变化主要发生在 **key 更换/丢失、host/home selector 变化、恢复/重装**；
- 其中大部分可以通过现有 Client Rebind、backup/restore、显式 activate、管理员恢复解决；
- 稳定 ClientID 的主要收益是客户端 key 轮换/身份连续性，但会引入 ClientID registry/
  委托、失去 did:key 自证性、协议/FFI/测试的大范围改造；
- HA/ServiceDID 绑定不需要拆分 ClientID，`ClientServiceBinding` 可独立解决；
- 若业务明确需要“ClientID 跨 key 轮换/多设备保持稳定”，再建立独立协议版本评估；
  否则目前没有足够证据支持拆分。

## 4. 建议继续补充的决策信息

在最终决策前，至少需要明确：

1. 客户端更换 key 的频率和触发器：定时轮换、泄漏、员工设备更换、备份恢复？
2. 更换 key 时，是否必须保留同一个 ClientID？外部哪些系统/审计/API 依赖 ClientID？
3. 多设备是否共享一个 ClientID；如果是，如何证明设备加入和防止盗用？
4. 客户端 key 丢失时，是否允许管理员用稳定 ClientID + 新 key 恢复；如何防止冒充？
5. selector/hardware 变化是否应保持 ClientID；如何区分“同一主机迁移”和“新主机”？
6. ClientID 是否跨 Gateway/平台全局唯一；各 Gateway 如何保持映射一致？
7. 是否接受 ClientID 不再自证（必须查询 registry/委托）；是否接受新增的状态/撤销机制？

已决定不拆分 ClientID/ClientDID；本轮不改变当前 `AimailClientId = did` 实现。
