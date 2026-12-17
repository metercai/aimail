# AIM-CLIENT-001 — Strict client ID evidence

Date: 2026-12-17
Status: Gateway activation requires a `did:key` AimailClientId and client membership proof. SDK fixture override retirement remains.

## Delivered

- Base activation (`/api/v1/activate-address-code` and legacy `/api/v1/activate-address`):
  - require `X-Aimail-Client-Id`;
  - reject non-`did:key` client IDs;
  - require `client_proof_signature`, `client_proof_nonce`, `client_proof_ts`;
  - verify `AIMail-ClientJoin-v1` with the activation code's system ID;
  - consume the client proof nonce before activation.
- Advanced activation:
  - requires a `did:key` client ID;
  - verifies the same client membership proof;
  - consumes the nonce.
- v4 integration test updated to send a real client key proof through the strict activation path.
- L2 lease fixture now creates a real client key via the SDK instead of a synthetic client ID.

## Verification

| Component | Command | Result |
|---|---|---|
| Gateway | `cargo test` | 484 lib + health + v4 integration passed |
| Advanced | `cargo check --all-targets` | passed |
| Python L0 | `PYTHONPATH=$PWD/pysdk python3 -m pytest tests/L0/pysdk -q` | 306 passed |

## Remaining

- Retire `AIMAIL_AGENT_SYSTEM_ID` as a production client-ID override (update local host tests to use managed client identity).
- Client key backup/restore drill and administrator recovery flow.
- Final acceptance matrix.
