# L1-ts — 签名改调内核，正文按字节传

判据：`computeApiSignature` 改调 `kernel().signV1Bytes(...)`；`cargo xtask freeze` 七面 holds（ABI **1.2**、py 导出清单同步）；
py/node 两个冒烟读到 `(1,2)`/`[1,2]`；`hmac_v1.json` 5 例仍通过；tssdk 522 例；L0 全绿。

层 1 命中 6 → **4**，`hmac-sign` 家族 3 → **1**（只剩 `preprocess.ts` 那处入站验签，属 L4/L5 面）；
ts-core 行数 7730 → **7725**（只降，基线已锁定）。

**为什么要先加导出而不是直接调用**：原 `signV1` 的 body 参数是 `string`，而 TS 的 `computeApiSignature` 允许 `Uint8Array`。
把二进制正文转成字符串再交给内核，任何非 UTF-8 字节都会变成替换字符 ⇒ 哈希不同 ⇒ 网关拒签，而且现场没有任何线索。
所以新增 `signV1Bytes(…, Buffer, ts)`（napi 的 `Buffer` 就是『这些是字节』），ABI 抬 minor 到 1.2。

```text
=== L1-ts 收尾：computeApiSignature 下沉（bytes 形状的导出）— evidence (2026-12-02T16:31:00Z) ===
--- 1) ABI 1.2（additive：Node 侧多了一个 bytes 形状的签名器）
[freeze] 3 FFI 用例集与 JSON 键名: holds
[freeze] 6 版本三线: holds
[freeze] PASS — 7 frozen surface(s) hold; only additive changes go to abi minor
--- 2) ts 侧签名改调内核；二进制正文不再经过字符串往返
4: * The signature itself is the kernel's (`aimail-auth`, via `signV1Bytes`); the raw API key still never
24: * a test that spawned Python from TypeScript to diff them. It now calls `signV1Bytes`, which takes the
37:  const signed = kernel().signV1Bytes(
--- 3) 两个冒烟与向量（唯一真源仍是 hmac_v1.json）
  ✓ abi_version() = (1, 2)
[L0] core smoke: ok
  ✓ abiVersion() = [1, 2]
  ✓ signV1() matches the hmac_v1 vector
[L0] node smoke: ok
[vectors] hmac_v1.json: 5 case(s) pass
[vectors] PASS — 253 case(s) across 9 file(s) (--check is the default verdict; writing is not a thing here)
--- 4) 棘轮：层 1 6→4，hmac-sign 3→1；ts-core 7730→7725
  ✓ hmac-sign: 1 hit(s) (baseline)
  ✓ layer 1 [L1 ident/auth (aimail-ident + aimail-auth)]: 4 hit(s) (baseline)
[carrier] PASS (ratchet holds) — D1/D2 NOT met: 160 hit(s) left; they must reach 0 by R5's last layer before R7 re-signs
  ✓ ts-core: 7725 lines (baseline)
--- 5) tssdk 522 例 + L0
      Tests  522 passed | 3 skipped (525)

═══ [L0] PASS — all gates green ═══
```
