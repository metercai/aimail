# AIMail Client Host Identity & AddressWorkspaceBinding (client protocol)

Status: current client protocol (2026-12-23). This note is the client-side companion to the approved
host identity / address binding design. It describes what the AIMail SDK, its host adapters and
native bindings implement and what the Gateway verifies.

## 1. Host identity

Client Host identity is did-sdk `HostRuntime`: a stable HostID plus the current HostDID. The host
adapter's long-lived process is the Host main and owns the Host home. Its state lives under:

```text
<host_home>/.aimail-host/          # did-sdk HostRuntime state (HostSeed, HostKeyBinding chain, home lock)
```

- The Host home is the host adapter's profile/gateway-instance home (for example
  `~/.dsh/profiles/web`, `~/.pi`, `~/.openclaw`), not the address workspace and not `AIMAIL_HOME`.
  did-sdk derives the stable HostID from the canonical Host home and the selected hardware/system
  provider; the raw provider value never enters AIMail protocol fields.
- The Host must be initialized explicitly once during provisioning. Python:
  `aimail-agent host-init --host-home <home> [--trust-roots-file <json>]`. SDK code: `initialize_host_identity(host_home)` /
  `initializeHostIdentity(hostHome)`. Normal startup, business requests and ordinary FFI calls only
  open (`open_host_identity` / `openHostIdentity`); a missing, corrupt or hardware-mismatched Host
  fails closed. There is no lazy creation or implicit recovery.
- The protocol keeps carrying the **HostDID** (bare did:key) in
  `host_did` / `X-Aimail-Client-Id`. The stable HostID is carried separately in activation,
  release proofs and in AddressWorkspaceBinding.
- HostDID rotation is deferred in this stage (R1). The current HostDID is the only client key; the
  old Client Rebind and rollback paths are removed. A later sub-stage will rotate via HostRuntime
  generation plus HostIdentityAnchor/currentness and authority HostBinding updates; old HostDIDs
  are never reactivated.
- The old `$AIMAIL_HOME/hosts/<HostID>/` SelfIdentity state, `clients/<AimailClientId>` directories
  and selector pointers are not read, migrated or created. Legacy hardware-fingerprint environment
  overrides are not read.
- Host state loss is fail-closed: a missing Host can only be explicitly initialized again (minting a
  new HostDID); old address bindings do not become valid automatically.

### 1.1 Principal/key field split

- `host_id` is the stable Host principal identifier.
- `host_did` is the current HostDID client key. It replaces the retired `agent_system_id`
  binding/config field; that name is no longer a protocol identity and is not read,
  derived, or accepted as an alias.
- `X-Aimail-Client-Id` still carries the current `host_did` (the self-certifying client key).
  It is not a stable HostID: the Gateway indexes pull membership and the pull slot by this key.
  HostDID rotation is deferred; `host_id` and the workspace-binding digest are independent of it.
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
activation stamp, the single address Ed25519 DID (`did_mail`) and its `key_agreement_public_key`.
A legacy/keyless binding is refused (`not-provenanced`) even if it otherwise looks armable; there
is no compatibility mode.

## 3. AddressWorkspaceBinding-v1

```text
workspace_binding =
  lowerhex(SHA256("AddressWorkspaceBinding-v1" || NUL || lower(email) ||
                  NUL || host_id || NUL || canonical_workspace_path))
```

`canonical_workspace_path` is the realpath of the local workspace. The Gateway receives only the
digest. HostDID is deliberately absent; the digest stays stable across the later HostDID-rotation
flow when it is introduced.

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
<address_did>
<sha256(code)>
<workspace_binding>
<nonce>
<timestamp>
```

The client calls the public activation preflight with the code, `host_id`, the current
HostKeyBinding hash and its generation. When the Gateway returns an
`address_host_binding_offer.claims` object, the client asks the open HostRuntime to produce its
Host acceptance proof for those exact claims and adds both to the activation request:

```json
{
  "host_binding_claims": {"issuer": "did:key:…", "subject_kind": "address", "…": "…"},
  "host_binding_acceptance": {"purpose": "…", "payload_hash": "…", "…": "…"}
}
```

The Gateway commits that AddressHostBinding atomically with the AddressWorkspaceBinding, using the
same validity window. If the preflight returns `address_host_binding_error`, the bind is refused
before activation. A preflight response with no offer field is handled as the older-Gateway
compatibility path; Gateways configured with an Address HostBinding authority always offer the
binding and reject DID activation without it.

The response confirms `host_id`, `workspace_binding`, `mapping_version`, `binding_state` (`active`),
the current `address_host_binding_hash`/`subject_host` and the existing address/EmailBindingVC
fields. The client verifies the echoed HostID/digest and writes the new fields locally; it never
writes the raw workspace path to the Gateway.

### Host-grounded EmailBindingVC

AIMail now consumes did-sdk's host-grounded `EmailBindingVC` profile
(`credential.email-binding-vc/v1`). A credential is locally valid only when it carries
`issuer_host`, `subject_host` and the separate top-level Host proof and both the issuer proof and
the Host proof verify. EmailBindingVCs issued by the old keyless/generic path are no longer
`Valid` and cannot authorize mail signing. The Gateway still performs the authority-side
ParticipantHostBinding / AddressHostBinding checks before issuing; AIMail verifies the resulting
issuer and Host proofs offline for mail signing.

AIMail's EmailBinding Anchor claim verification also uses did-sdk's host-grounded Anchor profile
check. A hostless `EmailBinding` Anchor is not accepted as proof of the sender's email binding;
the received attestation must carry the Gateway Host profile, issuer Host proof and subject Host.

Recipient key discovery uses the same EmailBinding anchor v2: one by-email attested read yields the
address DID, normalized email and `keyAgreementPublicKey`. The host-grounded claim check (profile
`anchor.email-binding/v2`), payload hash/public_payload and issuer Host evidence all apply before
the sealed send wraps content to that key. There is no separate KeyEncryption anchor or key list;
`credentialStatus.anchorId` of the EmailBindingVC points to this same anchor.

AnchorProof trust roots live only in the Host's signed `host-trust-roots` document. The first
did-sdk Host initialization selects an explicit trust-roots file (`--trust-roots-file` on the
`host-init` commands, `trust_roots_file` in the Python SDK, `trustRootsFile` in the TS SDK) or
did-sdk's compiled bundle; after that one write, verification reads the Host store document only,
and a root change is did-sdk `replace_trust_roots`. AIMail no longer accepts a per-product
`AIMAIL_ATTESTATION_TRUST_ROOT`, source trust-root map, or compiled fallback. Verifier paths use
did-sdk `AnchorVerifier` (AnchorProof-v1 plus the frozen claim registry) and the Host binding's
`host_id` selects which open Host's roots apply.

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

## 5. HostDID rotation (deferred, R1)

The old `AIMail-ClientRebind-v2` protocol and the `activate_host_identity` rollback were removed with
the legacy SelfIdentity storage. This stage exposes neither HostDID rotation nor rollback; the
current HostDID stays fixed. A later sub-stage will implement rotation through HostRuntime
generation, HostIdentityAnchor/currentness and authority HostBinding updates. Old Rebind credentials
and HostID-less proofs are not part of the current acceptance path.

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

- Rust FFI: `initialize_host_identity(host_home)` / `open_host_identity(host_home)` return the
  identity object (`host_id`, the protocol `host_did`, and HostRuntime metadata such as the full
  did:key form, Host home, generation and HKB hash). The old `ensure_host_identity`, `derive_host_id`
  and `rebind_client` exports are removed.
- TypeScript: `initializeHostIdentity()`, `openHostIdentity()`, `getHostIdentity()`, `getHostId()`,
  `getHostDid()`, `currentHostHome()`. Python: `initialize_host_identity()`, `open_host_identity()`,
  `get_host_identity()`, `get_host_id()`, `get_host_did()`, `current_host_home()`.
- Python provisioning command: `aimail-agent host-init --host-home <host-profile-home> [--trust-roots-file <json>]`. Host
  adapters must call the explicit initialization API in their provisioning step; normal startup
  only opens.
- `leave_client_member` signs through the already-open HostRuntime. `rebind_client` is removed.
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
and `tool_role_calibrator` FFI exports (and, with the HostRuntime migration, the legacy
`ensure_host_identity` / `derive_host_id` / `rebind_client` exports while adding explicit
`initialize_host_identity` / `open_host_identity`) keeps this on the unreleased ABI **2.0** line; no
deprecated shims remain. Python and TypeScript fail at native load with a diagnostic ABI-major
error when the installed addon and package disagree. The current export set is pinned by the freeze
check.
