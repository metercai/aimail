# L3 Windows Hermes/openclaw — historical LLM quota block (HTTP 402), resolved

Runs:
- [49671655309](https://github.com/metercai/aimail/actions/runs/49671655309) (all four platforms):
  Linux amd64/arm64 and macOS passed Hermes+openclaw; Windows failed because the first
  LLM preflight of each host returned HTTP 402.
- [49683444731](https://github.com/metercai/aimail/actions/runs/49683444731) (Windows-only):
  both hosts again failed at the LLM preflight with HTTP 402; no agent turn ran.

The endpoint itself returned `{"error":{"code":"402","message":"Insufficient account balance",
"type":"insufficient_balance"}}`. This is an external quota condition, not a host/SDK finding.
A later direct probe on 2026-12-16 still returned HTTP 402 `Insufficient account balance`; the
condition is unchanged. The Windows cells remain unproven until the LLM account is topped up or a
valid key is provided. Rerun with `cell=windows-amd64`, `agents=hermes openclaw`,
`welcome_timeout=600` after restoring quota.
