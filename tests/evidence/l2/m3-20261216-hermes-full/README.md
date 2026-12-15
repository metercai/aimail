# M3 L2 Hermes full (standalone full) — PASS

Run: `run-matrix.sh --host hermes --sdk py --stages "s1 s2 s3 s4 neg s9"` on
192.168.9.241, with `L2_M3=1`, aimail `58e97d9c`, local M3 gateway `f3484c3`,
chain-owner `d86b567`.

Result: **PASS=18 RED=0 GAP=0 N/A=1 RISK-ACCEPTED=0 VERDICT: PASS**.
Per-host: 18 PASS, 1 N/A (`composed-profile tool-mail rows` — a dsh-only concept).

The four-host full run (`m3-20261215-full4-q10/`) already contained Hermes; this standalone
run makes the Hermes full cell explicit in the L2 matrix. Evidence: `run.json`,
`results.txt`, `host.log`, `phases.txt`, `binding.json`, `audit.log`, `agentmail.log`.
