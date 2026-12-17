//! Encrypted backup/restore for one AIMail Client key.
//!
//! Format: magic || salt(16) || nonce(24) || XChaCha20-Poly1305 ciphertext. The key is derived from
//! an operator passphrase with Argon2, and the plaintext bundle contains the client key files plus
//! the local selector pointers that name this client. A restore verifies that the reconstructed key
//! reproduces the original `did:key`; it never creates a new identity.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Component, Path, PathBuf};

use argon2::Argon2;
use chacha20poly1305::aead::{Aead, KeyInit};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use serde::{Deserialize, Serialize};

use aimail_host::HostError;

use crate::client;
use crate::{create_private_dirs, write_private};

const MAGIC: &[u8] = b"AIMAIL-CLIENT-BACKUP-v1\n";
const SALT_LEN: usize = 16;
const NONCE_LEN: usize = 24;
const MIN_PASSWORD: usize = 8;

#[derive(Debug, Serialize, Deserialize)]
struct BackupBundle {
    version: u8,
    client_id: String,
    created_at: u64,
    /// Paths relative to `AIMAIL_HOME/clients/`.
    files: BTreeMap<String, String>,
}

fn password_ok(password: &str) -> Result<(), HostError> {
    if password.len() < MIN_PASSWORD {
        return Err(HostError::refused(format!(
            "backup password must be at least {MIN_PASSWORD} characters"
        )));
    }
    Ok(())
}

fn key_from_password(password: &str, salt: &[u8]) -> Result<[u8; 32], HostError> {
    let mut key = [0u8; 32];
    Argon2::default()
        .hash_password_into(password.as_bytes(), salt, &mut key)
        .map_err(|error| HostError::failed(format!("backup key derivation: {error}")))?;
    Ok(key)
}

fn collect_file(
    base: &Path,
    path: &Path,
    out: &mut BTreeMap<String, Vec<u8>>,
) -> Result<(), HostError> {
    let metadata = fs::symlink_metadata(path)
        .map_err(|error| HostError::failed(format!("backup stat: {error}")))?;
    let file_type = metadata.file_type();
    if file_type.is_symlink() {
        return Err(HostError::refused("backup refuses symlinks"));
    }
    if file_type.is_dir() {
        let entries = fs::read_dir(path)
            .map_err(|error| HostError::failed(format!("backup read dir: {error}")))?;
        for entry in entries {
            let entry =
                entry.map_err(|error| HostError::failed(format!("backup entry: {error}")))?;
            collect_file(base, &entry.path(), out)?;
        }
        return Ok(());
    }
    if !file_type.is_file() {
        return Ok(());
    }
    let relative = path
        .strip_prefix(base)
        .map_err(|_| HostError::failed("backup path outside clients root"))?
        .components()
        .map(|component| match component {
            Component::Normal(value) => value.to_string_lossy().to_string(),
            _ => String::new(),
        })
        .filter(|value| !value.is_empty())
        .collect::<Vec<_>>()
        .join("/");
    if relative.is_empty() || relative.split('/').any(|part| part == "..") {
        return Err(HostError::refused("unsafe backup path"));
    }
    let bytes =
        fs::read(path).map_err(|error| HostError::failed(format!("backup read: {error}")))?;
    out.insert(relative, bytes);
    Ok(())
}

fn collect_backup_files(
    home: &Path,
    client_id: &str,
) -> Result<BTreeMap<String, Vec<u8>>, HostError> {
    let clients = client::clients_root(home);
    let mut files = BTreeMap::new();
    let target = client::client_dir(home, client_id);
    if !target.is_dir() {
        return Err(HostError::refused("client key directory does not exist"));
    }
    // All key material under clients/<id>/ (did/keys/...).
    collect_file(&clients, &target, &mut files)?;
    // Selector pointers and the current pointer are not secret; including them makes a same-host
    // restore select the restored key instead of generating a new client identity.
    let hosts = clients.join(".hosts");
    if let Ok(entries) = fs::read_dir(&hosts) {
        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_file() {
                continue;
            }
            if fs::read_to_string(&path)
                .map(|value| value.trim() == client_id)
                .unwrap_or(false)
            {
                collect_file(&clients, &path, &mut files)?;
            }
        }
    }
    let current = client::current_client_path(home);
    if fs::read_to_string(&current)
        .map(|value| value.trim() == client_id)
        .unwrap_or(false)
    {
        collect_file(&clients, &current, &mut files)?;
    }
    if files.is_empty() {
        return Err(HostError::refused("no client files to back up"));
    }
    Ok(files)
}

/// Create an encrypted backup for one client. The caller supplies an independent passphrase.
pub fn backup_client(home: &Path, client_id: &str, password: &str) -> Result<Vec<u8>, HostError> {
    password_ok(password)?;
    let Some(client_id) = client::normalize_client_id(client_id) else {
        return Err(HostError::refused("invalid client id"));
    };
    if client::client_identity_for(home, &client_id).is_none() {
        return Err(HostError::refused("client key is not available"));
    }
    let files = collect_backup_files(home, &client_id)?;
    let bundle = BackupBundle {
        version: 1,
        client_id: client_id.clone(),
        created_at: std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|duration| duration.as_secs())
            .unwrap_or_default(),
        files: files
            .into_iter()
            .map(|(path, bytes)| (path, aimail_protocol::mail::base64url_encode(&bytes)))
            .collect(),
    };
    let plaintext = serde_json::to_vec(&bundle)
        .map_err(|error| HostError::failed(format!("backup encode: {error}")))?;
    let mut salt = [0u8; SALT_LEN];
    let mut nonce = [0u8; NONCE_LEN];
    getrandom::fill(&mut salt)
        .map_err(|error| HostError::failed(format!("backup salt: {error}")))?;
    getrandom::fill(&mut nonce)
        .map_err(|error| HostError::failed(format!("backup nonce: {error}")))?;
    let key = key_from_password(password, &salt)?;
    let cipher = XChaCha20Poly1305::new((&key).into());
    let ciphertext = cipher
        .encrypt(XNonce::from_slice(&nonce), plaintext.as_slice())
        .map_err(|_| HostError::failed("backup encryption failed"))?;
    let mut out = Vec::with_capacity(MAGIC.len() + SALT_LEN + NONCE_LEN + ciphertext.len());
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&salt);
    out.extend_from_slice(&nonce);
    out.extend_from_slice(&ciphertext);
    Ok(out)
}

fn safe_bundle_path(path: &str) -> Option<PathBuf> {
    if path.is_empty() || path.starts_with('/') || path.contains('\\') {
        return None;
    }
    let mut out = PathBuf::new();
    for part in path.split('/') {
        if part.is_empty() || part == "." || part == ".." {
            return None;
        }
        out.push(part);
    }
    Some(out)
}

/// Restore an encrypted backup and verify that it reproduces its original client DID.
///
/// Refuses to overwrite an existing client key directory, and refuses to interpret an unmatched
/// key as a new identity.
pub fn restore_client(home: &Path, bytes: &[u8], password: &str) -> Result<String, HostError> {
    password_ok(password)?;
    if !bytes.starts_with(MAGIC) {
        return Err(HostError::refused("not an AIMail client backup"));
    }
    let body = &bytes[MAGIC.len()..];
    if body.len() < SALT_LEN + NONCE_LEN {
        return Err(HostError::refused("truncated client backup"));
    }
    let (salt, rest) = body.split_at(SALT_LEN);
    let (nonce, ciphertext) = rest.split_at(NONCE_LEN);
    let key = key_from_password(password, salt)?;
    let cipher = XChaCha20Poly1305::new((&key).into());
    let plaintext = cipher
        .decrypt(XNonce::from_slice(nonce), ciphertext)
        .map_err(|_| HostError::refused("backup decryption failed"))?;
    let bundle: BackupBundle = serde_json::from_slice(&plaintext)
        .map_err(|error| HostError::failed(format!("backup decode: {error}")))?;
    if bundle.version != 1 {
        return Err(HostError::refused("unsupported client backup version"));
    }
    let Some(client_id) = client::normalize_client_id(&bundle.client_id) else {
        return Err(HostError::refused("backup has no valid client identity"));
    };
    if bundle.files.is_empty() {
        return Err(HostError::refused("backup has no valid client identity"));
    }
    let clients = client::clients_root(home);
    let target = client::client_dir(home, &client_id);
    if target.exists() {
        return Err(HostError::refused("client key directory already exists"));
    }
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or_default();
    let temp = clients.join(format!(".restore-{}-{stamp}", std::process::id()));
    create_private_dirs(&temp)
        .map_err(|error| HostError::failed(format!("restore temp: {error}")))?;
    let cleanup = |temp: &Path| {
        let _ = fs::remove_dir_all(temp);
    };
    for (path, encoded) in &bundle.files {
        let Some(relative) = safe_bundle_path(path) else {
            cleanup(&temp);
            return Err(HostError::refused("unsafe path in client backup"));
        };
        if relative.components().next().map(|c| c.as_os_str())
            != Some(std::ffi::OsStr::new(&client_id))
            && relative.components().next().map(|c| c.as_os_str())
                != Some(std::ffi::OsStr::new(".hosts"))
            && relative.as_os_str() != "current"
        {
            cleanup(&temp);
            return Err(HostError::refused("unexpected path in client backup"));
        }
        let Some(data) = aimail_protocol::mail::base64url_decode(encoded) else {
            cleanup(&temp);
            return Err(HostError::refused("invalid encoded file in client backup"));
        };
        let destination = temp.join(relative);
        if let Some(parent) = destination.parent() {
            if let Err(error) = create_private_dirs(parent) {
                cleanup(&temp);
                return Err(HostError::failed(format!("restore dir: {error}")));
            }
        }
        if let Err(error) = write_private(&destination, &data) {
            cleanup(&temp);
            return Err(HostError::failed(format!("restore write: {error}")));
        }
    }
    let staged_client = temp.join(&client_id);
    let Some((loaded_id, _)) = client::client_identity_in_dir(&staged_client, &client_id) else {
        cleanup(&temp);
        return Err(HostError::refused(
            "backup did not reproduce a usable client key",
        ));
    };
    if loaded_id != client_id {
        cleanup(&temp);
        return Err(HostError::refused(
            "restored client DID does not match backup",
        ));
    }
    create_private_dirs(&clients)
        .map_err(|error| HostError::failed(format!("clients dir: {error}")))?;
    fs::rename(&staged_client, &target).map_err(|error| {
        cleanup(&temp);
        HostError::failed(format!("restore adopt: {error}"))
    })?;
    // Restore selector pointers that named this client. The current pointer is restored last.
    let staged_hosts = temp.join(".hosts");
    if let Ok(entries) = fs::read_dir(&staged_hosts) {
        let target_hosts = clients.join(".hosts");
        create_private_dirs(&target_hosts)
            .map_err(|error| HostError::failed(format!("restore selector dir: {error}")))?;
        for entry in entries.flatten() {
            if !entry.path().is_file() {
                continue;
            }
            let name = entry.file_name();
            let destination = target_hosts.join(name);
            if destination.exists() {
                continue;
            }
            let bytes = match fs::read(entry.path()) {
                Ok(bytes) => bytes,
                Err(error) => {
                    cleanup(&temp);
                    return Err(HostError::failed(format!("restore selector read: {error}")));
                }
            };
            if let Err(error) = write_private(&destination, &bytes) {
                cleanup(&temp);
                return Err(HostError::failed(format!("restore selector: {error}")));
            }
        }
    }
    let staged_current = temp.join("current");
    if staged_current.is_file() {
        let destination = client::current_client_path(home);
        if !destination.exists() {
            let bytes = fs::read(&staged_current)
                .map_err(|error| HostError::failed(format!("restore current read: {error}")))?;
            write_private(&destination, &bytes)
                .map_err(|error| HostError::failed(format!("restore current: {error}")))?;
        }
    }
    cleanup(&temp);
    Ok(client_id)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

    use super::*;
    use std::fs;

    fn temp_home(tag: &str) -> PathBuf {
        std::env::temp_dir().join(format!(
            "aimail-client-backup-{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ))
    }

    #[test]
    fn encrypted_backup_restores_the_same_client_did_and_selector() {
        let home = temp_home("roundtrip");
        let (client_id, _) = client::ensure_client_identity_for(&home, "selector").unwrap();
        let seed_path = client::client_key_dir(&home, &client_id).join("primary.json");
        assert!(seed_path.is_file());
        let backup =
            backup_client(&home, &client_id, "correct horse battery staple").expect("backup");
        assert!(backup.starts_with(MAGIC));
        assert!(!backup.windows(32).any(|window| window == b"aimail-client")); // no plaintext marker
        fs::remove_dir_all(client::clients_root(&home)).unwrap();
        let restored =
            restore_client(&home, &backup, "correct horse battery staple").expect("restore");
        assert_eq!(restored, client_id);
        assert_eq!(
            client::current_client_identity_for(&home, "selector")
                .expect("selector")
                .0,
            client_id
        );
        let _ = fs::remove_dir_all(&home);
    }

    #[test]
    fn wrong_password_and_existing_target_are_refused() {
        let home = temp_home("refusals");
        let (client_id, _) = client::ensure_client_identity_for(&home, "selector").unwrap();
        let backup = backup_client(&home, &client_id, "correct horse battery staple").unwrap();
        assert!(restore_client(&home, &backup, "wrong password").is_err());
        let other = temp_home("other");
        let _ = client::ensure_client_identity_for(&other, "selector").unwrap();
        assert!(restore_client(&home, &backup, "correct horse battery staple").is_err());
        let _ = fs::remove_dir_all(&home);
        let _ = fs::remove_dir_all(&other);
    }

    #[test]
    fn a_backup_with_changed_ciphertext_is_refused() {
        let home = temp_home("tamper");
        let (client_id, _) = client::ensure_client_identity_for(&home, "selector").unwrap();
        let mut backup = backup_client(&home, &client_id, "correct horse battery staple").unwrap();
        let last = backup.len() - 1;
        backup[last] ^= 0x01;
        let other = temp_home("tamper-restore");
        assert!(restore_client(&other, &backup, "correct horse battery staple").is_err());
        let _ = fs::remove_dir_all(&home);
        let _ = fs::remove_dir_all(&other);
    }
}
