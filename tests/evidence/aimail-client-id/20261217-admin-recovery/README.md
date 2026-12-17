# AIM-CLIENT-001 — Administrator lost-key recovery evidence

Date: 2026-12-17
Status: Platform break-glass recovery implemented. Final acceptance and host fixture cleanup remain.

## Delivered

- `POST /api/v1/admin/aimail-client/rebind`
  - authenticated by the existing platform-scope management API key (HMAC);
  - requires old/new client did:key IDs, matching member systems and membership hash, a fresh
    nonce/timestamp, a required reason, and a new-client `AIMail-ClientRebind-v1` proof;
  - deliberately does not require the lost old client key;
  - writes the audit actor as `platform:<key id> reason=<reason>`;
  - reuses the transactional membership move, leaving DIDs, anchors, systems and pending mail
    unchanged.
- Documented in `docs/aimail-client-key-backup.md`.
- Handler test confirms an administrator can recover a single-system client after old-key loss.

## Verification

| Component | Command | Result |
|---|---|---|
| Gateway | `cargo test` | 485 lib + health + v4 integration passed |
| Admin recovery test | included | passed |
| Advanced | `cargo check --all-targets` | passed |

## Remaining

- `AIMAIL_AGENT_SYSTEM_ID` fixture override retirement.
- Final acceptance matrix and full evidence set.
