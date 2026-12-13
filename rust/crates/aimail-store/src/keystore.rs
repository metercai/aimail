//! The file-backed `Keystore` port (M2.2).
//!
//! The bytes live under the frozen layout the store already owns — `did/keys/<keyid>/seed` +
//! `meta.json`, `did/keys/primary.json` — and the cryptography is the upstream did-sdk
//! `keyvault-core` primitives (D-6). That split is deliberate: the key *material* rules
//! (Ed25519, `did:key`, deterministic signing) are upstream, the *placement* rules (one address
//! leaf, `0600`/`0700`, rotation never overwrites) are this crate's frozen surface.
//!
//! M2.2 does not sign any mail: [`FileKeystore`] is exercised by tests and by `did status`-style
//! callers only until M2.3 wires the send path. Keeping that boundary is what makes the "no M1
//! byte change" claim checkable.

use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use aimail_host::{HostError, Keystore};
use aimail_types::{Binding, KeyPurpose, KeyRef, PublicKey};
use keyvault_core::crypto::ed25519::sign_with_seed;
use keyvault_core::crypto::ed25519_dalek::SigningKey;
use keyvault_core::crypto::encode_did_key;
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
        Ok(SigningKey::from_bytes(&seed).verifying_key().to_bytes())
    }
}

impl FileKeystore {
    fn generate_at(&self, purpose: KeyPurpose, now: i64) -> Result<KeyRef, HostError> {
        let seed = random_seed()?;
        let public = SigningKey::from_bytes(&seed).verifying_key().to_bytes();
        let key = KeyRef::new(format!(
            "{}-{}",
            purpose_tag(purpose),
            &hex(&Sha256::digest(public))[..32]
        ));
        let meta = KeyMeta {
            purpose,
            algorithm: "ed25519".to_string(),
            created_at: now,
            superseded_at: None,
        };
        self.store.put_key(&key, &seed, &meta).map_err(host_error)?;
        self.store
            .set_primary(purpose, &key, now)
            .map_err(host_error)?;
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
            algorithm: "ed25519".to_string(),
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

#[cfg(test)]
mod tests {
    #![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

    use super::*;
    use keyvault_core::crypto::decode_did_key_pubkey;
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
            "api_key": "k"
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
        assert!(keyvault_core::crypto::ed25519::verify(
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
}
