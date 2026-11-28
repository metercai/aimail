# evidence/ — run artifacts kept as an audit trail

These are outputs of the L2 host matrix (`tests/host-acceptance/v2/run-matrix.sh`) and of the
L3 bootstrap matrix, copied here so a verdict can be re-read without a CI login. They are data,
not code: nothing imports them, and deleting a directory never changes a gate.

## Layout

```
evidence/l2/<UTC timestamp>-<host>-x/     one matrix cell run
    run.json      address, host, sdk_version, gateway_version
    binding.json  sanitsed binding record (api_key / secrets replaced by <redacted>)
    host.log      the host adapter's own log
    *.log         fixture stdout for the stages that ran
evidence/l2/round2-*/                     grouped reruns of a whole round
evidence/l3/<timestamp>-.../              L3 matrix summary + per-cell verdict lines
evidence/bootstrap-matrix/<timestamp>/    prompt-driven SDK bootstrap matrix
```

## Rules

1. **No credentials.** `tests/host-acceptance/v2/lib/evidence.sh` sanitises `binding.json`
   before writing; the one file that slipped through (a `webhook_secret`, 2026-11-23) is
   redacted. Do not paste a raw key here by hand.
2. **Verdicts live in the logs, not in the summary.** `run.json` says what ran; the `.log`
   files say what passed. A `GAP` in a log is a fixture defect — it is never evidence of a
   product pass.
3. **Keep the newest run of each cell.** Older duplicates of the same host can be dropped when
   a newer one carries the same pins; the git history still has them.
4. CI uploads the same artifacts per run (`l3-<platform>-<agent>-logs`), so a run directory
   here is a copy for offline reading, not the only copy.

The current green baselines:

- `l3/20261128T1425Z-matrix-green/` — 8/8 cells (4 platforms × dsh, pi), run 46152522625.
