# Agent Adapter Playbook (SDK Adapter Layer)

Status: current (2026-12-23). This replaces the 2026-10-23 point-by-point version, which
described the retired CLI, push/inbound, and old `src/core` layout. The current contract lives in:

- [Client Host Identity & AddressWorkspaceBinding](./aimail-host-identity-address-binding-client.md)
  — HostID/HostDID, explicit Host provisioning, activation/release, and binding fields.
- [Host Delivery Contract (SSE v3.0)](./aimail-host-sse-contract-v2.md) — pull, delivery, ack,
  session mapping and the welcome gate.
- [Host integration playbook](./agent-host-integration-playbook.md) — how to choose M vs S for a
  new host before writing an adapter.

This page covers how the two SDK packages implement host adapters. Paths are relative to the
repository root. There is **no CLI component** in the tree (`cli/` was retired on 2026-11-25);
there is no local inbound listener, port, webhook, or host-source patch in either SDK.

## 0. Current boundary rules

1. **Pull only.** Mail arrives through the Gateway pull surface (SSE, with long-poll fallback).
   An adapter registers tools and starts/reconciles the pull runtime; it does not expose an HTTP
   route or accept push.
2. **Host identity is did-sdk HostRuntime.** A Host has a stable HostID and a current HostDID.
   `host_id` is the stable principal field; `host_did` is the current client key carried in
   bindings and protocol headers. Host home decides the HostID; cwd/workspace never does. The
   host adapter's long-lived process is the Host main. A Host is initialized explicitly during
   provisioning; normal startup and business calls only open it, and missing state fails closed.
   The retired identity field is not read or accepted.
3. **Pull grouping uses the current HostDID.** One aggregate group per
   `(current HostDID, Gateway)` covers all addresses bound to that client key. HostDID rotation is
   deferred (R1) and the old Client Rebind is removed; the current HostDID is the only client key.
   HostID and the AddressWorkspaceBinding digest do not include the HostDID.
4. **Bindings are activation artefacts.** The kernel writes the binding; the adapter supplies
   the host's profile/gateway home, current workspace, and address model. The host-local H-09
   rule (one active address per workspace) is enforced before a code is consumed or a second
   address is bound. A hand-written or legacy binding does not arm.
5. **Delivery is acknowledged only after the host accepts it.** A pulled delivery is re-checked
   against the current binding, routed to the host session, and acked only after acceptance.
   Paused or unknown targets are reported as `skip`, not acked and not silently dropped.
6. **Automatic welcome is pull-gated.** The Gateway queues it only after the first successful
   claim-bearing pull. A resident host therefore needs a re-arm/reconcile cadence that discovers
   bindings written by another process. Pi is session-scoped (single-address); see §3.
7. **One tool surface.** The shared registry defines 14 tools, including `aimail_address`;
   `role_calibrator` is no longer a tool. An adapter translates that registry into the host's
   tool format; it does not keep a private tool table.
8. **Contract names have one source.** The Python constants module and its TS mirror are checked
   by L0. The naming values are listed in §4.

## 1. Package structure

| Surface | TypeScript package | Python package |
|---|---|---|
| Host-agnostic core (identity, config, pull, delivery, preprocessing) | `tssdk/packages/agent-aimail/src/com/` | `pysdk/aimail/com/` |
| Host registry and adapters | `tssdk/packages/agent-aimail/src/hosts/` | `pysdk/aimail/hosts/` |
| Tool registry / implementations | `tssdk/packages/agent-aimail/src/tools/` | `pysdk/aimail/tools/` |
| Contract constants | `tssdk/packages/agent-aimail/src/com/contract.ts` | `pysdk/aimail/com/aimail_contract.py` |
| Shared native kernel | Rust FFI (`rust/bindings/aimail-node`) | Rust FFI (`rust/bindings/aimail-py`) |
| Packaged resources | `resources/` staged into the package | `resources/` staged into the wheel |

The TS package is published as `agent-aimail`; its current host subpaths are exported from
`package.json` (`./openclaw`, `./dsh`, `./pi`, `./desktop`, plus core/tools entries). The Python
package is also published as `agent-aimail` and declares the two host entry points in
`pyproject.toml`.

Core code must not import a host adapter. Host facts are injected through the provider seams
(TS core setters and Python module-level providers) so the same core serves every host.

## 2. Adapter responsibilities

### 2.1 Entry and host self-check

- **TS:** the host loader imports the exported host subpath; the entry calls `activateHost('<host>')`
  and sets its host-home resolver. The registry is in
  `tssdk/packages/agent-aimail/src/hosts/registry.ts`; detection lives in
  `src/hosts/detect.ts`.
- **Python:** Hermes discovers `aimail.hosts.hermes_plugin:register` via
  `hermes_agent.plugins`; DeerFlow discovers `aimail.hosts.deerflow_plugin:install` via
  `deerflow.extensions`. Hermes additionally needs the host's own platform enablement
  (`platforms.aimail.enabled: true`) and a gateway start/restart before its platform adapter (and
  therefore pull) exists.
- Loading must not write host config or patch host source. Missing host configuration degrades
  with a diagnostic; it must not silently claim a binding or start a pull with the wrong identity.
- Explicit provisioning (installation, first enablement or an operator command) is the only place
  that calls `initializeHostIdentity` / `initialize_host_identity`. The host-native setup/install
  command invokes the adapter command: TS `agent-aimail-host-init --host-home <home>`; Python
  `aimail-agent host-init --host-home <home>` (both support `--if-missing` and optional `--trust-roots-file <json>`). Normal startup and
  ordinary FFI calls only open an already initialized Host.

### 2.2 Host home, HostID and HostDID

- Resolve the **Host home** from the host's profile/gateway instance:
  - OpenClaw: `~/.openclaw`; Pi: `~/.pi`; DSH: `$DSH_HOME/profiles/${DSH_PROFILE:-web}`.
  - Hermes and DeerFlow: one Host per gateway instance; the gateway root/home is the Host home,
    not the OS user's home. Per-profile/per-thread directories are mapping spaces, not identity.
- The HostRuntime state lives under that home (`.aimail-host`); did-sdk owns HostID, current
  HostDID and the HostKeyBinding chain. Use `host-identity.ts` / `host_identity.py`; never mint a
  local selector or read the legacy `AIMAIL_HOME/hosts` state.
- The host identity resolver must be installed before any activation or pull path can run.
  DSH sets the home seam at module load for that reason; other adapters set it at entry.
- Bindings written by the SDK carry both `host_id` and `host_did`. Keep the current HostDID at use
  time. HostDID rotation is deferred; the stable HostID does not rotate.

### 2.3 Workspace and binding context

- The adapter supplies the current canonical workspace, not a cwd guess. DSH, OpenClaw, Pi, Hermes
  and DeerFlow each resolve their active workspace for the address being bound.
- Python hosts install `set_binding_context_provider` with `host_id`, `host_did`,
  `workspace_path` and `address_model`; TS activation derives HostID/HostDID from the host-identity
  helpers and takes the workspace from the host entry.
- Declare `address_model`:
  - Pi is `single`: its session files have no safe cross-session wake/lock, so it refuses a
    second address before spending a code.
  - DSH, OpenClaw and DeerFlow are `multi`; Hermes is `multi` when multiplexed, otherwise
    `single`.
- One active address per workspace is a host-local invariant. The Gateway enforces one active
  workspace per address; the host must refuse a second address in the same workspace before the
  activation call. The raw workspace path never leaves the Host; only the
  AddressWorkspaceBinding-v1 digest is sent.

### 2.4 Activation and lifecycle

- Only `activate-address-code` (the tool action `aimail_address(action="bind", code=...)`) creates a
  binding. There is no legacy activation path, no code-less restore and no old client directory to
  import.
- Pause, resume, rebind and owner unbind go through the supported kernel/tool flow. An unbind must
  call the Gateway owner-release endpoint before local archiving; a failed network/4xx response
  leaves the binding intact.
- Do not fabricate a HostDID or copy a Host identity from another profile. Same-HostID key
  recovery uses did-sdk rekey under the existing HostID; it still needs the safety-officer flow
  for address memberships.

### 2.5 Pull lifecycle

- Use the shared pull entry (`startAgentPull` / the aggregate system pull in the Python SDK). Do
  not write a second HTTP/auth loop in the adapter.
- Resident hosts must reconcile on a cadence (5 s in DSH, OpenClaw, Hermes and DeerFlow) because
  binding-created hooks only fire in the process that wrote the binding. Reconcile must be a diff:
  unchanged live groups stay open.
- HostDID rotation changes the pull group key; the client key is current HostDID, not HostID.
- Pi is session-scoped and has no resident reconcile loop. Its release/process lifetime bounds
  the pull; if activation happens in another process while no Pi session is active, the first
  claim-bearing pull (and therefore the automatic welcome) waits until the host starts a pull.
  This is a known limit of the S host, not a Gateway retry failure.
- The PI-Desktop plugin is a separate package (`tssdk/packages/aimail-desktop-plugin`). It uses
  `agent-aimail/desktop` and a kernel broker pull over `pi.net.fetch` with poll-only transport.
  It is not one of the five SDK host adapters above.

### 2.6 Delivery, ack and welcome

- Re-read the binding at delivery time (pause/archive/rebind wins over an in-flight scan).
- Route through the existing host session/thread mapping. Preserve the E1/E2/E3 mapping and the
  direct-reply rule; never silently drop an unmapped or refused mail.
- Acknowledge only after the host accepted the mail. A pause or unknown target is a `skip` (not an
  ack, not an error). A failure that the host refused stays pending for retry.
- Do not call `role_calibrator` or a separate welcome API. The welcome mail arrives through the
  ordinary pull after the Gateway's first-pull gate opens.

### 2.7 Tools and host context

- Register exactly the shared registry's tool surface; tool names and parameter schemas must not
  be rewritten by an adapter. The current surface is 14 tools.
- Supply host-visible SOUL, skills and toolset names through the core providers. If a provider is
  absent the core must degrade to `""` or `[]`; never invent a default list.
- Keep host detection and outbound agent identity (`X-AIMail-Agent`) sourced from the host's
  actual installed version; do not guess a version.
- Board/skill resources are released from the package's `resources/` by the shared release
  helper. Release is idempotent and must not overwrite user-modified files.

## 3. Current host implementations

| Host | Side / entry | Host home | Address model | Resident pull |
|---|---|---|---|---|
| OpenClaw | TS `./openclaw` | `~/.openclaw` | multi | 5 s reconcile |
| DSH | TS `./dsh` (`hosts/dsh`) | `$DSH_HOME/profiles/<profile>` | multi | `mailHub` + 5 s reconcile |
| Pi | TS `./pi` | `~/.pi` | single | session-scoped, no resident loop |
| Hermes | Python `hermes_agent.plugins` | gateway root | single/multi by multiplexing | 5 s reconcile |
| DeerFlow | Python `deerflow.extensions` | gateway home | multi | 5 s reconcile |

The host entries are in `src/hosts/openclaw/`, `src/hosts/dsh/`, `src/hosts/pi/`,
`pysdk/aimail/hosts/hermes_plugin/` and `pysdk/aimail/hosts/deerflow_plugin/`.

## 4. Contract naming surface

These literals are part of the package contract; adapters and tests must use the shared constants,
not paraphrase them:

| Meaning | Value |
|---|---|
| Agent skill / toolset registration name | `agentmail` |
| Board skill name | `agentmail-board` |
| Binding file name under a system/address directory | `agentmail.json` |
| Pointer file name | `.agentmail` |

The binding layout is `AIMAIL_HOME/systems/{system_id}/{cleaned_addr}/agentmail.json`; pointer files
and the binding filename come from the constants above.

## 5. Verification checklist for an adapter change

- `cargo test`/`cargo clippy` for the shared Rust kernel and `python3` tests under `tests/L0`.
- `pnpm build` in `tssdk/`, then the TS tests (Vitest) for the touched host and shared core.
- Full `tests/L0/run.sh` passes (contract, freeze, vectors, isolation, no-legacy checks).
- Confirm the host's real home/profile layout for identity; never use cwd or the OS home as a
  substitute for a profile/gateway Host home.
- Confirm a second address in one workspace is refused before the Gateway call, and that a
  resident host discovers a binding written by another process through its reconcile cadence.
- Confirm the pull group is one per `(current HostDID, Gateway)`, delivery is acked only after the
  host accepted it, and the welcome still arrives through the pull path.
- No SDK release, tag, or version bump is implied by an adapter change.
