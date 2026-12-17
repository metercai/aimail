# AIM-CLIENT-001 — Phase 1–2 Evidence

Date: 2026-12-17
Status: Phase 1 (Gateway contract/storage rename) and Phase 2 (SDK/host legacy credential cleanup) implemented. Phases 3–6 remain.

## Scope delivered

- Gateway contract renamed to AimailClientId:
  - `X-Agent-System-Id` -> `X-Aimail-Client-Id`
  - `/api/v1/agent-system/*` -> `/api/v1/aimail-client/*`
  - `agent_system_addresses` -> `aimail_client_addresses`
  - `agent_system_id` -> `aimail_client_id`
  - Old aliases removed; no legacy `asid_*` migration.
- Advanced address activation updated to new header/function; system purge removes client membership rows.
- SDK/host legacy credentials removed:
  - Python `AIMAIL_ADMIN_KEY`, `AIMAIL_PRODUCT_CODE`, `AIMAIL_BRIDGE_URL` reads and returned credential fields;
  - Python SDK `compute_api_signature` export;
  - TS `SystemGatewayConfig.admin_key` and legacy webhook fields;
  - legacy config fields stripped on read;
  - L3 agent env no longer receives admin/system credentials;
  - host comments/tests cleaned.
- SDK pull paths/headers updated to the new Gateway contract.

## Verification

| Component | Command | Result |
|---|---|---|
| Gateway | `cd aimail-gateway && cargo test` | 479 lib tests, 1 health test, 1 v4 integration test passed |
| Gateway compile | `cargo check --all-targets` | passed |
| SDK Rust | `cd aimail/rust && cargo test -p aimail-transport -p aimail-client` | 108 + 6 tests passed |
| SDK Rust compile | `cargo check --workspace` | passed |
| Python L0 | `PYTHONPATH=$PWD/pysdk python3 -m pytest tests/L0/pysdk -q` | 306 passed |
| TypeScript | `cd tssdk && pnpm test` | 62 files, 396 passed, 2 skipped |
| TypeScript typecheck | `tsc --noEmit -p tsconfig.json` | passed (subagent run) |
| Advanced | `cd aimail-advanced && cargo check --all-targets` | passed |

Known environment limitation: full SDK Rust workspace `cargo test --workspace` cannot link `aimail-py` in this environment (pyo3/Python shared library symbols unavailable); the SDK crates and FFI compile checks passed and targeted Rust tests passed.

## Remaining acceptance items

- Client key generation/storage at `AIMAIL_HOME/clients/<AgentSystemId>/did/keys/`.
- Client membership join proof and client pull signature.
- Gateway client key authentication; removal of address-DID group authorization.
- Client Rebind endpoint and SDK flow.
- Public traceability minimization (`did/keys` minimal current DTO, chain-owner list restriction, trust-chain tests).
- Final acceptance matrix and completed evidence.
