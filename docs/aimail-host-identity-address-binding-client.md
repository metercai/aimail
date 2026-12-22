# AIMail Client Host Identity & AddressWorkspaceBinding (client protocol)

Status: current client protocol (2026-12-22). This note is the client-side companion to the approved
host identity / address binding design. It describes what the AIMail SDK, its host adapters and
native bindings implement and what the Gateway verifies.

## 1. Host identity

Client Host identity is did-sdk `SelfIdentity`: a stable HostID plus a rotatable HostDID.

```text
$AIMAIL_HOME/hosts/<HostID>/self-identity.json   # did-sdk SelfIdentityManager state
$AIMAIL_HOME/hosts/<HostID>/did/keys/            # current + historical Host keys (ClientDid)
```

- `HostID = derive_host_self_id(canonical(host_home), did_sdk::machine_fingerprint())`.
  The Host home is the host adapter's profile home (for example `~/.dsh/profiles/web`, `~/.pi`,
  `~/.openclaw`), not the address workspace and not `AIMAIL_HOME`.
- The protocol keeps carrying the **HostDID** (bare did:key) in
  `host_did` / `X-Aimail-Client-Id`. The stable HostID is carried separately in activation,
  Rebind and release proofs and in AddressWorkspaceBinding.
- The client key remains in the `ClientDid` namespace. HostDID rotation leaves the HostID, local
  bindings' `host_id`, and every AddressWorkspaceBinding digest unchanged.
- Same-HostID recovery of a lost HostDID uses did-sdk `rekey` only when the current identity is
  revoked/missing. An Active identity is never silently replaced. Rekeying is local key recovery:
  old HostDID memberships still need a safety-officer activation code before the address can pull
  or send again.
- The old `clients/<AimailClientId>` directories and `clients/current`/selector pointers are not
  read or migrated.

### 1.1 Principal/key field split

- `host_id` is the stable Host principal identifier.
- `host_did` is the current HostDID client key. It replaces the retired `agent_system_id`
  binding/config field; that name is no longer a protocol identity and is not read,
  derived, or accepted as an alias.
- `X-Aimail-Client-Id` still carries the current `host_did` (the self-certifying client key).
  It is not a stable HostID: the Gateway indexes pull membership and the pull slot by this key.
  Client Rebind moves them to the new HostDID while `host_id` and the workspace-binding digest
  stay unchanged.
- Binding/config objects carry both fields. A current V2 binding requires a valid `host_did`;
  old files that still only carry `agent_system_id` do not become V2 bindings and need a fresh
  activation.

### 1.2 Host-instance-scoped Hosts

`HostID`, `host_home` and the stable Host scope are host families:

- **Profile-host adapters** (DSH `~/.dsh/profiles/<profile>`, Pi `~/.pi`, OpenClaw `~/.openclaw`)
  derive a Host per profile/home.
- **Hermes and DeerFlow use one Host per gateway instance**: the Host home is the gateway's own
  root/home (an application-level directory, not the OS machine), so two gateways started under
  different roots get different HostIDs. A single multiplex gateway shares one HostID and current
  HostDID across its profiles/threads (Hermes keeps one Host for multiplexed profiles;
  DeerFlow serves many threads from one gateway home). Their per-profile/per-thread workspace is
  still in `workspace_path`, and lifecycle ownership compares the canonical current workspace, so
  a profile/thread naming another profile's address is refused. Sharing within one gateway is a
  deliberate multiplexing decision, not a relaxed owner check.

## 2. Local binding file

Activation writes these fields in addition to the existing binding fields:

```text
email
gateway_url
system_id
host_did               # current HostDID, used by pull/send auth
host_id                # stable HostID
workspace_path         # local only; raw path never leaves the Host
workspace_binding      # 64 lowercase hex (AddressWorkspaceBinding-v1)
mapping_version        # latest mapping_version returned by the Gateway
```

`anchor_id` is no longer part of the activation request or local binding. The kernel's binding
provenance/admission rules require all of `host_id`, `workspace_binding`, `mapping_version`, the
activation stamp and both DID keys. A legacy/keyless binding is refused (`not-provenanced`) even if
it otherwise looks armable; there is no compatibility mode.

## 3. AddressWorkspaceBinding-v1

```text
workspace_binding =
  lowerhex(SHA256("AddressWorkspaceBinding-v1" || NUL || lower(email) ||
                  NUL || host_id || NUL || canonical_workspace_path))
```

`canonical_workspace_path` is the realpath of the local workspace. The Gateway receives only the
digest. HostDID is deliberately absent, so a normal HostDID rotation does not change the digest.

Pull requests present the digest in the retained opaque header `X-Aimail-Anchor` as
`email;<64 hex>[,email;<64 hex>…]`. The old `sha256(lower(email) + NUL + workspace_path)` formula
and `anchor_id` request field are removed.

## 4. Activation (POST /api/v1/activate-address-code)

Required headers: `X-Aimail-Client-Id: <HostDID>`.

Request fields include the existing address proof fields plus:

```json
{
  "host_id": "host_<64 lowercase hex>",
  "workspace_binding": "<64 lowercase hex>",
  "client_proof_nonce": "…",
  "client_proof_ts": 1790000000,
  "client_proof_signature": "<base64url>"
}
```

The client proof is `AIMail-ClientJoin-v2` signed by the current HostDID:

```text
AIMail-ClientJoin-v2
<system_id>
<bare HostDID>
<host_id>
<lower(email)>
<did_api>
<sha256(code)>
<workspace_binding>
<nonce>
<timestamp>
```

The response confirms `host_id`, `workspace_binding`, `mapping_version`, `binding_state` (`active`)
and the existing address/EmailBindingVC fields. The client verifies the echoed HostID/digest and
writes the new fields locally; it never writes the raw workspace path to the Gateway.

A bind with an activation code always goes to the Gateway, even when an active local binding
exists (renewal, key rotation, authoritative mapping state). A bind without a code and an active
local binding is the idempotent `already_bound` short-circuit. An archived binding is never restored
locally; a bind with no code returns `code_required`.

Activation failure `409` is split by Gateway cause: `workspace_binding_conflict` maps to
`WORKSPACE_BINDING_CONFLICT` with a hint that the code was **not consumed** and the owner must
unbind on the Gateway before re-activating; a plain `409` remains `ADDRESS_ACTIVE`.

When DSH re-activates an existing address under a new GatewaySystemId, the new activation is
authoritative. DSH archives the old local binding directly (no owner release, since that would
target the new/old mapping incorrectly) and reports `local_cleanup_failed` if the archive cannot be
validated. It does not call `aimail_address(unbind)` for migration.

## 5. Client Rebind (POST /api/v1/aimail-client/rebind)

The Client Rebind protocol is `AIMail-ClientRebind-v2`. The request carries `host_id` and the two
HostDID proofs:

```text
AIMail-ClientRebind-v2
<sorted system_ids joined by ",">
<membership_hash>
<host_id>
<bare old HostDID>
<bare new HostDID>
<nonce>
<timestamp_ms>
```

The old key is now a historical key under the same HostID after local rotation. The local binding
files move their `host_did` to the new HostDID; `host_id` and `workspace_binding` stay
unchanged. A failed Gateway rebind activates the previous HostDID again locally. Multi-system
rebind still requires platform approval. Old Rebind-v1 requests and old HostID-less proofs are not
accepted.

## 6. Owner release / unbind

`aimail_address(action="unbind")` first calls:

```text
POST /api/v1/address/workspace-binding/release
X-Aimail-Client-Id: <current HostDID>
```

with body fields `email_address`, `host_id`, `workspace_binding`, `client_release_nonce`,
`client_release_ts`, `client_release_signature`.

The signature is `AIMail-AddressRelease-v1` signed by the HostDID:

```text
AIMail-AddressRelease-v1
<system_id>
<bare HostDID>
<host_id>
<lower(email)>
<workspace_binding>
<nonce>
<timestamp>
```

The Gateway verifies the current membership `(email, HostDID, system_id, host_id)` and that any
active binding's holder and digest match. A successful release marks the mapping `unbound`
(cancelling a pending welcome) and leaves the address key and EmailBindingVC untouched. The client
archives only after the Gateway confirms; a network/4xx failure keeps the local binding and returns
an error. There is no code-less local restore path. Re-binding needs a new activation code.

Before any local pause/resume/unbind (and the code-less `already_bound` short-circuit), the kernel
requires the binding's `host_id`/`host_did` to match the current Host and the binding's
canonical `workspace_path` to equal the current session/profile workspace. Python/TS adapters pass
that current workspace; a foreign workspace is refused with `WORKSPACE_MISMATCH` before mutation or
release. This is the isolation boundary for profiles and threads that share a Hermes/DeerFlow
gateway-instance Host.

## 7. Host / agent identity inputs

- Rust FFI: `ensure_host_identity(home, host_home)` returns `{host_id, host_did}`;
  `derive_host_id(host_home)` derives the stable ID.
- TypeScript: `getHostIdentity()`, `getHostId()`, `getHostDid()`, `currentHostHome()`.
- Python: `get_host_identity()`, `get_host_id()`, `get_host_did()`, `current_host_home()`.
- `rebind_client` / `leave_client_member` resolve the Host from the host home instead of a selector.
- `bind_address`, `tool_aimail_address` and their FFI wrappers take the stable `host_id` from the
  host seam; Host requests still authenticate with the current HostDID.

## 8. Welcome and identity calibration

After the first successful **new-address** activation, the Gateway records
`welcome_state=pending`; the automatic welcome is **gated on the first successful
claim-bearing pull** (the pull/stream/ack that presents the matching active
`AddressWorkspaceBinding` claim, persisted as `welcome_ready=1`). Once that first pull is
accepted the Gateway worker queues the welcome mail automatically (subject/body marker
preserved). The client no longer calls `role_calibrator`, and that tool/FFI/agent-list export is
removed from Rust, TypeScript and Python. The activation skill waits for the welcome, follows its
persona/signature/time instructions, replies in the same thread, and does not claim calibration
until `[AIMail] Persona applied` arrives. The RoleCalibrator prompt template and prompt-chain
recognition remain because the welcome still enters the agent through them.

Because the first pull is now a delivery prerequisite, a long-lived host adapter must keep
discovering local bindings that were written by another process (for example an activation tool
turned in the short-lived agent session while the host gateway is resident). DSH's mail hub,
DeerFlow, Hermes and OpenClaw therefore reconcile their local pull groups on a 5 s cadence;
binding-created hooks alone only reach the process that wrote the binding.

On a host whose plugin registers a gateway platform (Hermes), loading the Python entry point only
registers tools. The user must enable the platform in the host config (`platforms.aimail.enabled:
true` for Hermes) and start/restart the gateway; the platform adapter — and therefore the pull
that opens the welcome gate — is constructed only at gateway startup. Hot plugin reload does not
start a newly registered platform adapter.

The client surface has 14 tools. `role_calibrator` is not registered.

## 9. ABI 2.0

Removing the old `anchor_id`, `anchor_header`, `derive_agent_system_id`, `ensure_client_identity`
and `tool_role_calibrator` FFI exports is a breaking change. The ABI is **2.0** (not 1.x); no
deprecated shims remain. Python and TypeScript fail at native load with a diagnostic ABI-major
error when the installed addon and package disagree. The 2.0 export set is pinned by the freeze
check.
