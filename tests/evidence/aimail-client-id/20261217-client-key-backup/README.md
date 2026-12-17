# AIM-CLIENT-001 — Client key encrypted backup/restore evidence

Date: 2026-12-17
Status: Encrypted client-key backup and restore tool implemented and drilled.

## Delivered

- New `aimail-store::client_backup` library:
  - Argon2id passphrase KDF;
  - XChaCha20-Poly1305 encryption with random salt/nonce;
  - encrypted bundle includes the client key files, selector pointers that name this client, and the
    current pointer when it names the client;
  - restore refuses an existing client key directory, verifies the reconstructed key reproduces the
    original `did:key`, and refuses an unmatched or tampered backup.
- New operator binary:
  - `aimail-store --bin aimail-client-backup backup --home ... --client ... --out ...`
  - `restore --home ... --in ...`
  - Passphrase is read from `AIMAIL_CLIENT_BACKUP_PASSWORD`, not argv;
  - backup file is written with mode `0600`.
- This is intentionally not exposed through the SDK FFI; host plugins do not get a private-key
  export path.
- Operator documentation added: `docs/aimail-client-key-backup.md`.

## Drill

A temporary AIMAIL_HOME was created, a client key generated, and an encrypted backup written.
The `clients/` tree was deleted and restored from the backup. The restored client identity matched
the original `did:key`; the backup file was mode `0600`.

```text
client=did:key:z6M...
{"status":"backed_up","client_id":"did:key:z6M...","bytes":988}
-rw------- ... client.backup
{"status":"restored","client_id":"did:key:z6M..."}
IDENTITY_RESTORED
```

## Tests

| Component | Command | Result |
|---|---|---|
| Backup/restore library tests | `cargo test -p aimail-store client_backup` | 3 passed |
| Full aimail-store | `cargo test -p aimail-store` | 83 passed |
| SDK workspace compile | `cargo check --workspace` | passed |

Covered: same-DID round trip, selector restoration, wrong password, existing target refusal, and
ciphertext tamper refusal.

## Remaining

- Lost-key administrator recovery path (break-glass) is not yet implemented.
- `AIMAIL_AGENT_SYSTEM_ID` fixture override retirement remains.
- Final acceptance matrix.
