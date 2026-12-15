# M3 dsh S9 rerun after phases fix — 2026-12-15

Run: `run-matrix.sh --host dsh --sdk ts --stages "s1 s2 s3 s4 neg s9"` with `L2_M3=1`,
`L2_SLOT_SECOND=1`, aimail `b5e7fd12`, local M3 gateway `f3484c3`, chain-owner `d86b567`.

Result: `PASS=21 RED=0 GAP=0 N/A=0 VERDICT: PASS`.

The phase-markers append is now clean (six `phase=s9` entries; no `Permission denied` lines). The
second real process signed with the host DID via a safe `/root/.aimail` copy and got 409; the host
kept receiving and acking mail. This confirms the fixture-permission fix; it is one-host S9 evidence,
not a full matrix.
