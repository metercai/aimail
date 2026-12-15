# AIMail M3 Release Candidates

Status: candidate commits tagged locally as `-rc.1` for evaluation. No final release tag has
been created and no release candidate is signed off.

## Candidate matrix

| Repository | Candidate version | Dependency line | Candidate tag (planned) |
|---|---|---|---|
| did-sdk | 0.3.0 (`8a883b0`) | single base SDK | `v0.3.0-rc.1` |
| chain-sdk | 0.2.0 (`7c5736e`) | did-sdk 0.3.0 / keyvault-core 0.3.0 | `v0.2.0-rc.1` |
| chain-owner | 0.2.0 (`aed61cb`) | chain-sdk 0.2.0 | `v0.2.0-rc.1` |
| aimail-gateway | 1.2.0 (`85de2fa`) | did-sdk 0.3.0 / chain-sdk 0.2.0 / current aimail-protocol | `v1.2.0-rc.1` |
| aimail SDK | pending release review | aimail-protocol / did-sdk 0.3.0 | pending |

The gateway Cargo version is already 1.2.0; `tests/env/pins.env` remains at the published
v1.1.0 assets until the four release assets exist and their sha256 values can be recorded.

## Evidence currently available

- D3/S3: single `DidSdk`, target factories/config, multi-DID/attach/verify, host KeyVault,
  `RequestHandler`, base Python/Node S3 methods.
- M3.0b: chain-owner G8/G9, `AttestedAnchor`, `get_anchor_attested`, typed subject,
  `public_payload`, KeyVault-backed attestation signer.
- Gateway target line: local did-sdk/chain-sdk/aimail-protocol; chain-sdk anchor client;
  activation writes chain-owner; HTTP anchor read with `?nonce=`; DID-Auth-Results and 550 branch.
- V4/V5 probe: `aimail-gateway/tests/v4_gateway_anchor.rs` (real chain-owner, did-sdk key,
  gateway HTTP activation/read, empty M3 DB with `m3.fresh_install=true`). It now also verifies
  the API-access DID created by activation and uses that DID to authenticate a protected
  `/api/v1/whoami` request under fresh-install mode.
- AIMail G8 proof verification: `aimail-protocol::anchor::verify_attested_anchor`,
  `AttestedAnchor`/`AnchorProof`, `HttpDidVerifier` fresh nonce + trust root.
- M3.5 API-access DID: AIMail activation creates and proves a separate api-access DID;
  gateway activation binds it; `AimailKeyVault` supports ApiAccess; transport config auto-injects
  the address signer; gateway auth accepts DID and rejects HMAC when `m3.fresh_install` is on.
- Evidence index: `tests/evidence/l3/m3-sdk-spec-2026-12-15/README.md`.

## Open release blockers

1. V5 still has the legacy API-key/HMAC code and AIMail M2 state paths; fresh-install mode
   rejects HMAC and accepts the new api-access DID, but the legacy code has not been deleted.
2. M3.1b gateway `trusted` integrity recomputation is not implemented.
3. `tests/env/pins.env` cannot be advanced until gateway v1.2.0 release assets are built and
   hashed.
4. Final release tags and owner sign-off have not been produced; the local `-rc.1`
   evaluation tags are on the candidate commits listed above.

## Release steps (after blockers close)

1. Re-run the V1–V6 evidence commands and the gateway V4/V5 probe.
2. Re-tag the candidate commits if any post-candidate fixes are made, then create final
   release tags once the gate and owner sign-off are complete.
3. Build gateway assets for embedded platforms, record sha256 values in `tests/env/pins.env`,
   and run `check-version-consistency.sh`.
4. Obtain owner sign-off for M3.0a; only then publish release tags.
