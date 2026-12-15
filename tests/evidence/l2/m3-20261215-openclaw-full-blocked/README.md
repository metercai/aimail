# M3 openclaw full column blocked at S9 — 2026-12-15

This directory records the openclaw full-run failures; it is not a pass.

1. All-five concurrent full (`s1 s2 s3 s4 neg s9`) was stopped after openclaw (`l2oc-4057651`)
   stayed `Up (health: starting)` / unhealthy for over 7 minutes while dsh and pi had completed.
   This is the Q10 openclaw-concurrency limitation.
2. The Q10 single openclaw full run (`--host openclaw --sdk ts --stages "s1 s2 s3 s4 neg s9"`,
   aimail `58e97d9c`, gateway `f3484c3`, chain-owner `d86b567`) reached the host journey and
   completed S3 delivery/ack (audit delivery_id=1, acked=1), then blocked at S9 waiting for the S3
   hook agent run to complete. The container was still `health: starting`; `s9_ready` was never
   written. The gateway log showed `liveness heartbeat delayed: overdue=104933ms`, a reply-watchdog
   warning, and an embedded run still in `attempt-dispatch`; no subsequent `hook agent run
   completed` line appeared. The run was stopped after ~11 minutes rather than left hanging.

`phases.txt` stops at `journey_end`; `container.log` and `audit.log` are retained with the matrix
log. The openclaw quick evidence (`m3-20261215-five-quick/`, PASS=18 with 1 dsh-only N/A) remains
the authoritative green for openclaw S1-S4/neg. No openclaw full row is counted as PASS.
