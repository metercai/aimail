# AIM-CLIENT-001 — SDK leave flow and administrator member removal evidence

Date: 2026-12-17
Status: Host-side leave and platform-admin member removal implemented.

## Delivered

- Kernel `client_leave`:
  - resolves the old client from the selector;
  - verifies the local member and sends the client-signed leave request;
  - on success clears `agent_system_id` in the matching local binding;
  - keeps the binding file, address DID, API DID, anchor and mail data.
- Python/Node FFI and host wrappers:
  - `leave_client_member` / `leaveClientMember`.
- Gateway platform-admin removal:
  - `POST /api/v1/admin/aimail-client/remove`;
  - requires a platform-scope management key and a required reason;
  - removes only the matching membership row and audits actor/reason.
- Address transfer is therefore an explicit two-step operation: old-client leave, then new-client
  activation with an address authorization code.

## Verification

| Component | Command | Result |
|---|---|---|
| Gateway | `cargo test` | 486 lib + health + v4 integration passed |
| SDK Kernel leave test | `cargo test -p aimail-client client_leave` | passed |
| Python L0 | 306 passed |
| TypeScript | 62 files, 396 passed, 2 skipped |
| TS typecheck | passed |
| Advanced | `cargo check --all-targets` | passed |

## Remaining

- `AIMAIL_AGENT_SYSTEM_ID` fixture override retirement.
- Final acceptance matrix and complete evidence set.
