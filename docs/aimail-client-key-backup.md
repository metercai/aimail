# AIMail Client Key Backup and Restore

This is an operator procedure, not a host-plugin API. Host plugins must use the constrained
signing interfaces and must not expose a private-key export path.

## What is backed up

- `AIMAIL_HOME/clients/<AimailClientId>/did/keys/`
- local selector pointers that name this client (`clients/.hosts/...`)
- the current pointer when it names this client

Address DIDs (`did_mail`, `did_api`, KeyEncryption) are separate files and must be backed up
independently. They are not included in a client-key backup.

## Tool

The offline tool is built from the SDK repository:

```sh
cd rust
cargo build -p aimail-store --bin aimail-client-backup
```

The passphrase is read only from `AIMAIL_CLIENT_BACKUP_PASSWORD`, never from argv:

```sh
export AIMAIL_CLIENT_BACKUP_PASSWORD='use a long independent passphrase'
../rust/target/debug/aimail-client-backup backup \
  --home "$AIMAIL_HOME" --client "$CLIENT_ID" --out /offline/client.backup

../rust/target/debug/aimail-client-backup restore \
  --home "$AIMAIL_HOME" --in /offline/client.backup
```

The backup file is written with mode `0600`. It uses Argon2id key derivation and
XChaCha20-Poly1305 authenticated encryption. A restore journal is not created in plaintext.

## Restore rules

- The backup must reproduce the original client `did:key` (the canonical ID is the bare multibase form; `did:key:` is reconstructed for verification); a different key is rejected.
- An existing `clients/<AimailClientId>/did/keys/` directory is not overwritten.
- The restored selector/current pointers are written only when absent.
- A restore does not create a new client identity and does not touch address DIDs, anchors, system
  memberships, or pending mail.
- If the old client key is irrecoverable, use the platform-approved Client Rebind / administrator
  recovery path; do not invent a new identity and silently replace the old one.

## Operational guidance

- Keep the backup medium offline or in a separate access domain.
- Use a separate encryption passphrase from the host login credential.
- Do not copy one client key between two live hosts.
- Keep old address DIDs only for historical verification/decryption, marked separately from active
  keys.
- Perform periodic restore drills and record the client DID, backup timestamp, and outcome; never
  record the passphrase or seed.

## Lost key: administrator break-glass

If the old client key is gone and no backup is available, a platform administrator can force a
rebind after approving the replacement key:

```text
POST /api/v1/admin/aimail-client/rebind
```

- Authenticated with a platform-scope Gateway management API key (HMAC `X-Api-*` headers).
- The request carries old/new client IDs, `system_ids`, `membership_hash`, a fresh nonce/timestamp,
  the new client key's `AIMail-ClientRebind-v1` proof, and a required `reason`.
- The old client key signature is not required for this recovery path; the platform key is the
  approval. The audit row records `platform:<key id> reason=<reason>`.
- The same transactional checks apply: membership hash and system IDs must still match, the new
  client must have no existing members, and address DIDs/anchors/systems stay unchanged.

The ordinary `/api/v1/aimail-client/rebind` path still requires old and new client proofs.
