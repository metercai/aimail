# AIMail Client Host Identity & AddressWorkspaceBinding (client protocol)

Status: current client protocol (2026-12-21). This note is the client-side companion to the approved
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
  `agent_system_id` / `X-Aimail-Client-Id`. The stable HostID is carried separately in activation,
  Rebind and release proofs and in AddressWorkspaceBinding.
- The client key remains in the `ClientDid` namespace. HostDID rotation leaves the HostID, local
  bindings' `host_id`, and every AddressWorkspaceBinding digest unchanged.
- Same-HostID recovery of a lost HostDID uses did-sdk `rekey` only when the current identity is
  revoked/missing. An Active identity is never silently replaced. Rekeying is local key recovery:
  old HostDID memberships still need a safety-officer activation code before the address can pull
  or send again.
- The old `clients/<AimailClientId>` directories and `clients/current`/selector pointers are not
  read or migrated.

## 2. Local binding file

Activation writes these fields in addition to the existing binding fields:

```text
email
gateway_url
system_id
agent_system_id        # current HostDID, used by pull/send auth
host_id                # stable HostID
workspace_path         # local only; raw path never leaves the Host
workspace_binding      # 64 lowercase hex (AddressWorkspaceBinding-v1)
mapping_version        # latest mapping_version returned by the Gateway
```

`anchor_id` is no longer part of the activation request or local binding. A binding must contain
`host_id`, `workspace_binding` and `agent_system_id` to be used by the new client flow.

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
files move their `agent_system_id` to the new HostDID; `host_id` and `workspace_binding` stay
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

## 7. Host / agent identity inputs

- Rust FFI: `ensure_host_identity(home, host_home)` returns `{host_id, host_did}`;
  `derive_host_id(host_home)` derives the stable ID.
- TypeScript: `getHostIdentity()`, `getHostId()`, `getAgentSystemId()`, `currentHostHome()`.
- Python: `get_host_identity()`, `get_host_id()`, `get_agent_system_id()`, `current_host_home()`.
- `rebind_client` / `leave_client_member` resolve the Host from the host home instead of a selector.
- `bind_address`, `tool_aimail_address` and their FFI wrappers take the stable `host_id` from the
  host seam; Host requests still authenticate with the current HostDID.

## 8. Welcome and identity calibration

After the first successful **new-address** activation, the Gateway queues the welcome mail
automatically (subject/body marker preserved). The client no longer calls `role_calibrator`, and
that tool/FFI/agent-list export is removed from Rust, TypeScript and Python. The activation skill
waits for the welcome, follows its persona/signature/time instructions, replies in the same thread,
and does not claim calibration until `[AIMail] Persona applied` arrives. The RoleCalibrator prompt
template and prompt-chain recognition remain because the welcome still enters the agent through
them.

The client surface has 14 tools. `role_calibrator` is not registered.
