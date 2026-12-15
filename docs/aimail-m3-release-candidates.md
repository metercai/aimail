# AIMail M3 Release Candidates

Status: **release candidate; final tags not created and no sign-off.**
The local `-rc.1` tags are evaluation tags only. Several candidate heads have moved after the
`-rc.1` tags; those tags must not be treated as release points.

## Candidate matrix

| Repository | Version | Current head | Existing local tag | Planned final tag |
|---|---|---|---|---|
| did-sdk | 0.3.0 | `8a883b0` | `v0.3.0-rc.1` | `v0.3.0` |
| chain-sdk | 0.2.0 | `7c5736e` | `v0.2.0-rc.1` | `v0.2.0` |
| chain-owner | 0.2.0 | `d86b567` | `v0.2.0-rc.1` (older) | `v0.2.0` |
| aimail-gateway | 1.2.0 | `f3484c3` | `v1.2.0-rc.1` (older `85de2fa`) | `v1.2.0` |
| AIMail SDK | Python 0.6.0 / npm 0.8.0 | `f848c38d` | none for M3 | final SDK tag at publish |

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
- M3 L2 five-host quick: **PASS=89 RED=0 GAP=0 N/A=4** on 192.168.9.241 with local gateway
  `local-m3-f3484c3`, real chain-owner and DomainControl TXT. Evidence:
  `tests/evidence/l2/m3-20261215-five-quick/`.
- M3 dsh S9 with DID second client: **PASS=21** (`tests/evidence/l2/m3-20261215-dsh-s9/`).
- M3 four-host full (Q10, s1-s4/neg/s9): **PASS=75 RED=0 GAP=0 N/A=3** on 192.168.9.241
  (`tests/evidence/l2/m3-20261215-full4-q10/`); dsh S9 DID rerun **PASS=21**
  (`m3-20261215-dsh-s9-rerun/`).
- M3 openclaw full single: **BLOCKED at S9** after S3/ack; host unhealthy and no `s9_ready`
  (`m3-20261215-openclaw-full-blocked/`). The all-five concurrent full also stalled at openclaw.
- M3 C15 lease quick (`--skip-ttl`): **PARTIAL** (C1.7 N/A; `tests/evidence/l2/m3-20261215-lease-quick/`).
- PI-Desktop and L3 M3 minimal matrix: **not run**. Historical M2 L3 evidence is not M3 evidence.
  See [L2/L3 matrix](aimail-m3-l2l3-matrix.md).

## Open release blockers

1. L2 quick and four-host full (Q10) passed locally; openclaw full/S9 is blocked by the host
   (S3 hook run never completed; container unhealthy), and PI-Desktop/M3 s10/s11/s12 are not
   run/implemented. L3 cannot run until published M3 gateway/SDK artifacts and GitHub access are
   available. Existing L2 harness paths now use DID for M3; the management fixture uses the retained
   management HMAC surface.
2. L3 M3 minimal matrix is not run; target environment is GitHub runners (owner, 2026-12-15).
3. Final release dependency pins, gateway four-platform assets, and `tests/env/pins.env` are not
   produced. `pins.env` still points at the previous published gateway.
4. AIMail SDK final tag is created by the release publish workflow after the release gate; version is fixed as Python 0.6.0 / npm 0.8.0.
5. Management-plane system/platform/agent_admin API-key HMAC remains as an independent management
   authentication surface; owner confirmed this on 2026-12-15. Agent activation, binding, send and
   pull are DID-only.
6. M3.0a and M3.8 sign-off are not signed. See [sign-off record](aimail-m3-signoff.md).


## Release steps (after blockers close)

1. Re-run V1–V6 and L0 on the final candidate commits; run L2 quick/full and the minimum L3 matrix.
2. Bump/freeze final SDK versions; update release notes with actual tags/versions.
3. Create final upstream tags in order: did-sdk, chain-sdk, chain-owner, gateway, AIMail SDK;
   pin cross-repo dependencies to those tags/revisions and re-run tests.
4. Build gateway release assets, record their sha256 in `tests/env/pins.env`, and run
   `check-version-consistency.sh`.
5. Obtain owner/architecture sign-off; only then publish the final tags and SDK releases.

Do not create final release tags from this candidate state.
