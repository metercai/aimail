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
use did_sdk::host::HostContext;
use did_sdk::keyvault_core::{KeyAlgorithm, KeyId, KeyNamespace, KeyVault as _};
use did_sdk::{
    build_did_sdk_with_vault, AnchorHostEvidenceClaims, AnchorSubject, AnchorType,
    AutoConfirmHandler, CredentialIssuer, CredentialStatus, CredentialStatusResolver, DidSdkConfig,
    DidSdkError, EmailBindingVcIssueRequest, Signature as DidSignature, StoreScope,
    VerifiableCredential, ANCHOR_DOMAIN_CONTROL_ISSUE_PURPOSE, ANCHOR_EMAIL_BINDING_ISSUE_PURPOSE,
    DOMAIN_CONTROL_PROFILE, EMAIL_BINDING_PROFILE,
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

fn address_sdk_config(root: &std::path::Path) -> DidSdkConfig {
    DidSdkConfig {
        store_root: root.join("did"),
        store_scope: StoreScope::default_client(),
        password_file: root.join("did").join("store.password"),
        allow_auto_generate_password: true,
        ..Default::default()
    }
}

/// Initialize a test Host with the AnchorProof roots a test verifies against.
///
/// The roots file is passed explicitly as did-sdk's File first-provisioning source. After this
/// call only the Host's signed `host-trust-roots` document is read.
pub fn initialize_test_host_with_roots(
    host_root: &std::path::Path,
    roots: &[String],
) -> Result<HostContext, String> {
    let roots_file = host_root.join("trust-roots.json");
    std::fs::write(
        &roots_file,
        serde_json::to_vec(roots).map_err(|error| error.to_string())?,
    )
    .map_err(|error| format!("write test Host trust roots: {error}"))?;
    aimail_store::host_runtime::initialize_main_with_trust_roots_file(host_root, Some(&roots_file))
        .map_err(|error| format!("initialize test Host: {}", error.detail))
}

/// Initialize a test Host with one deterministic fixture AnchorProof root.
pub fn initialize_test_host(host_root: &std::path::Path) -> Result<HostContext, String> {
    let root = did_sdk::crypto::encode_did_key(&did_sdk::crypto::ed25519::public_key_from_seed(
        &[0x5a; 32],
    ));
    initialize_test_host_with_roots(host_root, &[root])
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
    let config = address_sdk_config(&issuer_root);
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
    let host_context = initialize_test_host(&host_root)?;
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
    let _ = std::fs::remove_dir_all(&host_root);
    let _ = std::fs::remove_dir_all(&issuer_root);
    Ok(issued.credential)
}

/// Sign host evidence for one AIMail test Anchor and return the four host-evidence fields.
///
/// The helper creates a real HostRuntime, uses its HostID as the Address subject host for
/// EmailBinding, and signs the provider AnchorHostEvidence input with the Host's current key. Callers merge the returned fields into the Anchor JSON or AnchorRecord extras.
#[allow(clippy::too_many_arguments)]
pub fn anchor_host_evidence(
    profile: &str,
    anchor_type: &AnchorType,
    issuer_did: &str,
    payload_hash: &str,
    subject: Option<&AnchorSubject>,
    service_id: Option<&str>,
    delegated_by_did: Option<&str>,
    public_payload: Option<&serde_json::Value>,
) -> Result<serde_json::Value, String> {
    let (purpose, expected_type, address_subject) = match profile {
        EMAIL_BINDING_PROFILE => (
            ANCHOR_EMAIL_BINDING_ISSUE_PURPOSE,
            AnchorType::EmailBinding,
            true,
        ),
        DOMAIN_CONTROL_PROFILE => (
            ANCHOR_DOMAIN_CONTROL_ISSUE_PURPOSE,
            AnchorType::DomainControl,
            false,
        ),
        other => return Err(format!("unsupported AIMail test anchor profile: {other}")),
    };
    if *anchor_type != expected_type {
        return Err(format!(
            "anchor type {anchor_type:?} does not match test profile {profile}"
        ));
    }
    if subject.is_none() {
        return Err("test anchor requires a typed subject".into());
    }
    let host_root = temp_root("anchor-host");
    std::fs::create_dir_all(&host_root).map_err(|error| error.to_string())?;
    let host_context = initialize_test_host(&host_root)?;
    let subject_host = address_subject.then(|| host_context.host_id().to_string());
    let claims = AnchorHostEvidenceClaims {
        anchor_type: anchor_type.clone(),
        issuer_did: issuer_did.to_string(),
        payload_hash: payload_hash.to_string(),
        subject: subject.cloned(),
        subject_host: subject_host.clone(),
        service_id: service_id.map(str::to_string),
        delegated_by_did: delegated_by_did.map(str::to_string),
        public_payload: public_payload.cloned(),
        issuer_host: host_context.host_ref(),
    };
    let signing_input = claims
        .signing_input(profile)
        .map_err(|error| format!("build AnchorHostEvidence input: {error}"))?;
    let proof = host_context
        .sign_execution(purpose, &signing_input)
        .map_err(|error| format!("sign AnchorHostEvidence: {error}"))?;
    let fields = serde_json::json!({
        "profile": profile,
        "issuer_host": claims.issuer_host,
        "issuer_host_proof": proof,
        "subject_host": subject_host,
    });
    drop(host_context);
    let _ = std::fs::remove_dir_all(&host_root);
    Ok(fields)
}

/// Add valid host evidence to a chain-owner-shaped Anchor JSON object.
pub fn attach_anchor_host_evidence(
    anchor: &mut serde_json::Value,
    profile: &str,
) -> Result<(), String> {
    let anchor_type: AnchorType = serde_json::from_value(
        anchor
            .get("anchor_type")
            .cloned()
            .ok_or("anchor JSON has no anchor_type")?,
    )
    .map_err(|error| format!("parse test anchor_type: {error}"))?;
    let issuer_did = anchor
        .get("issuer_did")
        .and_then(serde_json::Value::as_str)
        .ok_or("anchor JSON has no issuer_did")?;
    let payload_hash = anchor
        .get("payload_hash")
        .and_then(serde_json::Value::as_str)
        .ok_or("anchor JSON has no payload_hash")?;
    let subject = anchor
        .get("subject")
        .cloned()
        .map(serde_json::from_value::<AnchorSubject>)
        .transpose()
        .map_err(|error| format!("parse test anchor subject: {error}"))?;
    let service_id = anchor.get("service_id").and_then(serde_json::Value::as_str);
    let delegated_by_did = anchor
        .get("delegated_by_did")
        .and_then(serde_json::Value::as_str);
    let public_payload = anchor.get("public_payload");
    let fields = anchor_host_evidence(
        profile,
        &anchor_type,
        issuer_did,
        payload_hash,
        subject.as_ref(),
        service_id,
        delegated_by_did,
        public_payload,
    )?;
    let object = fields
        .as_object()
        .ok_or("Anchor host evidence is not an object")?;
    for (key, value) in object {
        anchor[key] = value.clone();
    }
    Ok(())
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
