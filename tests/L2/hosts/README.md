# L2 / L3 harness (SSE-V2) — doctrine and usage

Owner-ruled separation (2026-11-23). Both layers test the **SDK**; neither is a CLI test.

| | L2 | L3 |
|---|---|---|
| SDK under test | **current dev build** (`pnpm build` + `npm pack`) | **published latest** (the agent installs it during the journey) |
| Install | pre-installed into the host profile | the agent downloads/installs it — **the install is a test point** |
| Breadth | broad functional suite (activation, arming, delivery, multi-address, lifecycle, negatives) | closed-loop regression only: code → prompt → install → activate → address-code bind → welcome → identity card + signature |
| Platform | **this machine's OS+CPU only** | **dsh (tssdk) + hermes (pysdk)** across OS+CPU |
| Gateway | **published latest binary** (pins.env) | same |

Rule 5 consequence: a gateway defect must be fixed, gated and **released first**; both layers then
re-run against the new published binary. Never test the SDK against a dev-built gateway.

## Layout

```
tests/L2/hosts/
  lib/gw.sh          download+verify published gateway (pins.env), run it, sqlite helpers
  lib/gw.py          SDK-free signed client: public /apply, whitelist, admin code
  lib/assert.sh      PASS / RED / GAP / N/A / RISK-ACCEPTED + exit code
  lib/evidence.sh    per-run evidence (run.json, host.log, binding.json sanitised)
  lib/host_init.mjs  explicit Host provisioning for the TS host containers
  lib/host_init.py   explicit Host provisioning for the Python host containers
  lib/host-hardware/ fixture host hardware fingerprint for the container provider
  hosts/<host>.sh    adapter: boot / install / prompt / restart / log  (only place host names appear)
  cases/s1_activation.sh  s2_arming.sh  s3_delivery.sh
  cases/s4_multiaddr.sh   (C1 + C18: refusal must name the failed layer)
  cases/s5_lifecycle.sh   s6_threading.sh   (C8 / §9 mapping priority, host-side)
  cases/s7_session_gone.sh (C17 / §9.3 downgrade; needs host hook, GAP until wired)
  cases/negatives.sh
  run-matrix.sh      --host dsh|pi|openclaw|all  --stages "s1 s2"
```

## Result vocabulary

- `PASS` — assertion met
- `RED` — **product** defect (carries the smallest evidence line)
- `GAP` — fixture/environment defect; never counted as product red, must be fixed by QA

Exit code is non-zero when `RED>0` or `GAP>0`.

## Running

```bash
export LLM_API_KEY=<xiaomi key>          # real LLM, no proxy
bash tests/L2/hosts/run-matrix.sh --host dsh
bash tests/L2/hosts/run-matrix.sh --host all --stages "s1 s2"
```

Evidence lands in `tests/evidence/l2/<ts>-<host>-<case>/`.

## Host identity

Normal host startup only opens `<host_home>/.aimail-host`; it never initializes it. The L2
fixtures therefore provision each host explicitly before the adapter starts:

| host | Host home | provisioned by (host-adapter setup command) |
|---|---|---|
| dsh | `/root/.dsh/profiles/web` | `node <pkg>/bin/host-init.mjs --host-home <home> --if-missing` |
| openclaw | `/app/.openclaw` | same |
| pi | `/root/.pi` | `node /root/pkg/package/bin/host-init.mjs --host-home /root/.pi --if-missing` |
| hermes | `/opt/l2home` | `$VPY -m aimail.tools.aimail_agent host-init --host-home /opt/l2home --if-missing` |
| deerflow | `/app` | `$VPY -m aimail.tools.aimail_agent host-init --host-home /app --if-missing` |

The TS command is the package's `agent-aimail-host-init` bin; Python hosts use the AIMail CLI.
Both are the explicit first-enable entry point that the host-native setup/install invokes; normal
startup only opens. `--if-missing` keeps a multi-container journey idempotent; corrupt or partial
Host state is still left for the host's open call to reject. `AIMAIL_HARDWARE_FINGERPRINT` is
retired and is no longer passed to any host or to the lease fixture.

The host containers mount `lib/host-hardware/hardware-fingerprint` at the production path
`/run/aimail-host/hardware-fingerprint`. This is the L2 fixture's synthetic, stable
host-hardware value; it replaces the retired environment seam and does not expose the real
DMI/UUID. Production deployments must mount the host's actual hardware identifier at that path
(see the production targets document). Without the file a non-root host image (OpenClaw) cannot
read host DMI and Host initialization fail-closes with "no Host fingerprint provider produced a
valid value".

The M3 fixture now initializes the Gateway Host, generates the Gateway IssuerDID key, sets the
Gateway/chain-owner participant controller DID to that did:key, and registers the ServiceDID and
IssuerDID with Host-grounded SIB v1 credentials. The Gateway config includes `[host]` and the
issuer-did key, so Address HostBinding and EmailBindingVC issue through Gateway HostAuthority.
Chain-owner is started with `[host]` and `[host_bindings]` enabled; the chain-sdk platform-admin
helper registers the Service, enrolls the Gateway Host (Service HostBinding plus initial
HostIdentityAnchor), and then registers the SIBs under the enforced Service HostBinding and
issuer-Host currentness policy. DSH s1/s2 passes in this mode. The offline host-adapter bootstrap
still uses the chain-sdk platform-admin helper. A focused `gateway-admin-enroll.sh` runs the
Gateway's own platform-admin enrollment path instead: `M3_GATEWAY_ENROLL_MODE=admin` registers
only the Service, starts the Gateway with a fresh `[host]` home, and calls
`POST /api/v1/admin/host-identity/anchor`. Against chain-owner `[host_bindings]` it returns 201
with the Service HostBinding and initial HostIdentityAnchor. Registering the ServiceDID/IssuerDID
SIBs after that Admin enrollment is still open because the running Gateway owns its Host home; a
platform-admin SIB bootstrap needs the chain-owner's own Service HostBinding/HostIdentityAnchor or
another trusted platform Host. Published-SDK Host provisioning (L3) is still open: the L3 host
product's native setup must invoke the same host-adapter setup command after the published
package is installed.

## Status (round 1)

- Built and verified: published-gateway fixture, `/apply` public provisioning (including the
  `email_verify_code` requirement introduced by gateway v1.0.11), adapters for dsh/pi/openclaw,
  S1 (activation) + S2 (arming), evidence + vocabulary.
- Current verdict on the 0.5.1 dev build: **DSH S1 RED** — the session never emits a tool call
  (`turn/start` + `step/start` only), i.e. the open B4 (session tool surface) defect.
- Next: S3 delivery / S4 multi-address / S5 lifecycle / negatives; L3 runner (`tests/L3/run-v2.sh`)
  with pinned gateway + evidence.json; CI job.
