# L2 批量 5 — 指针与 board 凭据：文档下沉（ABI 1.3）

日期 2026-12-02。判据是两条问题，不是行数：**①是否各 agent 都需要的公共逻辑；②各 agent 的要求能否一致。**
两问都"是"就下沉，并把差异抽象掉（同 hermes `chat_id` / deerflow `thread_id` / desktop `externalId`）。

## 判断结果

| 文档 | ①公共 | ②可一致 | 结论 |
|---|---|---|---|
| 系统指针 `{system_id,email}` | 是：py `aimail_base.py::_write_pointer`、ts `pi/identity.ts`、ts `openclaw/identity.ts` 三份写同一字段集 | 可：字节完全相同（2 空格缩进、`system_id` 在前、尾随换行），差异只有**路径**——而路径本就该宿主给 | 下沉：内核出文档 + 容错读，路径入参 |
| `board_creds.json` | 是：路径规则 py `_board_creds_path` / ts `board.ts::boardCredsPath`；写 py `_store_board_credential` / ts `preprocess.ts`；读 py `_get_board_token` / ts `loadBoardCreds` | 可：同 schema `{board_id:{gateway_url,token}}`、同目录（就是绑定所在地址目录） | 下沉：路径规则 + 文档 + token 查询一起进内核 |
| dsh 状态文件 | 否：`dsh/workspace.ts::statusPath` 只有 dsh | — | 不下沉文档（上一批只下沉了机制，判断正确） |
| openclaw `hooks.token` | 否：openclaw 自己的 `openclaw.json` | 不可：宿主 schema | 不下沉（同上） |

## 实现

- `aimail-store::pointer`（[pointer.rs](../../../rust/crates/aimail-store/src/pointer.rs:1)）：`Pointer::render()` 手写渲染
  （字段顺序不能跟声明走，否则两台机器 diff 像损坏）、`read()` 容错（指针是缓存，绑定才是权威）、`write()` 走 `private::write_text`。
- `aimail-store::board`（[board.rs](../../../rust/crates/aimail-store/src/board.rs:1)）：`creds_path()`、
  `read()`（容错）、`token()`、`upsert()`（保留其它 board 与未知键）。
- `BindingFile::address_dir()` 新增（[binding.rs:358](../../../rust/crates/aimail-store/src/binding.rs:358)）：
  绑定与凭据是**同一个地址目录**里的两份文档，路径规则只该有一处。
- 导出（ABI **1.2 → 1.3**，加法）：`pointer_read`（返回 dict，py 侧原本就要 `.get`）、`pointer_write_json`、
  `board_creds_path`、`board_credential_token`、`board_upsert_credential`；napi 同五件（`pointerReadJson` 等）。
  `FFI_EXPORTS` 23 → **28**。

## 顺带修掉的两处"版本字面量"

`abi_version()` 的次版本原先被钉死在三个地方（`aimail-py` 单测、`core-smoke.py`、`core-smoke.mjs`），
每次加法导出都要改三处测试而不是改一处门禁。现在三处都只校验 **major=1 且 minor ≥ 2**：
次版本是加法承诺，面是否兼容由 `xtask/src/freeze.rs` 的具名清单判定（那才是知道这件事的门禁）。

## 适配层删掉了什么

- py：`_write_pointer` 5 行 → 1 行；3 处指针读（`aimail_base` 两处 + `aimail_tools` 一处 + hermes 插件一处）
  从 `open/read_text + json.loads` 变成一次 `_ffi.pointer_read`；`_board_creds_path` / `_store_board_credential` /
  `_get_board_token` 从"自建路径 + 读改写"变成一次内核调用。
- ts：`pi`/`openclaw` 的 `readPointer`/`writePointer`、`board.ts` 的路径与 `loadBoardCreds`、
  `preprocess.ts` 的凭据合并写——全部改调内核；`board.ts` 的 `BoardCredsFile` 接口整块删除。

行数：py-core 7854→7819、ts-core 7674→7659、ts-hosts 4522→4501（基线已跟降）。
契约字面量：119→105 命中（`.agentmail` 字面量改走 `POINTER_FILE` 常量，属于只降方向）。

## 一处有意的字节变化

`board_creds.json` 过去两侧不一致：Python `json.dumps(..., indent=2)` **无尾随换行**，TypeScript 有。
统一为**有**换行（文本文件约定，读方从不看尾部）；因此一次跨 SDK 的邀请合并会重写该文件一次，内容不变。

## 验证

```
cargo xtask gen && cargo xtask freeze     # PASS — 7 frozen surface(s) hold
bash tests/L0/run.sh                      # PASS — all gates green
                                          # (pytest 443、vitest 516+3 skipped、core-smoke py+node、字节比对)
python3 tools/check-carrier.py --check    # 层 2 仍 6（指针/凭据重复不在门禁口径内，见下）
```

## 登记：门禁看不见"文档重复"

`check-carrier` 的 L2 正则只认 `mode: 0o600`、`def save_agent_config(` 这类形状。一个文件被**三个宿主
用同一份 JSON 写**，只要每次都传对了 mode，门禁就是绿的——本批删掉的 4 处重复（指针 3→1、凭据 4→1）
在门禁上体现为 0。判据只能是上面那两条问题，门禁给不出答案。下一批 FTS 会把这条盲点补上一半：
`fts-index` 符号组确实在计数范围里（10 命中），那 10 个命中就是三份 FTS 实现。
