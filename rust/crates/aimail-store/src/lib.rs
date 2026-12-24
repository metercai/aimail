//! The on-disk layout of `~/.aimail` — paths, permissions and atomic writes, nothing else.
//!
//! M1 groundwork F7–F9 (master §5.3). Three properties matter more than the code:
//!
//! * **the paths are the contract**: an adapter that invents its own directory breaks a user's
//!   data silently, so every path here is built in one place and the layout is frozen at M1
//!   sign-off (master §5.5);
//! * **permissions are set at creation**: key material is `0600` and its parents `0700`, not
//!   "chmod later", because the window between write and chmod is the window that leaks;
//! * **writes are atomic**: a half-written nonce index or key file is worse than no file, since
//!   the reader cannot tell corruption from absence.
//!
//! This crate deliberately knows nothing about crypto: it stores a seed it is given and hands it
//! back. Deciding what a key means is the host keystore's job (`aimail-host::Keystore`, F20).

#![forbid(unsafe_code)]

pub mod alias;
pub mod client;
pub mod host_runtime;
pub mod keystore;
mod keyvault;

pub use keystore::FileKeystore;
pub use keyvault::address_key_agreement_agree;
pub use keyvault::address_key_agreement_public_key;
pub use keyvault::address_vc_store_dir;
pub use keyvault::AimailDid;
pub use keyvault::AimailKeyVault;
pub use keyvault::EmailBindingVcState;
pub mod attachments;
pub mod binding;
pub mod board;
pub mod ledger;
pub mod meta;
pub mod pointer;
pub mod resources;
pub mod search;
pub mod snapshot;
pub mod thread_ledger;

use std::collections::BTreeMap;
use std::io::Write as _;
use std::path::{Path, PathBuf};

use aimail_types::{KeyPurpose, KeyRef};
use serde::{Deserialize, Serialize};

/// Private-file helpers, for callers that own a file outside the binding layout (S7-L2).
///
/// Everything the SDK writes that contains credentials or mail goes through the same two rules the
/// store uses: parents `0700`, the file created `0600` **at creation** (a write-then-chmod leaves a
/// window), and a `tmp` + rename so a crash cannot leave half a file. They are public because the
/// Python and Node sides call them instead of re-implementing `os.open(..., 0o600)` per file type.
pub mod private {
    use std::path::Path;

    pub use crate::create_private_dirs as ensure_dir;
    pub use crate::write_private as write_atomic;

    /// Append to a private file, creating it `0600` and its parent `0700`.
    ///
    /// A log cannot be replaced atomically — appending is the operation, and the mode has to be set at
    /// creation, not after.
    pub fn append_text(path: &Path, bytes: &[u8]) -> crate::StoreResult<()> {
        use std::io::Write as _;
        if let Some(parent) = path.parent() {
            ensure_dir(parent)?;
        }
        #[cfg(unix)]
        let file = {
            use std::os::unix::fs::OpenOptionsExt as _;
            std::fs::OpenOptions::new()
                .append(true)
                .create(true)
                .mode(0o600)
                .open(path)
        };
        #[cfg(not(unix))]
        let file = std::fs::OpenOptions::new()
            .append(true)
            .create(true)
            .open(path);
        let mut file = file.map_err(|error| crate::StoreError::Io(error, path.to_path_buf()))?;
        file.write_all(bytes)
            .map_err(|error| crate::StoreError::Io(error, path.to_path_buf()))?;
        Ok(())
    }

    /// Write `bytes` to `path` atomically, creating the parent as `0700` first.
    ///
    /// Returns the path, so a caller can keep its "return the Path" contract.
    pub fn write_text(path: &Path, bytes: &[u8]) -> crate::StoreResult<std::path::PathBuf> {
        if let Some(parent) = path.parent() {
            ensure_dir(parent)?;
        }
        write_atomic(path, bytes)?;
        Ok(path.to_path_buf())
    }
}

/// A store root: either one address directory, or a test fixture's temp dir.
#[derive(Debug, Clone)]
pub struct Store {
    root: PathBuf,
}

/// One key's metadata (everything except the seed).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeyMeta {
    /// What this key may be used for (N30: three uses, no substitution).
    pub purpose: KeyPurpose,
    /// Algorithm token (`ed25519` / `x25519`).
    pub algorithm: String,
    /// Unix seconds when the key was created.
    pub created_at: i64,
    /// Set when the key has been superseded; the key stays readable (rotation, not deletion).
    #[serde(default)]
    pub superseded_at: Option<i64>,
}

/// What can go wrong. Deliberately coarse: the caller maps to a mail reason or a host error.
#[derive(Debug)]
pub enum StoreError {
    /// The path could not be created or written.
    Io(std::io::Error, PathBuf),
    /// A file exists but does not parse (corruption is never "absent").
    Corrupt(PathBuf, serde_json::Error),
    /// A binding exists but its identity is not a current HostDID.
    InvalidIdentity(PathBuf, String),
    /// The search index failed. The index is a cache, so this never means mail was lost.
    Sqlite(PathBuf, String),
}

impl std::fmt::Display for StoreError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Io(error, path) => write!(f, "{}: {error}", path.display()),
            Self::Corrupt(path, error) => write!(f, "{}: {error}", path.display()),
            Self::InvalidIdentity(path, detail) => write!(f, "{}: {detail}", path.display()),
            Self::Sqlite(path, detail) => write!(f, "{}: {detail}", path.display()),
        }
    }
}

impl std::error::Error for StoreError {}

type Result<T> = std::result::Result<T, StoreError>;

/// The public alias of the crate's result, for [`private`].
pub type StoreResult<T> = std::result::Result<T, StoreError>;

impl Store {
    /// A store rooted at `root` (created on first write).
    #[must_use]
    pub fn at(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    /// The root this store writes under.
    #[must_use]
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// The address directory (what a caller thinks of as "this mailbox").
    #[must_use]
    pub fn address_dir(&self) -> PathBuf {
        self.root.clone()
    }

    // ── F7: keys ────────────────────────────────────────────────────────────────────────────

    /// `did/keys/<keyid>/` — one directory per key, so rotation never overwrites.
    #[must_use]
    pub fn key_dir(&self, key: &KeyRef) -> PathBuf {
        self.address_dir().join("did").join("keys").join(&key.0)
    }

    /// `did/keys/primary.json` — which key is current, per purpose.
    #[must_use]
    pub fn primary_path(&self) -> PathBuf {
        self.address_dir()
            .join("did")
            .join("keys")
            .join("primary.json")
    }

    /// Store a key's seed + metadata. The seed file is `0600`, its parents `0700`.
    pub fn put_key(&self, key: &KeyRef, seed: &[u8], meta: &KeyMeta) -> Result<()> {
        let dir = self.key_dir(key);
        create_private_dirs(&dir)?;
        write_private(&dir.join("seed"), seed)?;
        write_private(
            &dir.join("meta.json"),
            &serde_json::to_vec(meta).map_err(|e| StoreError::Corrupt(dir.clone(), e))?,
        )?;
        Ok(())
    }

    /// Read a key's seed. Absent ⇒ `Ok(None)`; present but unreadable ⇒ error.
    pub fn read_seed(&self, key: &KeyRef) -> Result<Option<Vec<u8>>> {
        let path = self.key_dir(key).join("seed");
        match std::fs::read(&path) {
            Ok(bytes) => Ok(Some(bytes)),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(StoreError::Io(error, path)),
        }
    }

    /// Read a key's metadata.
    pub fn read_meta(&self, key: &KeyRef) -> Result<Option<KeyMeta>> {
        let path = self.key_dir(key).join("meta.json");
        match std::fs::read(&path) {
            Ok(bytes) => serde_json::from_slice(&bytes)
                .map(Some)
                .map_err(|e| StoreError::Corrupt(path, e)),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(StoreError::Io(error, path)),
        }
    }

    /// The current key for a purpose, if one was ever set.
    pub fn primary(&self, purpose: KeyPurpose) -> Result<Option<KeyRef>> {
        let map = self.read_primary_map()?;
        Ok(map.get(&purpose).cloned().map(KeyRef::new))
    }

    /// Make `key` the current key for `purpose`.
    ///
    /// The previous primary is kept on disk and marked superseded (F7: "the old key is still
    /// readable after rotation");
    /// deleting it would make every message signed with it unverifiable.
    pub fn set_primary(&self, purpose: KeyPurpose, key: &KeyRef, now: i64) -> Result<()> {
        let previous = self.primary(purpose)?;
        if let Some(old) = previous {
            if old.0 != key.0 {
                if let Some(mut meta) = self.read_meta(&old)? {
                    meta.superseded_at = Some(now);
                    let dir = self.key_dir(&old);
                    write_private(
                        &dir.join("meta.json"),
                        &serde_json::to_vec(&meta)
                            .map_err(|e| StoreError::Corrupt(dir.clone(), e))?,
                    )?;
                }
            }
        }
        let mut map = self.read_primary_map()?;
        map.insert(purpose, key.0.clone());
        let path = self.primary_path();
        create_private_dirs(path.parent().unwrap_or(&self.root))?;
        write_private(
            &path,
            &serde_json::to_vec(&map).map_err(|e| StoreError::Corrupt(path.clone(), e))?,
        )
    }

    fn read_primary_map(&self) -> Result<BTreeMap<KeyPurpose, String>> {
        let path = self.primary_path();
        match std::fs::read(&path) {
            Ok(bytes) => serde_json::from_slice(&bytes).map_err(|e| StoreError::Corrupt(path, e)),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(BTreeMap::new()),
            Err(error) => Err(StoreError::Io(error, path)),
        }
    }

    // ── F8: the nonce index ─────────────────────────────────────────────────────────────────

    /// `nonce-index.json` — replay protection keys, with expiry (N27).
    #[must_use]
    pub fn nonce_index_path(&self) -> PathBuf {
        self.address_dir().join("nonce-index.json")
    }

    /// Record a nonce. `Ok(false)` means it was already seen and has not expired: a replay.
    ///
    /// Expired entries are dropped on the way through, so the file cannot grow without bound.
    pub fn record_nonce(&self, from: &str, nonce: &str, now: i64, ttl: i64) -> Result<bool> {
        let path = self.nonce_index_path();
        let mut index: BTreeMap<String, i64> = match std::fs::read(&path) {
            Ok(bytes) => {
                serde_json::from_slice(&bytes).map_err(|e| StoreError::Corrupt(path.clone(), e))?
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => BTreeMap::new(),
            Err(error) => return Err(StoreError::Io(error, path)),
        };
        index.retain(|_key, expires| *expires > now);

        let key = format!("{from}\u{0}{nonce}");
        if index.contains_key(&key) {
            return Ok(false);
        }
        index.insert(key, now.saturating_add(ttl));
        create_private_dirs(&self.address_dir())?;
        write_private(
            &path,
            &serde_json::to_vec(&index).map_err(|e| StoreError::Corrupt(path.clone(), e))?,
        )?;
        Ok(true)
    }

    /// How many nonces are currently on record (tests and diagnostics).
    pub fn nonce_count(&self, now: i64) -> Result<usize> {
        let path = self.nonce_index_path();
        match std::fs::read(&path) {
            Ok(bytes) => {
                let index: BTreeMap<String, i64> =
                    serde_json::from_slice(&bytes).map_err(|e| StoreError::Corrupt(path, e))?;
                Ok(index.values().filter(|expires| **expires > now).count())
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(0),
            Err(error) => Err(StoreError::Io(error, path)),
        }
    }

    // ── F9: rejection copies ───────────────────────────────────────────────────────────────

    /// `did/rejected/<mail_id>.json` — the audit copy a rejected delivery leaves behind (N33).
    #[must_use]
    pub fn rejected_dir(&self) -> PathBuf {
        self.address_dir().join("did").join("rejected")
    }

    /// Write a rejection copy. The directory is `0700`, the file `0600`.
    pub fn write_rejected(&self, mail_id: &str, payload: &[u8]) -> Result<PathBuf> {
        let dir = self.rejected_dir();
        create_private_dirs(&dir)?;
        let safe = sanitise(mail_id);
        let path = dir.join(format!("{safe}.json"));
        write_private(&path, payload)?;
        Ok(path)
    }

    /// Whether a rejection copy exists for this id.
    #[must_use]
    pub fn has_rejected(&self, mail_id: &str) -> bool {
        self.rejected_dir()
            .join(format!("{}.json", sanitise(mail_id)))
            .is_file()
    }

    // ── M1.6: the binding file ──────────────────────────────────────────────────────────────────

    /// Read the address's binding file (its name is `aimail_contract::naming::BINDING_FILE`).
    ///
    /// Returns `Ok(None)` when the file is absent (an address that was never activated) and an error
    /// when it exists but does not parse — "corrupt" and "not there" are different answers, and a
    /// caller that conflates them will mint a new key over an existing one.
    pub fn read_binding(&self) -> Result<Option<aimail_types::Binding>> {
        let path = self.binding_path();
        match std::fs::read(&path) {
            Ok(bytes) => {
                let binding: aimail_types::Binding = serde_json::from_slice(&bytes)
                    .map_err(|error| StoreError::Corrupt(path.clone(), error))?;
                validate_binding_host_identity(&binding)
                    .map_err(|detail| StoreError::InvalidIdentity(path.clone(), detail))?;
                Ok(Some(binding))
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(StoreError::Io(error, path)),
        }
    }

    /// Write the binding file atomically with `0600`.
    ///
    /// The unknown-field map is preserved on the way through (`Binding.extra`), so a gateway or a
    /// later kernel that added a field does not lose it when this side rewrites the file.
    pub fn write_binding(&self, binding: &aimail_types::Binding) -> Result<PathBuf> {
        let path = self.binding_path();
        validate_binding_host_identity(binding)
            .map_err(|detail| StoreError::InvalidIdentity(path.clone(), detail))?;
        create_private_dirs(&self.address_dir())?;
        let bytes = serde_json::to_vec_pretty(binding)
            .map_err(|error| StoreError::Corrupt(path.clone(), error))?;
        let mut with_newline = bytes;
        with_newline.push(b'\n');
        write_private(&path, &with_newline)?;
        Ok(path)
    }

    /// The binding file path — the name comes from the naming surface, not from a local string.
    #[must_use]
    pub fn binding_path(&self) -> PathBuf {
        self.address_dir()
            .join(aimail_contract::naming::BINDING_FILE)
    }
}

fn validate_binding_host_identity(
    binding: &aimail_types::Binding,
) -> std::result::Result<(), String> {
    if aimail_ident::is_valid_client_ref(&binding.host_did) {
        Ok(())
    } else {
        Err(format!(
            "host_did is not the current HostDID: {:?}",
            binding.host_did
        ))
    }
}

/// Keep a mail id usable as a file name without letting it escape the directory.
fn sanitise(id: &str) -> String {
    let cleaned: String = id
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.' {
                c
            } else {
                '_'
            }
        })
        .collect();
    if cleaned.is_empty() || cleaned == "." || cleaned == ".." {
        "unnamed".to_string()
    } else {
        cleaned
    }
}

#[cfg(unix)]
pub fn create_private_dirs(dir: &Path) -> Result<()> {
    use std::os::unix::fs::{DirBuilderExt as _, PermissionsExt as _};
    let mut builder = std::fs::DirBuilder::new();
    builder.recursive(true).mode(0o700);
    builder
        .create(dir)
        .map_err(|error| StoreError::Io(error, dir.to_path_buf()))?;
    // `DirBuilder::mode` only applies when the directory is created. An existing directory (a host
    // profile dir, or one written by an older SDK) keeps whatever mode it had — so a 0755 dir stayed
    // world-readable and D2's "private directory 0700" was only true on a fresh path. This was hidden
    // on runners whose umask is 077 (mkdir(0755) became 0700); on a umask-002 runner
    // `test_atomic_write_private_tightens_existing_wide_dir` failed with 493 (0755) != 448 (0700).
    // Tighten explicitly: this function is only reached when the caller asked for a private dir
    // (`ensure_dir_mode != None`); host-owned dirs skip it entirely.
    std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))
        .map_err(|error| StoreError::Io(error, dir.to_path_buf()))
}

#[cfg(not(unix))]
pub fn create_private_dirs(dir: &Path) -> Result<()> {
    std::fs::create_dir_all(dir).map_err(|error| StoreError::Io(error, dir.to_path_buf()))
}

/// A unique sibling for an atomic write: `<name>.<pid>.<seq>.tmp`.
///
/// Unique rather than `<path>.tmp`, because "atomic" is a promise about *one* writer and private files
/// have several: a hub restart overlaps the outgoing process's last write with the incoming one's first,
/// and the Python and Node hosts can touch the same pointer. A shared temp name makes the loser's rename
/// fail with ENOENT — that is how a status file once passed locally and died on clean CI only.
/// pid + a per-process counter is enough: these are processes on one machine, not a network.
fn temp_sibling(path: &Path) -> PathBuf {
    use std::sync::atomic::{AtomicU64, Ordering};
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let seq = SEQ.fetch_add(1, Ordering::Relaxed);
    let name = path.file_name().map_or_else(
        || "tmp".to_string(),
        |name| name.to_string_lossy().into_owned(),
    );
    path.with_file_name(format!("{name}.{}.{seq}.tmp", std::process::id()))
}

#[cfg(unix)]
pub fn write_private(path: &Path, bytes: &[u8]) -> Result<()> {
    use std::os::unix::fs::OpenOptionsExt as _;
    let tmp = temp_sibling(path);
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(&tmp)
        .map_err(|error| StoreError::Io(error, tmp.clone()))?;
    file.write_all(bytes)
        .map_err(|error| StoreError::Io(error, tmp.clone()))?;
    file.sync_all()
        .map_err(|error| StoreError::Io(error, tmp.clone()))?;
    drop(file);
    finish(tmp, path)
}

#[cfg(not(unix))]
pub fn write_private(path: &Path, bytes: &[u8]) -> Result<()> {
    let tmp = temp_sibling(path);
    std::fs::write(&tmp, bytes).map_err(|error| StoreError::Io(error, tmp.clone()))?;
    finish(tmp, path)
}

/// Rename the temp over the target, and never leave the temp behind when that fails.
fn finish(tmp: PathBuf, path: &Path) -> Result<()> {
    if let Err(error) = std::fs::rename(&tmp, path) {
        let _ = std::fs::remove_file(&tmp);
        return Err(StoreError::Io(error, path.to_path_buf()));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    #![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

    use super::*;

    fn temp_store(tag: &str) -> (Store, PathBuf) {
        let dir = std::env::temp_dir().join(format!(
            "aimail-store-test-{tag}-{}-{:?}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).expect("temp dir");
        (Store::at(dir.clone()), dir)
    }

    fn meta(purpose: KeyPurpose) -> KeyMeta {
        KeyMeta {
            purpose,
            algorithm: "ed25519".into(),
            created_at: 1_700_000_000,
            superseded_at: None,
        }
    }

    #[test]
    fn f7_two_addresses_do_not_overwrite_each_other() {
        let (a, root_a) = temp_store("a");
        let (b, root_b) = temp_store("b");
        let key = KeyRef::new("mail-signing-1");
        a.put_key(&key, b"seed-a", &meta(KeyPurpose::MailSigning))
            .expect("put a");
        b.put_key(&key, b"seed-b", &meta(KeyPurpose::MailSigning))
            .expect("put b");
        assert_eq!(
            a.read_seed(&key).expect("read").as_deref(),
            Some(&b"seed-a"[..])
        );
        assert_eq!(
            b.read_seed(&key).expect("read").as_deref(),
            Some(&b"seed-b"[..])
        );
        assert_ne!(root_a, root_b);
    }

    #[test]
    fn f7_rotation_keeps_the_old_key_readable() {
        let (store, _root) = temp_store("rotate");
        let first = KeyRef::new("mail-signing-1");
        let second = KeyRef::new("mail-signing-2");
        store
            .put_key(&first, b"one", &meta(KeyPurpose::MailSigning))
            .expect("put 1");
        store
            .set_primary(KeyPurpose::MailSigning, &first, 100)
            .expect("primary 1");
        store
            .put_key(&second, b"two", &meta(KeyPurpose::MailSigning))
            .expect("put 2");
        store
            .set_primary(KeyPurpose::MailSigning, &second, 200)
            .expect("primary 2");

        assert_eq!(
            store
                .primary(KeyPurpose::MailSigning)
                .expect("primary")
                .as_ref()
                .map(|k| k.0.clone()),
            Some("mail-signing-2".to_string())
        );
        // The superseded key still hands back its seed and says when it was superseded.
        assert_eq!(
            store.read_seed(&first).expect("read").as_deref(),
            Some(&b"one"[..])
        );
        assert_eq!(
            store
                .read_meta(&first)
                .expect("meta")
                .and_then(|m| m.superseded_at),
            Some(200)
        );
        // Purposes do not share a primary (N30).
        assert_eq!(store.primary(KeyPurpose::Client).expect("primary"), None);
    }

    #[cfg(unix)]
    #[test]
    fn f7_and_f9_permissions_are_private() {
        use std::os::unix::fs::PermissionsExt as _;
        let (store, _root) = temp_store("perms");
        let key = KeyRef::new("mail-signing-1");
        store
            .put_key(&key, b"seed", &meta(KeyPurpose::MailSigning))
            .expect("put");
        let seed = store.key_dir(&key).join("seed");
        let mode = std::fs::metadata(&seed).expect("stat").permissions().mode() & 0o777;
        assert_eq!(mode, 0o600, "key material must be 0600");
        let parent = std::fs::metadata(store.key_dir(&key))
            .expect("stat dir")
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(parent, 0o700, "key directory must be 0700");

        let path = store
            .write_rejected("mail-1", b"{\"reason\":\"signature_invalid\"}")
            .expect("reject");
        let mode = std::fs::metadata(&path).expect("stat").permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
        let dir = std::fs::metadata(store.rejected_dir())
            .expect("stat")
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(dir, 0o700);
    }

    #[test]
    fn f8_nonce_replay_and_expiry() {
        let (store, _root) = temp_store("nonce");
        assert!(store
            .record_nonce("alice@test.local", "n1", 1000, 300)
            .expect("first"));
        // Same pair inside the window is a replay.
        assert!(!store
            .record_nonce("alice@test.local", "n1", 1100, 300)
            .expect("replay"));
        // A different sender with the same nonce is not (the key is the pair).
        assert!(store
            .record_nonce("bob@test.local", "n1", 1100, 300)
            .expect("other sender"));
        assert_eq!(store.nonce_count(1100).expect("count"), 2);
        // After the TTL the entry is gone and the same nonce is accepted again.
        assert_eq!(store.nonce_count(1400).expect("count"), 0);
        assert!(store
            .record_nonce("alice@test.local", "n1", 1401, 300)
            .expect("after ttl"));
    }

    #[test]
    fn f9_rejection_copy_is_written_and_findable() {
        let (store, _root) = temp_store("rejected");
        assert!(!store.has_rejected("mail-7"));
        let path = store.write_rejected("mail-7", b"{}").expect("write");
        assert!(path.is_file());
        assert!(store.has_rejected("mail-7"));
        // A hostile id cannot escape the directory.
        let path = store
            .write_rejected("../../etc/passwd", b"{}")
            .expect("write");
        assert!(path.starts_with(store.rejected_dir()));
    }

    #[test]
    fn binding_requires_a_current_host_did() {
        let missing = serde_json::json!({
            "email": "a@test.local",
            "gateway_url": "https://gw.test",
            "domain": "test.local",
            "system_id": "system-1"
        });
        assert!(
            serde_json::from_value::<aimail_types::Binding>(missing).is_err(),
            "a legacy binding without host_did must not deserialize"
        );

        let retired_field = serde_json::json!({
            "email": "a@test.local",
            "gateway_url": "https://gw.test",
            "domain": "test.local",
            "system_id": "system-1",
            "agent_system_id": "z6Mknkm1figyGzeG2WUHoiF7C2vucmdisY3sp1pbeMcbcgyH"
        });
        assert!(
            serde_json::from_value::<aimail_types::Binding>(retired_field).is_err(),
            "the retired agent_system_id field must not satisfy host_did"
        );

        let legacy = serde_json::json!({
            "email": "a@test.local",
            "gateway_url": "https://gw.test",
            "domain": "test.local",
            "system_id": "system-1",
            "host_did": "asid_legacy"
        });
        let binding: aimail_types::Binding =
            serde_json::from_value(legacy).expect("shape is valid");
        let (store, root) = temp_store("legacy-identity");
        assert!(matches!(
            store.write_binding(&binding),
            Err(StoreError::InvalidIdentity(..))
        ));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn m16_binding_write_is_private_and_unknown_fields_survive() {
        let (store, _root) = temp_store("binding");
        let mut value = serde_json::json!({
            "email": "a@test.local",
            "gateway_url": "http://127.0.0.1:18080",
            "domain": "test.local",
            "system_id": "system-1",
            "host_did": "z6MkwWcnuhjTqA6CFy2erM144qhfjKitdmQ3cz5xHB9Anzx1",
            "did_mail": "did:key:test",
            "agent_id": "agent",
            "future_field": {"nested": 1}
        });
        value["manager_address"] = serde_json::json!("mgr@example.com");
        let binding: aimail_types::Binding = serde_json::from_value(value).expect("parse");
        let path = store.write_binding(&binding).expect("write");
        assert_eq!(
            path.file_name().and_then(|n| n.to_str()),
            Some(aimail_contract::naming::BINDING_FILE)
        );

        let back = store.read_binding().expect("read").expect("present");
        assert_eq!(back, binding);
        assert_eq!(
            back.extra.get("future_field"),
            Some(&serde_json::json!({"nested": 1})),
            "an unknown field must survive a kernel rewrite"
        );

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mode = std::fs::metadata(&path).expect("stat").permissions().mode() & 0o777;
            assert_eq!(mode, 0o600, "the binding carries an api key");
        }
    }

    #[test]
    fn corrupt_index_is_an_error_not_an_empty_index() {
        let (store, _root) = temp_store("corrupt");
        std::fs::create_dir_all(store.address_dir()).expect("dir");
        std::fs::write(store.nonce_index_path(), b"{not json").expect("write");
        let err = store
            .record_nonce("a@test.local", "n", 1, 60)
            .expect_err("must not treat corruption as empty");
        assert!(matches!(err, StoreError::Corrupt(..)), "got {err:?}");
    }
}
