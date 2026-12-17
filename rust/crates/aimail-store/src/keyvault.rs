//! AIMail's address keystore as a host `KeyVault` for did-sdk.
//!
//! The frozen on-disk address layout stays owned by AIMail. This adapter exposes only the
//! mail-signing keys under the `client-did` namespace so did-sdk can list/attach them and sign
//! through them without importing the AIMail keystore internals.

use std::fs;

use async_trait::async_trait;
use did_sdk::keyvault_core::{
    KeyAlgorithm, KeyId, KeyNamespace, KeyVault, KeyVaultError, PublicKey, Signature,
};

use crate::{FileKeystore, KeyMeta, KeyPurpose, KeyRef, StoreError};
use aimail_host::{HostError, Keystore};

/// Host `KeyVault` adapter over AIMail's address-scoped [`FileKeystore`].
#[derive(Debug, Clone)]
pub struct AimailKeyVault {
    keystore: FileKeystore,
}

impl AimailKeyVault {
    /// Wrap an already-resolved address keystore.
    #[must_use]
    pub fn new(keystore: FileKeystore) -> Self {
        Self { keystore }
    }

    /// The underlying AIMail keystore.
    #[must_use]
    pub fn keystore(&self) -> &FileKeystore {
        &self.keystore
    }

    fn key_ref(key_id: &KeyId) -> Result<KeyRef, KeyVaultError> {
        match key_id.namespace() {
            Some(KeyNamespace::ClientDid) => key_id
                .local_id()
                .filter(|local| !local.is_empty())
                .map(KeyRef::new)
                .ok_or_else(|| KeyVaultError::InvalidKeyFormat(key_id.0.clone())),
            _ => Err(KeyVaultError::NamespaceViolation {
                key: key_id.0.clone(),
                actual: key_id.namespace().unwrap_or(KeyNamespace::ChainAccount),
                expected: KeyNamespace::ClientDid,
            }),
        }
    }

    fn read_meta(&self, key: &KeyRef) -> Result<KeyMeta, KeyVaultError> {
        self.keystore
            .store()
            .read_meta(key)
            .map_err(map_store_error)?
            .ok_or_else(|| KeyVaultError::KeyNotFound(key.0.clone()))
    }

    fn checked_key(&self, key_id: &KeyId) -> Result<(KeyRef, KeyPurpose), KeyVaultError> {
        let key = Self::key_ref(key_id)?;
        let meta = self.read_meta(&key)?;
        if meta.purpose != KeyPurpose::MailSigning && meta.purpose != KeyPurpose::ApiAccess {
            return Err(KeyVaultError::Unsupported);
        }
        Ok((key, meta.purpose))
    }

    fn mail_keys(&self) -> Result<Vec<KeyRef>, KeyVaultError> {
        let keys_dir = self.keystore.store().root().join("did").join("keys");
        let entries =
            fs::read_dir(&keys_dir).map_err(|error| KeyVaultError::IoError(error.to_string()))?;
        let mut keys = Vec::new();
        for entry in entries {
            let entry = entry.map_err(|error| KeyVaultError::IoError(error.to_string()))?;
            if !entry.file_type().map(|kind| kind.is_dir()).unwrap_or(false) {
                continue;
            }
            let key = KeyRef::new(entry.file_name().to_string_lossy().to_string());
            let Some(meta) = self
                .keystore
                .store()
                .read_meta(&key)
                .map_err(map_store_error)?
            else {
                continue;
            };
            if meta.purpose == KeyPurpose::MailSigning || meta.purpose == KeyPurpose::ApiAccess {
                keys.push(key);
            }
        }
        keys.sort_by(|left, right| left.0.cmp(&right.0));
        Ok(keys)
    }
}

#[async_trait]
impl KeyVault for AimailKeyVault {
    async fn generate(
        &self,
        namespace: KeyNamespace,
        algorithm: KeyAlgorithm,
    ) -> Result<KeyId, KeyVaultError> {
        if namespace != KeyNamespace::ClientDid {
            return Err(KeyVaultError::Unsupported);
        }
        if algorithm != KeyAlgorithm::Ed25519 {
            return Err(KeyVaultError::AlgorithmMismatch {
                key: String::new(),
                actual: algorithm,
                expected: KeyAlgorithm::Ed25519,
            });
        }
        let key = self
            .keystore
            .generate(KeyPurpose::MailSigning)
            .map_err(|error| KeyVaultError::SigningFailed(error.detail))?;
        Ok(KeyId::new(KeyNamespace::ClientDid, &key.0))
    }

    async fn load(&self, key_id: &KeyId) -> Result<(), KeyVaultError> {
        let key = Self::key_ref(key_id)?;
        self.keystore
            .store()
            .read_seed(&key)
            .map_err(map_store_error)?
            .ok_or_else(|| KeyVaultError::KeyNotFound(key.0.clone()))?;
        Ok(())
    }

    async fn sign(&self, key_id: &KeyId, payload: &[u8]) -> Result<Signature, KeyVaultError> {
        self.sign_checked(
            key_id,
            payload,
            KeyNamespace::ClientDid,
            KeyAlgorithm::Ed25519,
        )
        .await
    }

    async fn public_key(&self, key_id: &KeyId) -> Result<PublicKey, KeyVaultError> {
        let (key, _purpose) = self.checked_key(key_id)?;
        let public = self
            .keystore
            .public(&key)
            .map_err(|error| KeyVaultError::SigningFailed(error.detail))?;
        let bytes: [u8; 32] = public
            .bytes
            .try_into()
            .map_err(|_| KeyVaultError::InvalidKeyFormat(key.0.clone()))?;
        Ok(PublicKey::Ed25519(bytes))
    }

    async fn list_keys(
        &self,
        namespace: Option<KeyNamespace>,
    ) -> Result<Vec<KeyId>, KeyVaultError> {
        match namespace {
            Some(namespace) if namespace != KeyNamespace::ClientDid => Ok(Vec::new()),
            _ => Ok(self
                .mail_keys()?
                .into_iter()
                .map(|key| KeyId::new(KeyNamespace::ClientDid, &key.0))
                .collect()),
        }
    }

    async fn delete(&self, _key_id: &KeyId) -> Result<(), KeyVaultError> {
        // AIMail preserves old signing keys so historical mail stays verifiable.
        Err(KeyVaultError::Unsupported)
    }

    async fn sign_checked(
        &self,
        key_id: &KeyId,
        payload: &[u8],
        expected_namespace: KeyNamespace,
        expected_algorithm: KeyAlgorithm,
    ) -> Result<Signature, KeyVaultError> {
        let (key, purpose) = self.checked_key(key_id)?;
        if expected_namespace != KeyNamespace::ClientDid {
            return Err(KeyVaultError::NamespaceViolation {
                key: key_id.0.clone(),
                actual: KeyNamespace::ClientDid,
                expected: expected_namespace,
            });
        }
        if expected_algorithm != KeyAlgorithm::Ed25519 {
            return Err(KeyVaultError::AlgorithmMismatch {
                key: key_id.0.clone(),
                actual: KeyAlgorithm::Ed25519,
                expected: expected_algorithm,
            });
        }
        let signature = self
            .keystore
            .sign_for(purpose, &key, payload)
            .map_err(|error| KeyVaultError::SigningFailed(error.detail))?;
        Ok(Signature(signature))
    }
}

fn map_store_error(error: StoreError) -> KeyVaultError {
    KeyVaultError::IoError(error.to_string())
}

/// Host `KeyVault` adapter for AIMail **Client** keys.
///
/// It preserves the frozen `AIMAIL_HOME/clients/<AimailClientId>/did/keys` layout and exposes
/// only the `KeyPurpose::Client` key as `ClientDid/Ed25519` to did-sdk's `SelfIdentityManager`.
#[derive(Debug, Clone)]
pub struct AimailClientKeyVault {
    keystore: FileKeystore,
}

impl AimailClientKeyVault {
    /// Wrap the keystore rooted at one client directory.
    #[must_use]
    pub fn new(keystore: FileKeystore) -> Self {
        Self { keystore }
    }

    fn key_ref(key_id: &KeyId) -> Result<KeyRef, KeyVaultError> {
        match key_id.namespace() {
            Some(KeyNamespace::ClientDid) => key_id
                .local_id()
                .filter(|local| !local.is_empty())
                .map(KeyRef::new)
                .ok_or_else(|| KeyVaultError::InvalidKeyFormat(key_id.0.clone())),
            _ => Err(KeyVaultError::NamespaceViolation {
                key: key_id.0.clone(),
                actual: key_id.namespace().unwrap_or(KeyNamespace::ChainAccount),
                expected: KeyNamespace::ClientDid,
            }),
        }
    }

    fn client_keys(&self) -> Result<Vec<KeyRef>, KeyVaultError> {
        let keys_dir = self.keystore.store().root().join("did").join("keys");
        let entries =
            fs::read_dir(&keys_dir).map_err(|error| KeyVaultError::IoError(error.to_string()))?;
        let mut keys = Vec::new();
        for entry in entries {
            let entry = entry.map_err(|error| KeyVaultError::IoError(error.to_string()))?;
            if !entry.file_type().map(|kind| kind.is_dir()).unwrap_or(false) {
                continue;
            }
            let key = KeyRef::new(entry.file_name().to_string_lossy().to_string());
            let Some(meta) = self
                .keystore
                .store()
                .read_meta(&key)
                .map_err(map_store_error)?
            else {
                continue;
            };
            if meta.purpose == KeyPurpose::Client {
                keys.push(key);
            }
        }
        keys.sort_by(|left, right| left.0.cmp(&right.0));
        Ok(keys)
    }
}

#[async_trait]
impl KeyVault for AimailClientKeyVault {
    async fn generate(
        &self,
        namespace: KeyNamespace,
        algorithm: KeyAlgorithm,
    ) -> Result<KeyId, KeyVaultError> {
        if namespace != KeyNamespace::ClientDid {
            return Err(KeyVaultError::Unsupported);
        }
        if algorithm != KeyAlgorithm::Ed25519 {
            return Err(KeyVaultError::AlgorithmMismatch {
                key: String::new(),
                actual: KeyAlgorithm::Ed25519,
                expected: algorithm,
            });
        }
        let key = self
            .keystore
            .generate(KeyPurpose::Client)
            .map_err(|error| KeyVaultError::SigningFailed(error.detail))?;
        Ok(KeyId::new(KeyNamespace::ClientDid, &key.0))
    }

    async fn load(&self, key_id: &KeyId) -> Result<(), KeyVaultError> {
        let key = Self::key_ref(key_id)?;
        let meta = self
            .keystore
            .store()
            .read_meta(&key)
            .map_err(map_store_error)?
            .ok_or_else(|| KeyVaultError::KeyNotFound(key.0.clone()))?;
        if meta.purpose != KeyPurpose::Client {
            return Err(KeyVaultError::KeyNotFound(key.0.clone()));
        }
        self.keystore
            .store()
            .read_seed(&key)
            .map_err(map_store_error)?
            .ok_or_else(|| KeyVaultError::KeyNotFound(key.0.clone()))?;
        Ok(())
    }

    async fn sign(&self, key_id: &KeyId, payload: &[u8]) -> Result<Signature, KeyVaultError> {
        self.sign_checked(
            key_id,
            payload,
            KeyNamespace::ClientDid,
            KeyAlgorithm::Ed25519,
        )
        .await
    }

    async fn public_key(&self, key_id: &KeyId) -> Result<PublicKey, KeyVaultError> {
        let key = Self::key_ref(key_id)?;
        let meta = self
            .keystore
            .store()
            .read_meta(&key)
            .map_err(map_store_error)?
            .ok_or_else(|| KeyVaultError::KeyNotFound(key.0.clone()))?;
        if meta.purpose != KeyPurpose::Client {
            return Err(KeyVaultError::Unsupported);
        }
        let public = self
            .keystore
            .public(&key)
            .map_err(|error| KeyVaultError::SigningFailed(error.detail))?;
        let bytes: [u8; 32] = public
            .bytes
            .try_into()
            .map_err(|_| KeyVaultError::InvalidKeyFormat(key.0.clone()))?;
        Ok(PublicKey::Ed25519(bytes))
    }

    async fn list_keys(
        &self,
        namespace: Option<KeyNamespace>,
    ) -> Result<Vec<KeyId>, KeyVaultError> {
        match namespace {
            Some(namespace) if namespace != KeyNamespace::ClientDid => Ok(Vec::new()),
            _ => Ok(self
                .client_keys()?
                .into_iter()
                .map(|key| KeyId::new(KeyNamespace::ClientDid, &key.0))
                .collect()),
        }
    }

    async fn delete(&self, _key_id: &KeyId) -> Result<(), KeyVaultError> {
        Err(KeyVaultError::Unsupported)
    }

    async fn sign_checked(
        &self,
        key_id: &KeyId,
        payload: &[u8],
        expected_namespace: KeyNamespace,
        expected_algorithm: KeyAlgorithm,
    ) -> Result<Signature, KeyVaultError> {
        let key = Self::key_ref(key_id)?;
        if expected_namespace != KeyNamespace::ClientDid {
            return Err(KeyVaultError::NamespaceViolation {
                key: key_id.0.clone(),
                actual: KeyNamespace::ClientDid,
                expected: expected_namespace,
            });
        }
        if expected_algorithm != KeyAlgorithm::Ed25519 {
            return Err(KeyVaultError::AlgorithmMismatch {
                key: key_id.0.clone(),
                actual: KeyAlgorithm::Ed25519,
                expected: expected_algorithm,
            });
        }
        let meta = self
            .keystore
            .store()
            .read_meta(&key)
            .map_err(map_store_error)?
            .ok_or_else(|| KeyVaultError::KeyNotFound(key.0.clone()))?;
        if meta.purpose != KeyPurpose::Client {
            return Err(KeyVaultError::Unsupported);
        }
        let signature = self
            .keystore
            .sign_for(KeyPurpose::Client, &key, payload)
            .map_err(|error| KeyVaultError::SigningFailed(error.detail))?;
        Ok(Signature(signature))
    }
}

/// Address-scoped did-sdk handle for AIMail mail signing.
pub struct AimailDid {
    sdk: std::sync::Arc<did_sdk::DidSdk>,
    did: String,
}

impl AimailDid {
    /// Build did-sdk over the address keystore and attach the requested mail-signing key.
    pub fn for_address(
        root: &std::path::Path,
        did: &str,
        key: &KeyRef,
        label: Option<String>,
    ) -> Result<Self, HostError> {
        let keystore = FileKeystore::new(root);
        let vault = AimailKeyVault::new(keystore.clone());
        let config = did_sdk::DidSdkConfig {
            vc_storage_path: root.join("did").join("vc"),
            ..Default::default()
        };
        let sdk = did_sdk::build_did_sdk_with_vault(&config, std::sync::Arc::new(vault))
            .map_err(|error| HostError::failed(format!("did-sdk: {error}")))?;
        let key_id = KeyId::new(KeyNamespace::ClientDid, &key.0);
        sdk.attach_did_key(did, key_id, label)
            .map_err(|error| HostError::failed(format!("attach mail key: {error}")))?;
        sdk.set_active_did(did)
            .map_err(|error| HostError::failed(format!("activate mail did: {error}")))?;
        Ok(Self {
            sdk,
            did: did.to_string(),
        })
    }

    /// The DID bound to this signer.
    #[must_use]
    pub fn did(&self) -> &str {
        &self.did
    }

    /// Sign mail bytes through did-sdk's `sign_with_did`.
    pub fn sign(
        &self,
        message: &[u8],
        purpose: &str,
        payload_summary: &str,
        requestor: Option<String>,
    ) -> Result<Vec<u8>, HostError> {
        let context = did_sdk::SigningContext {
            purpose: purpose.to_string(),
            payload_summary: payload_summary.to_string(),
            requestor,
        };
        let signature =
            futures_executor::block_on(self.sdk.sign_with_did(&self.did, message, context))
                .map_err(|error| HostError::failed(format!("did-sdk sign: {error}")))?;
        Ok(signature.0)
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]
    use super::*;
    use did_sdk::{build_did_sdk_with_vault, DidSdkConfig};

    fn temp_root(tag: &str) -> std::path::PathBuf {
        std::env::temp_dir().join(format!(
            "aimail-keyvault-{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ))
    }

    #[test]
    fn injection_attaches_rotates_and_signs_through_did_sdk() {
        let root = temp_root("did-sdk");
        let keystore = FileKeystore::new(&root);
        let vault = AimailKeyVault::new(keystore.clone());
        let first = keystore.generate(KeyPurpose::MailSigning).unwrap();
        let first_did = keystore.key_did(&first).unwrap();
        let config = DidSdkConfig {
            vc_storage_path: root.join("vc"),
            ..Default::default()
        };
        let sdk = build_did_sdk_with_vault(&config, std::sync::Arc::new(vault.clone())).unwrap();
        let first_key_id = KeyId::new(KeyNamespace::ClientDid, &first.0);
        let local = sdk
            .attach_did_key(&first_did, first_key_id, Some("mail-signing".into()))
            .unwrap();
        assert_eq!(local.did, first_did);

        let rotated = keystore.generate(KeyPurpose::MailSigning).unwrap();
        let rotated_did = keystore.key_did(&rotated).unwrap();
        let keys = futures_executor::block_on(vault.list_keys(None)).unwrap();
        assert_eq!(keys.len(), 2);
        let rotated_key_id = KeyId::new(KeyNamespace::ClientDid, &rotated.0);
        sdk.attach_did_key(&rotated_did, rotated_key_id, None)
            .unwrap();
        sdk.set_active_did(&rotated_did).unwrap();
        let signature = futures_executor::block_on(sdk.sign_with_did(
            &rotated_did,
            b"mail-bytes",
            did_sdk::SigningContext {
                purpose: "mail".into(),
                payload_summary: "test".into(),
                requestor: None,
            },
        ))
        .unwrap();
        assert!(futures_executor::block_on(sdk.verify_with_did(
            &rotated_did,
            b"mail-bytes",
            &signature.0
        ))
        .unwrap());
        let _ = std::fs::remove_dir_all(&root);
    }
}
