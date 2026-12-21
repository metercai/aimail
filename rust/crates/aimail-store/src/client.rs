//! AIMail Client Host identity.
//!
//! The Host identity is did-sdk's stable-ID `SelfIdentity`: a stable HostID
//! (`host_<64 lowercase hex>`) plus the rotatable HostDID (the current client key).
//! Protocol fields such as `agent_system_id` and `X-Aimail-Client-Id` keep carrying the
//! bare HostDID.
//!
//! Layout:
//!
//! ```text
//! $AIMAIL_HOME/hosts/<HostID>/self-identity.json   # SelfIdentityManager schema v2
//! $AIMAIL_HOME/hosts/<HostID>/did/keys/            # current + historical Host keys
//! ```
//!
//! The HostID is derived from the canonical Host home and the did-sdk machine fingerprint;
//! the self-identity directory is keyed by that stable ID so a HostDID rotation or reinstall
//! does not change the Host identity. Old `clients/<AimailClientId>` directories and the
//! `clients/current` / selector pointers are not read or migrated.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use aimail_host::HostError;
use aimail_types::KeyRef;
use did_sdk::keyvault_core::{KeyAlgorithm, KeyId, KeyNamespace, KeyVault as _};
use did_sdk::{FileSelfIdentityStateStore, SelfIdentity, SelfIdentityManager, SelfIdentityState};
use sha2::{Digest, Sha256};

use crate::{create_private_dirs, AimailClientKeyVault, FileKeystore};

/// Canonical client ID: bare multibase did:key payload (`z6Mk...`). The `did:key:` method prefix
/// is the implicit default and is not stored or transmitted.
#[must_use]
pub fn normalize_client_id(input: &str) -> Option<String> {
    let bare = input
        .trim()
        .strip_prefix("did:key:")
        .unwrap_or(input.trim());
    if bare.starts_with("z6Mk")
        && bare.len() <= 128
        && bare.chars().all(|ch| ch.is_ascii_alphanumeric())
    {
        Some(bare.to_string())
    } else {
        None
    }
}

/// Whether an input names a HostDID/client id (bare or fully-qualified did:key spelling).
#[must_use]
pub fn is_client_id(input: &str) -> bool {
    normalize_client_id(input).is_some()
}

/// The stable Host identity at one point in time.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostIdentity {
    /// Stable HostID (`host_` + 64 lowercase hex).
    pub host_id: String,
    /// Current HostDID, bare did:key multibase (`z6Mk...`).
    pub host_did: String,
    /// KeyVault key reference for `host_did`.
    pub key: KeyRef,
}

/// `AIMAIL_HOME/hosts/`.
#[must_use]
pub fn hosts_root(home: &Path) -> PathBuf {
    home.join("hosts")
}

/// `AIMAIL_HOME/hosts/<HostID>/`.
#[must_use]
pub fn host_dir(home: &Path, host_id: &str) -> PathBuf {
    hosts_root(home).join(host_id)
}

/// `AIMAIL_HOME/hosts/<HostID>/did/keys/`.
#[must_use]
pub fn host_key_dir(home: &Path, host_id: &str) -> PathBuf {
    host_dir(home, host_id).join("did").join("keys")
}

/// `AIMAIL_HOME/hosts/<HostID>/self-identity.json`.
#[must_use]
pub fn host_identity_state_path(root: &Path) -> PathBuf {
    root.join("self-identity.json")
}

/// Canonical HostID inputs using did-sdk's Host helpers.
///
/// The Host home must already exist: deriving an ID from a missing path and letting a later
/// create change its canonical spelling would create a second Host identity for one profile.
pub fn host_id_for(host_home: &Path) -> Result<String, HostError> {
    let canonical = did_sdk::canonical_host_home(host_home)
        .map_err(|error| HostError::failed(format!("host home: {error}")))?;
    let fingerprint = did_sdk::machine_fingerprint()
        .map_err(|error| HostError::failed(format!("machine fingerprint: {error}")))?;
    host_id_from_parts(&canonical, &fingerprint)
}

/// Derive a HostID from explicit inputs. Exposed for diagnostics and deterministic tests.
pub fn host_id_from_parts(canonical_home: &str, fingerprint: &str) -> Result<String, HostError> {
    let id = did_sdk::derive_host_self_id(canonical_home, fingerprint)
        .map_err(|error| HostError::failed(format!("derive host id: {error}")))?;
    if !aimail_ident::is_valid_host_id(&id) {
        return Err(HostError::failed("derived host id has an invalid format"));
    }
    Ok(id)
}

fn open_host_manager(root: &Path) -> Result<SelfIdentityManager, HostError> {
    let keystore = FileKeystore::new(root);
    let vault = Arc::new(AimailClientKeyVault::new(keystore));
    let state = Arc::new(FileSelfIdentityStateStore::new(host_identity_state_path(
        root,
    )));
    futures_executor::block_on(SelfIdentityManager::open(
        vault,
        KeyNamespace::ClientDid,
        None,
        state,
    ))
    .map_err(|error| HostError::failed(format!("open Host self-identity: {error}")))
}

fn identity_to_host(root: &Path, identity: SelfIdentity) -> Result<HostIdentity, HostError> {
    identity_to_host_state(root, identity, true)
}

fn identity_to_host_state(
    root: &Path,
    identity: SelfIdentity,
    require_active: bool,
) -> Result<HostIdentity, HostError> {
    if require_active && identity.state != SelfIdentityState::Active {
        return Err(HostError::refused(format!(
            "Host identity {} is not active",
            identity.self_id
        )));
    }
    if !aimail_ident::is_valid_host_id(&identity.self_id) {
        return Err(HostError::refused(
            "Host self-identity carries an invalid HostID",
        ));
    }
    if identity.key_id.namespace() != Some(KeyNamespace::ClientDid) {
        return Err(HostError::refused(
            "Host self-identity key is not in the ClientDid namespace",
        ));
    }
    let host_did = normalize_client_id(&identity.active_did)
        .ok_or_else(|| HostError::refused("Host self-identity has no client did:key"))?;
    let local = identity
        .key_id
        .local_id()
        .filter(|value| !value.is_empty())
        .ok_or_else(|| HostError::refused("Host self-identity key has no local id"))?;
    let key = KeyRef::new(local);
    let seed = FileKeystore::new(root)
        .store()
        .read_seed(&key)
        .map_err(|error| HostError::failed(format!("read Host key: {error}")))?;
    if seed.is_none_or(|bytes| bytes.is_empty()) {
        return Err(HostError::refused(
            "Host self-identity key bytes are missing",
        ));
    }
    Ok(HostIdentity {
        host_id: identity.self_id,
        host_did,
        key,
    })
}

fn ensure_host_identity_at(home: &Path, host_id: &str) -> Result<HostIdentity, HostError> {
    let root = host_dir(home, host_id);
    create_private_dirs(&root)
        .map_err(|error| HostError::failed(format!("Host identity dir: {error}")))?;
    let manager = open_host_manager(&root)?;
    let identity =
        match futures_executor::block_on(manager.ensure(host_id, Some("AIMail Client Host"))) {
            Ok(identity) => identity,
            // Same-HostID recovery: a missing/invalid key is reconciled to Revoked by did-sdk on
            // open. Rekey only that revoked state; an Active current identity is never replaced.
            // This is local key recovery only — every old HostDID membership still requires the
            // safety officer's activation code before the address can pull/send again.
            Err(did_sdk::DidSdkError::SelfIdentityRevoked(_)) => {
                futures_executor::block_on(manager.rekey(host_id, Some("AIMail Client Host")))
                    .map_err(|error| {
                        HostError::failed(format!("rekey Host self-identity: {error}"))
                    })?
            }
            Err(error) => {
                return Err(HostError::failed(format!("Host self-identity: {error}")));
            }
        };
    identity_to_host(&root, identity)
}

/// Ensure the stable Host identity for `host_home` exists and return its current HostDID.
///
/// The Host home is the host adapter's profile home (for example `~/.dsh/profiles/web`), not
/// the address workspace and not `AIMAIL_HOME`. It must exist so its canonical path is stable.
pub fn ensure_host_identity(home: &Path, host_home: &Path) -> Result<HostIdentity, HostError> {
    let host_id = host_id_for(host_home)?;
    ensure_host_identity_at(home, &host_id)
}

/// Deterministic test/diagnostic seam: use an explicit machine fingerprint.
pub fn ensure_host_identity_with_fingerprint(
    home: &Path,
    host_home: &Path,
    fingerprint: &str,
) -> Result<HostIdentity, HostError> {
    let canonical = did_sdk::canonical_host_home(host_home)
        .map_err(|error| HostError::failed(format!("host home: {error}")))?;
    let host_id = host_id_from_parts(&canonical, fingerprint)?;
    ensure_host_identity_at(home, &host_id)
}

/// Load a Host identity by its stable HostID. Only the current Active HostDID is returned.
#[must_use]
pub fn host_identity_for(home: &Path, host_id: &str) -> Option<HostIdentity> {
    let host_id = host_id.trim();
    if !aimail_ident::is_valid_host_id(host_id) {
        return None;
    }
    let root = host_dir(home, host_id);
    if !root.is_dir() {
        return None;
    }
    let manager = open_host_manager(&root).ok()?;
    let identity = futures_executor::block_on(manager.load(host_id)).ok()??;
    identity_to_host(&root, identity).ok()
}

/// Read the Host identity for one host home without creating a new key.
#[must_use]
pub fn current_host_identity(home: &Path, host_home: &Path) -> Option<HostIdentity> {
    let host_id = host_id_for(host_home).ok()?;
    host_identity_for(home, &host_id)
}

/// Resolve the Host identity for a HostDID from local address bindings.
///
/// A binding carries both the current HostDID (`agent_system_id`) and the stable HostID.
/// This is the path client-request signing uses: it never keys an identity directory by the
/// HostDID itself.
#[must_use]
pub fn host_identity_for_client(home: &Path, client_id: &str) -> Option<HostIdentity> {
    let client_id = normalize_client_id(client_id)?;
    let mut host_ids: Vec<String> = Vec::new();
    for (_, document) in crate::binding::BindingFile::at(home).scan("") {
        if document.text("agent_system_id").trim() != client_id {
            continue;
        }
        let host_id = document.text("host_id");
        if aimail_ident::is_valid_host_id(&host_id) && !host_ids.contains(&host_id) {
            host_ids.push(host_id);
        }
    }
    for host_id in host_ids {
        if let Some(identity) = host_identity_for(home, &host_id) {
            if identity.host_did == client_id {
                return Some(identity);
            }
        }
    }
    None
}

/// The stable HostID that owns one current HostDID, resolved from local bindings.
#[must_use]
pub fn host_id_for_client(home: &Path, client_id: &str) -> Option<String> {
    host_identity_for_client(home, client_id).map(|identity| identity.host_id)
}

/// The HostID a local binding associates with one HostDID, without requiring that DID to be
/// current. Client-request signing uses this so a Rebind can still authenticate with the old
/// HostDID after the local key has already been rotated.
#[must_use]
pub fn host_id_for_any_client(home: &Path, client_id: &str) -> Option<String> {
    let client_id = normalize_client_id(client_id)?;
    for (_, document) in crate::binding::BindingFile::at(home).scan("") {
        if document.text("agent_system_id").trim() != client_id {
            continue;
        }
        let host_id = document.text("host_id");
        if aimail_ident::is_valid_host_id(&host_id) {
            return Some(host_id);
        }
    }
    None
}

/// Rotate the HostDID while keeping the stable HostID.
///
/// Returns `(previous, next)`. The old key remains in the Host's history; callers that fail
/// to complete the gateway-side Client Rebind must call [`activate_host_identity`] with the
/// old HostDID to make it current again.
pub fn rotate_host_identity(
    home: &Path,
    host_home: &Path,
) -> Result<(HostIdentity, HostIdentity), HostError> {
    rotate_host_identity_with_fingerprint(home, host_home, None)
}

/// Deterministic test/diagnostic seam for [`rotate_host_identity`].
pub fn rotate_host_identity_with_fingerprint(
    home: &Path,
    host_home: &Path,
    fingerprint: Option<&str>,
) -> Result<(HostIdentity, HostIdentity), HostError> {
    let canonical = did_sdk::canonical_host_home(host_home)
        .map_err(|error| HostError::failed(format!("host home: {error}")))?;
    let host_id = match fingerprint {
        Some(value) => host_id_from_parts(&canonical, value)?,
        None => {
            let value = did_sdk::machine_fingerprint()
                .map_err(|error| HostError::failed(format!("machine fingerprint: {error}")))?;
            host_id_from_parts(&canonical, &value)?
        }
    };
    let root = host_dir(home, &host_id);
    let manager = open_host_manager(&root)?;
    let previous = futures_executor::block_on(manager.load(&host_id))
        .map_err(|error| HostError::failed(format!("load Host self-identity: {error}")))?
        .ok_or_else(|| HostError::refused("Host identity is not initialized"))?;
    let previous = identity_to_host(&root, previous)?;
    let next = futures_executor::block_on(manager.rotate(&host_id))
        .map_err(|error| HostError::failed(format!("rotate Host self-identity: {error}")))?;
    let next = identity_to_host(&root, next)?;
    Ok((previous, next))
}

/// Re-activate a historical HostDID for a stable HostID (rollback after a failed Rebind).
pub fn activate_host_identity(
    home: &Path,
    host_id: &str,
    host_did: &str,
) -> Result<HostIdentity, HostError> {
    let host_did = normalize_client_id(host_did)
        .ok_or_else(|| HostError::refused("HostDID is not a did:key"))?;
    let manager = open_host_manager(&host_dir(home, host_id))?;
    let identity =
        futures_executor::block_on(manager.activate(host_id, &format!("did:key:{host_did}")))
            .map_err(|error| HostError::failed(format!("activate Host self-identity: {error}")))?;
    identity_to_host(&host_dir(home, host_id), identity)
}

fn sign_host_key(
    home: &Path,
    host_id: &str,
    key: &KeyRef,
    input: &[u8],
) -> Result<Vec<u8>, HostError> {
    let root = host_dir(home, host_id);
    let vault = AimailClientKeyVault::new(FileKeystore::new(&root));
    let key_id = KeyId::new(KeyNamespace::ClientDid, &key.0);
    futures_executor::block_on(vault.sign_checked(
        &key_id,
        input,
        KeyNamespace::ClientDid,
        KeyAlgorithm::Ed25519,
    ))
    .map(|signature| signature.0)
    .map_err(|error| HostError::failed(format!("Host signature: {error}")))
}

/// Sign with the current HostDID; both the stable HostID and HostDID must match.
pub fn host_sign_active(
    home: &Path,
    host_id: &str,
    client_id: &str,
    input: &[u8],
) -> Result<Vec<u8>, HostError> {
    let client_id = normalize_client_id(client_id)
        .ok_or_else(|| HostError::refused("client id is not a HostDID"))?;
    let identity = host_identity_for(home, host_id)
        .ok_or_else(|| HostError::refused("Host identity is not available"))?;
    if identity.host_did != client_id {
        return Err(HostError::refused(
            "HostDID is not the current Host self-identity",
        ));
    }
    sign_host_key(home, &identity.host_id, &identity.key, input)
}

/// Sign with the current or a historical HostDID. Used only for the two-key Client Rebind proof.
pub fn host_sign_historical(
    home: &Path,
    host_id: &str,
    client_id: &str,
    input: &[u8],
) -> Result<Vec<u8>, HostError> {
    let client_id = normalize_client_id(client_id)
        .ok_or_else(|| HostError::refused("client id is not a HostDID"))?;
    let root = host_dir(home, host_id);
    let manager = open_host_manager(&root)?;
    let want = format!("did:key:{client_id}");
    let current = futures_executor::block_on(manager.load(host_id))
        .map_err(|error| HostError::failed(format!("load Host self-identity: {error}")))?;
    let history = futures_executor::block_on(manager.history(host_id))
        .map_err(|error| HostError::failed(format!("load Host self-identity history: {error}")))?;
    let identity = current
        .into_iter()
        .chain(history)
        .find(|entry| entry.active_did == want && entry.state != SelfIdentityState::Revoked)
        .ok_or_else(|| HostError::refused("HostDID is not part of this Host identity"))?;
    let host = identity_to_host_state(&root, identity, false)?;
    sign_host_key(home, host_id, &host.key, input)
}

/// Member rows visible locally for one HostDID and gateway (`gateway_url` empty means all).
pub fn client_memberships(
    home: &Path,
    client_id: &str,
    gateway_url: &str,
) -> Vec<(String, String)> {
    let want_gateway = gateway_url.trim_end_matches('/');
    let mut rows = Vec::new();
    for (_, document) in crate::binding::BindingFile::at(home).scan("") {
        if document.text("agent_system_id").trim() != client_id {
            continue;
        }
        let doc_gateway = document
            .text("gateway_url")
            .trim_end_matches('/')
            .to_string();
        if !want_gateway.is_empty() && doc_gateway != want_gateway {
            continue;
        }
        let email = document.text("email").trim().to_lowercase();
        let system_id = document.text("system_id").trim().to_string();
        if email.is_empty() || system_id.is_empty() {
            continue;
        }
        rows.push((email, system_id));
    }
    rows.sort();
    rows.dedup();
    rows
}

/// Canonical membership hash shared with the Gateway (`address|system_id` lines).
#[must_use]
pub fn membership_hash(rows: &[(String, String)]) -> String {
    let mut lines: Vec<String> = rows
        .iter()
        .map(|(address, system_id)| {
            format!("{}|{}", address.trim().to_lowercase(), system_id.trim())
        })
        .collect();
    lines.sort();
    if lines.is_empty() {
        return format!("{:x}", Sha256::digest(b""));
    }
    format!(
        "{:x}",
        Sha256::digest(format!("{}\n", lines.join("\n")).as_bytes())
    )
}

/// Canonical `AIMail-ClientJoin-v2` preimage (shared with the Gateway verifier).
#[allow(clippy::too_many_arguments)]
pub fn client_join_preimage(
    system_id: &str,
    client_id: &str,
    host_id: &str,
    email: &str,
    did_api: &str,
    code_hash: &str,
    workspace_binding: &str,
    nonce: &str,
    timestamp: i64,
) -> Result<Vec<u8>, HostError> {
    for (field, value) in [
        ("system_id", system_id),
        ("client_id", client_id),
        ("host_id", host_id),
        ("email", email),
        ("did_api", did_api),
        ("code_hash", code_hash),
        ("workspace_binding", workspace_binding),
        ("nonce", nonce),
    ] {
        if value.contains('\n') || value.contains('\r') {
            return Err(HostError::refused(format!("{field} must be a single line")));
        }
    }
    if !aimail_ident::is_valid_host_id(host_id.trim()) {
        return Err(HostError::refused("host_id is not a stable HostID"));
    }
    if !valid_workspace_binding(workspace_binding) {
        return Err(HostError::refused(
            "workspace_binding is not an AddressWorkspaceBinding-v1 digest",
        ));
    }
    let client_id = client_id.strip_prefix("did:key:").unwrap_or(client_id);
    Ok(format!(
        "AIMail-ClientJoin-v2\n{system_id}\n{client_id}\n{host_id}\n{}\n{did_api}\n{code_hash}\n{workspace_binding}\n{nonce}\n{timestamp}\n",
        email.trim().to_lowercase()
    )
    .into_bytes())
}

/// Sign a Client Join-v2 proof with the active HostDID for `host_id`.
#[allow(clippy::too_many_arguments)]
pub fn client_join_proof(
    home: &Path,
    host_id: &str,
    client_id: &str,
    system_id: &str,
    email: &str,
    did_api: &str,
    code_hash: &str,
    workspace_binding: &str,
    nonce: &str,
    timestamp: i64,
) -> Result<String, HostError> {
    let client_id = normalize_client_id(client_id)
        .ok_or_else(|| HostError::refused("client id is not a HostDID"))?;
    let preimage = client_join_preimage(
        system_id,
        &client_id,
        host_id,
        email,
        did_api,
        code_hash,
        workspace_binding,
        nonce,
        timestamp,
    )?;
    let signature = host_sign_active(home, host_id, &client_id, &preimage)?;
    Ok(aimail_protocol::mail::base64url_encode(&signature))
}

/// Whether `value` is a 64-character lowercase hex workspace binding digest.
#[must_use]
pub fn valid_workspace_binding(value: &str) -> bool {
    value.trim().len() == 64
        && value
            .trim()
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
}

/// Canonical `AIMail-ClientRebind-v2` preimage.
#[must_use]
pub fn client_rebind_preimage(
    system_ids: &[String],
    membership_hash: &str,
    host_id: &str,
    old_client_id: &str,
    new_client_id: &str,
    nonce: &str,
    timestamp_ms: u64,
) -> Vec<u8> {
    let mut systems: Vec<String> = system_ids
        .iter()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
        .collect();
    systems.sort();
    systems.dedup();
    let old_client_id = old_client_id
        .strip_prefix("did:key:")
        .unwrap_or(old_client_id);
    let new_client_id = new_client_id
        .strip_prefix("did:key:")
        .unwrap_or(new_client_id);
    format!(
        "AIMail-ClientRebind-v2\n{}\n{membership_hash}\n{host_id}\n{old_client_id}\n{new_client_id}\n{nonce}\n{timestamp_ms}\n",
        systems.join(",")
    )
    .into_bytes()
}

/// Sign a Client Rebind-v2 proof. `client_id` may be the historical old HostDID.
#[allow(clippy::too_many_arguments)]
pub fn client_rebind_proof(
    home: &Path,
    host_id: &str,
    client_id: &str,
    system_ids: &[String],
    membership_hash: &str,
    old_client_id: &str,
    new_client_id: &str,
    nonce: &str,
    timestamp_ms: u64,
) -> Result<String, HostError> {
    let preimage = client_rebind_preimage(
        system_ids,
        membership_hash,
        host_id,
        old_client_id,
        new_client_id,
        nonce,
        timestamp_ms,
    );
    let signature = host_sign_historical(home, host_id, client_id, &preimage)?;
    Ok(aimail_protocol::mail::base64url_encode(&signature))
}

/// Canonical `AIMail-AddressRelease-v1` preimage.
#[allow(clippy::too_many_arguments)]
pub fn address_release_preimage(
    system_id: &str,
    client_id: &str,
    host_id: &str,
    email: &str,
    workspace_binding: &str,
    nonce: &str,
    timestamp: i64,
) -> Result<Vec<u8>, HostError> {
    for (field, value) in [
        ("system_id", system_id),
        ("client_id", client_id),
        ("host_id", host_id),
        ("email", email),
        ("workspace_binding", workspace_binding),
        ("nonce", nonce),
    ] {
        if value.contains('\n') || value.contains('\r') {
            return Err(HostError::refused(format!("{field} must be a single line")));
        }
    }
    if !aimail_ident::is_valid_host_id(host_id.trim()) {
        return Err(HostError::refused("host_id is not a stable HostID"));
    }
    if !valid_workspace_binding(workspace_binding) {
        return Err(HostError::refused(
            "workspace_binding is not an AddressWorkspaceBinding-v1 digest",
        ));
    }
    let client_id = client_id.strip_prefix("did:key:").unwrap_or(client_id);
    Ok(format!(
        "AIMail-AddressRelease-v1\n{system_id}\n{client_id}\n{host_id}\n{}\n{workspace_binding}\n{nonce}\n{timestamp}\n",
        email.trim().to_lowercase()
    )
    .into_bytes())
}

/// Sign an Address Release proof with the active HostDID for `host_id`.
#[allow(clippy::too_many_arguments)]
pub fn address_release_proof(
    home: &Path,
    host_id: &str,
    client_id: &str,
    system_id: &str,
    email: &str,
    workspace_binding: &str,
    nonce: &str,
    timestamp: i64,
) -> Result<String, HostError> {
    let client_id = normalize_client_id(client_id)
        .ok_or_else(|| HostError::refused("client id is not a HostDID"))?;
    let preimage = address_release_preimage(
        system_id,
        &client_id,
        host_id,
        email,
        workspace_binding,
        nonce,
        timestamp,
    )?;
    let signature = host_sign_active(home, host_id, &client_id, &preimage)?;
    Ok(aimail_protocol::mail::base64url_encode(&signature))
}

/// Load a Host identity directly from one `hosts/<HostID>/` directory (backup verification).
#[must_use]
pub fn host_identity_in_dir(root: &Path, host_id: &str) -> Option<HostIdentity> {
    if !root.is_dir() || !aimail_ident::is_valid_host_id(host_id) {
        return None;
    }
    let manager = open_host_manager(root).ok()?;
    let identity = futures_executor::block_on(manager.load(host_id)).ok()??;
    identity_to_host(root, identity).ok()
}

/// Read one Host identity file without touching the network.
#[must_use]
pub fn host_identity_for_path(root: &Path) -> Option<HostIdentity> {
    if !root.is_dir() {
        return None;
    }
    let name = root.file_name()?.to_str()?;
    host_identity_in_dir(root, name)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

    use super::*;

    const HOST_ID: &str = "host_0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
    const BINDING: &str = "1ca93fb661cba2d5a7e8cccfc261e72411b641880e5b4cd90412966cc5cb3fe4";

    fn temp_path(tag: &str) -> PathBuf {
        std::env::temp_dir().join(format!(
            "aimail-host-{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ))
    }

    fn setup(tag: &str) -> (PathBuf, PathBuf) {
        let root = temp_path(tag);
        let home = root.join("aimail");
        let host_home = root.join("agent-profile");
        std::fs::create_dir_all(&home).expect("home");
        std::fs::create_dir_all(&host_home).expect("host home");
        (home, host_home)
    }

    #[test]
    fn host_identity_is_stable_under_rotation_and_reinstall() {
        let (home, host_home) = setup("stable");
        let first =
            ensure_host_identity_with_fingerprint(&home, &host_home, "fp-1").expect("first host");
        assert!(first.host_id.starts_with("host_"));
        assert_eq!(first.host_id.len(), 69);
        assert!(first.host_did.starts_with("z6Mk"));
        assert!(host_identity_state_path(&host_dir(&home, &first.host_id)).is_file());
        assert!(host_key_dir(&home, &first.host_id).is_dir());

        let again =
            ensure_host_identity_with_fingerprint(&home, &host_home, "fp-1").expect("again");
        assert_eq!(again.host_id, first.host_id);
        assert_eq!(again.host_did, first.host_did);

        let (previous, rotated) =
            rotate_host_identity_with_fingerprint(&home, &host_home, Some("fp-1")).expect("rotate");
        assert_eq!(previous.host_id, rotated.host_id);
        assert_eq!(rotated.host_id, first.host_id);
        assert_ne!(previous.host_did, rotated.host_did);
        assert_eq!(
            host_identity_for(&home, &first.host_id)
                .expect("current")
                .host_did,
            rotated.host_did
        );
        assert_eq!(
            activate_host_identity(&home, &first.host_id, &previous.host_did)
                .expect("rollback")
                .host_did,
            previous.host_did
        );

        // Same home + fingerprint after losing the local state produces the same HostID and a
        // fresh HostDID: the stable identity is the HostID, not the key.
        let old_host_id = first.host_id.clone();
        std::fs::remove_dir_all(hosts_root(&home)).expect("remove host state");
        let reinstalled =
            ensure_host_identity_with_fingerprint(&home, &host_home, "fp-1").expect("reinstall");
        assert_eq!(reinstalled.host_id, old_host_id);
        assert_ne!(reinstalled.host_did, first.host_did);
        let _ = std::fs::remove_dir_all(home.parent().expect("root"));
    }

    #[test]
    fn host_homes_and_fingerprints_separate_host_ids_in_one_aimail_home() {
        let (home, host_home) = setup("separate");
        let other_home = home.parent().expect("root").join("other-profile");
        let same_home_other_machine = home.parent().expect("root").join("machine-profile");
        std::fs::create_dir_all(&other_home).expect("other home");
        std::fs::create_dir_all(&same_home_other_machine).expect("machine home");
        let a = ensure_host_identity_with_fingerprint(&home, &host_home, "fp-1").expect("a");
        let b = ensure_host_identity_with_fingerprint(&home, &other_home, "fp-1").expect("b");
        let c = ensure_host_identity_with_fingerprint(&home, &host_home, "fp-2").expect("c");
        assert_ne!(a.host_id, b.host_id);
        assert_ne!(a.host_id, c.host_id);
        assert_ne!(a.host_did, b.host_did);
        let _ = std::fs::remove_dir_all(home.parent().expect("root"));
    }

    #[test]
    fn a_lost_key_rekeys_under_the_same_host_id_without_touching_an_active_key() {
        let (home, host_home) = setup("rekey");
        let first = ensure_host_identity_with_fingerprint(&home, &host_home, "fp-rekey")
            .expect("first host");
        // An intact Active identity is returned unchanged (no silent key replacement).
        let unchanged = ensure_host_identity_with_fingerprint(&home, &host_home, "fp-rekey")
            .expect("unchanged");
        assert_eq!(unchanged.host_did, first.host_did);

        // Simulate losing the current Host key while the HostID state remains.
        let seed = host_key_dir(&home, &first.host_id)
            .join(&first.key.0)
            .join("seed");
        assert!(seed.is_file());
        std::fs::remove_file(&seed).expect("remove seed");
        let recovered =
            ensure_host_identity_with_fingerprint(&home, &host_home, "fp-rekey").expect("rekey");
        assert_eq!(recovered.host_id, first.host_id, "HostID stays stable");
        assert_ne!(
            recovered.host_did, first.host_did,
            "a fresh HostDID is minted"
        );
        assert_eq!(
            host_identity_for(&home, &first.host_id)
                .expect("current recovered")
                .host_did,
            recovered.host_did
        );
        // The lost HostDID is no longer usable for local signing.
        assert!(host_sign_active(&home, &first.host_id, &first.host_did, b"old").is_err());
        let _ = std::fs::remove_dir_all(home.parent().expect("root"));
    }

    #[test]
    fn client_join_preimage_is_the_wire_format() {
        let preimage = client_join_preimage(
            "system-1",
            "did:key:client",
            HOST_ID,
            "Alice@Test.Local",
            "did:key:api",
            "codehash",
            BINDING,
            "nonce",
            100,
        )
        .expect("preimage");
        assert_eq!(
            String::from_utf8(preimage).unwrap(),
            format!(
                "AIMail-ClientJoin-v2\nsystem-1\nclient\n{HOST_ID}\nalice@test.local\ndid:key:api\ncodehash\n{BINDING}\nnonce\n100\n"
            )
        );
        assert!(client_join_preimage(
            "system-1",
            "client",
            "host_bad",
            "a@test.local",
            "did:key:api",
            "hash",
            BINDING,
            "nonce",
            100
        )
        .is_err());
    }

    #[test]
    fn client_rebind_and_release_preimages_are_v2_and_v1() {
        let preimage = client_rebind_preimage(
            &["sys2".to_string(), "sys1".to_string()],
            "hash",
            HOST_ID,
            "did:key:old",
            "did:key:new",
            "nonce",
            100,
        );
        assert_eq!(
            String::from_utf8(preimage).unwrap(),
            format!("AIMail-ClientRebind-v2\nsys1,sys2\nhash\n{HOST_ID}\nold\nnew\nnonce\n100\n")
        );
        let release = address_release_preimage(
            "system-1",
            "did:key:client",
            HOST_ID,
            "Alice@Test.Local",
            BINDING,
            "release-nonce",
            123,
        )
        .expect("release preimage");
        assert_eq!(
            String::from_utf8(release).unwrap(),
            format!(
                "AIMail-AddressRelease-v1\nsystem-1\nclient\n{HOST_ID}\nalice@test.local\n{BINDING}\nrelease-nonce\n123\n"
            )
        );
    }

    #[test]
    fn client_rebind_preimage_and_membership_hash_are_pinned() {
        let preimage = client_rebind_preimage(
            &["sys2".to_string(), "sys1".to_string()],
            "hash",
            "host_0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
            "did:key:old",
            "did:key:new",
            "nonce",
            100,
        );
        assert_eq!(
            String::from_utf8(preimage).unwrap(),
            "AIMail-ClientRebind-v2\nsys1,sys2\nhash\nhost_0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef\nold\nnew\nnonce\n100\n"
        );
        let rows = vec![
            ("b@test.local".to_string(), "sys2".to_string()),
            ("a@test.local".to_string(), "sys1".to_string()),
        ];
        assert_eq!(
            membership_hash(&rows),
            "141b1ec9c33cf1a417827e3a97fe7204a5df9604f815723eab73db845b137d99"
        );
    }

    #[test]
    fn two_hosts_in_one_aimail_home_get_separate_identities_and_keys() {
        let (home, host_home) = setup("two-hosts");
        let other_home = home.parent().expect("root").join("profile-b");
        std::fs::create_dir_all(&other_home).expect("other");
        let a = ensure_host_identity_with_fingerprint(&home, &host_home, "fp-1").expect("a");
        let b = ensure_host_identity_with_fingerprint(&home, &other_home, "fp-1").expect("b");
        assert_ne!(a.host_id, b.host_id);
        assert_ne!(a.host_did, b.host_did);
        assert_ne!(a.key, b.key);
        let _ = std::fs::remove_dir_all(home.parent().expect("root"));
    }

    #[test]
    fn proof_signatures_verify_against_the_host_did() {
        let (home, host_home) = setup("proofs");
        let host =
            ensure_host_identity_with_fingerprint(&home, &host_home, "fp-proof").expect("host");
        let proof = client_join_proof(
            &home,
            &host.host_id,
            &host.host_did,
            "system-1",
            "a@test.local",
            "did:key:api",
            "codehash",
            BINDING,
            "nonce",
            100,
        )
        .expect("join proof");
        let preimage = client_join_preimage(
            "system-1",
            &host.host_did,
            &host.host_id,
            "a@test.local",
            "did:key:api",
            "codehash",
            BINDING,
            "nonce",
            100,
        )
        .expect("preimage");
        let signature = aimail_protocol::mail::base64url_decode(&proof).expect("base64url");
        let did = format!("did:key:{}", host.host_did);
        let public = did_sdk::crypto::decode_did_key_pubkey(&did).expect("public");
        assert!(did_sdk::crypto::ed25519::verify(
            &public, &preimage, &signature
        ));

        let release = address_release_proof(
            &home,
            &host.host_id,
            &host.host_did,
            "system-1",
            "a@test.local",
            BINDING,
            "release-nonce",
            123,
        )
        .expect("release proof");
        let release_preimage = address_release_preimage(
            "system-1",
            &host.host_did,
            &host.host_id,
            "a@test.local",
            BINDING,
            "release-nonce",
            123,
        )
        .expect("release preimage");
        let signature = aimail_protocol::mail::base64url_decode(&release).expect("base64url");
        assert!(did_sdk::crypto::ed25519::verify(
            &public,
            &release_preimage,
            &signature
        ));
        let _ = std::fs::remove_dir_all(home.parent().expect("root"));
    }

    #[test]
    fn host_identity_can_be_resolved_from_a_local_binding_for_signing() {
        let (home, host_home) = setup("binding-host");
        let host =
            ensure_host_identity_with_fingerprint(&home, &host_home, "fp-binding").expect("host");
        let doc = crate::binding::BindingDoc::parse(
            serde_json::json!({
                "email": "a@test.local",
                "gateway_url": "http://gw.invalid",
                "system_id": "sys1",
                "agent_system_id": host.host_did,
                "host_id": host.host_id,
                "workspace_binding": BINDING,
            })
            .to_string()
            .as_bytes(),
        )
        .expect("doc");
        crate::binding::BindingFile::at(&home)
            .write("sys1", "a@test.local", &doc)
            .expect("binding");
        let resolved = host_identity_for_client(&home, &host.host_did).expect("resolved");
        assert_eq!(resolved.host_id, host.host_id);
        assert_eq!(
            host_id_for_client(&home, &host.host_did),
            Some(host.host_id.clone())
        );
        assert!(host_sign_active(&home, &resolved.host_id, &host.host_did, b"hello").is_ok());
        let _ = std::fs::remove_dir_all(home.parent().expect("root"));
    }
}
