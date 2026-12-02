# L2 批量 4 — ts 侧最后六处真实私有写盘（层 2 12 → 6）

日期 2026-12-02。命令：`python3 tools/check-carrier.py --layer 2 --check`（改前 12，改后 6）。

## 规则

层 2 的判据是"私有文件的最后一道写"属于 `aimail-store`，不是 `mkdtemp` 式的辅助。
`mode: 0o600` / `mode: 0o700` 出现在适配层就是命中，即使这一次调用没写错。

## 六个站点（改前 → 改后）

| 改前 | 改后 | 写的是什么 |
|---|---|---|
| `src/core/search.ts:82` `fsp.mkdir(dir, { mode: 0o700 })` | `kernel().ensurePrivateDir(...)` [search.ts:81](../../../tssdk/packages/agent-aimail/src/core/search.ts:81) | FTS 索引目录 |
| `src/core/preprocess.ts:532-533` `mkdir` + `writeFile({ mode: 0o600 })` | `kernel().writePrivateText(..., true)` [preprocess.ts:532](../../../tssdk/packages/agent-aimail/src/core/preprocess.ts:532) | board 凭据 |
| `src/dsh/mail-hub.ts:516-533` `mkdir` + 自建 tmp + rename | `kernel().writePrivateText(..., true)` [mail-hub.ts:516](../../../tssdk/packages/agent-aimail/src/dsh/mail-hub.ts:516) | hub 状态文件 |
| `src/openclaw/identity.ts:98-107` `promises.mkdir` + `writeFile({ mode })` | `kernel().writePrivateText(..., true)` [openclaw/identity.ts:98](../../../tssdk/packages/agent-aimail/src/openclaw/identity.ts:98) | `~/.openclaw/.agentmail` 指针 |
| `src/openclaw/identity.ts:144` `fs.writeFileSync(p, ..., { mode: 0o600 })` | `kernel().writePrivateText(..., false)` [openclaw/identity.ts:140](../../../tssdk/packages/agent-aimail/src/openclaw/identity.ts:140) | `openclaw.json` 的 `hooks.token` |
| `src/pi/identity.ts:123-132` `fs.mkdirSync` + `writeFileSync({ mode })` | `kernel().writePrivateText(..., true)` [pi/identity.ts:123](../../../tssdk/packages/agent-aimail/src/pi/identity.ts:123) | `~/.pi` 指针 |

**"需要 sync 版 napi 导出"这条阻塞不成立**：napi 的 `write_private_text` 本来就是同步函数
（`rust/bindings/aimail-node/src/lib.rs:191`），是 ts 调用点写成了 `await`，看起来像异步。
`ensureHooksWiring()` / `pi.writePointer()` 保持同步即可，没有新增导出，ABI 仍 1.2。

## 先决条件：内核的临时名必须唯一（否则这次下沉会退回一个已修的 bug）

`aimail_store::write_private` 原来用 `<path>.tmp`（`path.with_extension("tmp")`）——**共享**临时名。
mail-hub 原来的注释记录过一次真实故障：`restart` 时旧 hub 的末次写与新 hub 的首次写重叠，
共享 tmp 让后者的 rename 以 ENOENT 失败，本地不重叠所以只有干净 CI 挂。
直接把 mail-hub 换成 `writePrivateText` 就会把这个 bug 搬回内核路径，因此先改内核：

- `temp_sibling()` → `<name>.<pid>.<seq>.tmp`（[aimail-store/src/lib.rs:404](../../../rust/crates/aimail-store/src/lib.rs:404)）
- `finish()` → rename 失败时删掉临时文件，不留残渣（同文件 :442）

这也是 Python 与 Node 两个宿主同时写同一个指针时的同一问题，收益不只 mail-hub。
`cargo test -p aimail-store` 47 passed；绑定字节比对（`compare-binding-bytes.py`）不受影响——
临时名不进产物，L0 里该项仍 PASS。

## 计数

| 门禁 | 改前 | 改后 |
|---|---|---|
| `check-carrier --layer 2` | 12 | **6** |
| ts-core 行数（boundary） | 7674（基线） | 7674（基线，本批先 +1 后 -1：合并了 search.ts 的两条 `node:fs` 导入） |
| ts-hosts 行数（boundary） | 4547（基线） | 4522（基线**下调** 25） |

层 2 余 6 = 4 处"声明形状"（py `save_agent_config`/`atomic_write_private`、ts `agentConfigPath`/`saveAgentConfig`，
函数体已是内核）+ 2 处口径待定（py `binding_config_path` 访问器、`_resources_release.py:99` 构建期落盘）。

## 验证

```
cd tssdk && pnpm exec tsc -b packages/agent-aimail      # clean
cd tssdk && npx vitest run                              # 516 passed | 3 skipped
python3 -m pytest tests/L0/pysdk -q                     # 443 passed
bash tests/L0/run.sh                                    # PASS — all gates green
```

## 发现（本批不改，登记）

`preprocess.ts` 的**附件**落盘仍是 `fsp.writeFile(localPath, content)`（无 mode，默认 0644），
而附件就是邮件内容，按 §"私有文件"的定义应当也走内核。它没有进 L2 计数是因为门禁只认
`mode: 0o600` 字面量，不是因为它合规。下沉需要 `writePrivateBytes(path, Uint8Array, ensureDir)`：
`downloadAttachment` 返回 `Uint8Array`（`core/gateway.ts:431`），经字符串中转会破坏二进制
——和 `signV1`/`signV1Bytes` 分家是同一类错误。属新增 napi 导出（additive ABI minor），
留给 S8 的 re-freeze 一起做，避免本批夹带 ABI 变更。
