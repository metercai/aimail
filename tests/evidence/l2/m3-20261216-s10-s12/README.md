# M3 L2 s10/s11/s12 — 2026-12-16

Host: `192.168.9.241` (`llmlab`, Linux x86_64). This is **local/pre-release** M3 gateway
evidence, not published-gateway verification.

Product sources used for every run in this directory:

| repo | commit/source |
|---|---|
| aimail | `761690bd` (M3 product base) |
| aimail-gateway | local build of `b0bc32b` (`local-m3-b0bc32b`) |
| chain-owner | `d86b567` |
| TS SDK | `agent-aimail 0.8.0` (dev tarball) |
| Python SDK | `agent-aimail 0.6.0` (dev wheel) |

The M3 harness commits over `761690bd` are listed at the end. No published artifact, tag, or
remote was changed.

## Results

```text
final five-host M3 run:   PASS=211 RED=0 GAP=0 N/A=3   VERDICT PASS
openclaw s11/s12 clean:   PASS=24  RED=0 GAP=0 N/A=0   VERDICT PASS
dsh s12 mode sweep:       9/9 combinations PASS (RED=0 GAP=0)
```

### Five-host final (`m3-20261216-final5/`)

Command:

```bash
L2_M3=1 GW_BIN=/home/ubuntu/m3/aimail-gateway/target/release/aimail-gateway \
M3_ROOT=/home/ubuntu/m3 \
M3_GATEWAY_SHA=b0bc32b M3_CHAIN_OWNER_SHA=d86b567 M3_AIMAIL_SHA=761690bd \
M3_GATEWAY_LABEL=local-m3-b0bc32b GW_HTTP_PORT=19047 GW_SMTP_PORT=13347 \
EV_ROOT=/home/ubuntu/m3/evidence/l2/m3-20261216-final5 L2_CONCURRENCY=3 \
bash tests/L2/hosts/run-matrix.sh \
  --host "dsh pi openclaw hermes deerflow" --sdk all \
  --stages "s1 s2 s10 s11 s12" \
  --stages-by-host "openclaw:s10 s11"
```

Stages actually run per host:

- `dsh`, `pi`, `hermes`, `deerflow`: `s1 s2 s10 s11 s12`
- `openclaw`: `s10 s11`

The final run aggregates all rows in `logs/test-final5.log`; per-host evidence is under
`m3-20261216-final5/` (one directory per host with `run.json`, `results.txt`, `s10.json`,
`s11.json`, `s11_binding.json`, `s12.json`, logs and the host session stores).

The openclaw rows are deliberately split because `/hooks/agent` admits one agent turn at a
time in this image and the S3 probe's turn otherwise keeps the admission slot. The clean
openclaw s12 evidence is the separate `m3-20261216-openclaw-s11-s12/` run below; S3/S9
evidence already exists in the earlier clean runs (`m3-20261216-openclaw-full/`,
`m3-20261215-five-quick/` and the existing L2 full evidence).

### Openclaw s12 clean standalone (`m3-20261216-openclaw-s11-s12/`)

Command:

```bash
L2_M3=1 GW_BIN=/home/ubuntu/m3/aimail-gateway/target/release/aimail-gateway \
M3_ROOT=/home/ubuntu/m3 \
M3_GATEWAY_SHA=b0bc32b M3_CHAIN_OWNER_SHA=d86b567 M3_AIMAIL_SHA=761690bd \
M3_GATEWAY_LABEL=local-m3-b0bc32b GW_HTTP_PORT=19057 GW_SMTP_PORT=13357 \
EV_ROOT=/home/ubuntu/m3/evidence/l2/m3-20261216-openclaw-s11-s12 \
bash tests/L2/hosts/run-matrix.sh --host openclaw --sdk ts --stages "s11 s12"
```

Result: **PASS=24 RED=0 GAP=0 N/A=0. VERDICT PASS.** This is the clean openclaw s12 default
(`did_mode=verified`, `recipient_binding=off`) evidence. The M3-only openclaw path skips the S3
probe, so S2/S3 are not in this pass; they remain covered by the existing clean S3/S9 runs.

### s12 external signed-SMTP mode sweep (`m3-20261216-matrix-dsh-ext/`, `...-ext2/`)

A mode matrix on dsh with the same signed plain mail injected via SMTP:

| did_mode / recipient_binding | result | evidence |
|---|---|---|
| transparent / off | PASS=21 | `m3-20261216-matrix-dsh-ext/transparent-off/` |
| verified / off | PASS=23 | `m3-20261216-matrix-dsh-ext/verified-off/` |
| trusted / off | PASS=23 | `m3-20261216-matrix-dsh-ext/trusted-off/` |
| verified / signal | PASS=25 | `m3-20261216-matrix-dsh-ext/verified-signal/` |
| verified / strict | PASS=25 | `m3-20261216-matrix-dsh-ext2/verified-strict/` |
| transparent / signal | PASS=23 | `m3-20261216-matrix-dsh-ext/transparent-signal/` |
| transparent / strict | PASS=23 | `m3-20261216-matrix-dsh-ext2/transparent-strict/` |
| trusted / signal | PASS=25 | `m3-20261216-matrix-dsh-ext2/trusted-signal/` |
| trusted / strict | PASS=25 | `m3-20261216-matrix-dsh-ext2/trusted-strict/` |

The per-combination run logs are in `logs/matrix*.log`. The stale pre-fix
`verified/strict` copy (which only timed out because the SMTP client overwrote the DATA 550
with a QUIT reply) is not included; `logs/matrix5-verified-strict.log` is the strict-fix run.
`verified/signal` was re-run with the same raw SMTP client used by the strict runs
(`logs/matrix7-verified-signal.log`).

#### What the mode sweep actually exercises

- The same signed plain message is sent by the host SDK to its own address, then injected
  through the gateway's SMTP inbound path. To make that possible on the single-gateway fixture,
  the harness temporarily deactivates the host address row and removes the bare `test.local`
  domain row for the SDK send (so the outbound copy goes to the external SMTP sink instead of
  an internal API copy), captures the signed outbound MIME, reactivates the address, re-injects
  the MIME via SMTP, and restores the bare domain row. The chain-owner anchor and the signature
  are the real fixture objects; this is an entry-path simulation, not a product change.
- `transparent`: no `DID-Auth-Results` claim delivered; the SDK still selfchecks accept.
- `verified`: the SMTP receiver stores `result=verified; integrity=delegated; address=verified`;
  the SDK records the same claim and accepts.
- `trusted`: the SMTP receiver's evidence-based recomputation is stored and delivered as
  `integrity=pass; integrity-source=gateway`; the SDK records the gateway claim and accepts.
  This is the entry-side recomputation scope. An internal API-origin self-send has no SMTP/MIME
  receipt evidence and its `delegated` result is expected; that path is not claimed as trusted
  recomputation.
- `recipient_binding=signal|strict`: in addition to the signed same-mail verdict, the harness
  injects an **unsigned external SMTP mail** with an envelope/header mismatch to exercise the
  policy, because on a single gateway a valid DID-signed sender is an internal domain and the
  SMTP anti-loop rejects it with 550. `signal` accepts (250) and logs `envelope_mismatch`;
  `strict` rejects with SMTP 550. The raw SMTP transcript records the exact exchange; the strict
  client must not wait for a reply to QUIT after the 550 (the mailin FSM remains in DATA state),
  which was the fixture bug fixed in the harness.

## Per-stage assertions (summary)

- **s10**: sealed `restricted` send with one attachment; host ledger inbound + ack; SDK snapshot
  present; sealed outer envelope; inner-signature selfcheck accepted; `did/slots.json` shows
  `last_seen_level=restricted` and a decrypt; decrypted attachment bytes match the sent hash;
  no rejected copy. Host transcript body canary is a `NOTE` on lazy-transcript hosts (dsh/pi);
  the SDK's accept and attachment/temp/host canary cover the delivered plaintext.
- **s11**: a genuinely new address (not the host's current binding); gateway bind succeeds;
  binding carries `did_mail`, `did_api`, `did_anchor_id` and no agent `api_key`; a DID-signed
  HTTP request returns 200 as the new address (`key_prefix=did`), with `X-Aimail-Did` and
  `X-Aimail-Signature`, **no `X-Api-Signature` agent HMAC**; gateway health reports
  `hmac_policy=reject-agent`; no agent API-key row exists for the new address. Management HMAC
  remains separate management authentication.
- **s12**: gateway mode is read from `/health`; the gateway `DID-Auth-Results` vs the SDK's
  stored verdict/address/integrity claim are compared; untampered signed mail must leave no
  rejected copy.

## Product fixes discovered by these runs

These are historical and are not failures in the final evidence:

- PullRegistry did not install the inbound DeliveryVerifier (dsh s10 sealed mail remained
  sealed with no local verdict / no `did/gateway.json` or `did/slots.json`). Fixed by
  `4ca32c40`; evidence of the pre-fix gap is under `history/m3-20261216-dsh-s10-s12/`.
- Multi-address attachment identity: deerflow s10 sent sealed self mail but the pull service
  fetched the attachment under the group representative identity, so the gateway's per-address
  permission check rejected the attachment and `open_sealed` reported `sealed_unsupported`.
  Fixed by `761690bd`; the identity-bug evidence is under `history/m3-df-s10-debug/`.
- Gateway trusted-mode result propagation was fixed by `b0bc32b`: SMTP receiver stores the
  evidence-based `DID-Auth-Results` (including trusted `integrity=pass` and
  `envelope=mismatch`), the webhook payload forwards it, and only records without a stored
  result use the evidence-free fallback. The final mode sweep shows trusted/off PASS.

`history/m3-20261216-final4-s10-s12/` is the pre-`b0bc32b` four-host run retained for
traceability; the final five-host run above supersedes it.

## Harness commits over product `761690bd`

```text
4ca32c40  fix(transport): install the inbound DeliveryVerifier in PullRegistry       (lead)
761690bd  fix(transport): use the delivery address for multi-address attachments     (lead)
b0bc32b   fix(gateway): preserve SMTP trusted integrity evidence in inbound results  (gateway repo)
7c35efa8  test(l2): add M3 s10-s12 host cases and gateway mode matrix
ba35772b  test(l2): harden M3 host probes for Python config and lazy session stores
d34227dd  test(l2): exercise recipient_binding with an external sender on single-gateway L2
4c62111c  test(l2): wait for openclaw's S3 agent run before M3 direct sends
d0dc29a8  test(l2): drive s12 trusted/binding modes through a signed SMTP entry
45afbe44  test(l2): restore the fixture domain row after external s12
7698f400  test(l2): return s12 evidence from the internal-send path
d92b6d57  test(l2): allow concurrent openclaw agent runs during M3 delivery          (experiment; reverted in e0111eda)
4abd8949  test(l2): shorten the openclaw S3 grace wait under M3 concurrency
e0111eda  test(l2): sequence openclaw M3 sends behind the agent admission slot
9ceacc59  test(l2): separate openclaw M3 runs from the S3 agent turn
deaad0d1  test(l2): use the host-side M3 flag for the openclaw S3 skip
```

## Known fixture notes

- Openclaw `/hooks/agent` admits one agent turn at a time in this image. The final run runs
  openclaw with S10+S11 only and a separate clean S11+S12 run; S3/S9 evidence is from the
  existing clean runs. The all-in-one openclaw S10/S12 run is not used as a pass.
- The s12 external mode sweep is a dsh run. The five-host final uses the default
  `verified/off` s12 path (internal API-origin self-send); the trusted/recipient_binding mode
  matrix is the dsh sweep above, per the entry-side scope rule.
- `recipient_binding` mismatch cannot be exercised with a valid internal DID-signed sender on
  the single-gateway fixture because of the SMTP anti-loop; the signal/strict policy checks use
  an unsigned external SMTP sender, while the signed same-mail verdict is checked with the
  separately injected signed SMTP mail.
- The clean openclaw S11/S12 run intentionally omits S3 (and therefore S2's stream evidence);
  S2/S3 remain covered by the earlier clean S3/S9 runs.
