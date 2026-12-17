# AIM-CLIENT-001 — Address ownership guard evidence

Date: 2026-12-17
Status: Address activation cannot silently transfer a member to another client. Explicit leave/join
transfer remains unimplemented.

## Delivered

- Base activation (`/api/v1/activate-address-code`, legacy `/api/v1/activate-address`) and advanced
  activation now check the existing `aimail_client_addresses` owner before consuming the activation
  code.
- If the address already belongs to another client, activation returns `409
  address_owned_by_another_client`.
- Same-client re-activation (key rotation) remains allowed.
- The activation code remains unconsumed on the ownership conflict.
- Explicit address transfer still requires old-client leave/migration and new-client join proofs;
  that separate flow is not yet implemented.

## Verification

| Component | Command | Result |
|---|---|---|
| Gateway | `cargo test` | 485 lib + health + v4 integration passed |
| v4 address-ownership test | included | second client gets 409, membership unchanged |
| Advanced | `cargo check --all-targets` | passed |

## Remaining

- Explicit address leave/transfer flow.
- `AIMAIL_AGENT_SYSTEM_ID` fixture override retirement.
- Final acceptance matrix and complete evidence set.
