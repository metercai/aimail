# AIMail M3 Release Candidates

Status: **release candidate; final tags not created and no sign-off.**
The local `-rc.1` tags are evaluation tags only. Several candidate heads have moved after the
`-rc.1` tags; those tags must not be treated as release points.

## Candidate matrix

| Repository | Version | Current head | Existing local tag | Planned final tag |
|---|---|---|---|---|
| did-sdk | 0.3.0 | `8a883b0` | `v0.3.0-rc.1` | `v0.3.0` |
| chain-sdk | 0.2.0 | `7c5736e` | `v0.2.0-rc.1` | `v0.2.0` |
| chain-owner | 0.2.0 | `aed61cb` | `v0.2.0-rc.1` | `v0.2.0` |
| aimail-gateway | 1.2.0 | `38b52f4` | `v1.2.0-rc.1` (older `85de2fa`) | `v1.2.0` |
| AIMail SDK | Python 0.5.0 / npm 0.7.0 (M3 candidate 0.6.0 / 0.8.0) | `e5641543` plus release docs | none for M3 | final SDK tag pending version review |

Dependency line: did-sdk 0.3.0 → chain-sdk 0.2.0 → chain-owner 0.2.0; gateway is 1.2.0.
Development manifests currently use sibling `path` dependencies for did-sdk, chain-sdk and
aimail-protocol. Those are not release pins. The final release commits must pin fixed tags/revisions
and re-run the full verification.

## Evidence currently available

- V1–V6 working-tree evidence and test logs: `tests/evidence/l3/m3-sdk-spec-2026-12-15/`
  (README updated with final run results).
- V4 real chain-owner / gateway / did-sdk smoke: `aimail-gateway/tests/v4_gateway_anchor.rs`.
- M3 L0: Rust/FFI, Python L0, TypeScript vitest/build, gateway full suite, vectors, freeze and
  contract gates as listed in [M3 release notes](aimail-m3-release-notes.md).
- L2/L3: **not run for M3**. See [L2/L3 matrix](aimail-m3-l2l3-matrix.md). Historical M2 L3
  evidence is not M3 evidence.

## Open release blockers

1. L2 five-host quick/full + PI-Desktop and the M3 L2 additions are not run. The current environment
   has no Docker host images, LLM API key, or published M3 gateway/SDK; existing L2/L3 harness paths
   still contain old binding `api_key` probes and must be migrated/rerun once artifacts are published.
2. L3 M3 minimal matrix is not run; requires published M3 gateway/SDK and verifier runners.
3. Final release dependency pins, gateway four-platform assets, and `tests/env/pins.env` are not
   produced. `pins.env` still points at the previous published gateway.
4. AIMail SDK final version/tag decision is pending (candidate Python 0.6.0 / npm 0.8.0).
5. Management-plane system/platform/agent_admin API-key HMAC remains, while agent activation,
   binding, send and pull are DID-only. Owner must confirm this scope interpretation or require a
   separate management-auth change.
6. M3.0a and M3.8 sign-off are not signed. See [sign-off record](aimail-m3-signoff.md).
7. `test_wheel_layout` needs a `maturin`-capable environment for the full L0 result.

## Release steps (after blockers close)

1. Re-run V1–V6 and L0 on the final candidate commits; run L2 quick/full and the minimum L3 matrix.
2. Bump/freeze final SDK versions; update release notes with actual tags/versions.
3. Create final upstream tags in order: did-sdk, chain-sdk, chain-owner, gateway, AIMail SDK;
   pin cross-repo dependencies to those tags/revisions and re-run tests.
4. Build gateway release assets, record their sha256 in `tests/env/pins.env`, and run
   `check-version-consistency.sh`.
5. Obtain owner/architecture sign-off; only then publish the final tags and SDK releases.

Do not create final release tags from this candidate state.
