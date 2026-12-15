# M3 dsh S9 single-slot check with DID second client — 2026-12-15

Run: `run-matrix.sh --host dsh --sdk ts --stages "s1 s2 s3 s4 neg s9"` on aimail baseline `91916c7b` + M3 L2 overlay (now `0681417d`), with `L2_M3=1`,
`L2_SLOT_SECOND=1`, local M3 gateway `f3484c3`, chain-owner `d86b567`.

Result: `PASS=21 RED=0 GAP=0 N/A=0 VERDICT: PASS`.

The second client was a real second process signing with the host's DID via a safe copy of
`/root/.aimail` (not the management key); the gateway returned 409 while the host kept receiving
and acking mail. The `phases.txt` append emitted permission warnings because the host driver had
created the file as root; it did not affect the verdict, and the parent-side write was made
tolerant in `slot.sh` after this run. A rerun to confirm the fix passed: see `m3-20261215-dsh-s9-rerun/`.

This is one-host S9 evidence, not a five-host full matrix.
