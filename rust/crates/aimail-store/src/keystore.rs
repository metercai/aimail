//! The file-backed address `Keystore` (M2.2).
//!
//! The bytes live under the frozen layout the store already owns — `did/keys/<keyid>/seed` +
//! `meta.json`, `did/keys/primary.json` — and the cryptography is the upstream did-sdk
//! primitives. The placement rules (one address leaf, `0600`/`0700`, rotation never overwrites)
//! remain this crate's frozen surface.
//!
//! User-visible signing (send and activation) goes through did-sdk's `sign_with_did` via the
//! address `AimailDid`; [`FileKeystore`] owns key material and layout.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use aimail_host::{HostError, Keystore};
use aimail_types::{Binding, KeyPurpose, KeyRef, PublicKey};
use did_sdk::crypto::ed25519::sign_with_seed;
use did_sdk::crypto::encode_did_key;
use sha2::{Digest, Sha256};

use crate::{KeyMeta, Store, StoreError};

/// A `Keystore` that keeps one address's seeds under its own leaf.
#[derive(Debug, Clone)]
pub struct FileKeystore {
    store: Store,
}

impl FileKeystore {
    /// A keystore rooted at one address directory (the same root a [`Store`] uses).
    #[must_use]
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self {
            store: Store::at(root),
        }
    }

    /// Wrap an existing store (the caller already resolved the address leaf).
    #[must_use]
    pub fn from_store(store: Store) -> Self {
        Self { store }
    }

    /// The store this keystore writes through.
    #[must_use]
    pub fn store(&self) -> &Store {
        &self.store
    }

    /// The `did:key` for one key.
    pub fn key_did(&self, key: &KeyRef) -> Result<String, HostError> {
        if self.key_algorithm(key)? != "ed25519" {
            return Err(HostError::refused("key is not an ed25519 signing key"));
        }
        let public = self.public_bytes(key)?;
        Ok(encode_did_key(&public))
    }

    /// The current mail-signing `did:key`, if one exists.
    pub fn primary_did(&self, purpose: KeyPurpose) -> Result<Option<String>, HostError> {
        match self.store.primary(purpose).map_err(host_error)? {
            Some(key) => self.key_did(&key).map(Some),
            None => Ok(None),
        }
    }

    /// A short, non-secret fingerprint for diagnostics (first 16 hex of SHA-256 of the public key).
    pub fn fingerprint(&self, key: &KeyRef) -> Result<String, HostError> {
        let public = self.public_bytes(key)?;
        Ok(hex(&Sha256::digest(public))[..32].to_string())
    }

    /// Ensure a mail-signing key exists and return it with its `did:key`.
    ///
    /// A primary pointer whose seed is gone is treated as "no identity": a dangling pointer must
    /// not make every later send fail silently.
    pub fn ensure_mail_identity(&self, now: i64) -> Result<(KeyRef, String), HostError> {
        if let Some(key) = self
            .store
            .primary(KeyPurpose::MailSigning)
            .map_err(host_error)?
        {
            if self.store.read_seed(&key).map_err(host_error)?.is_some() {
                let did = self.key_did(&key)?;
                return Ok((key, did));
            }
        }
        let key = self.generate_at(KeyPurpose::MailSigning, now)?;
        let did = self.key_did(&key)?;
        Ok((key, did))
    }

    /// Stamp the current mail `did:key` into the binding and persist it atomically.
    ///
    /// `did_binding_id` is **not** set here: it comes from the gateway's issuance response (M2.5),
    /// and inventing one would be a lie the receiver could not verify.
    pub fn bind_mail_did(&self, binding: &mut Binding, now: i64) -> Result<PathBuf, HostError> {
        let (_, did) = self.ensure_mail_identity(now)?;
        binding.did_mail = Some(did);
        binding.did_mail_primary = Some(true);
        self.store.write_binding(binding).map_err(host_error)
    }

    /// Derive the 32-byte X25519 secret for a KeyEncryption key (M3.4 receiver).
    pub fn x25519_secret(&self, key: &KeyRef) -> Result<[u8; 32], HostError> {
        let meta = self
            .store
            .read_meta(key)
            .map_err(host_error)?
            .ok_or_else(|| HostError::refused(format!("unknown key: {}", key.0)))?;
        if meta.purpose != KeyPurpose::KeyEncryption || meta.algorithm != "x25519" {
            return Err(HostError::refused("key is not a KeyEncryption key"));
        }
        let seed = self.read_seed(key)?;
        Ok(aimail_protocol::sealed::x25519_secret_from_seed(&seed))
    }

    /// Sign with a key of an explicit purpose (N30: the caller states the use, the store checks it).
    pub fn sign_for(
        &self,
        purpose: KeyPurpose,
        key: &KeyRef,
        input: &[u8],
    ) -> Result<Vec<u8>, HostError> {
        let meta = self
            .store
            .read_meta(key)
            .map_err(host_error)?
            .ok_or_else(|| HostError::refused(format!("unknown key: {}", key.0)))?;
        if meta.purpose != purpose {
            return Err(HostError::refused(format!(
                "key {} is {:?}, not {:?}",
                key.0, meta.purpose, purpose
            )));
        }
        if meta.algorithm != "ed25519" {
            return Err(HostError::refused("only ed25519 keys can sign"));
        }
        let seed = self.read_seed(key)?;
        Ok(sign_with_seed(&seed, input))
    }

    fn read_seed(&self, key: &KeyRef) -> Result<[u8; 32], HostError> {
        let raw = self
            .store
            .read_seed(key)
            .map_err(host_error)?
            .ok_or_else(|| HostError::refused(format!("unknown key: {}", key.0)))?;
        raw.as_slice()
            .try_into()
            .map_err(|_| HostError::failed(format!("key {} has a corrupt seed", key.0)))
    }

    fn public_bytes(&self, key: &KeyRef) -> Result<[u8; 32], HostError> {
        let seed = self.read_seed(key)?;
        if self.key_algorithm(key)? == "x25519" {
            Ok(aimail_protocol::sealed::x25519_public_from_seed(&seed))
        } else {
            Ok(did_sdk::crypto::ed25519::public_key_from_seed(&seed))
        }
    }

    fn key_algorithm(&self, key: &KeyRef) -> Result<String, HostError> {
        self.store
            .read_meta(key)
            .map_err(host_error)?
            .map(|meta| meta.algorithm)
            .ok_or_else(|| HostError::refused(format!("unknown key: {}", key.0)))
    }
}

impl FileKeystore {
    fn generate_at(&self, purpose: KeyPurpose, now: i64) -> Result<KeyRef, HostError> {
        self.generate_key_at(purpose, now, true)
    }

    /// Generate an additional key without changing the current primary (rotation preparation).
    pub fn generate_additional(&self, purpose: KeyPurpose) -> Result<KeyRef, HostError> {
        self.generate_key_at(purpose, unix_now(), false)
    }

    /// Promote an existing key to primary for its purpose.
    pub fn make_primary(&self, purpose: KeyPurpose, key: &KeyRef) -> Result<(), HostError> {
        self.store
            .set_primary(purpose, key, unix_now())
            .map_err(host_error)
    }

    fn generate_key_at(
        &self,
        purpose: KeyPurpose,
        now: i64,
        make_primary: bool,
    ) -> Result<KeyRef, HostError> {
        let seed = random_seed()?;
        let (public, algorithm) = if purpose == KeyPurpose::KeyEncryption {
            (
                aimail_protocol::sealed::x25519_public_from_seed(&seed),
                "x25519",
            )
        } else {
            (
                did_sdk::crypto::ed25519::public_key_from_seed(&seed),
                "ed25519",
            )
        };
        let key = KeyRef::new(format!(
            "{}-{}",
            purpose_tag(purpose),
            &hex(&Sha256::digest(public))[..32]
        ));
        let meta = KeyMeta {
            purpose,
            algorithm: algorithm.to_string(),
            created_at: now,
            superseded_at: None,
        };
        self.store.put_key(&key, &seed, &meta).map_err(host_error)?;
        if make_primary {
            self.store
                .set_primary(purpose, &key, now)
                .map_err(host_error)?;
        }
        Ok(key)
    }
}

impl Keystore for FileKeystore {
    fn generate(&self, purpose: KeyPurpose) -> Result<KeyRef, HostError> {
        self.generate_at(purpose, unix_now())
    }

    /// The port's default use is mail signing; an `api-access` key must not be usable here by
    /// accident (N30).
    fn sign(&self, key: &KeyRef, input: &[u8]) -> Result<Vec<u8>, HostError> {
        self.sign_for(KeyPurpose::MailSigning, key, input)
    }

    fn public(&self, key: &KeyRef) -> Result<PublicKey, HostError> {
        let bytes = self.public_bytes(key)?;
        Ok(PublicKey {
            algorithm: self.key_algorithm(key)?,
            bytes: bytes.to_vec(),
        })
    }

    fn rotate(&self, purpose: KeyPurpose) -> Result<KeyRef, HostError> {
        self.generate(purpose)
    }
}

fn random_seed() -> Result<[u8; 32], HostError> {
    let mut seed = [0u8; 32];
    getrandom::fill(&mut seed).map_err(|error| HostError::failed(format!("rng: {error}")))?;
    Ok(seed)
}

fn unix_now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs() as i64)
        .unwrap_or_default()
}

fn purpose_tag(purpose: KeyPurpose) -> &'static str {
    match purpose {
        KeyPurpose::MailSigning => "mail-signing",
        KeyPurpose::ApiAccess => "api-access",
        KeyPurpose::KeyEncryption => "key-encryption",
        KeyPurpose::Client => "client",
    }
}

fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        let _ = write!(out, "{byte:02x}");
    }
    out
}

fn host_error(error: StoreError) -> HostError {
    HostError::failed(format!("keystore: {error}"))
}

// ── Pending identity (activation) ─────────────────────────────────────────────────────────────
//
// Activation needs a DID before the gateway has told us the final address leaf (the `system_id`
// is only known from the activation response). The key is therefore generated under
// `~/.aimail/pending/<email>/`, signs the bind proof, and is adopted into the frozen
// `did/keys` layout once the response arrives. The pending directory is removed afterwards.

/// The per-email scratch directory used for the pre-activation key.
#[must_use]
pub fn pending_root(home: &Path, email: &str) -> PathBuf {
    home.join("pending").join(safe_component(email))
}

/// Create (or reuse) a pending identity of one purpose and return `(did, key_ref)`.
pub fn pending_identity_for(
    home: &Path,
    email: &str,
    purpose: KeyPurpose,
    now: i64,
) -> Result<(String, String), HostError> {
    let root = pending_root(home, email);
    create_private_dir(&root)?;
    let keystore = FileKeystore::new(&root);
    let key = match purpose {
        KeyPurpose::MailSigning => keystore.ensure_mail_identity(now)?.0,
        KeyPurpose::ApiAccess => {
            if let Some(key) = keystore
                .store()
                .primary(KeyPurpose::ApiAccess)
                .map_err(host_error)?
            {
                if keystore
                    .store()
                    .read_seed(&key)
                    .map_err(host_error)?
                    .is_some()
                {
                    key
                } else {
                    keystore.generate_at(KeyPurpose::ApiAccess, now)?
                }
            } else {
                keystore.generate_at(KeyPurpose::ApiAccess, now)?
            }
        }
        KeyPurpose::KeyEncryption => {
            return Err(HostError::refused(
                "use pending_encryption_identity for encryption keys",
            ));
        }
        KeyPurpose::Client => {
            return Err(HostError::refused(
                "client keys are managed by the client keystore, not pending address keys",
            ));
        }
    };
    let did = keystore.key_did(&key)?;
    Ok((did, key.0))
}

/// Create (or reuse) the pending KeyEncryption key; returns `(key_ref, x25519_public)`.
pub fn pending_encryption_identity(
    home: &Path,
    email: &str,
    now: i64,
) -> Result<(String, [u8; 32]), HostError> {
    let root = pending_root(home, email);
    create_private_dir(&root)?;
    let keystore = FileKeystore::new(&root);
    let key = match keystore
        .store()
        .primary(KeyPurpose::KeyEncryption)
        .map_err(host_error)?
    {
        Some(key)
            if keystore
                .store()
                .read_seed(&key)
                .map_err(host_error)?
                .is_some() =>
        {
            key
        }
        _ => keystore.generate_at(KeyPurpose::KeyEncryption, now)?,
    };
    let public = keystore.public_bytes(&key)?;
    Ok((key.0, public))
}

/// Create (or reuse) the pending mail identity and return its `did:key`.
pub fn pending_identity(home: &Path, email: &str, now: i64) -> Result<(String, String), HostError> {
    pending_identity_for(home, email, KeyPurpose::MailSigning, now)
}

/// Sign the `AimailBind-v1` preimage with a pending key of one purpose; base64url(no padding).
pub fn pending_sign_for(
    home: &Path,
    email: &str,
    code: &str,
    ts: i64,
    purpose: KeyPurpose,
) -> Result<String, HostError> {
    let root = pending_root(home, email);
    let keystore = FileKeystore::new(&root);
    let key = keystore
        .store()
        .primary(purpose)
        .map_err(host_error)?
        .ok_or_else(|| HostError::refused("no pending key for purpose"))?;
    let did = keystore.key_did(&key)?;
    let preimage = aimail_protocol::mail::bind_proof_preimage(code, email, ts, &did)
        .map_err(|error| HostError::failed(error.to_string()))?;
    let signer = crate::keyvault::AimailDid::for_address(
        &root,
        &did,
        &key,
        Some(format!("pending-{}", purpose_tag(purpose))),
    )?;
    let signature = signer.sign(&preimage, "activation", "AIMail bind proof", None)?;
    Ok(aimail_protocol::mail::base64url_encode(&signature))
}

/// Sign the `AimailBind-v1` preimage with the pending mail key; base64url(no padding).
pub fn pending_sign(home: &Path, email: &str, code: &str, ts: i64) -> Result<String, HostError> {
    pending_sign_for(home, email, code, ts, KeyPurpose::MailSigning)
}

/// Move the pending key into the final address leaf (never overwriting an existing identity).
///
/// Returns the DID the address now uses. The pending directory is removed on success.
pub fn adopt_pending(home: &Path, email: &str, binding_dir: &Path) -> Result<String, HostError> {
    let root = pending_root(home, email);
    let source = root.join("did").join("keys");
    if !source.is_dir() {
        return Err(HostError::refused("no pending mail key to adopt"));
    }
    let store = Store::at(binding_dir);
    if let Some(existing) = store.primary(KeyPurpose::MailSigning).map_err(host_error)? {
        if store.read_seed(&existing).map_err(host_error)?.is_some() {
            let did = FileKeystore::from_store(store).key_did(&existing)?;
            fs::remove_dir_all(&root).ok();
            return Ok(did);
        }
    }
    let target = binding_dir.join("did").join("keys");
    if let Some(parent) = target.parent() {
        create_private_dir(parent)?;
    }
    copy_tree(&source, &target)?;
    let adopted = FileKeystore::new(binding_dir);
    let key = adopted
        .store()
        .primary(KeyPurpose::MailSigning)
        .map_err(host_error)?
        .ok_or_else(|| HostError::failed("adopted key has no primary"))?;
    let did = adopted.key_did(&key)?;
    fs::remove_dir_all(&root).ok();
    Ok(did)
}

/// Remove the scratch directory (failure paths call this explicitly; success does it in adopt).
pub fn pending_cleanup(home: &Path, email: &str) {
    let _ = fs::remove_dir_all(pending_root(home, email));
}

/// Adopt the pending key into the address leaf and write the DID facts into the binding.
///
/// The leaf path comes from the store's frozen layout (`BindingFile::address_dir`), so the
/// adapter never re-implements it. The binding must already exist (activation wrote it); a
/// missing binding still gets the key, but there is nothing to stamp.
pub fn bind_commit(
    home: &Path,
    system_id: &str,
    email: &str,
    anchor_id: &str,
    issuer_did: &str,
) -> Result<String, HostError> {
    let leaf = crate::binding::BindingFile::at(home).address_dir(system_id, email);
    let did = adopt_pending(home, email, &leaf)?;
    let store = Store::at(&leaf);
    if let Some(mut binding) = store.read_binding().map_err(host_error)? {
        binding.did_mail = Some(did.clone());
        binding.did_mail_primary = Some(true);
        if !anchor_id.trim().is_empty() {
            binding.extra.insert(
                "did_anchor_id".to_string(),
                serde_json::json!(anchor_id.trim()),
            );
        }
        if !issuer_did.trim().is_empty() {
            binding.extra.insert(
                "did_issuer".to_string(),
                serde_json::json!(issuer_did.trim()),
            );
        }
        store.write_binding(&binding).map_err(host_error)?;
    }
    Ok(did)
}

fn safe_component(email: &str) -> String {
    let lowered = email.trim().to_lowercase();
    let mut out = String::with_capacity(lowered.len());
    for ch in lowered.chars() {
        if ch.is_ascii_alphanumeric() || matches!(ch, '.' | '_' | '@' | '-') {
            out.push(ch);
        } else {
            out.push('_');
        }
    }
    if out.is_empty() || out == "." || out == ".." {
        "unknown".to_string()
    } else {
        out
    }
}

fn create_private_dir(path: &Path) -> Result<(), HostError> {
    fs::create_dir_all(path).map_err(|error| HostError::failed(format!("pending dir: {error}")))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o700));
    }
    Ok(())
}

fn copy_tree(source: &Path, target: &Path) -> Result<(), HostError> {
    fs::create_dir_all(target).map_err(|error| HostError::failed(format!("adopt dir: {error}")))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(target, fs::Permissions::from_mode(0o700));
    }
    for entry in
        fs::read_dir(source).map_err(|error| HostError::failed(format!("adopt read: {error}")))?
    {
        let entry = entry.map_err(|error| HostError::failed(format!("adopt entry: {error}")))?;
        let from = entry.path();
        let to = target.join(entry.file_name());
        if from.is_dir() {
            copy_tree(&from, &to)?;
        } else {
            fs::copy(&from, &to)
                .map_err(|error| HostError::failed(format!("adopt copy: {error}")))?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = fs::set_permissions(&to, fs::Permissions::from_mode(0o600));
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    #![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

    use super::*;
    use did_sdk::crypto::decode_did_key_pubkey;
    use serde_json::json;

    fn temp_root(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "aimail-keystore-test-{tag}-{}-{:?}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).expect("temp dir");
        dir
    }

    fn binding() -> Binding {
        serde_json::from_value(json!({
            "email": "alice@test.local",
            "gateway_url": "https://gw.test",
            "domain": "test.local",
            "system_id": "sys",
            "agent_system_id": "z6Mkib6FoZ6kVqneVetYQQ3tzmQM3Q7YuAsyp319hrRNeKSh",
            "did_mail": "did:key:test"
        }))
        .expect("binding fixture")
    }

    #[test]
    fn generate_writes_seed_meta_primary_and_a_private_layout() {
        let root = temp_root("layout");
        let ks = FileKeystore::new(&root);
        let key = ks.generate(KeyPurpose::MailSigning).expect("generate");

        let dir = ks.store().key_dir(&key);
        assert!(dir.join("seed").is_file());
        assert!(dir.join("meta.json").is_file());
        assert_eq!(
            ks.store().primary(KeyPurpose::MailSigning).unwrap(),
            Some(key.clone())
        );
        let meta = ks.store().read_meta(&key).unwrap().expect("meta");
        assert_eq!(meta.purpose, KeyPurpose::MailSigning);
        assert_eq!(meta.algorithm, "ed25519");

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let seed_mode = std::fs::metadata(dir.join("seed"))
                .unwrap()
                .permissions()
                .mode();
            let dir_mode = std::fs::metadata(&dir).unwrap().permissions().mode();
            assert_eq!(seed_mode & 0o777, 0o600, "seed must be 0600");
            assert_eq!(dir_mode & 0o777, 0o700, "key dir must be 0700");
        }

        let did = ks.key_did(&key).expect("did");
        assert!(did.starts_with("did:key:z"), "{did}");
        let decoded = decode_did_key_pubkey(&did).expect("decode did:key");
        assert_eq!(decoded, ks.public_bytes(&key).unwrap());
        std::fs::remove_dir_all(root).ok();
    }

    #[test]
    fn sign_verify_and_recovery_after_reopening_the_store() {
        let root = temp_root("recovery");
        let ks = FileKeystore::new(&root);
        let key = ks.generate(KeyPurpose::MailSigning).expect("generate");
        let public = ks.public(&key).expect("public");
        let signature = ks.sign(&key, b"hello").expect("sign");
        assert!(did_sdk::crypto::ed25519::verify(
            &public.bytes.as_slice().try_into().unwrap(),
            b"hello",
            &signature
        ));

        drop(ks);
        let reopened = FileKeystore::new(&root);
        assert_eq!(
            reopened.store().primary(KeyPurpose::MailSigning).unwrap(),
            Some(key.clone())
        );
        assert_eq!(
            reopened.sign(&key, b"hello").unwrap(),
            signature,
            "deterministic seed"
        );
        std::fs::remove_dir_all(root).ok();
    }

    #[test]
    fn two_addresses_never_share_a_key() {
        let one = temp_root("addr-one");
        let two = temp_root("addr-two");
        let a = FileKeystore::new(&one)
            .generate(KeyPurpose::MailSigning)
            .unwrap();
        let b = FileKeystore::new(&two)
            .generate(KeyPurpose::MailSigning)
            .unwrap();
        assert_ne!(a, b);
        assert_ne!(
            FileKeystore::new(&one).key_did(&a).unwrap(),
            FileKeystore::new(&two).key_did(&b).unwrap()
        );
        std::fs::remove_dir_all(one).ok();
        std::fs::remove_dir_all(two).ok();
    }

    #[test]
    fn rotation_keeps_the_old_key_readable() {
        let root = temp_root("rotate");
        let ks = FileKeystore::new(&root);
        let old = ks.generate(KeyPurpose::MailSigning).unwrap();
        let new = ks.rotate(KeyPurpose::MailSigning).unwrap();
        assert_ne!(old, new);
        assert_eq!(
            ks.store().primary(KeyPurpose::MailSigning).unwrap(),
            Some(new)
        );
        assert!(ks.sign(&old, b"x").is_ok(), "the old key still signs (F7)");
        assert!(ks
            .store()
            .read_meta(&old)
            .unwrap()
            .unwrap()
            .superseded_at
            .is_some());
        std::fs::remove_dir_all(root).ok();
    }

    #[test]
    fn a_key_of_another_purpose_is_refused_by_the_mail_sign_path() {
        let root = temp_root("purpose");
        let ks = FileKeystore::new(&root);
        let api = ks.generate(KeyPurpose::ApiAccess).unwrap();
        let error = ks
            .sign(&api, b"x")
            .expect_err("N30: api-access is not mail signing");
        assert_eq!(error.code, "refused");
        assert!(ks.sign_for(KeyPurpose::ApiAccess, &api, b"x").is_ok());
        assert!(ks.public(&api).is_ok());
        std::fs::remove_dir_all(root).ok();
    }

    #[test]
    fn unknown_keys_are_refused_not_invented() {
        let root = temp_root("unknown");
        let ks = FileKeystore::new(&root);
        let key = KeyRef::new("nope");
        assert_eq!(ks.sign(&key, b"x").unwrap_err().code, "refused");
        assert_eq!(ks.public(&key).unwrap_err().code, "refused");
        std::fs::remove_dir_all(root).ok();
    }

    #[test]
    fn bind_mail_did_persists_the_did_and_not_a_fake_binding_id() {
        let root = temp_root("binding");
        let ks = FileKeystore::new(&root);
        let mut binding = binding();
        ks.bind_mail_did(&mut binding, 1).expect("stamp");
        let stored = ks.store().read_binding().unwrap().expect("binding file");
        assert!(stored.did_mail.is_some());
        assert_eq!(stored.did_mail_primary, Some(true));
        assert_eq!(stored.did_binding_id, None, "issuance owns this field");
        std::fs::remove_dir_all(root).ok();
    }

    #[test]
    fn a_pending_identity_signs_the_bind_proof_and_is_adopted_then_removed() {
        let home = temp_root("pending-home");
        let binding = temp_root("pending-binding");
        let (did, _key) = pending_identity(&home, "Alice@Test.Local", 1).unwrap();
        let proof = pending_sign(&home, "alice@test.local", "code", 7).unwrap();
        let public = did_sdk::crypto::decode_did_key_pubkey(&did).unwrap();
        let preimage =
            aimail_protocol::mail::bind_proof_preimage("code", "alice@test.local", 7, &did)
                .unwrap();
        let signature = aimail_protocol::mail::base64url_decode(&proof).unwrap();
        assert!(did_sdk::crypto::ed25519::verify(
            &public, &preimage, &signature
        ));
        assert!(pending_root(&home, "alice@test.local").is_dir());

        let adopted = adopt_pending(&home, "alice@test.local", &binding).unwrap();
        assert_eq!(adopted, did);
        assert!(!pending_root(&home, "alice@test.local").exists());
        let keystore = FileKeystore::new(&binding);
        let key = keystore
            .store()
            .primary(KeyPurpose::MailSigning)
            .unwrap()
            .expect("adopted primary");
        assert_eq!(keystore.key_did(&key).unwrap(), did);
        assert!(keystore.sign(&key, b"x").is_ok());
        std::fs::remove_dir_all(home).ok();
        std::fs::remove_dir_all(binding).ok();
    }

    #[test]
    fn adopting_never_overwrites_an_existing_identity() {
        let home = temp_root("pending-home-2");
        let binding = temp_root("pending-binding-2");
        let keystore = FileKeystore::new(&binding);
        let existing = keystore.generate(KeyPurpose::MailSigning).unwrap();
        let existing_did = keystore.key_did(&existing).unwrap();
        let (pending_did, _) = pending_identity(&home, "bob@test.local", 1).unwrap();
        assert_ne!(pending_did, existing_did);
        let adopted = adopt_pending(&home, "bob@test.local", &binding).unwrap();
        assert_eq!(adopted, existing_did, "the local identity wins");
        std::fs::remove_dir_all(home).ok();
        std::fs::remove_dir_all(binding).ok();
    }

    #[test]
    fn key_encryption_keys_are_x25519_and_not_reusable_as_signing_keys() {
        let root = temp_root("key-encryption");
        let ks = FileKeystore::new(&root);
        let key = ks.generate(KeyPurpose::KeyEncryption).unwrap();
        let public = ks.public(&key).unwrap();
        assert_eq!(public.algorithm, "x25519");
        assert_eq!(public.bytes.len(), 32);
        assert!(ks.sign_for(KeyPurpose::KeyEncryption, &key, b"x").is_err());
        assert!(ks.key_did(&key).is_err());
        let primary = ks.store().primary(KeyPurpose::KeyEncryption).unwrap();
        assert_eq!(primary, Some(key));
        std::fs::remove_dir_all(root).ok();
    }
}
