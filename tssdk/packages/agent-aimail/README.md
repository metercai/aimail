# agent-aimail

AIMail's single TypeScript SDK package. One package serves Node.js agent hosts: host-agnostic
core (gateway client, pull, delivery preprocessing, DID verification, activation), the shared
14-tool surface, and host adapters for OpenClaw, DSH, Pi and PI-Desktop (the latter through
`@aimail/desktop-plugin`).

## Install (host-native, no CLI)

Each host installs the same package; the package identifies its host environment at startup and
branches:

```bash
# OpenClaw (gateway plugin)
openclaw plugins install agent-aimail --force --accept-capabilities

# dsh (DeepSeek Harness, self-mounting bundle)
dsh plugin --profile web add agent-aimail

# pi (earendil-works/pi-coding-agent, extension)
pi install npm:agent-aimail
```

The AIMail CLI is retired; installation and host enablement are host-native. A host must still
enable the plugin through its own mechanism.

## Host identity and activation

At startup the package resolves its host environment (host SDK resolvability + config dir),
asserts that the entry being executed matches that host, then runs the host's activation path
(board/skill resources → tool registration → pull start/reconcile). Adding a new host type means
one registry entry plus one adapter under `src/hosts/`; the shared core is never copied.

The profile hosts (DSH, Pi, OpenClaw) derive the stable HostID from their profile/home
(`~/.dsh/profiles/<profile>`, `~/.pi`, `~/.openclaw`). The Python Hermes and DeerFlow adapters use
one Host per gateway instance (the gateway home, not the OS user's home). The current HostDID is
the current client key under that HostID; `host_id` and `host_did` are both written to bindings.
Host state is owned by did-sdk HostRuntime under that home (`.aimail-host`). Provisioning must
initialize it explicitly: the host-native setup/install command invokes
`agent-aimail-host-init --host-home <home>` (Python hosts: `aimail-agent host-init --host-home
<home>`), which calls did-sdk `initializeHostIdentity`. Normal startup and business calls only
open it and fail closed when missing. The old Client Rebind and rollback are removed and HostDID
rotation is deferred (R1); HostID and the AddressWorkspaceBinding digest do not include the
HostDID.

There is no local inbound listener, port or webhook; delivery is by gateway pull (SSE or
long-poll). The welcome mail is gated on the first successful claim-bearing pull, so resident
hosts run a reconcile cadence to discover bindings written by another process.

## Layout

- `src/com/` — host-agnostic core (identity, config, activation/pull/delivery, preprocessing,
  contract)
- `src/hosts/` — host registry, detection and adapters (`openclaw`, `dsh`, `pi`, `desktop`)
- `src/tools/` — the 14-tool registry and implementations
- `src/generated/` — untracked generated tool spec (canonical: `rust/crates/aimail-contract/tool-spec.json`)
- `resources/` — board role prompts and agent skills (staged at pack time)
- `test/` — per-host and shared-core tests

## Exports

- `agent-aimail` — host identification entry (detection + registry)
- `agent-aimail/com` — shared core API
- `agent-aimail/tools` — tool registry/types
- `agent-aimail/{openclaw,dsh,pi,desktop}` — host entries
- `agent-aimail/{mail-service,inbound,mail-hub}` — DSH companion entries (no listener)
