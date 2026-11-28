# tests/ — the verification harnesses

Everything here exists to **judge** the product. Anything that exists to **produce or publish** it
lives in the two release scripts at the repository root (`publish-npm.sh`) or in the release dispatch
itself (version bump). Both are invoked
by CI; the distinction is verdict vs. action, not who runs them.

## Layout

| path | level | what it is |
| --- | --- | --- |
| `tests/sdk/` | L0 | pytest suites for the SDK surface + `l0-gate-tests.sh`, the single dev gate (contract, pyflakes, pytest, tssdk build/vitest) |
| `tests/sdk/release/` | L2 | artifact checks of what will be published: wheel smoke in a clean venv, tarball contents |
| `tests/contract/` | L0 | the gates themselves: contract single source, literal ratchet, zero-bridge, file ownership, no-local-endpoint |
| `tests/host-acceptance/v2/` | L2 | host × stage matrix against a local gateway; per-host adapters in `hosts/`, fixtures in `lib/` |
| `tests/l3/` | L3 | published artifacts only, across OS/arch: the agent installs the SDK during the journey |
| `tests/agent-env/` | — | environment preparation single source (`pins.env`, `prepare.sh`, `verify.sh`, docker images) used by L2 and L3 |
| `tests/release/` | L2 | the `.piplug` desktop-plugin artifact gate (build → smoke → pack → re-read) |
| `tests/evidence/` | — | run artifacts of L2/L3 (data, see its README) |

Entry points: `tests/sdk/l0-gate-tests.sh` (L0), `tests/host-acceptance/v2/run-matrix.sh` (L2),
`tests/l3/run-l3.sh` (L3, one cell) and `tests/l3/run-v2.sh` (L3 wrapper).

## Rules

1. **A test judges, it does not ship.** No harness may publish, bump a version, or create a tag.
   The reverse is the same rule: those scripts must not assert product behaviour — if a failure there
   should turn a build red, it belongs in `tests/`.
2. **Artifacts go to `tests/evidence/`.** The harnesses default there (`EV_ROOT`, `OUT`); a run
   directory is data, never imported by code.
3. **Fixtures live next to their harness** (`lib/`, `hosts/`, `cases/`), not in a shared bucket: a
   fixture that serves two harnesses has to be moved deliberately, not discovered by accident.
4. **A cell that cannot run is a `GAP`, never a skip.** There is no "not counted" verdict —
   `N/A` only marks an obligation that genuinely does not apply to a host (contract §16 C17).
5. **The verdict must come from a capability probe**, not from the host's name: `hosts/<host>.sh`
   is the only place a host name may appear.
