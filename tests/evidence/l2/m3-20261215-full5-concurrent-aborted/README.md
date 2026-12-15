# M3 five-host concurrent full — aborted at openclaw (Q10 trigger) — 2026-12-15

This is failure evidence, not a verdict. The all-five concurrent full (`s1 s2 s3 s4 neg s9`,
aimail `58e97d9c`, gateway `f3484c3`, chain-owner `d86b567`) was stopped because openclaw stayed
unhealthy (`l2oc-4057651`) after dsh and pi had completed; openclaw had only `run.json`. The
remaining hosts had not started. Q10's four-host + openclaw-single split was then used; see
`m3-20261215-full4-q10/` and `m3-20261215-openclaw-full-blocked/`.
