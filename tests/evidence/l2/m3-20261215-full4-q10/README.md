# M3 L2 four-host full matrix (Q10 split) — 2026-12-15

Run: `run-matrix.sh --host "dsh pi hermes deerflow" --sdk all --stages "s1 s2 s3 s4 neg s9"`
with `L2_M3=1`, aimail `58e97d9c`, local M3 gateway `f3484c3`, chain-owner `d86b567`.

Result: `PASS=75 RED=0 GAP=0 N/A=3 VERDICT: PASS`.
Per host: dsh 20, pi 18, hermes 18, deerflow 19; the 3 N/A are the dsh-only composed-profile rows.

This is the Q10 four-host half of the M3 full matrix. A preceding all-five concurrent full run
(dsh/pi/openclaw + hermes/deerflow) was stopped because openclaw remained unhealthy; that is why
the Q10 split was used. The openclaw full single run is recorded separately as blocked at S9.
The five-host quick evidence remains authoritative for openclaw S1-S4/neg.
