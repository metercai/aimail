# M3 L2 five-host quick matrix — 2026-12-15

Host: `192.168.9.241` (`llmlab`, Linux x86_64). This is **local/pre-release** M3 gateway evidence,
not published-gateway verification.

## Result

```text
L2/L3 matrix: PASS=89 RED=0 GAP=0 N/A=4 RISK-ACCEPTED=0
VERDICT: PASS
```

Hosts: `dsh`, `pi`, `openclaw`, `hermes`, `deerflow`. Stages: `s1 s2 s3 s4 neg`.
`N/A=4` are the dsh-only composed-profile rows on the other four hosts, which are correctly
reported as not applicable, not as passes.

## Source and commands

Remote checkout root `/home/ubuntu/m3` was populated from the local source of truth:

| repo | commit/source |
|---|---|
| aimail | `91916c7b` + the M3 L2 harness overlay (M3 fixture, DID S1 assertions, gateway label) |
| aimail-gateway | `f3484c3` (local release build, includes the two L2-discovered fixes) |
| chain-owner | `d86b567` |
| chain-sdk | `7c5736e` |
| did-sdk | `8a883b0` |
| TS SDK | `agent-aimail 0.8.0` (dev tarball) |
| Python SDK | `agent-aimail 0.6.0` (dev wheel) |

Command (LLM credentials sourced from `/home/ubuntu/.hermes/profiles/verifier/.env`, never printed):

```bash
cd /home/ubuntu/m3/aimail
PATH="$HOME/.nvm/versions/node/v22.23.5/bin:$HOME/.cargo/bin:$HOME/.local/bin:$PATH"
L2_M3=1 GW_BIN=/home/ubuntu/m3/aimail-gateway/target/release/aimail-gateway \
M3_ROOT=/home/ubuntu/m3 \
M3_GATEWAY_SHA=f3484c3 M3_CHAIN_OWNER_SHA=d86b567 M3_AIMAIL_SHA=91916c7b \
M3_GATEWAY_LABEL=local-m3-f3484c3 \
GW_HTTP_PORT=18090 GW_SMTP_PORT=12530 \
EV_ROOT=/home/ubuntu/m3/evidence/l2/five-quick \
bash tests/L2/hosts/run-matrix.sh --host all --sdk all --stages "s1 s2 s3 s4 neg"
```

`run.json` in each host directory records `gateway_version=local-m3-f3484c3`,
`gateway_source=local-pre-release`, and the gateway/chain-owner/aimail SHAs. The gateway version
is deliberately not the `pins.env` released version.

## M3 fixture actually exercised

- Real `centralized-state-service` with genesis `ChainOwner` + gateway `Issuer` for `test.local`,
  seeded `EmailBinding`, `DomainControl`, `KeyEncryption` anchor types, and an Ed25519 attestation
  signer.
- Gateway `[m3] fresh_install=true`, `[chain_anchor]` enabled against chain-owner, `[did]
  mode=verified`, and deterministic chain KeyVault keys.
- A real DomainControl anchor created by the gateway admin domain path; the TXT value was read
  back from `/api/v1/domain-control/test.local/status` and served by local dnsmasq as
  `_email-verification.test.local TXT ev-anchor=chain:<anchor_id>`; activation consumed it.
- No mock chain-owner, no mock TXT resolver, no management key used as an agent credential.
- Host bindings contain `did_mail`, `did_api`, `did_anchor_id`, and no `api_key`; S1 asserts those
  fields explicitly when `L2_M3=1`.

Fixture configs are in `fixture/`.

## Product defects exposed and fixed

1. **Gateway startup panic**: production binary merged `create_router` with the base activation
   router that re-declared `POST /api/v1/activate-address-code`; axum panicked with
   "Overlapping method route". Fixed in gateway `f3484c3`; regression test
   `base_activation_router_merges_without_a_duplicate_route`.
2. **Management HMAC rejected in fresh install**: `auth_layer` rejected every non-DID request before
   key verification, so the L2 management fixture (`gw_admin.py`, whitelist setup) could not
   provision the domain. Fixed in `f3484c3`: management-scope keys may authenticate with HMAC;
   agent-only keys remain `auth_scheme_retired`. Regression coverage was added to the fresh-install
   auth test.

## Evidence contents

- `matrix.log` — complete matrix output (and the final `PASS=89` summary).
- `<timestamp>-<host>-x/` — `run.json`, `results.txt`, `host.log`, `binding.json`, ledger/audit logs.
- `fixture/` — gateway/chain-owner/DNS configs and chain-owner health; no private key material.

## Notes

- The matrix used the local M3 gateway, not a published asset; it cannot be presented as published
  gateway release verification.
- PI-Desktop was not in this five-host quick run.
