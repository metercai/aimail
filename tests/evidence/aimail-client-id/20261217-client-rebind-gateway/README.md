# AIM-CLIENT-001 — Gateway Client Rebind evidence

Date: 2026-12-17
Status: Gateway Client Rebind implemented; SDK Rebind flow remains.

## Delivered

- `POST /api/v1/aimail-client/rebind` (client-key authenticated).
- Request fields:
  - old/new client IDs;
  - sorted `system_ids`;
  - membership hash;
  - client rebind nonce/timestamp;
  - old and new client key proofs over `AIMail-ClientRebind-v1`.
- Gateway checks:
  - old client is authenticated by the client middleware;
  - old membership and `system_ids` still match;
  - old and new client key proofs verify;
  - new client has no existing members;
  - body nonce is single-use.
- Transactional DB update:
  - moves only `aimail_client_addresses.aimail_client_id`;
  - leaves address DIDs, anchors, systems and pending deliveries untouched;
  - rejects a changed membership or an existing new client;
  - writes an `aimail_client_rebinds` audit row.
- D4 platform approval:
  - multi-system Rebind requires a platform-admin API key HMAC approval over the exact request bytes;
  - missing approval is refused with 403.
- Single-system and multi-system tests, plus platform approval HMAC verification test.

## Verification

| Component | Command | Result |
|---|---|---|
| Gateway | `cargo test` | 484 lib + health + v4 integration passed |
| Rebind single-system | handler test | rows moved, old client empty, new client has members |
| Multi-system without approval | handler test | 403 platform approval required |
| Platform approval | auth test | platform-scope API key accepted |

One unrelated storage test (`rename_agent_address_migrates_all_references`) showed a one-off parallel
UNIQUE constraint failure and passed on immediate retry and on the full rerun.

## Remaining

- SDK/kernel Client Rebind flow (new key generation, old/new proofs, local binding update).
- Advanced activation join-proof verification.
- Strict `did:key` client ID and retirement of the `AIMAIL_AGENT_SYSTEM_ID` fixture bypass.
- Public traceability minimization.
- Client key backup/restore drill and final acceptance matrix.
