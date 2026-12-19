# AIMail did-sdk 0.5 migration

Date: 2026-12-20. This record covers the shared Rust kernel migration and the
EmailBindingVC local/R2 path. Gateway issuance/delivery remains stage 5.

## Dependency

`rust/Cargo.toml` pins `did-sdk` to `v0.5.0` (final tag, commit
`6ee8461`).

## Client identity

- `clients/<AimailClientId>/did/keys/` remains the frozen key layout.
- Each client directory now owns a did-sdk `FileSelfIdentityStateStore` at
  `clients/<AimailClientId>/did/self-identity.json` (plus its lock/meta files).
  The store is created 0600 by did-sdk.
- `SelfIdentityManager::open` is used for client lifecycle. Existing keys are
  not imported implicitly: pre-0.5 client directories without self-identity
  state are not adopted. A missing `did/keys` directory lists as empty.
- Client backup/restore includes the new state file.

## Signing confirmation

did-sdk 0.5 requires an installed `RequestHandler`; absence fails closed with
`ConfirmationUnavailable`. AIMail installs a per-operation policy around each
`sign_with_did` call:

- signer DID, purpose, BLAKE2b-256 message digest, message length and requestor
  must match the operation AIMail is about to perform;
- VP presentment, authorization signing and VC issuance confirmation are denied;
- the handler is replaced by a deny-all policy after the operation.

AIMail never installs `AutoConfirmHandler` in production code.

## EmailBindingVC local store and R2

- Credentials use did-sdk's local file credential store at
  `<address>/did/vc/<vc_hash>.json` (lazy; no VC path does not open the store).
- `AimailDid::store_email_binding_vc` validates type, subject DID and
  `credentialStatus.anchorId`, then stores via did-sdk and returns `vc_hash`.
- `AimailDid::email_binding_vc_state` verifies proof/expiry with did-sdk and
  asks the installed host `CredentialStatusResolver` for anchor status:
  `Missing`, `Valid`, `Expired`, `Revoked`, `Invalid` or `Unknown`.
- R2: when a matching EmailBindingVC exists, mail signing proceeds only for
  `Valid`. `Expired`, `Revoked`, `Invalid` and `Unknown` are refused with a
  `refused` `HostError`; no missing-VC path is blocked.
- A host that has a VC stored must install a status resolver before signing.
  The did-sdk base makes no chain/network call; without a resolver the state is
  `Unknown` and signing fails closed.
- The mail header `vc=chain:<anchor_id>` remains the fact-anchor reference, not
  the VC body.

## Verification

- AIMail Rust workspace: `cargo test --workspace --all-targets` passed; fmt,
  clippy, generated mirrors, conformance vectors and the M1 freeze check passed.
- Native bindings: `aimail-py` and `aimail-node` built; Python and Node core
  smokes passed (ABI 1.28, vector calls and pull smoke).
- The migration adds targeted tests for scoped confirmation, client state /
  legacy-key non-adoption, VC storage layout, proof tampering, expiry,
  revocation and missing-resolver refusal.
- Full validation on the final pin: L0 gate PASS (Rust 601 tests, Python 344
  passed / 3 skipped, TypeScript 460 passed / 2 skipped, both binding smokes,
  generated mirrors, 307 conformance vectors, M1 freeze and contract gates).

## Out of scope

- Gateway EmailBindingVC issuance and binding-response delivery (stage 5).
- AIMail package release/tagging.
