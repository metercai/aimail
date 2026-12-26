# L3 M3 deterministic did:web fixture

This directory is the fixed, **test-only** ServiceID identity used by the L3 M3 fixture.
It is not a product key and must never be used outside L3.

- ServiceID: `did:web:raw.githubusercontent.com:metercai:aimail:main:tests:L3:fixtures:gateway`
- `did.json` is fetched by chain-sdk from
  `https://raw.githubusercontent.com/metercai/aimail/main/tests/L3/fixtures/gateway/did.json`
  (the v8 resolver rejects localhost / private did:web hosts, so the document is not
  generated per run).
- `keys/` is the matching chain-sdk FileKeystore. `keys.password` is its public, test-only
  password and `init-keys.out` records the key ids printed by chain-sdk v0.8.0
  `mini_cli init-keys`.
- `did.json` exposes `#service` in `authentication` and `#issuer-mail` in
  `assertion_method`; the gateway's ServiceSigner role binding uses the issuer method
  with scope `mail`.

If the fixture is intentionally rotated, regenerate the keystore and `did.json` with
`mini_cli init-keys` for the ServiceID above, keep both verification methods, and commit
all files here together with the matching ServiceID/role-binding updates.
