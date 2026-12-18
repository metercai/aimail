# tests/evidence/ — run artifacts kept as an audit trail

These are outputs of the L2 host matrix (`tests/host-acceptance/com/run-matrix.sh`) and of the L3
bootstrap matrix, kept here so a verdict can be re-read without a CI login. They are data, not
code: nothing imports them, and deleting a directory never changes a gate.

They live under `tests/` because that is what produces them — the same reason the harnesses do.

## Layout

```
tests/evidence/l2/<UTC timestamp>-<host>-x/     one matrix cell run
    run.json      address, host, sdk_version, gateway_version
    binding.json  sanitised binding record (api_key / secrets replaced by <redacted>)
    host.log      the host adapter's own log
    *.log         fixture stdout for the stages that ran
tests/evidence/l2/round2-*/                     grouped reruns of a whole round
tests/evidence/l3/<timestamp>-.../              L3 matrix summary + per-cell verdict lines
tests/evidence/bootstrap-matrix/<timestamp>/    prompt-driven SDK bootstrap matrix
```

The two harnesses write here by default (`EV_ROOT`, and `OUT` in `bootstrap-matrix.sh`), so a run
lands in the repository without anyone copying files around.

## Rules

1. **No credentials, databases or logs.** `tests/host-acceptance/com/lib/evidence.sh` sanitises
   `binding.json` before writing; the one file that slipped through (a `webhook_secret`,
   2026-11-23) is redacted. Do not paste a raw key here by hand.
   Audit M-03 (2026-12-18) removed the material that had slipped in: the 4 `binding.json`
   `api_key` values above are now `<redacted>`, and the `*.system.key`, `aimail.db.admin_key`,
   `aimail.db*` (SQLCipher DB + WAL + SHM) and 60 `*.log` files under this tree were deleted.
   `.gitignore` now covers `*.key`, `*.admin_key`, `*.db*` and `*.log`, and
   `tests/L0/contract/check-no-secrets.py` fails L0 if any of those file types or a
   high-signal secret value is committed. Logs live in CI artifacts
   (`l3-<platform>-<agent>-logs`); do not re-add captured logs here.
   **These values are still in git history.** Owner decision 2026-12-18 (M-03 option A) is to
   rotate/revoke the affected fixture credentials and retain the history, rather than rewrite
   shared history in this window; the residual historical exposure is explicitly accepted. If any
   fixture credential is later found to be trusted by a reachable system, escalate to a coordinated
   `git filter-repo` operation (rewriting shared history is not part of a regular commit).
2. **Verdicts live in the logs, not in the summary.** `run.json` says what ran; the `.log` files
   say what passed. A `GAP` in a log is a fixture defect — it is never evidence of a product pass.
3. **Keep the newest run of each cell.** Older duplicates of the same host can be dropped when a
   newer one carries the same pins; the git history still has them.
4. CI uploads the same artifacts per run (`l3-<platform>-<agent>-logs`), so a run directory here is
   a copy for offline reading, not the only copy.

Current green baselines:

- `l3/20261128T1425Z-matrix-green/` — 8/8 cells (4 platforms × dsh, pi), run 46152522625.
