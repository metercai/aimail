# AIM-CLIENT-001 — Client member leave evidence

Date: 2026-12-17
Status: Client-key authenticated member leave endpoint implemented. Host-side local leave update and
platform-admin member removal remain.

## Delivered

- `POST /api/v1/aimail-client/leave`
  - authenticated by the existing client-key middleware;
  - request names `address` and `system_id`;
  - removes only the matching `aimail_client_addresses` row;
  - writes an `aimail_client_leaves` audit row (client id, address, system, actor);
  - leaves address DIDs, anchors, API keys, systems and pending mail untouched;
  - refreshes the client's anchor-witness cache.
- Combined with the activation ownership guard, moving an address now requires:
  1. old client key authenticated leave; then
  2. new client key authenticated activation with a valid activation code.
  An activation code alone cannot overwrite membership.

## Verification

| Component | Command | Result |
|---|---|---|
| Gateway | `cargo test` | 486 lib + health + v4 integration passed |
| Leave handler test | included | member removed, address state preserved |
| Advanced | `cargo check --all-targets` | passed |

## Remaining

- Host SDK local binding update after leave/transfer.
- Platform-admin member removal.
- `AIMAIL_AGENT_SYSTEM_ID` fixture override retirement.
- Final acceptance matrix.
