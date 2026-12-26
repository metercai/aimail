# L3 gate contract — post-release, dsh and pi (tssdk path)

**Verdict scope: this file is the single statement of what L3 covers.** If a document,
dashboard or release note claims a different cell set, this file wins.

> 统一的逐点检测清单见 `docs/l3-loop-checkpoints.md`（C0–C13，每宿主一套夹具）；
> 新宿主接入的适配清单见 `docs/new-host-adaptation-checklist.md`。

## 1. What L3 is

L3 = the **published** SDK, installed **by the agent itself inside the journey**, run against
the **published** gateway, end to end, on a real OS/CPU with a real LLM. Only closed-loop
regression is in scope: code → prompt → plugin install → activate → address-code bind →
welcome → identity card + signature.

Not in scope: unit behaviour, contracts, install ergonomics on a dev machine, any artifact
built from the working tree.

## 2. Matrix — 4 platforms × 4 agents = 16 cells

Owner added Hermes and openclaw to the matrix on 2026-12-16 (the earlier 4×dsh/pi cell set
remains the baseline; the 8 new cells are recorded in `tests/evidence/l3/m3-20261216/`).

| platform | runner | agents |
|---|---|---|
| linux-amd64 | `ubuntu-latest` | dsh, pi, hermes, openclaw |
| linux-arm64 | `ubuntu-24.04-arm` | dsh, pi, hermes, openclaw |
| macos-arm64 | `macos-latest` | dsh, pi, hermes, openclaw |
| windows-amd64 | `windows-latest` | dsh, pi, hermes, openclaw |

Workflow: `.github/workflows/l3-matrix.yml` (matrix `include` above; `workflow_dispatch` input
`cell=<platform>/<agent>` filters inside the job — a job-level `if` breaks dispatch, 422).

Executable: `tests/L3/run-l3.sh` per cell, which hands the journey to `tests/L3/dsh-v2.sh` or
`tests/L3/journey-<host>.sh` (`pi`, `hermes`, `openclaw`).
Local wrapper: `tests/L3/run-v2.sh [--cell platform/agent]`; its default matrix is the four hosts
across all four platforms.

## 3. Hosts in the live matrix

Owner ruling 2026-11-23 established the self-bootstrap L3 cells; owner added `hermes` and
`openclaw` on 2026-12-16. The retired cells and the reason each was retired:

| retired cell | reason |
|---|---|
| `dsh-aimail` (CLI entry) | the CLI install path (`aimail install`) is no longer shipped; the host plugin mechanism is the only install path |
| `deerflow` | the host has no execution ability (owner: N/A) |

The live L3 matrix is every platform × `dsh`, `pi`, `hermes`, `openclaw`. Hermes installs the
published Python wheel; openclaw uses its published npm package (or the L2 container base when
present) and its hooks surface. Unknown `L3_AGENT` values are refused (`rc=1`), and `run-v2.sh`
refuses a non-L3 cell with `rc=2`. Editing the workflow matrix alone cannot re-enable a retired
cell.

## 4. Commands

```bash
# whole L3 (8 cells; the wrapper runs them locally one after another)
export LLM_API_KEY=…                 # runtime only, never committed
bash tests/L3/run-v2.sh

# one cell
bash tests/L3/run-v2.sh --cell linux-amd64/dsh

# CI (verifier only, post-release)
gh workflow run l3-matrix.yml -f cell=linux-amd64/dsh
```

Who may run: **verifier only**. A developer's deliverable is judged by L2; a developer run
of L3 is context, not evidence.

## 5. Result vocabulary

| token | meaning | affects verdict |
|---|---|---|
| `PASS` | assertion met | no |
| `RED` (exit 1) | assertion failed → product defect until attributed otherwise | yes |
| `GAP` (exit 2) | environment/incomplete prerequisites — never a pass | yes |

A run with a `GAP` is not a green run: fix the fixture or the environment and rerun.

### 5.1 A filtered cell's `success` means "not run"

With `workflow_dispatch -f cell=<platform>/<agent>`, the other cells keep a runner slot but
every step is skipped, so the job reports `success`. Their log says
`::notice::skipped by dispatch filter`. Count only the dispatched cell; never read a
one-cell dispatch as "4/4 green".

### 5.2 Automatic welcome gate and C9

The approved Host-identity plan moved the automatic welcome to the Gateway: after the first
new-address activation the worker queues it server-side, but only after the address has had
one successful **claim-bearing pull** whose `X-Aimail-Anchor` matches the active
`AddressWorkspaceBinding` (`welcome_ready=1`). The client no longer calls `role_calibrator()`
to trigger welcome, and hooks/session-push hosts do not bypass this gate.

Consequently C9 cannot be a SKIP for Hermes/OpenClaw: before C10 every host must prove the
first successful pull. Hermes/OpenClaw run checks
`tests/L3/lib/check_first_pull.py` against the Gateway DB (`welcome_ready` and
`welcome_state`), and both also compare the local binding against the authoritative
`address_workspace_binding` row and the Host's current `SelfIdentity` state
(`check_binding.py --gateway-db --aimail-home`). A resident host whose agent binding was
written by another process must re-discover bindings without waiting for a restart
(Hermes/OpenClaw use a 5 s reconcile cadence, matching DSH/DeerFlow).

Hermes has one additional host rule: its Python entry point lives in the gateway process,
but a plugin platform adapter is only constructed during **gateway startup** from the
host's configured enabled platforms. `pip install` + enabling the plugin registers the
mail tools; it does not start inbound. The L3 fixture therefore performs the user's
host-config step (`hermes config set platforms.aimail.enabled true`) and a real
`hermes gateway restart` before the bind turn, then requires the host gateway to log the
AIMail platform as connected. Hot plugin reload only re-wires existing adapters.
Its C6 detection uses `hermes plugins list --user --plain` and accepts the host's own
`agent.log` registration/tools evidence for pip entry-point plugins, rather than turning
a host-list lag into a silent SKIP.

## 6. Evidence per cell

- `l3-<platform>-<agent>-logs` artifact: full stdout, gateway log, dsh host log, session
  persistence, delivery ledger excerpts (`dsh-v2.sh` dumps these on failure).
- Gateway pin + sha256 from `tests/env/pins.env` (both layers read the same file;
  move it only through `update-pins.sh`).
- dsh version must equal the `DSH_VERSION` pin — checked right after ① installs it; a
  mismatch is a `GAP` (refuse to judge), not a red.

### 6.1 M3 DID signing of the verification query

The post-welcome query-mail + whoami assertion no longer uses a binding `api_key`/HMAC secret.
The binding must carry the current activation fields: `email`/`gateway_url`/`domain`/`system_id`/
`agent_id`, the bare HostDID in `host_did`, the Host/workspace provenance (`host_id`,
`workspace_binding`, `mapping_version`), the single address DID (`did_mail`), its `key_agreement_public_key` and the EmailBinding anchor;
the check is `tests/L3/lib/check_binding.py`.

- **dsh / pi / openclaw (Node hosts)**: the installed `agent-aimail` package's Node addon is
  called through `signedHeadersJson`; sdk root is the package root (`dist/com/native.js`).
- **hermes (Python host)**: the installed `agent-aimail` wheel is imported from its
  site-packages and calls the Python FFI `signed_headers_json`.
- The resulting `X-Aimail-*` headers sign the real query mail and `GET /api/v1/whoami`;
  the persona/signature assertion itself is unchanged.
- If the installed SDK/keystore cannot be reached, the check exits `2` and the journey
  reports `ENV GAP`; it never falls back to HMAC or fabricates a pass.

### 6.2 M3 chain-owner and DomainControl fixture

The published gateway pinned by `tests/env/pins.env` is an M3 gateway: activation requires a
chain owner and a fresh DomainControl TXT check. The L3 session therefore starts the **real**
released chain-owner (`metercai/chain-owner` tag `v0.8.0`) with a genesis ChainOwner plus the
gateway's Issuer participant for `l3.local`, seeded `EmailBinding` / `DomainControl` /
`HostIdentityAnchor` types and an attestation signer. The workflow builds the fixture's
`centralized-state-service` and chain-sdk's `mini_cli` from chain-owner `v0.8.0` and
chain-sdk `v0.8.0`.

The gateway ServiceID is a canonical bare `did:web` DID backed by the deterministic
`tests/L3/fixtures/gateway` fixture: the `did.json` served from the aimail `main` raw-content
path and the matching test-only FileKeystore. The v8 resolver rejects localhost and private
hosts, so the document is not generated per run. `init-keys.out` records its key ids.

The session:

1. loads the fixture ServiceID keys, starts chain-owner to read
   `/health.attestation_signer`, writes the Host trust-roots file, then restarts it with
   `[host]` and `[host_bindings]` (including chain-owner's own ServiceID) enabled;
2. registers the gateway ServiceID, enrolls the Gateway Host's Service HostBinding with
   `mini_cli enroll-gateway-host`, then registers the `#issuer-mail` issuer role binding
   (scope `mail`) through `mini_cli register-service-role-binding` and its Host home;
3. configures `[host]` (open the enrolled Gateway Host home), `[m3] fresh_install=true`,
   `[chain_anchor]` (endpoint, participant 0 = issuer `did:key`, KeyVault, service id), and
   `[relay] dns_server`;
4. creates the session domain once and reads its exact TXT value from the public
   `/api/v1/domain-control/l3.local/status` endpoint;
5. starts `tests/L3/lib/txt_dns.py`, a zero-dependency responder that synthesizes only
   `_email-verification.l3.local TXT` and forwards every other query to the runner resolver
   (or SERVFAIL when no resolver is discoverable);
6. leaves the per-host journeys to call the idempotent `domain_control.py` helper, so dsh/pi
   cannot create a second DomainControl anchor/TXT concurrently.

did-sdk v8 Host startup only opens existing Host state. After the agent installs the published
SDK, each host journey runs the SDK's explicit host-native provisioning command
(`agent-aimail-host-init` / `bin/host-init.mjs`, or `aimail-agent host-init` for Hermes) for
that host's Host home with `--if-missing` and the M3 fixture trust-roots file:
`$DSH_HOME/profiles/web`, `~/.pi`, `~/.openclaw`, or the Hermes gateway root.

Neither the gateway nor the SDK under test comes from the working tree. `L3_GATEWAY_HOSTNAME`
may be set to `127.0.0.1` for a host that cannot edit `/etc/hosts`; the normal CI value is
`l3.local`. The chain-owner and TXT responder are stopped by the session's ownership-guarded
cleanup (shared children never stop the session owner's processes).

## 7. Paid-for incidents (do not reintroduce)

| symptom | root cause | guard now |
|---|---|---|
| every cell died at ① with `AGENT: unbound variable`, rc=127 | the host-version pin check sat **before** `AGENT=` was assigned, under `set -u`; it also read `dsh --version` before ① installed dsh | pin check moved after ①; assigning `AGENT` precedes any use |
| 9 cells advertised, 5 of them re-running a retired CLI path | matrix was never reduced when the install path was retired | default matrix is 4 platforms × dsh/pi (8 cells); unknown agents are refused; explicit-only journeys are not default |
| two "install semantics" (CLI vs plugin) in one gate | the CLI tail (④ install → ④b webhook host → ⑤ `aimail welcome` → ⑥ CLI signature probe) outlived the CLI | CLI tail deleted; `run-l3.sh` fails loudly if the journey ever falls through |
| every cell died at ② with `LOGDIR: unbound variable` | the per-cell gateway-pin evidence redirected to `$LOGDIR`, never assigned; `set -u` makes that fatal right after the gateway sha256 check | writes to `$LOG_ARCHIVE`; observed in run 45109593307 / job 137478660334 |
| `pins.env: line 27: GATEWAY_SHA256_linux-amd64=…: command not found` (×4) in every run | the file is *sourced*; `-` in a key is not a valid assignment, so bash executed the line — rc=127 aborts `host-images.yml` under `set -e`, and only polluted L3 | keys renamed to `GATEWAY_SHA256_linux_amd64` / `_linux_arm64` / `_macos_arm64` / `_windows_amd64`; the two grep consumers translate with `${plat//-/_}` |
| pi/hermes/openclaw turns died with `env: '-u': No such file or directory` on every platform | GNU env stops parsing options at the first `name=value`; a retired AIMail trust-root environment assignment before `-u` made `-u` the command | put the trust-root env assignment after all `env -u …` options and before the host command (also when `env` is invoked through `run_timeout`); never place assignments before env options |
| Hermes/OpenClaw waited for welcome forever after a successful bind; C9 was skipped as “session push/hooks” | the welcome trigger is now the Gateway's first-successful-pull gate; the binding was created by the short-lived agent process and the long-lived host only armed pull at startup or from an in-process hook, so no pull ever happened | C9 requires `welcome_ready=1` before welcome (`check_first_pull.py`), the skip is removed, and Hermes/OpenClaw resident hosts reconcile discovered bindings every 5 s |
| Hermes bound successfully but never had a pull; `hermes plugins list` showed no aimail row | the L3 fixture enabled the Python plugin but never enabled the host's gateway platform (`platforms.aimail.enabled`), and its "restart" only cleared sessions/reloaded plugins — plugin tools appeared, but the gateway never constructed the platform adapter | fixture sets the user platform config and performs a real gateway restart; C7 waits for `aimail connected`, C6 also accepts host-log load evidence, and C9 still gates on the Gateway's first pull |
| OpenClaw C7 waited 120 s for `mail tools: 15` and reported no reload | the retired `role_calibrator` tool left the manifest at 14 tools; the journey's stale count turned a healthy hot-loaded gateway into a false negative | OpenClaw C7 waits for the actual `mail tools: 14`; the TS registry/manifest tests pin 14 |

Known accepted flake: a single Windows cell red with `No reply within …s` plus gateway
`partial MX delivery failure` — record it, rerun once, escalate on a repeat.

## 8. Host bootstrap history (pi / openclaw) and the bootstrap doctrine

### 8.1 What L3 must simulate (owner ruling 2026-11-23)

L3 is a **user**, not a test harness. The journey starts with an applicant asking the gateway
for an activation code over the mail path, and the agent environment starts **clean** (no SDK,
no plugin). Installing the published SDK is **the agent's own bootstrap**, triggered by the
activation prompt — the fixture must never run the install.

The activation mail body already carries the instruction (advanced `email_notify.rs:149`):
> Use `aimail_address` to activate and bind the dedicated AIMail mailbox {address} for this
> agent (gateway: {gw}; activation code: {raw_code}). If `aimail_address` is unavailable or
> unregistered, install the `agent-aimail` plugin using your platform's plugin install
> command, then try `aimail_address` again for activation and binding. If it is still
> unavailable, stop and tell the user to restart the agent runtime to load the plugin and
> retry activation and binding afterward; no reinstallation is needed.

Canonical text: `docs/aimail-host-sse-contract-v2.md` Appendix A (do not re-copy it elsewhere;
quote by section so a wording change cannot leave this gate stale again).

So the fixture's only jobs are: apply for the code, hand the mail body over verbatim as a user
turn, and verify what happened. Anything the fixture installs itself is a **fake pass**.

### 8.2 Assertions that make "self-bootstrap" provable

1. before the turn: no `agent-aimail` in the host's plugin registry and no binding on disk
   (a pre-existing plugin means the environment was not clean — GAP, not PASS);
2. after the turn: the registry contains `agent-aimail@<npm latest>` installed **during the
   turn**, and the host transcript shows the agent's own install command (bash/tool call);
   the fixture's own command log must show no install;
3. then the bind: binding file with `host_id`, `workspace_binding`, `mapping_version`, the HostDID
   in `host_did`, `gateway_url`, and no `webhook_url`;
4. then the closed loop: welcome queued → applicant approves → `whoami` returns persona +
   signature;
5. install evidence and bind evidence are asserted separately, so "agent installed but never
   bound" cannot be reported as a generic failure.

### 8.3 Per-host mechanics (everything else is shared with the dsh journey)

| step | dsh (today: **fixture installs — to be reconciled**) | pi | openclaw |
|---|---|---|---|
| install by the agent | `dsh plugin add agent-aimail` must move into the agent's shell turn | agent runs `pi install agent-aimail@latest` (or npm) in its bash tool | agent runs `openclaw plugins install agent-aimail@latest` |
| user turn channel | dsh web API session RPC | `pi -p "<mail body>"` | `openclaw agent --local "<mail body>"` |
| install applied | host restart | next `pi` process | next `openclaw` run |
| bind evidence | binding file + `status.json` SSE | binding file + plugin log | binding file + `SSE reconcile` |
| LLM evidence | `sessionStats.llmMs` | assistant text in the turn output | turn output + dispatch log |

**Deviation to fix on dsh**: `dsh-v2.sh` step [3] has the *user* run `dsh plugin add` and step
[4] restarts the host. Under 8.1 that install must be the agent's own action; dsh stays green
either way, so this is a doctrine alignment, not a blocker — track it here until the dsh
journey is rewritten to the same shape.

### 8.4 Rule for adding cells

A cell enters `l3-matrix.yml` only after its journey passes once locally. A cell that can only die is
noise, not coverage. Platform-inapplicable gates (POSIX modes on Windows, llmMs counters the
host does not expose) are reported as skipped-with-reason and never counted as passes.

### 8.5 dsh self-bootstrap: first PASS under the doctrine (2026-11-23, local linux-amd64)

```
[1] 申请人在网关申请激活码（走邮件），正文原样作为用户消息
[2] 干净 profile（无插件、无 binding）收到正文
[3] ✓ clean state confirmed
    user nudge（纯文字）→ ✓ agent bootstrapped the plugin itself:
      agent-aimail@0.5.2 (= npm latest), installed_by=agent, fixture ran no install
    transcript 证据: plugin_manager {"action":"install_bundle","target":"agent-aimail"}
[4] ✓ 重启宿主（插件在下一次启动生效）
[5] ✓ binding 落地 / ownership row / mode 600 / no webhook_url / SSE streams non-empty
[6] ✓ welcome 入队 → manager approve → persona-applied
[7] ✓ whoami: persona='L3 dsh V2 regression persona', signature='-- L3 dsh V2'
VERDICT: PASS
```
pins at the time: gateway v1.0.14, npm agent-aimail 0.5.2, dsh 0.2.2-rc.1 (historical PASS
record; current pins live in `tests/env/pins.env`).

判决条件（不得放宽）：安装必须是 agent 自己发起（宿主 plugin_manager 工具、或宿主的 CLI、或 npm/pnpm 命令），
夹具零 install；环境必须在安装前干净；夹具泄露（transcript 出现 tests/l3）⇒ INVALID，不判产品。

### 8.6 pi self-bootstrap: PASS (2026-11-24, local linux-amd64)

```
[2] clean pi env (no plugin, no binding, no settings reference)
[3] ✓ agent bootstrapped the plugin itself: agent-aimail@0.5.2 (= npm latest), installed_by=agent
[4] next pi process picks it up
[5] ✓ binding landed (host_did=asid_…, gateway_url, no webhook_url)
[6] ✓ welcome queued → applicant approves → persona applied
[7] ✓ whoami: persona + signature in effect
VERDICT: PASS
```
Host hooks: `pi_host_turn` (one `pi -p` per user turn), `plugin_pkg` (find under `$PI_HOME`),
no llmMs counter (turn output is the evidence), no daemon to restart.

Traps this brought out, all fixture-side (each one would have produced a wrong verdict):
1. `pi`'s settings are **declarative** (`packages: ["npm:agent-aimail"]`): pi re-installs the package
   by itself on start, so a leftover settings entry is indistinguishable from an agent self-bootstrap.
   Clean state now includes clearing that reference, and the clean-state assertion rejects it.
2. a welcome that is delivered+acked leaves no `pending_deliveries` row; querying only the queue made
   a correct calibration look like a failure (false RED). The evidence now comes from `emails` first.
3. `run-v2.sh` reported PASS with zero cells after silently skipping pi — zero cells now exit FAIL.
## §9 openclaw L3 — reuse the L2 container base, do not rebuild it on the host

Rebuilding openclaw on the host scratch HOME wasted a full session: state-lock contention,
model-fallback aborts and `plugins install` argument ambiguity only exist outside its image.
The proven mechanics are already in `tests/L2/hosts/hosts/openclaw.sh`:

1. run inside `aimail-host-openclaw:latest` (`docker run --rm --network host --entrypoint bash`),
   same as the L2 adapter — only the pre-install differs (L2 installs the SDK, L3 leaves it out);
2. install (agent-side, L3): `openclaw plugins install agent-aimail@latest --accept-capabilities`
   then `openclaw plugins enable agent-aimail --accept-capabilities`;
3. **binding goes through the meta-tool**: `dispatch_action` with id `aimail_address`
   (`{"action":"bind","code":…,"email":…,"gateway_url":…}`) — a direct `aimail_address` call
   does not exist on this host and can never bind;
4. one turn = `pkill -f "openclaw gateway"; timeout 420 openclaw agent --local --message "<prompt>"`.

L3 additions on top of that: clean plugin state, the standard activation prompt decoded from the
mail (not the raw MIME message), and version compare against npm latest.

## §10 L3 = the L2 harness minus the SDK install (do not rebuild environments)

Owner (2026-11-26): L2 already solved clean-host + LLM config as images
`aimail-host-<host>:latest`. L3 differs in one thing only: the SDK is not pre-installed.

So: boot the same image, write the same LLM config, skip the install, then let the
activation prompt drive `pip install agent-aimail` / `openclaw plugins install` / `pi install`.

Concrete change: `run-matrix.sh --sdk none` (new value) = today's `--sdk ts|py` path with the
install step skipped. No host-side rebuild, no git clone per cell, no chromium download.

Acceptance: host installs the PUBLISHED SDK itself, binds, closes the welcome loop, no nudge.
