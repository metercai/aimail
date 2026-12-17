# AIM-CLIENT-001 — Client identity + membership join evidence

Date: 2026-12-17
Status: Stage 3 partial (host identity + client membership join). Pull client signature and Client Rebind remain.

## Delivered

- Host identity (`getAgentSystemId` / `get_agent_system_id`) now returns the client key's `did:key`.
  - The old derivation remains a local, opaque selector for per-profile client-key selection.
  - Client identity cache is keyed by `(AIMAIL_HOME, selector)`.
- Client key selector mapping under `clients/.hosts/<sha256(selector)>`.
- Activation (`bindAddress` / kernel bind):
  - preflights the code to obtain `system_id`;
  - signs `AIMail-ClientJoin-v1` with the client key when the client ID is a `did:key`;
  - sends `client_proof_signature`, `client_proof_ts`, `client_proof_nonce`.
- Gateway activation verifies the client join proof:
  - requires proof for a `did:key` client ID;
  - validates timestamp window, nonce, code hash, address, `did_api`, anchor, system ID;
  - consumes the nonce via `did_nonces`;
  - rejects invalid proofs before claiming the activation code.
- L2/L3 binding checks now require the client ID to be a `did:key`.

## Verification

| Component | Command | Result |
|---|---|---|
| Gateway | `cargo test` | 480 lib + health + v4 integration passed |
| SDK Rust | `cargo test -p aimail-store -p aimail-client -p aimail-transport` | passed |
| Python L0 | `PYTHONPATH=$PWD/pysdk python3 -m pytest tests/L0/pysdk -q` | 306 passed |
| TypeScript | `pnpm test` | 62 files, 396 passed, 2 skipped |
| Advanced compile | `cargo check --all-targets` | passed |
| Identity tests | TS/Python | passed |

## Known intermediate gaps

- `AIMAIL_AGENT_SYSTEM_ID` is still an explicit test/fixture override; when set to a non-DID it
  bypasses client-key proof. It must be retired or made DID/key-backed before final acceptance.
- Gateway still accepts a non-DID `X-Aimail-Client-Id` on activation as the transition path for
  fixtures; final acceptance requires rejecting it.
- Advanced activation does not yet verify the client join proof (it accepts the header and binds
  the membership).
- Client pull still uses address-DID auth; client pull signature (`AIMail-ClientSig-v1`) is not
  implemented yet.
- Client Rebind and public traceability minimization remain.
