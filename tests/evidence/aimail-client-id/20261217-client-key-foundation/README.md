# AIM-CLIENT-001 — Client key foundation evidence

Date: 2026-12-17
Status: Stage 3 foundation only (client key storage + FFI); host/identity and pull integration remain.

## Delivered

- Added `KeyPurpose::Client` to the kernel key-purpose model and keystore implementations.
- Added client keystore module:
  - `AIMAIL_HOME/clients/<AimailClientId>/did/keys/`
  - `clients/current` pointer for the current client.
  - `ensure_client_identity(home)` and `current_client_identity(home)`.
- Added FFI:
  - Python `ensure_client_identity(home=None)`
  - Node `ensureClientIdentity(home?)`
- Added tests:
  - generated key is under the frozen client path;
  - second lookup reuses the same client key;
  - pointer can be rebuilt from the client directory.

## Verification

| Component | Command | Result |
|---|---|---|
| Store/type/host Rust tests | `cargo test -p aimail-types -p aimail-host -p aimail-store` | passed |
| Client key tests | included in `aimail-store` run | 2 passed |
| SDK workspace compile | `cargo check --workspace` | passed |
| Python L0 | `PYTHONPATH=$PWD/pysdk python3 -m pytest tests/L0/pysdk -q` | 306 passed |
| Python FFI smoke | `ensure_client_identity(temp_home)` | returned `did:key:...`; `clients/<id>/did/keys/primary.json` exists |

Note: `cargo build -p aimail-py` in this environment required the macOS PyO3 dynamic-lookup linker flags
(`-undefined dynamic_lookup`); the rebuilt cdylib was staged to `pysdk/aimail/_core.abi3.so` for the
Python smoke/L0 checks.

## Remaining

- Select/switch host identity to `AimailClientId`.
- Client join proof and Gateway verification.
- Client pull signature and membership/anchor authentication.
- Client Rebind.
- Public traceability minimization.
