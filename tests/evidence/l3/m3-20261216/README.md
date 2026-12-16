# M3 L3 post-release matrix — 2026-12-16

Scope: **4 platforms × 4 hosts = 16 cells** (dsh/pi baseline; owner added Hermes/openclaw on
2026-12-16), executed on GitHub runners against the **published** M3 artifacts:

- gateway `v1.2.0` from the release asset pinned in `tests/env/pins.env`
  (`linux-amd64` sha256 `e060295a7740…`); each job downloads and verifies the pin.
- npm `agent-aimail@0.8.0` (registry latest at run time); the host agent installs it itself.
- pi `1.6.1` / dsh host from the pinned L3 environment.
- M3 chain-owner/chain-sdk built from their public `v0.2.0` tags solely as the L3 chain fixture;
  the gateway and SDK under test are release assets, not the working tree.

The expanded matrix is satisfied **cell-by-cell**. Full-matrix attempts were used to find and fix
harness-only flakes (gateway pid cleanup, dsh C0 pre-turn capture, missing `flock` on macOS/Windows,
the 300 s dsh turn budget, Windows host-turn timeouts and shared-home bootstrap-trace attribution).
After those fixes:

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

## Hermes and openclaw extension (owner request 2026-12-16)

The default L3 matrix was expanded from 4×dsh/pi to **4 platforms × 4 hosts (16 cells)**.
The 8 dsh/pi cells remain as above. The new cells:

| Cell | Verdict | Evidence run | Cell log |
|---|---|---|---|
| linux-amd64 / hermes | **PASS** | [49671655309](https://github.com/metercai/aimail/actions/runs/49671655309) | `hermes/linux-amd64/hermes.log` |
| linux-arm64 / hermes | **PASS** | [49671655309](https://github.com/metercai/aimail/actions/runs/49671655309) | `hermes/linux-arm64/hermes.log` |
| macos-arm64 / hermes | **PASS** | [49671655309](https://github.com/metercai/aimail/actions/runs/49671655309) | `hermes/macos-arm64/hermes.log` |
| windows-amd64 / hermes | **PASS** | [49720536708](https://github.com/metercai/aimail/actions/runs/49720536708) | `hermes/windows-amd64/hermes.log` |
| linux-amd64 / openclaw | **PASS** | [49671655309](https://github.com/metercai/aimail/actions/runs/49671655309) | `openclaw/linux-amd64/openclaw.log` |
| linux-arm64 / openclaw | **PASS** | [49671655309](https://github.com/metercai/aimail/actions/runs/49671655309) | `openclaw/linux-arm64/openclaw.log` |
| macos-arm64 / openclaw | **PASS** | [49671655309](https://github.com/metercai/aimail/actions/runs/49671655309) | `openclaw/macos-arm64/openclaw.log` |
| windows-amd64 / openclaw | **PASS** | [49728364549](https://github.com/metercai/aimail/actions/runs/49728364549) | `openclaw/windows-amd64/openclaw.log` |

The earlier Windows cells hit the fixture LLM preflight with `HTTP 402 Insufficient account
balance`; after the account was topped up, Windows Hermes passed in run `49720536708` and Windows
openclaw passed in run `49728364549`. The quota-failure record is retained as historical evidence
under `../m3-20261216-windows-llm-402/`.

Harness fixes required for the new hosts: host-specific LLM config writers for Hermes/openclaw,
openclaw provider credentials preserved across the plugin-install restart, portable per-turn
timeouts for Windows, the `py` launcher redirected to Hermes's bundled interpreter, a Windows-safe
openclaw tool-count probe, and selecting the expected host's line from the shared Windows
`bootstrap.log` (concurrent cells append host=hermes and host=openclaw).
