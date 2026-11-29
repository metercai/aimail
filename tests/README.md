# tests/ — the verification harnesses, by level

Everything here exists to **judge** the product. Anything that exists to **produce or publish** it
lives at the repository root (`publish-npm.sh`, `check-version-consistency.sh`) or in the release
dispatch itself (version bump). Both are invoked by CI; the distinction is verdict vs. action.

There is no L1: the SDK has no "integration tier between unit and host" — a value either holds in
isolation (L0) or against a real host/gateway (L2/L3).

## Layout

```
tests/
  L0/                    every commit: code and contract, no host involved
    run.sh               the single dev gate (what .github/workflows/gate.yml runs)
    stage-resources.sh   stages resources/ into the packages the contract rules read
    contract/            the gates themselves + c8 thread vectors + ratchet baselines
    pysdk/               the 435 pytest suites for the Python package
    artifacts/           what will be published: wheel in a clean venv, npm tarball contents
  L2/                    a real host against a local gateway, this machine only
    hosts/               the host × stage matrix (run-matrix.sh, cases/, hosts/, lib/)
    plugin/              the .piplug desktop-plugin artifact gate (build → smoke → pack → re-read)
  L3/                    published artifacts only, cross-OS/arch, the agent bootstraps itself
    run-l3.sh            one cell; run-v2.sh runs the matrix
    journey-<host>.sh    one host's closed loop; boot-loop/bootstrap-matrix for the SDK bootstrap
    lib/                 per-host turn drivers + fixtures (smtp sink)
  env/                   host environment preparation, shared by L2 and L3 (pins.env,
                         prepare.sh/verify.sh, docker images, LLM config)
  evidence/              run artifacts (data — see its README)
```

The three published artifacts and where each is judged:

| artifact | L0 | L2 | L3 |
| --- | --- | --- | --- |
| `pysdk` (PyPI `agent-aimail`) | `L0/pysdk` + `L0/artifacts` | `L2/hosts` (python hosts) | `L3` |
| `tssdk` (npm `agent-aimail`) | unit suites live in `tssdk/packages/*/test` (npm toolchain; `pnpm test` from `L0/run.sh`) | `L2/hosts` (js hosts) | `L3` |
| `pi-desktop` (`.piplug`) | — | `L2/plugin` | — |

## Rules

1. **A test judges, it does not ship.** No harness may publish, bump a version or create a tag.
2. **Artifacts go to `tests/evidence/`.** The harnesses default there (`EV_ROOT`, `OUT`); a run
   directory is data, never imported.
3. **Fixtures live next to their harness** (`L2/hosts/lib`, `L2/hosts/hosts`, `L3/lib`). L3 does not
   reach into L2's tree: a fixture used by both moves to `env/` deliberately, not by accident.
4. **A cell that cannot run is a `GAP`, never a skip.** There is no "not counted" verdict; `N/A`
   marks an obligation that genuinely does not apply to a host (contract §16 C17).
5. **The verdict comes from a capability probe**, not from the host's name: `L2/hosts/hosts/<host>.sh`
   is the only place a host name may appear.
6. **One source per verdict: the product log.** `L2` judges from the SDK ledger (`L2/hosts/lib/ledger.sh`,
   `audit.log`) and L3 from the host's own logs. There is no database fallback and no stderr fallback:
   the pending-table poll produced a measured false PASS (it read 0 inside the ~7 ms between "email
   committed" and "pending row inserted"), and a host may reword its own stderr. If the log does not
   say it, it did not happen — the cell says RED (product) or GAP (the fixture produced no log at all).
7. **One gateway and one build per run, hosts in parallel.** Both layers boot the gateway once and
   run every host under test concurrently:
   * L2 — `tests/L2/hosts/run-matrix.sh --sdk all` : one dev build (ts tarball + py wheel), one
     gateway, then `dsh pi openclaw hermes deerflow` at once. Each host has its own `$WORK/<host>`,
     evidence dir, container name and exit rows; the parent aggregates from `results.txt`.
   * L3 — `tests/L3/run-l3-matrix.sh --agents "dsh pi"` : one pinned gateway + one SMTP sink for the
     job, then one `run-l3.sh` process per agent with its own `HOME` (so the SDK the agent installs
     for itself cannot collide) and its own log/archive/exit code.
   Concurrency rules the fixtures must keep: no shared mutable file without an owner (the L2 apply
   phase is serialised with `flock` because the verify code travels through one sink), no
   truncation of a spool another host reads, and no gateway restart by a host that does not own it
   (`L3_GW_SHARED=1`).
