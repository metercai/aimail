//! Test-only fixtures for AIMail address credentials.
//!
//! This crate is never shipped. It exists so unit/integration tests exercise the
//! production EmailBindingVC requirement with a cryptographically valid credential
//! instead of a test-only bypass.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use aimail_host::Keystore as _;
use aimail_store::{AimailDid, AimailKeyVault, FileKeystore};
use aimail_types::KeyPurpose;
use did_sdk::host::HostRuntime;
use did_sdk::keyvault_core::{KeyAlgorithm, KeyId, KeyNamespace, KeyVault as _};
use did_sdk::{
    build_did_sdk_with_vault, AutoConfirmHandler, CredentialIssuer, CredentialStatus,
    CredentialStatusResolver, DidSdkConfig, DidSdkError, EmailBindingVcIssueRequest,
    Signature as DidSignature, VerifiableCredential,
};
use futures_executor::block_on;

struct LocalIssuer {
    vault: AimailKeyVault,
    key: KeyId,
    did: String,
}

#[async_trait::async_trait]
impl CredentialIssuer for LocalIssuer {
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
    async fn resolve(&self, _vc: &VerifiableCredential) -> Result<CredentialStatus, DidSdkError> {
        Ok(self.0)
    }
}

fn temp_root(tag: &str) -> std::path::PathBuf {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or_default();
    let sequence = NEXT.fetch_add(1, Ordering::Relaxed);
    std::env::temp_dir().join(format!(
        "aimail-testkit-{tag}-{}-{nanos}-{sequence}",
        std::process::id(),
    ))
}

/// Issue a cryptographically valid `EmailBindingVC` for one address key.
pub fn issue_email_binding_vc(
    client_did: &str,
    email: &str,
    anchor_id: &str,
) -> Result<VerifiableCredential, String> {
    let issuer_root = temp_root("issuer");
    std::fs::create_dir_all(&issuer_root).map_err(|error| error.to_string())?;
    let keystore = FileKeystore::new(&issuer_root);
    let vault = AimailKeyVault::new(keystore.clone());
    let key = keystore
        .generate(KeyPurpose::MailSigning)
        .map_err(|error| error.detail)?;
    let did = keystore.key_did(&key).map_err(|error| error.detail)?;
    let key_id = KeyId::new(KeyNamespace::ClientDid, &key.0);
    let config = DidSdkConfig {
        vc_storage_path: issuer_root.join("did").join("vc"),
        ..Default::default()
    };
    let sdk = build_did_sdk_with_vault(&config, Arc::new(AimailKeyVault::new(keystore.clone())))
        .map_err(|error| error.to_string())?;
    sdk.set_request_handler(Arc::new(AutoConfirmHandler));
    let issuer = LocalIssuer {
        vault,
        key: key_id,
        did: did.clone(),
    };
    let host_root = temp_root("host");
    std::fs::create_dir_all(&host_root).map_err(|error| error.to_string())?;
    let host_runtime = block_on(HostRuntime::initialize_main(&host_root))
        .map_err(|error| format!("initialize test Host: {error}"))?;
    let host_context = host_runtime.context();
    let issued = block_on(sdk.issue_email_binding_vc(
        &host_context,
        Arc::new(issuer),
        EmailBindingVcIssueRequest {
            holder_did: client_did.to_string(),
            email: email.to_string(),
            subject_host: host_context.host_id().to_string(),
            expiration_date: None,
            credential_status: Some(serde_json::json!({
                "id": format!("chain:{anchor_id}"),
                "type": "AnchorStatus",
                "anchorId": anchor_id,
            })),
        },
        None,
    ))
    .map_err(|error| error.to_string())?;
    drop(host_context);
    drop(host_runtime);
    let _ = std::fs::remove_dir_all(&host_root);
    let _ = std::fs::remove_dir_all(&issuer_root);
    Ok(issued.credential)
}

/// Give an address signer a valid EmailBindingVC and a host status resolver that
/// returns `Valid` for it. The credential still passes normal VC proof checks.
pub fn install_valid_email_binding_vc(
    signer: &AimailDid,
    email: &str,
    anchor_id: &str,
) -> Result<(), String> {
    let vc = issue_email_binding_vc(signer.did(), email, anchor_id)?;
    let value = serde_json::to_value(&vc).map_err(|error| error.to_string())?;
    signer
        .store_email_binding_vc_json(&value, email, Some(&vc.issuer), anchor_id)
        .map_err(|error| error.detail)?;
    signer.set_credential_status_resolver(Arc::new(StaticStatusResolver(CredentialStatus::Valid)));
    Ok(())
}
