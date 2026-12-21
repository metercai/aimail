//! Encrypted backup/restore for one AIMail Client Host identity.
//!
//! The bundle contains the stable HostID directory (`self-identity.json` and `did/keys/`) for
//! one Host. It is an operator tool for the same host/machine: restore refuses an existing
//! target and verifies that the reconstructed state still exposes the recorded HostID and
//! HostDID. The old `clients/<AimailClientId>` layout and its selector pointers are not read.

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

const MAGIC: &[u8] = b"AIMAIL-HOST-BACKUP-v1\n";
const SALT_LEN: usize = 16;
const NONCE_LEN: usize = 24;
const MIN_PASSWORD: usize = 8;
const BUNDLE_VERSION: u8 = 2;

#[derive(Debug, Serialize, Deserialize)]
struct BackupBundle {
    version: u8,
    host_id: String,
    host_did: String,
    created_at: u64,
    /// Paths relative to `AIMAIL_HOME/hosts/<HostID>/`.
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
        .map_err(|_| HostError::failed("backup path outside Host identity root"))?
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
    host_id: &str,
) -> Result<BTreeMap<String, Vec<u8>>, HostError> {
    let target = client::host_dir(home, host_id);
    if !target.is_dir() {
        return Err(HostError::refused("Host identity directory does not exist"));
    }
    let mut files = BTreeMap::new();
    collect_file(&target, &target, &mut files)?;
    if files.is_empty() {
        return Err(HostError::refused("no Host identity files to back up"));
    }
    Ok(files)
}

/// Create an encrypted backup for one Host identity. The caller supplies an independent passphrase.
pub fn backup_client(home: &Path, host_id: &str, password: &str) -> Result<Vec<u8>, HostError> {
    password_ok(password)?;
    let host_id = host_id.trim();
    if !aimail_ident::is_valid_host_id(host_id) {
        return Err(HostError::refused("invalid HostID"));
    }
    let Some(identity) = client::host_identity_for(home, host_id) else {
        return Err(HostError::refused("Host identity is not available"));
    };
    let files = collect_backup_files(home, host_id)?;
    let bundle = BackupBundle {
        version: BUNDLE_VERSION,
        host_id: host_id.to_string(),
        host_did: identity.host_did.clone(),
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

/// Restore an encrypted Host identity backup and verify the recorded HostID/HostDID.
pub fn restore_client(home: &Path, bytes: &[u8], password: &str) -> Result<String, HostError> {
    password_ok(password)?;
    if !bytes.starts_with(MAGIC) {
        return Err(HostError::refused("not an AIMail Host identity backup"));
    }
    let body = &bytes[MAGIC.len()..];
    if body.len() < SALT_LEN + NONCE_LEN {
        return Err(HostError::refused("truncated Host identity backup"));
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
    if bundle.version != BUNDLE_VERSION {
        return Err(HostError::refused(
            "unsupported Host identity backup version",
        ));
    }
    let host_id = bundle.host_id.trim().to_string();
    if !aimail_ident::is_valid_host_id(&host_id) {
        return Err(HostError::refused("backup has no valid HostID"));
    }
    if client::normalize_client_id(&bundle.host_did).is_none() || bundle.files.is_empty() {
        return Err(HostError::refused("backup has no valid HostDID"));
    }
    let hosts = client::hosts_root(home);
    let target = client::host_dir(home, &host_id);
    if target.exists() {
        return Err(HostError::refused("Host identity directory already exists"));
    }
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or_default();
    let temp = hosts.join(format!(".restore-{}-{stamp}", std::process::id()));
    create_private_dirs(&temp)
        .map_err(|error| HostError::failed(format!("restore temp: {error}")))?;
    let cleanup = |temp: &Path| {
        let _ = fs::remove_dir_all(temp);
    };
    for (path, encoded) in &bundle.files {
        let Some(relative) = safe_bundle_path(path) else {
            cleanup(&temp);
            return Err(HostError::refused("unsafe path in Host identity backup"));
        };
        let Some(data) = aimail_protocol::mail::base64url_decode(encoded) else {
            cleanup(&temp);
            return Err(HostError::refused(
                "invalid encoded file in Host identity backup",
            ));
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
    let Some(loaded) = client::host_identity_in_dir(&temp, &host_id) else {
        cleanup(&temp);
        return Err(HostError::refused(
            "backup did not reproduce a usable Host identity",
        ));
    };
    if loaded.host_id != host_id || loaded.host_did != bundle.host_did {
        cleanup(&temp);
        return Err(HostError::refused(
            "restored Host identity does not match the backup",
        ));
    }
    create_private_dirs(&hosts)
        .map_err(|error| HostError::failed(format!("hosts dir: {error}")))?;
    fs::rename(&temp, &target).map_err(|error| {
        cleanup(&temp);
        HostError::failed(format!("restore adopt: {error}"))
    })?;
    Ok(host_id)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

    use super::*;
    use std::fs;

    fn temp_home(tag: &str) -> (PathBuf, PathBuf) {
        let root = std::env::temp_dir().join(format!(
            "aimail-host-backup-{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let home = root.join("aimail");
        let host_home = root.join("profile");
        fs::create_dir_all(&home).expect("home");
        fs::create_dir_all(&host_home).expect("profile");
        (home, host_home)
    }

    #[test]
    fn encrypted_backup_restores_the_same_host_id_and_did() {
        let (home, host_home) = temp_home("roundtrip");
        let host =
            client::ensure_host_identity_with_fingerprint(&home, &host_home, "fp-backup").unwrap();
        let backup =
            backup_client(&home, &host.host_id, "correct horse battery staple").expect("backup");
        assert!(backup.starts_with(MAGIC));
        assert!(!backup.windows(14).any(|window| window == b"aimail-client"));
        fs::remove_dir_all(client::hosts_root(&home)).unwrap();
        let restored =
            restore_client(&home, &backup, "correct horse battery staple").expect("restore");
        assert_eq!(restored, host.host_id);
        let current = client::host_identity_for(&home, &host.host_id).expect("restored");
        assert_eq!(current.host_did, host.host_did);
        let _ = fs::remove_dir_all(home.parent().expect("root"));
    }

    #[test]
    fn wrong_password_and_existing_target_are_refused() {
        let (home, host_home) = temp_home("refusals");
        let host =
            client::ensure_host_identity_with_fingerprint(&home, &host_home, "fp-refuse").unwrap();
        let backup = backup_client(&home, &host.host_id, "correct horse battery staple").unwrap();
        assert!(restore_client(&home, &backup, "wrong password").is_err());
        let (other, other_home) = temp_home("other");
        let _ =
            client::ensure_host_identity_with_fingerprint(&other, &other_home, "fp-other").unwrap();
        assert!(restore_client(&home, &backup, "correct horse battery staple").is_err());
        let _ = fs::remove_dir_all(home.parent().expect("root"));
        let _ = fs::remove_dir_all(other.parent().expect("root"));
    }

    #[test]
    fn a_backup_with_changed_ciphertext_is_refused() {
        let (home, host_home) = temp_home("tamper");
        let host =
            client::ensure_host_identity_with_fingerprint(&home, &host_home, "fp-tamper").unwrap();
        let mut backup =
            backup_client(&home, &host.host_id, "correct horse battery staple").unwrap();
        let last = backup.len() - 1;
        backup[last] ^= 0x01;
        let (other, _) = temp_home("tamper-restore");
        assert!(restore_client(&other, &backup, "correct horse battery staple").is_err());
        let _ = fs::remove_dir_all(home.parent().expect("root"));
        let _ = fs::remove_dir_all(other.parent().expect("root"));
    }
}
