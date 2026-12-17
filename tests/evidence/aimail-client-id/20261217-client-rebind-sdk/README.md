# AIM-CLIENT-001 — SDK Client Rebind evidence

Date: 2026-12-17
Status: Host SDK Client Rebind flow implemented for single-system clients. Multi-system approval remains a platform-operator path.

## Delivered

- Client store additions:
  - `create_client_identity` (new key without switching pointers);
  - `activate_client_identity` (selector/current pointer update);
  - `current_client_identity_for` (read-only selector lookup);
  - `client_memberships` and `membership_hash`;
  - `AIMail-ClientRebind-v1` preimage/proof;
  - client key removal for failed attempts.
- Kernel Client Rebind:
  - resolves the old client from the host selector;
  - reads local members for the target gateway;
  - refuses multi-system clients and clients with members on another gateway;
  - generates a new client key;
  - signs old/new `AIMail-ClientRebind-v1` proofs;
  - sends the request with old client auth;
  - on success updates local `agent_system_id` fields and the selector pointer.
- FFI/python/node:
  - `rebind_client` / `rebindClient`;
  - Python and TypeScript host wrappers reset the identity cache after success.
- Kernel flow test:
  - a loopback gateway returns 200;
  - local binding moves to the new client ID;
  - selector points at the new key;
  - old key directory remains available.

## Verification

| Component | Command | Result |
|---|---|---|
| SDK Rust | `cargo test -p aimail-store -p aimail-client -p aimail-transport` | store 80, client 6, transport 110 passed |
| Gateway | `cargo test` | 484 lib + health + v4 integration passed |
| Python L0 | `PYTHONPATH=$PWD/pysdk python3 -m pytest tests/L0/pysdk -q` | 306 passed |
| TypeScript | `pnpm test` | 62 files, 396 passed, 2 skipped |
| TypeScript typecheck | `tsc --noEmit -p tsconfig.json` | passed |
| Python FFI | `rebind_client` export | present |

## Remaining

- Advanced activation join-proof verification.
- Strict `did:key` client ID and retirement of `AIMAIL_AGENT_SYSTEM_ID`.
- Public traceability minimization.
- Client key backup/restore drill and final acceptance matrix.
