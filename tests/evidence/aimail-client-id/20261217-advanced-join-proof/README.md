# AIM-CLIENT-001 — Advanced activation join-proof evidence

Date: 2026-12-17
Status: Advanced activation now verifies the client membership join proof. Strict client ID and public minimization remain.

## Delivered

- `ActivateAddressCodeRequest` accepts `did_api`, `anchor_id`, `client_proof_signature`, `client_proof_ts`, `client_proof_nonce`.
- Advanced activation, when the `X-Aimail-Client-Id` is a `did:key`:
  - requires the proof fields;
  - checks the proof timestamp window and nonce length;
  - resolves the activation code's system ID;
  - verifies `AIMail-ClientJoin-v1` with the client key;
  - consumes the nonce before the activation transaction;
  - then runs the existing atomic activation and only then binds membership.
- Non-DID client IDs remain on the transitional fixture path; final acceptance will reject them.

## Verification

| Component | Command | Result |
|---|---|---|
| Advanced compile | `cargo check --all-targets` | passed |
| Gateway compile/test (shared client helper) | `cargo test` | 484 lib + health + v4 integration passed |

## Remaining

- Strict `did:key` client IDs and retirement of `AIMAIL_AGENT_SYSTEM_ID`.
- Public traceability minimization in Gateway and chain-owner.
- Client key backup/restore drill.
- Final acceptance matrix.
