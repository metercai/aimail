# M3.0a spec-freeze evidence (2026-12-15)

Scope: did-sdk 0.3.0, chain-sdk v0.2.0, chain-owner v0.2.0. This directory records the
V1–V6 validation evidence for the published M3.8 release. The evidence is complete; the final
owner M3.0a/M3.8 sign-off remains pending (see `docs/aimail-m3-signoff.md`).

## V1 dependency/version

- chain-sdk package version: 0.2.0; chain-owner workspace version: 0.2.0; did-sdk: 0.3.0.
- `cargo tree -d` shows no root-level duplicate `did-sdk` or `keyvault-core` in chain-sdk,
  chain-owner or the AIMail Rust workspace.
- chain-owner crates/services have no direct `did-sdk` / `keyvault-core` dependency; they use
  chain-sdk re-exports.
- chain-sdk re-exports `did_sdk` and `keyvault_core`.
- The chain-sdk Chain backend and chain-owner Chain POC path were removed for M3; only Mock/Centralized remain (Chain is M4).

## V2 wire fixtures

Canonical fixtures live in `chain-sdk/tests/fixtures/m3/`:

- `anchor_type_key_encryption.json`
- `anchor_subject_email.json`
- `anchor_subject_domain.json`
- `anchor_record.json`
- `attested_anchor.json`
- `attested_anchor_input.txt`

`chain-sdk` `tests/m3_wire_fixtures.rs` and `chain-owner-sdk` `tests/m3_wire_fixtures.rs`
both parse the same files (the latter via the sibling chain-sdk repo). API compile coverage
is in `scoped_create_options_are_api_compilable`.

## V3 security negatives

Covered by existing chain-owner tests: G9 domain/scope checks, issuer permission checks,
G8 nonce/tamper/signature verification, and payload/public_payload handling. The G8
attestation test verifies the canonical `AnchorAttestation-v1` input and rejects missing
nonce. Additional endpoint-level nonce replay coverage remains an M3.0b review item.

## V4 cross-repository path

V4 working-tree probe is now available at `aimail-gateway/tests/v4_gateway_anchor.rs`:

- a did-sdk user key creates a did:key;
- the gateway's real `[chain_anchor]` config path builds the chain-sdk anchor client;
- the client creates an EmailBinding anchor in a live centralized chain-owner service,
  reads it back, and fetches/verifies the chain-owner attestation against the pinned trust root.

Run: `cd aimail-gateway && cargo test --test v4_gateway_anchor`.

The probe also builds the gateway HTTP router over an empty M3 database
(`m3.fresh_install = true`), requests `/api/v1/did/anchor/<id>?nonce=...`, and confirms that
the response is the chain-owner `AttestedAnchor` while local `did_anchors` stays empty. The
same probe POSTs a did-sdk signed bind proof to `/api/v1/activate-address-code` and confirms
the new address's anchor is created in chain-owner, not in the local M2 table. The base gateway
now mounts that SDK-facing activation route (legacy `/activate-address` stays as an alias).

The AIMail SDK side now has G8 proof verification: `AttestedAnchor`/`AnchorProof` in
`aimail-types`, `verify_attested_anchor` in `aimail-protocol`, and nonce/trust-root wiring in
`HttpDidVerifier` (`ServiceConfig.attestation_trust_root`). The V4 probe feeds the real
chain-owner response through `aimail_protocol::anchor::verify_attested_anchor` as well, so the
evidence covers the SDK verification entry rather than only chain-sdk's verifier.

M3.5 API-access DID is now carried end to end: AIMail activation creates a separate
`api-access` DID, gateway activation binds it with purpose `api-access`, the transport config
auto-injects an `AimailDid` request signer from the address binding, and the gateway auth layer
accepts those signatures while rejecting HMAC in `m3.fresh_install` mode.

## V5 fresh install

The chain-sdk/chain-owner M3 trees have no Chain backend and no M1/M2 state migration path.
Gateway has `[m3] fresh_install = true`, which requires `[chain_anchor] enabled` and disables
local `did_anchors` fallback. The V4 probe starts the gateway HTTP router on an empty database
and proves the public anchor read uses chain-owner, not a local M2 row. Agent activation,
binding, send and pull are DID-only; the agent API-key/HMAC paths are rejected in fresh-install
mode. The management-plane system/platform/agent_admin API-key HMAC remains as an independent
management authentication surface (owner confirmed 2026-12-15); it is not used by agent SDK
paths.

## V6 D3/S3

Implemented on the current working trees:

- single non-generic `DidSdk`; no Client/Server, did-sdk-client/server artifacts, mode switch,
  Centralized backend or built-in did:web;
- multi-DID local index, explicit signer, attach existing KeyVault key, host KeyVault injection,
  DID-level sign/verify, user-confirmation handler, VC/VP verification, DidResolver extension;
- chain-sdk service superset with its own did:web resolver and participant/service signing;
- AIMail user-side crates use did-sdk crypto; AIMail address FileKeystore implements host
  KeyVault and send/activation signing goes through `sign_with_did`;
- base Python/Node bindings expose the S3 local DID APIs.

## Final verification (final M3.8 release, 2026-12-15/16)

- did-sdk `cargo test --locked --all-features`: 70 passed.
- chain-sdk `cargo test --locked --all-features`: 134 passed.
- chain-owner `cargo test --locked --all-features`: 71 passed.
- AIMail Rust (native exclusions): 489 passed; PyO3 tests 2 passed; vectors 307 cases; freeze
  and gen checks PASS.
- aimail-gateway `cargo test --locked --all-features`: **480 passed**, including
  `tests/v4_gateway_anchor.rs` (real chain-owner, DID bind, public anchor read,
  attestation verification).
- Python L0: 303 passed, including the wheel-layout tests after installing `maturin`.
- TypeScript SDK: `tsc --noEmit` PASS; 61 files / **394 passed** / 2 skipped (L0 per-file process
  isolation); `pnpm run build` PASS.
- Release gate: final aimail gate/sdk-gates PASS at release commit `67c015aa`; the published
  gateway v1.2.0 assets match `tests/env/pins.env`.
- V1: no duplicate top-level did-sdk/keyvault-core; chain-owner service and SDK consume both only
  through chain-sdk; gateway/chain-sdk/chain-owner version matrix is 0.3.0 / 0.2.0 / 0.2.0.
- V2/V3: M3 wire fixtures, G8 nonce/tamper/signer checks, G9 domain/scope/permission checks pass
  in the full dependency-repo runs above.
- V5: agent activation/binding no longer issues or consumes agent API keys; fresh-install mode
  rejects HMAC and reads anchor authority only through chain-owner. Management-plane
  system/platform/agent_admin API-key HMAC is still present as an independent management
  authentication surface; owner confirmed this scope on 2026-12-15; it is not used by agent SDK paths.
- V6: single non-generic DidSdk, host KeyVault, multi-DID, VC/VP, chain-sdk did:web superset and
  no direct keyvault-core dependency in AIMail user crates are covered by the dependency runs.

## Release state and gate status

- Published: gateway `v1.2.0` (four platform assets, sha256 pinned), Python SDK `0.6.0`
  (`pysdk-v0.6.0`), npm `0.8.0`, PI-Desktop plugin `0.3.0`, plus upstream tags did-sdk `v0.3.0`,
  chain-sdk `v0.2.0`, chain-owner `v0.2.0`.
- L2: five-host quick PASS, four-host full PASS (Q10), dsh S9 DID PASS; openclaw full/S9 remains
  host-blocked (not counted). PI-Desktop plugin gate PASS with bundled native addon.
- L3: owner-approved 4-platform × dsh/pi = **8/8 cells PASS** on GitHub runners against the
  published gateway/SDK; evidence `tests/evidence/l3/m3-20261216/`. Full-matrix attempts exposed
  harness-only cleanup/C0/lock/timeout issues, fixed before the final cells; no product code
  changes were needed for L3.
- V1–V4 and V6 have runnable evidence; V5 is satisfied for the agent path, with the management
  API-key HMAC retained by owner decision. **The final M3.0a/M3.8 signature is not yet recorded**
  and the final M3 repository tags have not been created. See `docs/aimail-m3-signoff.md`. Do not
  treat the evidence index as an owner signature.
