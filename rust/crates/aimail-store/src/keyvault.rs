//! AIMail's address keystore as a host `KeyVault` for did-sdk.
//!
//! The frozen on-disk address layout stays owned by AIMail. This adapter exposes only the
//! mail-signing keys under the `client-did` namespace so did-sdk can list/attach them and sign
//! through them without importing the AIMail keystore internals.

use std::fs;
use std::path::PathBuf;

use async_trait::async_trait;
use did_sdk::keyvault_core::{
    KeyAlgorithm, KeyId, KeyNamespace, KeyVault, KeyVaultError, PublicKey, Signature,
};

use crate::{FileKeystore, KeyMeta, KeyPurpose, KeyRef, StoreError};
use aimail_host::{HostError, Keystore};
use did_sdk::server_request::{
    AuthorizationRequest, AuthorizationResponse, RequestHandler, SignatureRequest,
    SignatureResponse, VcIssueRequest, VpRequest, VpResponse,
};
use did_sdk::DidSdkError;
use did_sdk::{
    CredentialStatus, CredentialStatusResolver, VcVerificationResult, VerifiableCredential,
    VerificationReason,
};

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
        if meta.purpose != KeyPurpose::MailSigning {
            return Err(KeyVaultError::Unsupported);
        }
        Ok((key, meta.purpose))
    }

    fn agreement_key_ref(key_id: &KeyId) -> Result<KeyRef, KeyVaultError> {
        match key_id.namespace() {
            Some(KeyNamespace::AddressKeyAgreement) => key_id
                .local_id()
                .filter(|local| !local.is_empty())
                .map(KeyRef::new)
                .ok_or_else(|| KeyVaultError::InvalidKeyFormat(key_id.0.clone())),
            other => Err(KeyVaultError::NamespaceViolation {
                key: key_id.0.clone(),
                actual: other.unwrap_or(KeyNamespace::ClientDid),
                expected: KeyNamespace::AddressKeyAgreement,
            }),
        }
    }

    fn checked_agreement_key(&self, key_id: &KeyId) -> Result<KeyRef, KeyVaultError> {
        let key = Self::agreement_key_ref(key_id)?;
        let meta = self.read_meta(&key)?;
        if meta.purpose != KeyPurpose::AddressKeyAgreement || meta.algorithm != "x25519" {
            return Err(KeyVaultError::Unsupported);
        }
        Ok(key)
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
            if meta.purpose == KeyPurpose::MailSigning {
                keys.push(key);
            }
        }
        keys.sort_by(|left, right| left.0.cmp(&right.0));
        Ok(keys)
    }

    fn agreement_keys(&self) -> Result<Vec<KeyRef>, KeyVaultError> {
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
            if meta.purpose == KeyPurpose::AddressKeyAgreement && meta.algorithm == "x25519" {
                keys.push(key);
            }
        }
        keys.sort_by(|left, right| left.0.cmp(&right.0));
        Ok(keys)
    }

    fn address_seed(&self, key: &KeyRef) -> Result<[u8; 32], KeyVaultError> {
        let raw = self
            .keystore
            .store()
            .read_seed(key)
            .map_err(map_store_error)?
            .ok_or_else(|| KeyVaultError::KeyNotFound(key.0.clone()))?;
        raw.as_slice()
            .try_into()
            .map_err(|_| KeyVaultError::InvalidKeyFormat(key.0.clone()))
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
        let key = match key_id.namespace() {
            Some(KeyNamespace::ClientDid) => Self::key_ref(key_id)?,
            Some(KeyNamespace::AddressKeyAgreement) => Self::agreement_key_ref(key_id)?,
            _ => {
                return Err(KeyVaultError::NamespaceViolation {
                    key: key_id.0.clone(),
                    actual: key_id.namespace().unwrap_or(KeyNamespace::ClientDid),
                    expected: KeyNamespace::ClientDid,
                })
            }
        };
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
        match key_id.namespace() {
            Some(KeyNamespace::AddressKeyAgreement) => {
                let key = self.checked_agreement_key(key_id)?;
                let public = self
                    .keystore
                    .public(&key)
                    .map_err(|error| KeyVaultError::SigningFailed(error.detail))?;
                let bytes: [u8; 32] = public
                    .bytes
                    .try_into()
                    .map_err(|_| KeyVaultError::InvalidKeyFormat(key.0.clone()))?;
                Ok(PublicKey::X25519(bytes))
            }
            _ => {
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
        }
    }

    async fn list_keys(
        &self,
        namespace: Option<KeyNamespace>,
    ) -> Result<Vec<KeyId>, KeyVaultError> {
        let mut out = Vec::new();
        if namespace.is_none() || namespace == Some(KeyNamespace::ClientDid) {
            out.extend(
                self.mail_keys()?
                    .into_iter()
                    .map(|key| KeyId::new(KeyNamespace::ClientDid, &key.0)),
            );
        }
        if namespace.is_none() || namespace == Some(KeyNamespace::AddressKeyAgreement) {
            out.extend(
                self.agreement_keys()?
                    .into_iter()
                    .map(|key| KeyId::new(KeyNamespace::AddressKeyAgreement, &key.0)),
            );
        }
        Ok(out)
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

    async fn derive_x25519(&self, address_key_id: &KeyId) -> Result<KeyId, KeyVaultError> {
        if address_key_id.namespace() != Some(KeyNamespace::ClientDid) {
            return Err(KeyVaultError::NamespaceViolation {
                key: address_key_id.0.clone(),
                actual: address_key_id
                    .namespace()
                    .unwrap_or(KeyNamespace::ClientDid),
                expected: KeyNamespace::ClientDid,
            });
        }
        let (address_key, _purpose) = self.checked_key(address_key_id)?;
        let address_seed = self.address_seed(&address_key)?;
        let secret =
            did_sdk::keyvault_core::crypto::x25519::derive_address_agreement_secret(&address_seed)
                .map_err(|error| KeyVaultError::DerivationFailed(error.to_string()))?;
        let public = did_sdk::keyvault_core::crypto::x25519::public_key(&secret);
        let local_id = format!("x25519_{}", hex::encode(public));
        let key_ref = KeyRef::new(local_id.clone());
        let meta = self
            .keystore
            .store()
            .read_meta(&key_ref)
            .map_err(map_store_error)?;
        match meta {
            Some(meta)
                if meta.purpose == KeyPurpose::AddressKeyAgreement
                    && meta.algorithm == "x25519" =>
            {
                let stored = self.address_seed(&key_ref)?;
                if stored != *secret {
                    return Err(KeyVaultError::InvalidKeyFormat(
                        "existing X25519 key does not match the address key derivation".into(),
                    ));
                }
            }
            Some(_) => {
                return Err(KeyVaultError::InvalidKeyFormat(
                    "existing key at the address agreement id has the wrong purpose".into(),
                ))
            }
            None => {
                let meta = KeyMeta {
                    purpose: KeyPurpose::AddressKeyAgreement,
                    algorithm: "x25519".to_string(),
                    created_at: unix_now(),
                    superseded_at: None,
                };
                self.keystore
                    .store()
                    .put_key(&key_ref, &secret[..], &meta)
                    .map_err(map_store_error)?;
            }
        }
        Ok(KeyId::new(KeyNamespace::AddressKeyAgreement, &local_id))
    }

    async fn x25519_agree(
        &self,
        key_id: &KeyId,
        peer_public_key: &[u8; 32],
    ) -> Result<did_sdk::keyvault_core::DerivedSecret, KeyVaultError> {
        let key = self.checked_agreement_key(key_id)?;
        let secret = self.address_seed(&key)?;
        let shared = did_sdk::keyvault_core::crypto::x25519::agree(&secret, peer_public_key)
            .ok_or_else(|| {
                KeyVaultError::AgreementFailed(
                    "x25519 peer public key is not contributory".to_string(),
                )
            })?;
        Ok(did_sdk::keyvault_core::DerivedSecret::from_bytes(
            shared.to_vec(),
        ))
    }
}

fn unix_now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_secs() as i64)
        .unwrap_or_default()
}

fn map_store_error(error: StoreError) -> KeyVaultError {
    KeyVaultError::IoError(error.to_string())
}

/// RequestHandler that approves only the exact signing request AIMail is about
/// to make (signer DID, purpose, digest, length, requestor). Everything else,
/// including VP, authorization and VC issuance confirmations, is denied.
struct ExpectedMailSignaturePolicy {
    signer_did: String,
    purpose: String,
    message_digest: String,
    message_len: usize,
    requestor: Option<String>,
}

#[async_trait::async_trait]
impl RequestHandler for ExpectedMailSignaturePolicy {
    async fn on_challenge(
        &self,
        request: &SignatureRequest<'_>,
    ) -> Result<SignatureResponse, DidSdkError> {
        let approved = request.signer_did == self.signer_did
            && request.purpose == self.purpose
            && request.message_digest == self.message_digest
            && request.message_len == self.message_len
            && request.requestor == self.requestor.as_deref();
        Ok(SignatureResponse {
            approved,
            reason: (!approved)
                .then(|| "signing request does not match the AIMail operation".into()),
        })
    }

    async fn on_vp_request(&self, _request: &VpRequest<'_>) -> Result<VpResponse, DidSdkError> {
        Ok(VpResponse {
            approved: false,
            reason: Some("AIMail address signer does not present VPs".into()),
        })
    }

    async fn on_authorization_request(
        &self,
        _request: &AuthorizationRequest<'_>,
    ) -> Result<AuthorizationResponse, DidSdkError> {
        Ok(AuthorizationResponse {
            approved: false,
            reason: Some("AIMail address signer does not sign authorization objects".into()),
        })
    }

    async fn on_vc_issue(
        &self,
        _request: &VcIssueRequest<'_>,
    ) -> Result<AuthorizationResponse, DidSdkError> {
        Ok(AuthorizationResponse {
            approved: false,
            reason: Some("AIMail address signer does not issue VCs".into()),
        })
    }
}

struct DenyAllRequestPolicy;

#[async_trait::async_trait]
impl RequestHandler for DenyAllRequestPolicy {
    async fn on_challenge(
        &self,
        _request: &SignatureRequest<'_>,
    ) -> Result<SignatureResponse, DidSdkError> {
        Ok(SignatureResponse {
            approved: false,
            reason: Some("no AIMail signing operation is active".into()),
        })
    }

    async fn on_vp_request(&self, _request: &VpRequest<'_>) -> Result<VpResponse, DidSdkError> {
        Ok(VpResponse {
            approved: false,
            reason: Some("AIMail address signer does not present VPs".into()),
        })
    }

    async fn on_authorization_request(
        &self,
        _request: &AuthorizationRequest<'_>,
    ) -> Result<AuthorizationResponse, DidSdkError> {
        Ok(AuthorizationResponse {
            approved: false,
            reason: Some("AIMail address signer does not sign authorization objects".into()),
        })
    }

    async fn on_vc_issue(
        &self,
        _request: &VcIssueRequest<'_>,
    ) -> Result<AuthorizationResponse, DidSdkError> {
        Ok(AuthorizationResponse {
            approved: false,
            reason: Some("AIMail address signer does not issue VCs".into()),
        })
    }
}

/// Local R2 state of the address's EmailBindingVC(s).
///
/// `Missing` means no EmailBindingVC has been delivered yet. It is allowed only
/// for signing that precedes credential issuance (activation, enrollment and
/// address-key proof publication). Mail-content signing requires a current
/// `Valid` EmailBindingVC; once any matching credential exists, all signing
/// requires `Valid`. Invalid, expired, revoked or unverifiable credentials are
/// always refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EmailBindingVcState {
    /// No matching EmailBindingVC is stored for this address DID.
    Missing,
    /// At least one matching credential has a valid proof and host-verified status.
    Valid,
    /// No valid credential exists; at least one is expired.
    Expired,
    /// No valid credential exists; at least one is revoked.
    Revoked,
    /// No valid credential exists; at least one proof/credential is invalid.
    Invalid,
    /// No valid credential exists and the host status could not be determined.
    Unknown,
}

impl EmailBindingVcState {
    /// Whether a stored EmailBindingVC authorizes mail signing.
    #[must_use]
    pub fn is_valid(self) -> bool {
        matches!(self, Self::Valid)
    }
}

/// Run a did-sdk future that may use Tokio's blocking pool (did-sdk's
/// FileCredentialStore calls `spawn_blocking`). AIMail's calling APIs are
/// synchronous, so provide a current-thread runtime when the caller has none.
fn run_did_future<F: std::future::Future>(future: F) -> Result<F::Output, HostError> {
    match tokio::runtime::Handle::try_current() {
        Ok(_) => Ok(futures_executor::block_on(future)),
        Err(_) => {
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .map_err(|error| HostError::failed(format!("did-sdk runtime: {error}")))?;
            Ok(runtime.block_on(future))
        }
    }
}

/// Derive the address's X25519 child through the `KeyVault::derive_x25519` API and read its
/// public key through `KeyVault::public_key`. The Ed25519 seed never leaves the vault.
pub fn address_key_agreement_public_key(
    root: &std::path::Path,
    address_key: &KeyRef,
) -> Result<[u8; 32], HostError> {
    let vault = AimailKeyVault::new(FileKeystore::new(root));
    address_key_agreement_public_key_with(&vault, address_key)
}

fn address_key_agreement_public_key_with(
    vault: &AimailKeyVault,
    address_key: &KeyRef,
) -> Result<[u8; 32], HostError> {
    let address_key_id = KeyId::new(KeyNamespace::ClientDid, &address_key.0);
    let agreement_key = run_did_future(vault.derive_x25519(&address_key_id))
        .map_err(|error| HostError::failed(error.detail))?
        .map_err(|error| HostError::failed(format!("derive address X25519 child: {error}")))?;
    match run_did_future(vault.public_key(&agreement_key))
        .map_err(|error| HostError::failed(error.detail))?
        .map_err(|error| HostError::failed(format!("read address X25519 public key: {error}")))?
    {
        did_sdk::keyvault_core::PublicKey::X25519(bytes) => Ok(bytes),
        _ => Err(HostError::failed(
            "address key agreement key is not an X25519 key",
        )),
    }
}

/// Compute the X25519 shared secret with the derived address child through the `KeyVault`
/// `derive_x25519` + `x25519_agree` APIs (no private scalar leaves the vault).
pub fn address_key_agreement_agree(
    root: &std::path::Path,
    address_key: &KeyRef,
    peer_public_key: &[u8; 32],
) -> Result<[u8; 32], HostError> {
    let vault = AimailKeyVault::new(FileKeystore::new(root));
    let address_key_id = KeyId::new(KeyNamespace::ClientDid, &address_key.0);
    let agreement_key = run_did_future(vault.derive_x25519(&address_key_id))
        .map_err(|error| HostError::failed(error.detail))?
        .map_err(|error| HostError::failed(format!("derive address X25519 child: {error}")))?;
    let shared = run_did_future(vault.x25519_agree(&agreement_key, peer_public_key))
        .map_err(|error| HostError::failed(error.detail))?
        .map_err(|error| HostError::failed(format!("address X25519 agreement: {error}")))?;
    shared
        .as_bytes()
        .try_into()
        .map_err(|_| HostError::failed("address X25519 shared secret is not 32 bytes"))
}

/// did-sdk store configuration for one address leaf (`did/` under the address directory).
fn address_did_sdk_config(root: &std::path::Path) -> did_sdk::DidSdkConfig {
    let store_root = root.join("did");
    did_sdk::DidSdkConfig {
        store_root,
        store_scope: did_sdk::StoreScope::default_client(),
        password_file: root.join("did").join("store.password"),
        allow_auto_generate_password: true,
        ..Default::default()
    }
}

/// The did-sdk credential store directory under one address leaf.
#[must_use]
pub fn address_vc_store_dir(root: &std::path::Path) -> std::path::PathBuf {
    address_did_sdk_config(root)
        .store_config()
        .scope_dir()
        .join("credentials")
}

/// Address-scoped did-sdk handle for AIMail mail signing.
pub struct AimailDid {
    sdk: std::sync::Arc<did_sdk::DidSdk>,
    did: String,
    vc_root: PathBuf,
    sign_lock: std::sync::Mutex<()>,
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
        let config = address_did_sdk_config(root);
        let vc_root = config.store_config().scope_dir().join("credentials");
        let sdk = did_sdk::build_did_sdk_with_vault(&config, std::sync::Arc::new(vault))
            .map_err(|error| HostError::failed(format!("did-sdk: {error}")))?;
        let key_id = KeyId::new(KeyNamespace::ClientDid, &key.0);
        futures_executor::block_on(sdk.attach_did_key(did, key_id, label))
            .map_err(|error| HostError::failed(format!("attach mail key: {error}")))?;
        sdk.set_active_did(did)
            .map_err(|error| HostError::failed(format!("activate mail did: {error}")))?;
        Ok(Self {
            sdk,
            did: did.to_string(),
            vc_root,
            sign_lock: std::sync::Mutex::new(()),
        })
    }

    /// The DID bound to this signer.
    #[must_use]
    pub fn did(&self) -> &str {
        &self.did
    }

    /// Install the host credential-status resolver used for R2. The did-sdk base
    /// never queries a chain itself; the host supplies the status decision.
    pub fn set_credential_status_resolver(
        &self,
        resolver: std::sync::Arc<dyn CredentialStatusResolver>,
    ) {
        self.sdk.set_credential_status_resolver(resolver);
    }

    /// Store an EmailBindingVC in this address's did-sdk credential store.
    ///
    /// Only structural checks run here; proof, expiry and credentialStatus are
    /// checked by [`Self::email_binding_vc_state`] (and therefore by `sign` when
    /// a matching credential exists). The returned key is did-sdk's content hash.
    pub fn store_email_binding_vc(&self, vc: VerifiableCredential) -> Result<String, HostError> {
        if !Self::is_email_binding_vc_for(&vc, &self.did) {
            return Err(HostError::refused(
                "credential is not an EmailBindingVC for this address DID",
            ));
        }
        let has_anchor_status = vc
            .credential_status
            .as_ref()
            .and_then(|status| status.get("anchorId"))
            .and_then(serde_json::Value::as_str)
            .is_some_and(|anchor| !anchor.trim().is_empty());
        if !has_anchor_status {
            return Err(HostError::refused(
                "EmailBindingVC must carry credentialStatus.anchorId",
            ));
        }
        run_did_future(self.sdk.store_vc(vc))?
            .map_err(|error| HostError::failed(format!("store EmailBindingVC: {error}")))
    }

    /// Parse, bind-check, and store an EmailBindingVC delivered inline by activation.
    ///
    /// The checks bind the credential to the local address DID, email, gateway
    /// issuer (when known), and the fact anchor in the response. If any check
    /// fails the credential is not stored; the caller may surface the warning
    /// without losing the activation result.
    pub fn store_email_binding_vc_json(
        &self,
        value: &serde_json::Value,
        expected_email: &str,
        expected_issuer: Option<&str>,
        expected_anchor_id: &str,
    ) -> Result<String, HostError> {
        let vc: VerifiableCredential = serde_json::from_value(value.clone())
            .map_err(|error| HostError::refused(format!("invalid EmailBindingVC JSON: {error}")))?;
        if !Self::is_email_binding_vc_for(&vc, &self.did) {
            return Err(HostError::refused(
                "credential is not an EmailBindingVC for this address DID",
            ));
        }
        if !vc.issuer.starts_with("did:key:") {
            return Err(HostError::refused(
                "EmailBindingVC issuer must be a did:key; AIMail has no host did:web resolver",
            ));
        }
        let expected_email = expected_email.trim();
        if expected_email.is_empty()
            || vc
                .credential_subject
                .get("email")
                .and_then(serde_json::Value::as_str)
                .is_none_or(|email| !email.eq_ignore_ascii_case(expected_email))
        {
            return Err(HostError::refused(
                "EmailBindingVC email does not match the activated address",
            ));
        }
        if expected_anchor_id.trim().is_empty()
            || vc
                .credential_status
                .as_ref()
                .and_then(|status| status.get("anchorId"))
                .and_then(serde_json::Value::as_str)
                != Some(expected_anchor_id)
        {
            return Err(HostError::refused(
                "EmailBindingVC anchor does not match the binding response",
            ));
        }
        if let Some(issuer) = expected_issuer.filter(|issuer| !issuer.trim().is_empty()) {
            if vc.issuer != issuer {
                return Err(HostError::refused(
                    "EmailBindingVC issuer does not match the binding response",
                ));
            }
        }
        if let Some(issuer_did) = vc
            .credential_subject
            .get("issuer_did")
            .and_then(serde_json::Value::as_str)
        {
            if issuer_did != vc.issuer {
                return Err(HostError::refused(
                    "EmailBindingVC subject issuer does not match the credential issuer",
                ));
            }
        }
        if vc.anchor_id.is_some() {
            return Err(HostError::refused(
                "EmailBindingVC must not carry a top-level anchor_id",
            ));
        }
        self.store_email_binding_vc(vc)
    }

    /// List EmailBindingVCs for this address DID from the local credential store.
    pub fn list_email_binding_vcs(&self) -> Result<Vec<VerifiableCredential>, HostError> {
        let vcs = run_did_future(self.sdk.list_vcs())?
            .map_err(|error| HostError::failed(format!("list VCs: {error}")))?;
        Ok(vcs
            .into_iter()
            .filter(|vc| Self::is_email_binding_vc_for(vc, &self.did))
            .collect())
    }

    /// R2 read/verify path for the address's EmailBindingVC(s).
    ///
    /// This is local verification plus the installed host status resolver. A
    /// host that has not installed a resolver cannot produce `Valid`.
    pub fn email_binding_vc_state(&self) -> Result<EmailBindingVcState, HostError> {
        if !self.has_credential_files()? {
            return Ok(EmailBindingVcState::Missing);
        }
        let vcs = self.list_email_binding_vcs()?;
        if vcs.is_empty() {
            return Ok(EmailBindingVcState::Missing);
        }
        let mut states = Vec::with_capacity(vcs.len());
        for vc in vcs {
            let verification: VcVerificationResult = run_did_future(self.sdk.verify_vc(&vc))?
                .map_err(|error| HostError::failed(format!("verify EmailBindingVC: {error}")))?;
            if !verification.verified {
                states.push(
                    if matches!(verification.reason, Some(VerificationReason::Expired)) {
                        EmailBindingVcState::Expired
                    } else {
                        EmailBindingVcState::Invalid
                    },
                );
                continue;
            }
            let status =
                run_did_future(self.sdk.check_credential_status(&vc))?.map_err(|error| {
                    HostError::failed(format!("resolve credential status: {error}"))
                })?;
            states.push(match status {
                Some(CredentialStatus::Valid) => EmailBindingVcState::Valid,
                Some(CredentialStatus::Revoked) => EmailBindingVcState::Revoked,
                Some(CredentialStatus::Unknown) | None => EmailBindingVcState::Unknown,
            });
        }
        // A renewed, valid credential may coexist with an old revoked/expired one.
        if states.contains(&EmailBindingVcState::Valid) {
            return Ok(EmailBindingVcState::Valid);
        }
        Ok(if states.contains(&EmailBindingVcState::Revoked) {
            EmailBindingVcState::Revoked
        } else if states.contains(&EmailBindingVcState::Expired) {
            EmailBindingVcState::Expired
        } else if states.contains(&EmailBindingVcState::Invalid) {
            EmailBindingVcState::Invalid
        } else {
            EmailBindingVcState::Unknown
        })
    }

    fn has_credential_files(&self) -> Result<bool, HostError> {
        let entries = match fs::read_dir(&self.vc_root) {
            Ok(entries) => entries,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(false),
            Err(error) => {
                return Err(HostError::failed(format!(
                    "read EmailBindingVC store: {error}"
                )))
            }
        };
        for entry in entries {
            let entry = entry.map_err(|error| {
                HostError::failed(format!("read EmailBindingVC store entry: {error}"))
            })?;
            if entry.path().extension().and_then(|ext| ext.to_str()) == Some("json") {
                return Ok(true);
            }
        }
        Ok(false)
    }

    fn subject_did(vc: &VerifiableCredential) -> Option<&str> {
        vc.credential_subject
            .get("id")
            .or_else(|| vc.credential_subject.get("did"))
            .and_then(serde_json::Value::as_str)
    }

    fn is_email_binding_vc(vc: &VerifiableCredential) -> bool {
        vc.types.iter().any(|kind| kind == "EmailBindingVC")
    }

    fn is_email_binding_vc_for(vc: &VerifiableCredential, did: &str) -> bool {
        Self::is_email_binding_vc(vc) && Self::subject_did(vc) == Some(did)
    }

    /// Sign mail bytes through did-sdk's `sign_with_did`.
    pub fn sign(
        &self,
        message: &[u8],
        purpose: &str,
        payload_summary: &str,
        requestor: Option<String>,
    ) -> Result<Vec<u8>, HostError> {
        let _guard = self
            .sign_lock
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let credential_state = self.email_binding_vc_state()?;
        // R2 gates mail-content signing. HTTP request authentication uses the same address key
        // but does not require a mail-content credential; the gateway checks its own auth facts.
        if purpose == "mail" && credential_state != EmailBindingVcState::Valid {
            return Err(HostError::refused(format!(
                "email binding credential is {credential_state:?}; mail signing requires a valid EmailBindingVC"
            )));
        }
        let digest = did_sdk::crypto::blake2b256(message);
        let policy = ExpectedMailSignaturePolicy {
            signer_did: self.did.clone(),
            purpose: purpose.to_string(),
            message_digest: hex::encode(digest),
            message_len: message.len(),
            requestor: requestor.clone(),
        };
        self.sdk.set_request_handler(std::sync::Arc::new(policy));
        let context = did_sdk::SigningContext {
            purpose: purpose.to_string(),
            payload_summary: payload_summary.to_string(),
            requestor,
        };
        let signature =
            futures_executor::block_on(self.sdk.sign_with_did(&self.did, message, context));
        self.sdk
            .set_request_handler(std::sync::Arc::new(DenyAllRequestPolicy));
        signature
            .map_err(|error| HostError::failed(format!("did-sdk sign: {error}")))
            .map(|signature| signature.0)
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]
    use super::*;
    use did_sdk::build_did_sdk_with_vault;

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
    fn scoped_mail_confirmation_checks_did_purpose_digest_and_length() {
        let message = b"mail bytes";
        let digest = hex::encode(did_sdk::crypto::blake2b256(message));
        let policy = ExpectedMailSignaturePolicy {
            signer_did: "did:key:test-signer".into(),
            purpose: "mail".into(),
            message_digest: digest.clone(),
            message_len: message.len(),
            requestor: None,
        };
        let matching = SignatureRequest {
            signer_did: "did:key:test-signer",
            purpose: "mail",
            payload_summary: "outbound mail",
            message_digest: &digest,
            message_len: message.len(),
            requestor: None,
        };
        let approved = futures_executor::block_on(policy.on_challenge(&matching)).unwrap();
        assert!(
            approved.approved,
            "matching mail signature must be confirmed"
        );

        let wrong_digest = SignatureRequest {
            message_digest: "00",
            ..matching.clone()
        };
        let rejected = futures_executor::block_on(policy.on_challenge(&wrong_digest)).unwrap();
        assert!(!rejected.approved, "a different digest must be rejected");

        let wrong_did = SignatureRequest {
            signer_did: "did:key:another",
            ..matching
        };
        let rejected = futures_executor::block_on(policy.on_challenge(&wrong_did)).unwrap();
        assert!(
            !rejected.approved,
            "a different signer DID must be rejected"
        );
    }

    #[test]
    fn raw_did_sdk_does_not_sign_when_no_handler_is_installed() {
        let root = temp_root("no-handler");
        let keystore = FileKeystore::new(&root);
        let vault = AimailKeyVault::new(keystore.clone());
        let key = keystore.generate(KeyPurpose::MailSigning).unwrap();
        let did = keystore.key_did(&key).unwrap();
        let config = address_did_sdk_config(&root);
        let sdk = build_did_sdk_with_vault(&config, std::sync::Arc::new(vault)).unwrap();
        let key_id = KeyId::new(KeyNamespace::ClientDid, &key.0);
        futures_executor::block_on(sdk.attach_did_key(&did, key_id, Some("mail-signing".into())))
            .unwrap();
        let error = futures_executor::block_on(sdk.sign_with_did(
            &did,
            b"mail",
            did_sdk::SigningContext {
                purpose: "mail".into(),
                payload_summary: "test".into(),
                requestor: None,
            },
        ))
        .expect_err("did-sdk 0.5 must fail closed without a handler");
        assert!(matches!(
            error,
            did_sdk::DidSdkError::ConfirmationUnavailable
        ));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn injection_attaches_rotates_and_signs_through_did_sdk() {
        let root = temp_root("did-sdk");
        let keystore = FileKeystore::new(&root);
        let vault = AimailKeyVault::new(keystore.clone());
        let first = keystore.generate(KeyPurpose::MailSigning).unwrap();
        let first_did = keystore.key_did(&first).unwrap();
        let config = address_did_sdk_config(&root);
        let sdk = build_did_sdk_with_vault(&config, std::sync::Arc::new(vault.clone())).unwrap();
        sdk.set_request_handler(std::sync::Arc::new(did_sdk::AutoConfirmHandler));
        let first_key_id = KeyId::new(KeyNamespace::ClientDid, &first.0);
        let local = futures_executor::block_on(sdk.attach_did_key(
            &first_did,
            first_key_id,
            Some("mail-signing".into()),
        ))
        .unwrap();
        assert_eq!(local.did, first_did);

        let rotated = keystore.generate(KeyPurpose::MailSigning).unwrap();
        let rotated_did = keystore.key_did(&rotated).unwrap();
        let keys = futures_executor::block_on(vault.list_keys(None)).unwrap();
        assert_eq!(keys.len(), 2);
        let rotated_key_id = KeyId::new(KeyNamespace::ClientDid, &rotated.0);
        futures_executor::block_on(sdk.attach_did_key(&rotated_did, rotated_key_id, None)).unwrap();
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

    #[test]
    fn address_x25519_child_uses_the_vault_derive_and_agree_apis() {
        let root = temp_root("x25519");
        let keystore = FileKeystore::new(&root);
        let address_key = keystore.generate(KeyPurpose::MailSigning).unwrap();
        let vault = AimailKeyVault::new(keystore.clone());
        let address_key_id = KeyId::new(KeyNamespace::ClientDid, &address_key.0);
        let derived = futures_executor::block_on(vault.derive_x25519(&address_key_id)).unwrap();
        let again = futures_executor::block_on(vault.derive_x25519(&address_key_id)).unwrap();
        assert_eq!(derived, again, "derive_x25519 must be idempotent");
        assert_eq!(derived.namespace(), Some(KeyNamespace::AddressKeyAgreement));
        let PublicKey::X25519(public) =
            futures_executor::block_on(vault.public_key(&derived)).unwrap()
        else {
            panic!("address key agreement child must be X25519");
        };
        let peer_secret =
            *did_sdk::keyvault_core::crypto::x25519::derive_address_agreement_secret(&[9u8; 32])
                .unwrap();
        let peer_public = did_sdk::keyvault_core::crypto::x25519::public_key(&peer_secret);
        let shared =
            futures_executor::block_on(vault.x25519_agree(&derived, &peer_public)).unwrap();
        let peer_shared =
            did_sdk::keyvault_core::crypto::x25519::agree(&peer_secret, &public).unwrap();
        assert_eq!(shared.as_bytes(), peer_shared.as_slice());
        assert!(futures_executor::block_on(vault.sign(&derived, b"not a signing key")).is_err());
        assert_eq!(
            futures_executor::block_on(vault.list_keys(Some(KeyNamespace::AddressKeyAgreement)))
                .unwrap(),
            vec![derived.clone()]
        );
        assert!(futures_executor::block_on(vault.derive_x25519(&derived)).is_err());
        let _ = std::fs::remove_dir_all(&root);
    }
}

#[cfg(test)]
mod email_binding_vc_tests {
    #![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]
    use super::*;
    use did_sdk::host::HostRuntime;
    use did_sdk::{
        build_did_sdk_with_vault, AutoConfirmHandler, CredentialIssuer, DidSdkConfig,
        EmailBindingVcIssueRequest, Signature as DidSignature,
    };

    fn temp_root(tag: &str) -> PathBuf {
        std::env::temp_dir().join(format!(
            "aimail-ebvc-{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ))
    }

    struct TestIssuer {
        vault: AimailKeyVault,
        key: KeyId,
        did: String,
    }

    #[async_trait::async_trait]
    impl CredentialIssuer for TestIssuer {
        fn issuer_did(&self) -> &str {
            &self.did
        }

        async fn sign_credential(&self, signing_input: &[u8]) -> Result<DidSignature, DidSdkError> {
            let signature = self
                .vault
                .sign_checked(
                    &self.key,
                    signing_input,
                    KeyNamespace::ClientDid,
                    KeyAlgorithm::Ed25519,
                )
                .await
                .map_err(|error| DidSdkError::SigningFailed(error.to_string()))?;
            Ok(DidSignature(signature.0))
        }
    }

    struct StaticStatusResolver(CredentialStatus);

    #[async_trait::async_trait]
    impl CredentialStatusResolver for StaticStatusResolver {
        async fn resolve(
            &self,
            _vc: &VerifiableCredential,
        ) -> Result<CredentialStatus, DidSdkError> {
            Ok(self.0)
        }
    }

    async fn initialize_test_host(host_root: &std::path::Path) -> HostRuntime {
        let mut config = DidSdkConfig::default();
        config.store_root = host_root.join("store");
        config.store_scope = did_sdk::StoreScope::for_host_home(host_root).unwrap();
        config.password_file = host_root.join("store.password");
        let store = config.open_store().unwrap();
        HostRuntime::initialize_main_with_store(host_root, &store)
            .await
            .unwrap()
    }

    fn address_signer(root: &std::path::Path) -> (AimailDid, FileKeystore) {
        let keystore = FileKeystore::new(root);
        let key = keystore.generate(KeyPurpose::MailSigning).unwrap();
        let did = keystore.key_did(&key).unwrap();
        let signer = AimailDid::for_address(root, &did, &key, Some("mail-signing".into())).unwrap();
        (signer, keystore)
    }

    fn email_binding_vc(client_did: &str, expiration_date: Option<&str>) -> VerifiableCredential {
        let issuer_root = temp_root("issuer");
        let keystore = FileKeystore::new(&issuer_root);
        let vault = AimailKeyVault::new(keystore.clone());
        let key = keystore.generate(KeyPurpose::MailSigning).unwrap();
        let did = keystore.key_did(&key).unwrap();
        let key_id = KeyId::new(KeyNamespace::ClientDid, &key.0);
        let config = address_did_sdk_config(&issuer_root);
        let sdk = build_did_sdk_with_vault(
            &config,
            std::sync::Arc::new(AimailKeyVault::new(keystore.clone())),
        )
        .unwrap();
        sdk.set_request_handler(std::sync::Arc::new(AutoConfirmHandler));
        let issuer = TestIssuer {
            vault,
            key: key_id,
            did,
        };
        let host_root = temp_root("host");
        std::fs::create_dir_all(&host_root).unwrap();
        let host_runtime = futures_executor::block_on(initialize_test_host(&host_root));
        let host_context = host_runtime.context();
        let issued = futures_executor::block_on(sdk.issue_email_binding_vc(
            &host_context,
            std::sync::Arc::new(issuer),
            EmailBindingVcIssueRequest {
                holder_did: client_did.to_string(),
                email: "alice@example.com".to_string(),
                subject_host: host_context.host_id().to_string(),
                expiration_date: expiration_date.map(str::to_string),
                credential_status: Some(serde_json::json!({
                    "id": "chain:test",
                    "type": "AnchorStatus",
                    "anchorId": "test-anchor",
                })),
            },
            None,
        ))
        .expect("issue EmailBindingVC");
        drop(host_context);
        drop(host_runtime);
        let _ = std::fs::remove_dir_all(&host_root);
        let _ = std::fs::remove_dir_all(&issuer_root);
        issued.credential
    }

    #[test]
    fn checked_store_rejects_mismatched_delivery_bindings() {
        let root = temp_root("checked");
        let (signer, _keystore) = address_signer(&root);
        let vc = email_binding_vc(signer.did(), None);
        let value = serde_json::to_value(&vc).unwrap();
        assert!(signer
            .store_email_binding_vc_json(
                &value,
                "other@example.com",
                Some(&vc.issuer),
                "test-anchor"
            )
            .is_err());
        assert!(signer
            .store_email_binding_vc_json(
                &value,
                "alice@example.com",
                Some(&vc.issuer),
                "other-anchor"
            )
            .is_err());
        assert!(signer
            .store_email_binding_vc_json(
                &value,
                "alice@example.com",
                Some("did:key:zOtherIssuer"),
                "test-anchor",
            )
            .is_err());
        let mut wrong_subject = vc.clone();
        wrong_subject.credential_subject["id"] = serde_json::json!("did:key:zOtherSubject");
        assert!(signer
            .store_email_binding_vc_json(
                &serde_json::to_value(&wrong_subject).unwrap(),
                "alice@example.com",
                Some(&vc.issuer),
                "test-anchor",
            )
            .is_err());
        let mut did_web = vc.clone();
        did_web.issuer = "did:web:gw.test".into();
        assert!(signer
            .store_email_binding_vc_json(
                &serde_json::to_value(&did_web).unwrap(),
                "alice@example.com",
                Some("did:web:gw.test"),
                "test-anchor",
            )
            .is_err());
        let hash = signer
            .store_email_binding_vc_json(
                &value,
                "alice@example.com",
                Some(&vc.issuer),
                "test-anchor",
            )
            .expect("matching delivery stores");
        assert!(!hash.is_empty());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn mail_signing_without_email_binding_vc_is_refused() {
        let root = temp_root("mail-requires-vc");
        let (signer, _keystore) = address_signer(&root);
        assert_eq!(
            signer.email_binding_vc_state().expect("state"),
            EmailBindingVcState::Missing
        );
        let refused = signer
            .sign(b"mail", "mail", "test", None)
            .expect_err("mail signing must not proceed without a valid EmailBindingVC");
        assert_eq!(refused.code, "refused");
        assert!(refused.detail.contains("Missing"));
        assert!(refused.detail.contains("mail signing"));
        // Enrollment/key-publication proofs are signed before the VC exists and remain possible.
        assert!(!signer
            .sign(b"proof", "activation", "AIMail bind proof", None)
            .expect("pre-credential proof")
            .is_empty());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn stored_email_binding_vc_is_verified_and_revocation_blocks_signing() {
        let root = temp_root("valid");
        let (signer, _keystore) = address_signer(&root);
        let vc = email_binding_vc(signer.did(), None);
        let hash = signer.store_email_binding_vc(vc).expect("store VC");
        assert!(
            address_vc_store_dir(&root)
                .join(format!("{hash}.json"))
                .is_file(),
            "VC must use did-sdk's unified store credential layout"
        );
        assert_eq!(
            signer.email_binding_vc_state().expect("state"),
            EmailBindingVcState::Unknown,
            "without a host resolver the local VC cannot be called Valid"
        );
        let refused_without_resolver = signer
            .sign(b"mail", "mail", "test", None)
            .expect_err("a VC without a host status resolver must not be trusted");
        assert_eq!(refused_without_resolver.code, "refused");
        assert!(refused_without_resolver.detail.contains("Unknown"));
        signer.set_credential_status_resolver(std::sync::Arc::new(StaticStatusResolver(
            CredentialStatus::Valid,
        )));
        assert_eq!(
            signer.email_binding_vc_state().expect("state"),
            EmailBindingVcState::Valid
        );
        assert!(!signer
            .sign(b"mail", "mail", "test", None)
            .unwrap()
            .is_empty());
        signer.set_credential_status_resolver(std::sync::Arc::new(StaticStatusResolver(
            CredentialStatus::Revoked,
        )));
        let refused = signer
            .sign(b"mail", "mail", "test", None)
            .expect_err("revoked VC must block signing");
        assert_eq!(refused.code, "refused");
        assert!(refused.detail.contains("Revoked"));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn tampered_email_binding_vc_blocks_signing() {
        let root = temp_root("tampered");
        let (signer, _keystore) = address_signer(&root);
        let mut vc = email_binding_vc(signer.did(), None);
        vc.credential_subject["email"] = serde_json::json!("mallory@example.com");
        signer.store_email_binding_vc(vc).expect("store VC");
        assert_eq!(
            signer.email_binding_vc_state().expect("state"),
            EmailBindingVcState::Invalid
        );
        signer.set_credential_status_resolver(std::sync::Arc::new(StaticStatusResolver(
            CredentialStatus::Valid,
        )));
        let refused = signer
            .sign(b"mail", "mail", "test", None)
            .expect_err("tampered VC must block signing");
        assert_eq!(refused.code, "refused");
        assert!(refused.detail.contains("Invalid"));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn expired_email_binding_vc_blocks_signing() {
        let root = temp_root("expired");
        let (signer, _keystore) = address_signer(&root);
        let vc = email_binding_vc(signer.did(), Some("2001-01-01T00:00:00Z"));
        signer.store_email_binding_vc(vc).expect("store VC");
        assert_eq!(
            signer.email_binding_vc_state().expect("state"),
            EmailBindingVcState::Expired
        );
        signer.set_credential_status_resolver(std::sync::Arc::new(StaticStatusResolver(
            CredentialStatus::Valid,
        )));
        let refused = signer
            .sign(b"mail", "mail", "test", None)
            .expect_err("expired VC must block signing");
        assert_eq!(refused.code, "refused");
        assert!(refused.detail.contains("Expired"));
        let _ = std::fs::remove_dir_all(&root);
    }
}
