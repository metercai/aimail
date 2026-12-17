# AIM-CLIENT-001 — Client pull authentication evidence

Date: 2026-12-17
Status: Stage 3 pull authentication implemented. Client Rebind, advanced join verification and public minimization remain.

## Delivered

- SDK request signing for `/api/v1/aimail-client/*`:
  - signs `AIMail-ClientSig-v1` with the client key;
  - covers HTTP method, path, timestamp, nonce, body hash, client ID, membership hash and anchor hash;
  - sends `X-Aimail-Client-Signature`, `X-Aimail-Timestamp`, `X-Aimail-Nonce`;
  - does not send `X-Aimail-Did` / `X-Aimail-Signature` on client pull legs;
  - membership scan is scoped to `(AimailClientId, gateway_url)`.
- Gateway client authentication:
  - only client-key signatures authenticate `/api/v1/aimail-client/*`;
  - loads the client's membership rows from `aimail_client_addresses`;
  - recomputes membership and anchor hashes;
  - rejects stale timestamps, invalid signatures and replayed nonces;
  - inserts `ClientPrincipal` for the three pull handlers.
- Client handlers no longer require an address `ApiKeyRecord` or owner check.
- Address-level APIs and attachment endpoints retain `AIMail-HttpSig-v1` / address DID authentication.
- Matching canonical hash vectors are pinned in both Gateway and SDK.

## Verification

| Component | Command | Result |
|---|---|---|
| Gateway | `cargo test` | 482 lib + health + v4 integration passed |
| SDK Rust | `cargo test -p aimail-store -p aimail-client -p aimail-transport` | passed (transport 110) |
| Python L0 | `PYTHONPATH=$PWD/pysdk python3 -m pytest tests/L0/pysdk -q` | 306 passed |
| TypeScript | `pnpm test` | 62 files, 396 passed, 2 skipped |
| Advanced compile | `cargo check --all-targets` | passed |
| Client pull signature test | SDK | headers include client signature and no address DID |
| Client auth/replay test | Gateway | valid signature accepted; replay returns 409 |

## Remaining

- Client Rebind API and SDK flow.
- Advanced activation join-proof verification.
- Strict `did:key` client ID and retirement of `AIMAIL_AGENT_SYSTEM_ID` fixture bypass.
- Public traceability minimization.
- Client key backup/restore drill and final acceptance matrix.
