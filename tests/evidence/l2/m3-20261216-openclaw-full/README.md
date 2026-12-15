# M3 L2 openclaw full (Q10 single-host full) — PASS

Run: `run-matrix.sh --host openclaw --sdk ts --stages "s1 s2 s3 s4 neg s9"` on
192.168.9.241, with `L2_M3=1`, aimail `58e97d9c`, local M3 gateway `f3484c3`,
chain-owner `d86b567`.

Result: **PASS=19 RED=0 GAP=0 N/A=1 RISK-ACCEPTED=0 VERDICT: PASS**.
Per-host: 19 PASS, 1 N/A (`composed-profile tool-mail rows` — a dsh-only concept).

This closes the previously blocked openclaw full column. The block was a host-timing
artifact, not a product RED: the S3 hook agent run had not completed when the earlier run
was stopped after ~11 minutes. In this rerun the harness waited through `s9_ready` (the S3
hook run completed at ~06:52, ~7 minutes after `journey_end`); S9 mail A/B and the C15
assertion then completed. The openclaw container's healthcheck can read `unhealthy` while
the gateway is in startup/maintenance, but the journey itself completes. The adapter's S9
wait is bounded at 15 minutes for the S3 hook run; do not stop the run before that window.

Evidence: `run.json`, `results.txt`, `host.log`, `phases.txt`, `binding.json`, `audit.log`,
`agentmail.log`. This is the Q10 single-host half of the full matrix; the four-host full
(dsh/pi/hermes/deerflow) is the other half and already passed with Hermes.
