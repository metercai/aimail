//! AIMail Client identity keystore.
//!
//! The client key lives outside any address directory:
//! `AIMAIL_HOME/clients/<AimailClientId>/did/keys/`.
//! This module only manages generation/lookup of that key and its identity pointer.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use aimail_host::HostError;
use aimail_types::{KeyPurpose, KeyRef};
use did_sdk::keyvault_core::{KeyAlgorithm, KeyId, KeyNamespace, KeyVault as _};
use did_sdk::{FileSelfIdentityStateStore, SelfIdentityManager};
use sha2::{Digest, Sha256};

use crate::{create_private_dirs, write_private, AimailClientKeyVault, FileKeystore};

/// `AIMAIL_HOME/clients/`.
#[must_use]
pub fn clients_root(home: &Path) -> PathBuf {
    home.join("clients")
}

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

/// Whether an input names a client ID (bare or fully-qualified did:key spelling).
#[must_use]
pub fn is_client_id(input: &str) -> bool {
    normalize_client_id(input).is_some()
}

/// `AIMAIL_HOME/clients/<AimailClientId>/`.
#[must_use]
pub fn client_dir(home: &Path, client_id: &str) -> PathBuf {
    let id = normalize_client_id(client_id).unwrap_or_else(|| "invalid".to_string());
    clients_root(home).join(id)
}

/// `AIMAIL_HOME/clients/<AimailClientId>/did/keys/`.
#[must_use]
pub fn client_key_dir(home: &Path, client_id: &str) -> PathBuf {
    client_dir(home, client_id).join("did").join("keys")
}

/// The single current-client pointer (`AIMAIL_HOME/clients/current`).
#[must_use]
pub fn current_client_path(home: &Path) -> PathBuf {
    clients_root(home).join("current")
}

fn selector_pointer_path(home: &Path, selector: &str) -> PathBuf {
    let digest = format!("{:x}", Sha256::digest(selector.as_bytes()));
    clients_root(home).join(".hosts").join(digest)
}

fn read_selector_current(home: &Path, selector: &str) -> Option<String> {
    fs::read_to_string(selector_pointer_path(home, selector))
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
}

fn write_selector_current(home: &Path, selector: &str, client_id: &str) -> Result<(), HostError> {
    let path = selector_pointer_path(home, selector);
    if let Some(parent) = path.parent() {
        create_private_dirs(parent)
            .map_err(|error| HostError::failed(format!("client selector dir: {error}")))?;
    }
    write_private(&path, client_id.as_bytes())
        .map_err(|error| HostError::failed(format!("client selector pointer: {error}")))
}

fn read_current(home: &Path) -> Option<String> {
    fs::read_to_string(current_client_path(home))
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
}

fn write_current(home: &Path, client_id: &str) -> Result<(), HostError> {
    create_private_dirs(&clients_root(home))
        .map_err(|error| HostError::failed(format!("clients dir: {error}")))?;
    write_private(&current_client_path(home), client_id.as_bytes())
        .map_err(|error| HostError::failed(format!("client pointer: {error}")))
}

fn client_identity_state_path(root: &Path) -> PathBuf {
    root.join("did").join("self-identity.json")
}

fn client_manager(ks: FileKeystore, root: &Path) -> Option<SelfIdentityManager> {
    let vault = Arc::new(AimailClientKeyVault::new(ks));
    let state = Arc::new(FileSelfIdentityStateStore::new(client_identity_state_path(
        root,
    )));
    futures_executor::block_on(SelfIdentityManager::open(
        vault,
        KeyNamespace::ClientDid,
        None,
        state,
    ))
    .ok()
}

fn load_client_at(root: &Path, client_id: &str) -> Option<(String, KeyRef)> {
    let client_id = normalize_client_id(client_id)?;
    let ks = FileKeystore::new(root);
    let manager = client_manager(ks.clone(), root)?;
    let did = format!("did:key:{client_id}");
    let identity = futures_executor::block_on(manager.load(&did)).ok()??;
    let key = KeyRef::new(identity.key_id.local_id()?);
    ks.store().read_seed(&key).ok()?.as_ref()?;
    Some((client_id, key))
}

fn load_client(home: &Path, client_id: &str) -> Option<(String, KeyRef)> {
    let client_id = normalize_client_id(client_id)?;
    load_client_at(&client_dir(home, &client_id), &client_id)
}

fn scan_clients(home: &Path) -> Option<(String, KeyRef)> {
    let root = clients_root(home);
    let entries = fs::read_dir(&root).ok()?;
    let mut found: Vec<(String, KeyRef)> = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        let Some(name) = path.file_name().and_then(|value| value.to_str()) else {
            continue;
        };
        if normalize_client_id(name).is_none() {
            continue;
        }
        if let Some(found_identity) = load_client(home, name) {
            found.push(found_identity);
        }
    }
    found.sort_by(|a, b| a.0.cmp(&b.0));
    found.into_iter().next()
}

fn generate_client(
    home: &Path,
    selector: Option<&str>,
    activate: bool,
) -> Result<(String, KeyRef), HostError> {
    let root = clients_root(home);
    create_private_dirs(&root)
        .map_err(|error| HostError::failed(format!("clients dir: {error}")))?;
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or_default();
    let temp = root.join(format!(".pending-client-{}-{stamp}", std::process::id()));
    create_private_dirs(&temp)
        .map_err(|error| HostError::failed(format!("client temp: {error}")))?;
    create_private_dirs(&temp.join("did"))
        .map_err(|error| HostError::failed(format!("client did dir: {error}")))?;
    let ks = FileKeystore::new(&temp);
    let manager = match client_manager(ks.clone(), &temp) {
        Some(manager) => manager,
        None => {
            let _ = fs::remove_dir_all(&temp);
            return Err(HostError::failed("open client did-sdk lifecycle"));
        }
    };
    let identity = match futures_executor::block_on(manager.generate(None)) {
        Ok(identity) => identity,
        Err(error) => {
            let _ = fs::remove_dir_all(&temp);
            return Err(HostError::failed(format!(
                "client did-sdk lifecycle: {error}"
            )));
        }
    };
    let did = identity.active_did;
    let key = match identity.key_id.local_id() {
        Some(local) => KeyRef::new(local),
        None => {
            let _ = fs::remove_dir_all(&temp);
            return Err(HostError::failed("client key has no local id"));
        }
    };
    let client_id = normalize_client_id(&did).ok_or_else(|| {
        let _ = fs::remove_dir_all(&temp);
        HostError::failed("generated client key did is not a did:key")
    })?;
    let target = client_dir(home, &client_id);
    if target.exists() {
        let _ = fs::remove_dir_all(&temp);
        return Err(HostError::refused(format!(
            "client key directory already exists for {client_id}"
        )));
    }
    if let Err(error) = fs::rename(&temp, &target) {
        let _ = fs::remove_dir_all(&temp);
        return Err(HostError::failed(format!("client adopt: {error}")));
    }
    if activate {
        write_current(home, &client_id)?;
        if let Some(selector) = selector {
            write_selector_current(home, selector, &client_id)?;
        }
    }
    Ok((client_id, key))
}

/// Generate a new client key without changing the current/selector pointers.
pub fn create_client_identity(home: &Path) -> Result<(String, KeyRef), HostError> {
    generate_client(home, None, false)
}

/// Point the current client and (when provided) the host selector at an existing client key.
pub fn activate_client_identity(
    home: &Path,
    selector: &str,
    client_id: &str,
) -> Result<(), HostError> {
    load_client(home, client_id)
        .ok_or_else(|| HostError::refused("client key is not available"))?;
    write_current(home, client_id)?;
    if !selector.trim().is_empty() {
        write_selector_current(home, selector, client_id)?;
    }
    Ok(())
}

/// Read the selected client identity without creating one.
pub fn current_client_identity_for(home: &Path, selector: &str) -> Option<(String, KeyRef)> {
    let selector = selector.trim();
    if selector.is_empty() {
        return current_client_identity(home);
    }
    let client_id = read_selector_current(home, selector)?;
    load_client(home, &client_id)
}

/// Remove one generated client key directory (used when a failed Rebind must discard its new key).
pub fn remove_client_identity(home: &Path, client_id: &str) {
    let _ = fs::remove_dir_all(client_dir(home, client_id));
}

/// Member rows visible locally for one client and gateway (`gateway_url` empty means all).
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

/// Canonical `AIMail-ClientRebind-v1` preimage.
#[must_use]
pub fn client_rebind_preimage(
    system_ids: &[String],
    membership_hash: &str,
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
        "AIMail-ClientRebind-v1\n{}\n{membership_hash}\n{old_client_id}\n{new_client_id}\n{nonce}\n{timestamp_ms}\n",
        systems.join(",")
    )
    .into_bytes()
}

/// Sign `AIMail-ClientRebind-v1` with a client key, returning base64url.
#[allow(clippy::too_many_arguments)]
pub fn client_rebind_proof(
    home: &Path,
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
        old_client_id,
        new_client_id,
        nonce,
        timestamp_ms,
    );
    let signature = client_sign(home, client_id, &preimage)?;
    Ok(aimail_protocol::mail::base64url_encode(&signature))
}

/// Load a client identity directly from its key directory (restore verification).
pub fn client_identity_in_dir(dir: &Path, client_id: &str) -> Option<(String, KeyRef)> {
    load_client_at(dir, client_id)
}

/// Load one specific client identity by its `did:key` id, if the key exists.
pub fn client_identity_for(home: &Path, client_id: &str) -> Option<(String, KeyRef)> {
    load_client(home, client_id)
}

/// Canonical `AIMail-ClientJoin-v1` preimage (shared with the Gateway verifier).
#[allow(clippy::too_many_arguments)]
pub fn client_join_preimage(
    system_id: &str,
    client_id: &str,
    email: &str,
    did_api: &str,
    code_hash: &str,
    anchor_id: &str,
    nonce: &str,
    timestamp: i64,
) -> Result<Vec<u8>, HostError> {
    for (field, value) in [
        ("system_id", system_id),
        ("client_id", client_id),
        ("email", email),
        ("did_api", did_api),
        ("code_hash", code_hash),
        ("anchor_id", anchor_id),
        ("nonce", nonce),
    ] {
        if value.contains('\n') || value.contains('\r') {
            return Err(HostError::refused(format!("{field} must be a single line")));
        }
    }
    let client_id = client_id.strip_prefix("did:key:").unwrap_or(client_id);
    Ok(format!(
        "AIMail-ClientJoin-v1\n{system_id}\n{client_id}\n{}\n{did_api}\n{code_hash}\n{anchor_id}\n{nonce}\n{timestamp}\n",
        email.trim().to_lowercase()
    )
    .into_bytes())
}

/// Sign the client membership join preimage with the named client key. Returns base64url.
#[allow(clippy::too_many_arguments)]
pub fn client_join_proof(
    home: &Path,
    client_id: &str,
    system_id: &str,
    email: &str,
    did_api: &str,
    code_hash: &str,
    anchor_id: &str,
    nonce: &str,
    timestamp: i64,
) -> Result<String, HostError> {
    let (_, key) = load_client(home, client_id)
        .ok_or_else(|| HostError::refused("client key is not available"))?;
    let client_id = normalize_client_id(client_id)
        .ok_or_else(|| HostError::refused("client_id is not a client did:key"))?;
    let preimage = client_join_preimage(
        system_id, &client_id, email, did_api, code_hash, anchor_id, nonce, timestamp,
    )?;
    let sig = FileKeystore::new(client_dir(home, &client_id)).sign_for(
        KeyPurpose::Client,
        &key,
        &preimage,
    )?;
    Ok(aimail_protocol::mail::base64url_encode(&sig))
}

/// Sign bytes with the named client key.
pub fn client_sign(home: &Path, client_id: &str, input: &[u8]) -> Result<Vec<u8>, HostError> {
    let (normalized, key) = load_client(home, client_id)
        .ok_or_else(|| HostError::refused("client key is not available"))?;
    let vault = AimailClientKeyVault::new(FileKeystore::new(client_dir(home, &normalized)));
    let key_id = KeyId::new(KeyNamespace::ClientDid, &key.0);
    futures_executor::block_on(vault.sign_checked(
        &key_id,
        input,
        KeyNamespace::ClientDid,
        KeyAlgorithm::Ed25519,
    ))
    .map(|signature| signature.0)
    .map_err(|error| HostError::failed(format!("client sign: {error}")))
}

/// Read the current client identity, if one exists. Does not create a key.
pub fn current_client_identity(home: &Path) -> Option<(String, KeyRef)> {
    if let Some(client_id) = read_current(home) {
        if let Some(identity) = load_client(home, &client_id) {
            return Some(identity);
        }
    }
    if let Some(identity) = scan_clients(home) {
        let _ = write_current(home, &identity.0);
        return Some(identity);
    }
    None
}

/// Ensure the current client identity exists, generating a key if necessary.
///
/// The returned client ID is the ED25519 `did:key` of the client key. The key is stored at
/// `AIMAIL_HOME/clients/<AimailClientId>/did/keys/`.
pub fn ensure_client_identity(home: &Path) -> Result<(String, KeyRef), HostError> {
    if let Some(identity) = current_client_identity(home) {
        return Ok(identity);
    }
    generate_client(home, None, true)
}

/// Ensure the client identity selected by a host-local selector.
///
/// The selector is the host's stable per-profile key (the legacy derivation is a suitable opaque
/// selector); it is not sent to the Gateway. Different selectors can select different client keys
/// in the same `AIMAIL_HOME`.
pub fn ensure_client_identity_for(
    home: &Path,
    selector: &str,
) -> Result<(String, KeyRef), HostError> {
    let selector = selector.trim();
    if selector.is_empty() {
        return ensure_client_identity(home);
    }
    if let Some(client_id) = read_selector_current(home, selector) {
        if let Some(identity) = load_client(home, &client_id) {
            return Ok(identity);
        }
    }
    generate_client(home, Some(selector), true)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

    use super::*;

    fn temp_home(tag: &str) -> PathBuf {
        std::env::temp_dir().join(format!(
            "aimail-client-{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ))
    }

    #[test]
    fn client_identity_is_generated_at_the_frozen_path_and_reused() {
        let home = temp_home("path");
        let (id, key) = ensure_client_identity(&home).expect("client");
        assert!(id.starts_with("z6Mk"));
        assert!(client_key_dir(&home, &id)
            .join(&key.0)
            .join("seed")
            .is_file());
        assert_eq!(
            std::fs::read_to_string(current_client_path(&home))
                .expect("pointer")
                .trim(),
            id
        );

        let (again, again_key) = ensure_client_identity(&home).expect("again");
        assert_eq!(again, id);
        assert_eq!(again_key, key);
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn client_identity_state_is_persisted_and_legacy_keys_are_not_adopted() {
        let home = temp_home("legacy");
        let (id, key) = ensure_client_identity(&home).expect("client");
        let state = client_identity_state_path(&client_dir(&home, &id));
        assert!(state.is_file(), "client state must be persisted");
        assert!(client_key_dir(&home, &id)
            .join(&key.0)
            .join("seed")
            .is_file());
        std::fs::remove_file(current_client_path(&home)).expect("remove pointer");
        std::fs::remove_file(&state).expect("remove state");
        assert!(
            current_client_identity(&home).is_none(),
            "pre-v0.5 client keys without self-identity state must not be adopted"
        );
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn current_pointer_can_be_rebuilt_from_the_client_directory() {
        let home = temp_home("scan");
        let (id, key) = ensure_client_identity(&home).expect("client");
        std::fs::remove_file(current_client_path(&home)).expect("remove pointer");
        let (found, found_key) = current_client_identity(&home).expect("scan");
        assert_eq!(found, id);
        assert_eq!(found_key, key);
        assert!(current_client_path(&home).is_file());
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn client_join_preimage_is_the_wire_format() {
        let preimage = client_join_preimage(
            "system-1",
            "did:key:client",
            "Alice@Test.Local",
            "did:key:api",
            "codehash",
            "anchor",
            "nonce",
            100,
        )
        .expect("preimage");
        assert_eq!(
            String::from_utf8(preimage).unwrap(),
            "AIMail-ClientJoin-v1\nsystem-1\nclient\nalice@test.local\ndid:key:api\ncodehash\nanchor\nnonce\n100\n"
        );
    }

    #[test]
    fn client_rebind_preimage_and_membership_hash_are_pinned() {
        let preimage = client_rebind_preimage(
            &["sys2".to_string(), "sys1".to_string()],
            "hash",
            "did:key:old",
            "did:key:new",
            "nonce",
            100,
        );
        assert_eq!(
            String::from_utf8(preimage).unwrap(),
            "AIMail-ClientRebind-v1\nsys1,sys2\nhash\nold\nnew\nnonce\n100\n"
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
    fn host_selectors_select_distinct_client_keys_in_one_home() {
        let home = temp_home("selector");
        let (a, a_key) = ensure_client_identity_for(&home, "profile-a").expect("a");
        let (b, b_key) = ensure_client_identity_for(&home, "profile-b").expect("b");
        assert_ne!(a, b);
        assert_ne!(a_key, b_key);
        assert_eq!(
            ensure_client_identity_for(&home, "profile-a")
                .expect("a2")
                .0,
            a
        );
        assert_eq!(
            ensure_client_identity_for(&home, "profile-b")
                .expect("b2")
                .0,
            b
        );
        let _ = std::fs::remove_dir_all(&home);
    }
}
