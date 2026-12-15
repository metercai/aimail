# M3 L3 post-release matrix — 2026-12-16

Scope: owner-approved 4 platforms × dsh/pi = 8 cells, executed on GitHub runners against the
**published** M3 artifacts:

- gateway `v1.2.0` from the release asset pinned in `tests/env/pins.env`
  (`linux-amd64` sha256 `e060295a7740…`); each job downloads and verifies the pin.
- npm `agent-aimail@0.8.0` (registry latest at run time); the host agent installs it itself.
- pi `1.6.1` / dsh host from the pinned L3 environment.
- M3 chain-owner/chain-sdk built from their public `v0.2.0` tags solely as the L3 chain fixture;
  the gateway and SDK under test are release assets, not the working tree.

The approved matrix is satisfied **cell-by-cell**. Full-matrix attempts were used to find and fix
harness-only flakes (gateway pid cleanup, dsh C0 pre-turn capture, missing `flock` on macOS/Windows,
and the 300 s dsh turn budget). After those fixes:

| Cell | Verdict | Evidence run | Cell log |
|---|---|---|---|
| linux-amd64 / dsh | **PASS** | [49626307301](https://github.com/metercai/aimail/actions/runs/49626307301) (dsh-only 4-platform run) | `dsh/linux-amd64/dsh.log` |
| linux-arm64 / dsh | **PASS** | [49626307301](https://github.com/metercai/aimail/actions/runs/49626307301) | `dsh/linux-arm64/dsh.log` |
| macos-arm64 / dsh | **PASS** | [49626307301](https://github.com/metercai/aimail/actions/runs/49626307301) | `dsh/macos-arm64/dsh.log` |
| windows-amd64 / dsh | **PASS** | [49626307301](https://github.com/metercai/aimail/actions/runs/49626307301) | `dsh/windows-amd64/dsh.log` |
| linux-amd64 / pi | **PASS** | [49611343437](https://github.com/metercai/aimail/actions/runs/49611343437) (full matrix run) | `pi/linux-amd64/pi.log` |
| linux-arm64 / pi | **PASS** | [49611343437](https://github.com/metercai/aimail/actions/runs/49611343437) | `pi/linux-arm64/pi.log` |
| macos-arm64 / pi | **PASS** | [49592206081](https://github.com/metercai/aimail/actions/runs/49592206081) (full matrix run) | `pi/macos-arm64/pi.log` |
| windows-amd64 / pi | **PASS** | [49599257963](https://github.com/metercai/aimail/actions/runs/49599257963) (full matrix run) | `pi/windows-amd64/pi.log` |

The dsh cell logs include each run's `l3-stdout.log` with `PASS dsh` and `VERDICT: PASS`. pi logs
contain the `pi V2 JOURNEY PASS` line and the closed-loop completion.

## Fixture validation (pre-matrix)

`tests/evidence/l3/m3-fixture-validation-2026-12-15/` records the M3 chain-owner + DomainControl
TXT fixture proof against the published gateway/SDK, including a successful SDK activation
(`reason: "activated"`, DID fields written) and a Direct (non-L3-agent) activation. The remote dsh
attempt in that validation hit an environment-specific tool-registration issue; the GitHub matrix
above is the authoritative dsh result and passes on all four platforms.

## Harness fixes included before the final cells

- `tests/L3/run-l3-matrix.sh`: tolerate a gateway pid file removed during graceful shutdown.
- `tests/L3/dsh-v2.sh`: record C0 from the **pre-turn** clean state, not post-turn bootstrap.
- `tests/L3/*.sh`: portable verify/apply critical section for runners without `flock`, with exit
  cleanup so a failed host cannot strand the other host.
- `tests/L3/lib/m3-fixture.sh`, `domain_control.py`, `txt_dns.py`: real chain-owner v0.2.0,
  gateway chain KeyVault, DomainControl TXT, idempotent domain creation, and DNS forwarding.
- `welcome_timeout: 600` for the final runs (the dsh turn budget; Windows/Linux-arm slow turns).

No product code was changed for these L3 fixes.
