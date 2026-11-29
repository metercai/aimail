# L2 + L3 timing baseline — new `tests/` layout, no release

Recorded on the machine that runs the local harnesses (64 core / 251 G), against the **published**
gateway `v1.0.21` (rebuilt from the gateway's `main`, `sha256=ad4041e4…`) and the **dev** SDK build
produced by the run itself (`agent-aimail 0.6.1`). Nothing was published: this is a measurement run
after the `tests/` reorganisation (`L0/`, `L2/`, `L3/`, `env/`, `evidence/`).

Environment: see `env.txt` (host CLIs: dsh 0.2.2-rc.5, pi 1.6.1, openclaw 2026.11.5,
hermes v0.20.1; node 24.15.0, pnpm 12.21.0, python 3.11.5).

## Results (`timing.tsv`)

| unit | layer | seconds | verdict | PASS/RED/GAP |
| --- | --- | ---: | --- | --- |
| `run-matrix.sh --host dsh --stages "s1 s2 s3"` | L2 | **73** | PASS | 16/0/0 |
| `run-matrix.sh --host pi --stages "s1 s2 s3"` | L2 | **79** | PASS | 15/0/0 |
| `run-matrix.sh --host openclaw --stages "s1 s2 s3"` | L2 | **94–97** (was 486) | PASS | 15/0/0 |
| `run-matrix.sh --sdk py --host hermes --stages "s1 s2 s3"` | L2 | **109** | PASS | 15/0/0 |
| `run-matrix.sh --sdk py --host deerflow --stages "s1 s2 s3"` | L2 | **129** | PASS | 15/0/0 |
| `L3_PLATFORM=linux-amd64 L3_AGENT=dsh tests/L3/run-l3.sh` | L3 | **463** | PASS | — |
| `L3_PLATFORM=linux-amd64 L3_AGENT=pi tests/L3/run-l3.sh` | L3 | **232** | PASS | — |

L2 total (5 hosts): **876 s → ~485 s** after the openclaw fix below. L2 median host: 96 s.
L3 total (2 linux cells): **695 s** (unchanged; nothing was optimised there yet).

## Where the time goes

- **L2, one host ≈ 75 s** of which ~40 s is the frame (`pnpm build` + `npm pack` of the dev SDK,
  gateway download if not cached, gateway boot, host image start) and the rest the stages.
- **L2 openclaw was 486 s, now 98 s.** The guess in the first pass (a host restart per stage) was
  wrong — there is only one journey per host. Phase marks showed the real cost: the bind turn ran
  until `timeout 420` killed it (**422 s of the 488 s cell**), because `openclaw agent --local` does
  not exit after the tool call. The binding file had appeared at second 32. Turns now run in the
  background and are stopped the moment their effect is observable (`turn_effect_seen ms=32000`),
  with the 420 s budget kept as the upper bound for a turn that produces nothing.
  Lifecycle (`s5`, pause/unbind) uses the same mechanism and went 522 s → **128 s**.

  The second, subtler cost sat in the ack probe: the container polled `pending_deliveries` every 2 s
  to stay alive for the host's ack, but the ack lands in 1–2 s, so it either caught it (4 s) or
  missed the window and burned its whole 240 s budget — same verdict, two very different run times
  (measured 4 s and 240 s on the same tree). It is now a handshake: the host writes
  `/out/inject_done` when its own probe finishes and the container exits then. Five consecutive
  runs: 95/94/97/96/95 s.

  One residual is **not** the harness: in roughly one run in four the model does not dispatch the
  bind at all, so S1 is RED (266 s, and the same failure took ~1260 s before, when each attempt
  waited out its full budget). That is model nondeterminism, recorded honestly as RED.
  Residual split at 98 s: 22 s plugin install, ~33 s bind turn, ~22 s gateway cold start, ~20 s
  frame/assertions.
- **L3 dsh = 463 s**, of which **238 s is LLM time** (`llmMs: 237810` from the cell's own evidence):
  the turn itself dominates, not the harness. Frame (gateway fetch+verify+boot, env prepare, host
  boot) is ~60 s; the rest is turn wait and the post-turn assertions.
- **L3 pi = 232 s** — half of dsh, because pi's turn is shorter (no llmMs counter, but the same
  phases run).
- So: L2 is cheap per host and dominated by one host; L3 is dominated by model turn latency, which
  the harness cannot compress — only the frame (~60 s) can be.

## What this run needed beyond a clean checkout

Two defects surfaced by running locally after the reorganisation; both fixed in the same series:

1. **The SMTP sink was missing for L2.** `gw.sh` started `tests/L2/hosts/fixture/smtp_sink.py`,
   which had been deleted with the pre-v2 tree (the path rewrite only moved the reference). The sink
   died instantly, so every `/apply` became `GAP: stage=inbox` while the gateway logged
   `SMTP delivery failed … Connection refused`. Fixed by moving the one sink to
   `tests/env/lib/smtp_sink.py` and pointing both layers at it (commit `48ee7521`).
2. **The L3 pi integrity tripwire read the previous run's transcripts.** It scanned the newest
   three session files, which on a machine that has run the cell before are old sessions quoting
   harness paths → every re-run reported `INVALID cell`. Now it only scans sessions written after
   this run started (`_RUN_SINCE`).

Also required for a repeatable local L3: **a clean host**. A leftover global `agent-aimail`
(`npm ls -g`) fails `tests/env/verify.sh` by design — the first pi attempt stopped there
(`✗ tssdk present: agent-aimail@0.6.1`). `npm uninstall -g agent-aimail` clears it.

## Reproduce

```bash
set -a; . ~/.hermes/profiles/verifier/.env; set +a
export LLM_API_KEY="$XIAOMI_API_KEY" LLM_BASE_URL=… LLM_MODEL=mimo-v2.6-flash

# L2, per host (timed with `time`)
bash tests/L2/hosts/run-matrix.sh --host dsh --stages "s1 s2 s3"
bash tests/L2/hosts/run-matrix.sh --sdk py --host hermes --stages "s1 s2 s3"

# L3, per cell
L3_PLATFORM=linux-amd64 L3_AGENT=dsh AIMAIL_REPO=$PWD bash tests/L3/run-l3.sh
```

Nothing here publishes: L2 builds a dev tarball from the worktree and L3 installs the **published**
SDK from npm into the host itself.
