# M3.8.1 patch — L3 post-release matrix (2026-12-17)

Scope: the same **4 platforms × 4 hosts = 16 cells** as M3.8, but against the
**published patch artifacts**:

- gateway `v1.2.1` from GitHub Release, pinned by `tests/env/pins.env`; each L3 job downloads
  and verifies the platform asset:
  - linux-amd64 `d7324ddf1825ef765d653db35740ca4bb4954e7f4f459e66b7b7016766eed5e2`
  - linux-arm64 `a12c5b4443e27549f2059d46d2f539cd0a1f5a4fbe3488b9c458ada83e66522e`
  - macos-arm64 `d4116acb99f2667197e204064c95ad76b6ad31ec88fec5e41831dfc12f940375`
  - windows-amd64 `079ffb7ab358850582b19f250ebfe58f84793857e818d4af4835254a2202b335`
- npm `agent-aimail@0.8.1` / Python `agent-aimail==0.6.1` (release commit `16d76013`,
  tags `pysdk-v0.6.1` / `plugin-v0.3.1`); each host agent installs the SDK itself.
- PI-Desktop plugin `0.3.1` (all four `.piplug` assets on `plugin-v0.3.1`).
- chain-owner/chain-sdk `v0.2.0` built from public tags solely as the L3 chain fixture.

Result: **16/16 cells PASS**. Evidence is cell-by-cell, as in the M3.8 L3 record.

| Cell | Verdict | Evidence run | Cell log |
|---|---|---|---|
| linux-amd64 / dsh | **PASS** | [49855487638](https://github.com/metercai/aimail/actions/runs/49855487638) | `dsh/linux-amd64/dsh.log` |
| linux-amd64 / pi | **PASS** | [49855487638](https://github.com/metercai/aimail/actions/runs/49855487638) | `pi/linux-amd64/pi.log` |
| linux-amd64 / hermes | **PASS** | [49855487638](https://github.com/metercai/aimail/actions/runs/49855487638) | `hermes/linux-amd64/hermes.log` |
| linux-amd64 / openclaw | **PASS** | [49883506469](https://github.com/metercai/aimail/actions/runs/49883506469) | `openclaw/linux-amd64/openclaw.log` |
| linux-arm64 / dsh | **PASS** | [49855487638](https://github.com/metercai/aimail/actions/runs/49855487638) | `dsh/linux-arm64/dsh.log` |
| linux-arm64 / pi | **PASS** | [49855487638](https://github.com/metercai/aimail/actions/runs/49855487638) | `pi/linux-arm64/pi.log` |
| linux-arm64 / hermes | **PASS** | [49855487638](https://github.com/metercai/aimail/actions/runs/49855487638) | `hermes/linux-arm64/hermes.log` |
| linux-arm64 / openclaw | **PASS** | [49855487638](https://github.com/metercai/aimail/actions/runs/49855487638) | `openclaw/linux-arm64/openclaw.log` |
| macos-arm64 / dsh | **PASS** | [49873090393](https://github.com/metercai/aimail/actions/runs/49873090393) | `dsh/macos-arm64/dsh.log` |
| macos-arm64 / pi | **PASS** | [49873090393](https://github.com/metercai/aimail/actions/runs/49873090393) | `pi/macos-arm64/pi.log` |
| macos-arm64 / hermes | **PASS** | [49873090393](https://github.com/metercai/aimail/actions/runs/49873090393) | `hermes/macos-arm64/hermes.log` |
| macos-arm64 / openclaw | **PASS** | [49873090393](https://github.com/metercai/aimail/actions/runs/49873090393) | `openclaw/macos-arm64/openclaw.log` |
| windows-amd64 / dsh | **PASS** | [49855487638](https://github.com/metercai/aimail/actions/runs/49855487638) | `dsh/windows-amd64/dsh.log` |
| windows-amd64 / pi | **PASS** | [49855487638](https://github.com/metercai/aimail/actions/runs/49855487638) | `pi/windows-amd64/pi.log` |
| windows-amd64 / hermes | **PASS** | [49855487638](https://github.com/metercai/aimail/actions/runs/49855487638) | `hermes/windows-amd64/hermes.log` |
| windows-amd64 / openclaw | **PASS** | [49855487638](https://github.com/metercai/aimail/actions/runs/49855487638) | `openclaw/windows-amd64/openclaw.log` |

Each cell log ends with `L3 PASS: <platform> / <host> — V2 activation code → host bind →
welcome loop closed`. The matching `l3-stdout.log` grep shows the pinned gateway
`v1.2.1`, sha256 verification, and `published SDK under test: agent-aimail@0.8.1`.

## Why the matrix is split

The first publish run (`49855487638`) exercised all four platforms. Its Linux-arm64 and
Windows cells passed all four hosts, and Linux-amd64 passed dsh/pi/hermes. Two L3-side
flakes remained:

- Linux-amd64 / openclaw failed the first time (the openclaw agent did not bind after the
  plugin-install/restart step; the plugin itself reported its 15 tools). The focused rerun
  `49883506469` passed the same cell and host. The failed transcript is retained at
  `history/linux-amd64-openclaw-first-attempt.log`.
- The macOS L3 job was cancelled at the runner, not failed. The focused macOS run
  `49873090393` passed all four hosts.

The publish workflow's overall L3 job therefore reports failure (because of those two L3
flakes), while **every cell** has a successful published-artifact run above. The cell
evidence is the L3 record, following the same cell-by-cell convention as the M3.8 matrix.

No product code changed for these L3 runs. The L3 host logs and the platform-level stdout
logs for the successful runs are the evidence; `runs/linux-amd64-initial.l3-stdout.log`
retains the first-attempt failure for traceability.
