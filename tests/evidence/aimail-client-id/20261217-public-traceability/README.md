# AIM-CLIENT-001 — Public traceability minimization evidence

Date: 2026-12-17
Status: Public traceability minimization implemented in Gateway and chain-owner.

## Delivered

### Gateway

- `GET /api/v1/did/keys/:address?purpose=key-encryption` now returns a minimal public DTO:
  - only current, non-revoked, non-expired KeyEncryption anchors;
  - fields: `anchor_id`, `anchor_type`, `issuer_did`, `payload_hash`, `revoked`,
    `created_at`, `valid_until`, `subject`, and `public_payload` limited to `did` and `enc_pub_b64`;
  - no `submitter_id`, `delegated_by_did`, or full historical AnchorRecord.
- Production discovery queries chain-owner by subject (`anchor_type=KeyEncryption&subject=<address>`)
  instead of fetching every KeyEncryption anchor for local filtering.
- Public anchor-by-id reads remain available for trust-chain verification.

### chain-owner

- Public `GET /anchors` now requires a `subject` filter, so the full anchor store cannot be enumerated.
- It returns only active anchors (not revoked, not expired); historical/revoked records remain
  readable by anchor id.
- Public list fields are minimized; `submitter_id`/`delegated_by_did` are no longer exposed.
- Added a test proving a subject-less `/anchors` list is rejected.

## Verification

| Component | Command | Result |
|---|---|---|
| Gateway | `cargo test` | 484 lib + health + v4 integration passed |
| Gateway v4 direct chain query | included | passed; production subject query path exercised |
| chain-owner | `cargo test -p centralized-chain-service` | 16 tests passed |
| chain-owner subject filter test | included | passed |

## Remaining

- Strict `did:key` Client ID and retirement of `AIMAIL_AGENT_SYSTEM_ID`.
- Client key backup/restore drill and administrator recovery flow.
- Final acceptance matrix and evidence.
