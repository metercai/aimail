# AIM-CLIENT-001 v1.3 — Final acceptance evidence

Date: 2026-12-17
Status: v1.3 product decisions implemented and verified; residual follow-ups are listed below.

## v1.3 decisions

- **Address transfer:** a valid one-time address activation code is the transfer authorization.
  Gateway activation may overwrite the address membership when the new client proves its own
  client key; the old client must not leave first. Every owner change writes an
  `aimail_client_transfers` audit row. Client leave remains available as a voluntary exit.
- **Client ID representation:** `AimailClientId` is always an Ed25519 `did:key`; `did:key:` is the
  implicit default method prefix and is omitted from the canonical value. Gateway storage, HTTP
  header, signatures, local client directory, selector pointers and backup IDs use the bare
  multibase form (`z6Mk...`). Existing fully-qualified input is normalized at boundaries.
- **Host client-control APIs:** Rebind/leave host wrappers live in dedicated
  `tssdk/.../src/com/client-control.ts` and `pysdk/aimail/com/client_control.py` modules. The kernel
  remains the protocol authority; selector resolution and cache invalidation stay in the shared SDK
  layer. The core-boundary baseline was deliberately refreshed; the final group sizes are recorded
  below.

## Test commands and results

| Area | Command | Result |
|---|---|---|
| Gateway | `cd aimail-gateway && cargo test` | 487 lib + health + v4 integration passed |
| SDK Rust | `cd aimail/rust && cargo test -p aimail-store -p aimail-client -p aimail-transport` | store 83, client 7, transport 110, http 6 passed |
| SDK compile | `cargo check --workspace` | passed |
| Python L0 | `PYTHONPATH=$PWD/pysdk python3 -m pytest tests/L0/pysdk -q` | 306 passed |
| TypeScript | `cd tssdk && pnpm test` | 62 files, 396 passed, 2 skipped |
| TypeScript typecheck | `tsc --noEmit -p tsconfig.json` | passed |
| chain-owner | `cargo test -p centralized-chain-service` | 16 passed |
| Advanced targeted | `cargo test purge_system_cascades_boards_and_system_rows` | passed |
| Advanced compile | `cargo check --all-targets` | passed |
| Backup tests | `cargo test -p aimail-store client_backup` | 3 passed |
| Encrypted restore drill | CLI backup → delete clients → restore | same bare client ID restored; backup mode 0600 |
| Static carrier | `check-carrier.py` | PASS |
| Static legacy push | `check-legacy-push-scope.py` | clean |
| Static zero-bridge | `check-zero-bridge.py .` | clean |
| Static ownership | `check-file-ownership.py .` | clean |
| Static contract | `check-contract-single-source.py` | PASS |
| Core boundary | `check-core-boundary.py` | PASS; baseline updated to py-core 5774, ts-core 7420, ts-runtime 207, ts-hosts 4636 |

Known environment limitation: the full Advanced suite has 9 pre-existing machine-code tests that
require `/etc/machine-id`; they fail on this macOS host. The targeted purge test passes.

## Requirement matrix

| ID | Acceptance | Evidence |
|---|---|---|
| C-01 | AimailClientId is a did:key | Bare multibase canonical value; generation, signing and verification tests; v4 strict activation |
| C-02 | Client key path | `clients/<bare-id>/did/keys/`; client key tests; backup/restore drill |
| C-03 | Address DID independent | Rebind updates only membership; activation transfer does not delete DID/anchor; Rebind tests |
| C-04 | Member join needs client proof | v4 missing-proof 400; activation transfer requires new client key proof; join preimage tests |
| C-05 | system_id from activation code, multi-system members | activation code lookup; multi-system client auth test; Rebind multi-system test |
| C-06 | Client pull with client key, not address did_api | client auth test; SDK client signature test; client middleware requires client proof |
| C-07 | membership/anchor integrity | pinned membership/anchor hashes in gateway + SDK; client auth replay test; signed request includes both |
| C-08 | Client Rebind | single-system move test; multi-system platform-approval test; admin lost-key recovery test |
| C-09 | Key recovery | encrypted backup/restore drill; same DID restored |
| C-10 | Legacy credential cleanup | Python/TS L0 suites; static gates; config migration tests |
| C-11 | Gateway contract naming | contract tests and v4/client endpoint tests |
| C-12 | Multi-GatewaySystemId | multi-system membership hash/auth test; multi-system Rebind test; purge cleanup test |
| C-13 | System lifecycle cleanup | Advanced purge test asserts membership rows removed |
| C-14 | Public traceability | minimal active KeyEncryption DTO; subject-scoped active chain-owner listing; v4 and chain-owner tests |
| C-15 | Private key storage/backup | client key tests; backup CLI; restore drill; docs/aimail-client-key-backup.md |
| C-16 | Authorization/audit | purpose isolation; strict client proof; platform approval; `aimail_client_transfers`/`aimail_client_leaves`/`aimail_client_rebinds` audit rows; no seed in audit/log output |

## Residual follow-ups

- `AIMAIL_AGENT_SYSTEM_ID` remains a host-test fixture seam; Gateway strict client-ID validation
  rejects non-client values on activation and client pull, but the seam is not removed from local
  host tests/L2 harness.
- There is no separate client-status table; a client with no members is rejected as unbound, and
  Rebind/leave/activation-transfer remove or replace membership.
- After an activation transfer, the old host's local binding can remain stale until it is updated or
  leaves; its client-signed pulls fail against the new membership. There is no push notification of
  the transfer.
- L2/L3 remote suites were not rerun in this environment.
- Earlier evidence directories under `tests/evidence/aimail-client-id/` predate v1.3's bare client-ID
  representation and activation-authoritative transfer decision.
