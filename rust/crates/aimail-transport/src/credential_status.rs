//! Host-provided `credentialStatus` resolution for EmailBindingVC.
//!
//! The did-sdk base never queries a chain. AIMail's host adapter supplies this
//! resolver, which reads the EmailBinding fact anchor through the gateway's
//! attested anchor endpoint and verifies it against the pinned chain-owner root.
//! Unavailable/mismatched statuses fail closed (`Unknown`); only an active,
//! well-formed EmailBinding anchor matching the credential claims is `Valid`.

use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use aimail_protocol::anchor::{email_binding_preimage, payload_hash, verify_attested_anchor};
use aimail_protocol::httpsig::fresh_nonce;
use aimail_protocol::url::{encode_path_segment, encode_query_value};
use aimail_types::{AnchorRecord, AttestedAnchor};
use async_trait::async_trait;
use did_sdk::{CredentialStatus, CredentialStatusResolver, DidSdkError, VerifiableCredential};

use crate::attestation::effective_attestation_trust_root;
use crate::http::{HttpClient, HttpConfig};

/// Default short budget for the per-signature status check.
const DEFAULT_TIMEOUT_MS: u64 = 5_000;

/// Resolves an EmailBindingVC's `credentialStatus.anchorId` through the gateway.
#[derive(Debug, Clone)]
pub struct GatewayCredentialStatusResolver {
    base_url: String,
    trust_root: String,
    timeout_ms: u64,
}

impl GatewayCredentialStatusResolver {
    /// Create a resolver for one gateway base URL.
    ///
    /// `explicit_trust_root` wins over `AIMAIL_ATTESTATION_TRUST_ROOT` and the
    /// compiled chain-owner root, mirroring the rest of the verifier paths.
    #[must_use]
    pub fn new(base_url: impl Into<String>, explicit_trust_root: Option<&str>) -> Self {
        Self {
            base_url: base_url.into().trim_end_matches('/').to_string(),
            trust_root: effective_attestation_trust_root(explicit_trust_root),
            timeout_ms: DEFAULT_TIMEOUT_MS,
        }
    }

    async fn resolve_status(&self, vc: &VerifiableCredential) -> CredentialStatus {
        if !vc.types.iter().any(|kind| kind == "EmailBindingVC") {
            return CredentialStatus::Unknown;
        }
        let Some(anchor_id) = vc
            .credential_status
            .as_ref()
            .and_then(|status| status.get("anchorId"))
            .and_then(serde_json::Value::as_str)
            .filter(|value| !value.trim().is_empty())
        else {
            return CredentialStatus::Unknown;
        };
        let Some(nonce) = fresh_nonce() else {
            return CredentialStatus::Unknown;
        };
        let path = format!(
            "/api/v1/did/anchor/{}?nonce={}",
            encode_path_segment(anchor_id),
            encode_query_value(&nonce)
        );
        let Ok(client) = HttpClient::new(
            HttpConfig::new(self.base_url.clone()).with_timeout_ms(self.timeout_ms),
        ) else {
            return CredentialStatus::Unknown;
        };
        let reply = client.request(reqwest::Method::GET, &path, None, &[]).await;
        if reply.status != 200 {
            return CredentialStatus::Unknown;
        }
        let value = serde_json::Value::Object(reply.fields);
        let Ok(attested) = serde_json::from_value::<AttestedAnchor>(value) else {
            return CredentialStatus::Unknown;
        };
        let Ok(anchor) = verify_attested_anchor(&attested, anchor_id, &nonce, &self.trust_root)
        else {
            return CredentialStatus::Unknown;
        };
        status_from_anchor(&anchor, vc)
    }
}

#[async_trait]
impl CredentialStatusResolver for GatewayCredentialStatusResolver {
    async fn resolve(&self, vc: &VerifiableCredential) -> Result<CredentialStatus, DidSdkError> {
        Ok(self.resolve_status(vc).await)
    }
}

/// Install the gateway resolver on one mail/API signer.
///
/// The signer's status check then runs when a matching EmailBindingVC is
/// present. The `Missing` state remains reachable for pre-credential enrollment
/// proofs, but mail-content signing refuses it; only a resolved `Valid`
/// credential authorizes mail signing.
pub fn install_gateway_status_resolver(
    signer: &aimail_store::AimailDid,
    base_url: &str,
    explicit_trust_root: Option<&str>,
) {
    signer.set_credential_status_resolver(Arc::new(GatewayCredentialStatusResolver::new(
        base_url,
        explicit_trust_root,
    )));
}

fn status_from_anchor(anchor: &AnchorRecord, vc: &VerifiableCredential) -> CredentialStatus {
    if anchor.anchor_type != "EmailBinding" {
        return CredentialStatus::Unknown;
    }
    if anchor.extra.get("profile").and_then(|v| v.as_str()) != Some(did_sdk::EMAIL_BINDING_PROFILE)
    {
        return CredentialStatus::Unknown;
    }
    if anchor.extra.get("issuer_did").and_then(|v| v.as_str()) != Some(vc.issuer.as_str()) {
        return CredentialStatus::Unknown;
    }
    let subject = &vc.credential_subject;
    let Some(did) = subject
        .get("id")
        .or_else(|| subject.get("did"))
        .and_then(serde_json::Value::as_str)
    else {
        return CredentialStatus::Unknown;
    };
    let Some(email) = subject.get("email").and_then(serde_json::Value::as_str) else {
        return CredentialStatus::Unknown;
    };
    let Some(payload) = anchor
        .extra
        .get("public_payload")
        .and_then(|v| v.as_object())
    else {
        return CredentialStatus::Unknown;
    };
    if payload.get("did").and_then(|v| v.as_str()) != Some(did) {
        return CredentialStatus::Unknown;
    }
    let Some(key_agreement_public_key) = payload
        .get("keyAgreementPublicKey")
        .and_then(serde_json::Value::as_str)
    else {
        return CredentialStatus::Unknown;
    };
    let Ok(preimage) = email_binding_preimage(did, email, &vc.issuer, key_agreement_public_key)
    else {
        return CredentialStatus::Unknown;
    };
    if anchor.payload_hash.as_deref() != Some(payload_hash(&preimage).as_str()) {
        return CredentialStatus::Unknown;
    }
    if anchor.revoked {
        return CredentialStatus::Revoked;
    }
    if let Some(valid_until) = anchor.valid_until {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_secs() as i64)
            .unwrap_or_default();
        if now >= valid_until {
            return CredentialStatus::Unknown;
        }
    }
    CredentialStatus::Valid
}

#[cfg(test)]
mod tests {
    #![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

    use super::*;
    use aimail_host::Keystore as _;
    use aimail_store::keystore::FileKeystore;
    use aimail_store::{AimailDid, EmailBindingVcState};
    use aimail_types::KeyPurpose;
    use did_sdk::keyvault_core::crypto::ed25519_dalek::{Signer as _, SigningKey};
    use did_sdk::keyvault_core::crypto::encode_did_key;
    use did_sdk::keyvault_core::MemoryKeystore;
    use did_sdk::{
        build_did_sdk_with_vault, AutoConfirmHandler, CredentialIssuer, DidSdkConfig, DidSdkError,
        EmailBindingVcIssueRequest, Signature as DidSignature, VerifiableCredential,
    };
    use std::io::{Read as _, Write as _};
    use std::net::TcpListener;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::Duration;

    fn email_binding_vc() -> VerifiableCredential {
        VerifiableCredential {
            context: vec!["https://www.w3.org/ns/credentials/v2".into()],
            id: "urn:uuid:test".into(),
            types: vec!["VerifiableCredential".into(), "EmailBindingVC".into()],
            issuer: "did:key:z6MkIssuer".into(),
            issuance_date: "2026-12-20T00:00:00Z".into(),
            expiration_date: None,
            credential_subject: serde_json::json!({
                "id": "did:key:z6MkSubject",
                "email": "alice@example.com",
            }),
            credential_status: Some(serde_json::json!({
                "id": "chain:anchor-1",
                "type": "AnchorStatus",
                "anchorId": "anchor-1",
            })),
            proof: None,
            host_proof: None,
            anchor_id: None,
        }
    }

    #[test]
    fn missing_or_wrong_type_credential_status_is_unknown() {
        let resolver = GatewayCredentialStatusResolver::new("http://127.0.0.1:9", None);
        let mut vc = email_binding_vc();
        vc.credential_status = None;
        assert_eq!(
            futures_executor::block_on(resolver.resolve_status(&vc)),
            CredentialStatus::Unknown
        );
        let mut vc = email_binding_vc();
        vc.types = vec!["VerifiableCredential".into()];
        assert_eq!(
            futures_executor::block_on(resolver.resolve_status(&vc)),
            CredentialStatus::Unknown
        );
    }

    struct TestIssuer {
        key: SigningKey,
        did: String,
    }

    #[async_trait]
    impl CredentialIssuer for TestIssuer {
        fn issuer_did(&self) -> &str {
            &self.did
        }

        async fn sign_credential(&self, signing_input: &[u8]) -> Result<DidSignature, DidSdkError> {
            Ok(DidSignature(
                self.key.sign(signing_input).to_bytes().to_vec(),
            ))
        }
    }

    fn unix_now() -> i64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_secs() as i64)
            .unwrap_or_default()
    }

    fn temp_root(tag: &str) -> std::path::PathBuf {
        std::env::temp_dir().join(format!(
            "aimail-status-{tag}-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ))
    }

    #[test]
    fn attested_anchor_resolver_drives_r2_valid_and_revoked() {
        let root = temp_root("r2");
        std::fs::create_dir_all(&root).unwrap();
        let keystore = FileKeystore::new(&root);
        let key = keystore.generate(KeyPurpose::MailSigning).unwrap();
        let did = keystore.key_did(&key).unwrap();
        let signer =
            AimailDid::for_address(&root, &did, &key, Some("mail-signing".into())).unwrap();

        let issuer_key = SigningKey::from_bytes(&[8u8; 32]);
        let issuer_did = encode_did_key(&issuer_key.verifying_key().to_bytes());
        let attestation_key = SigningKey::from_bytes(&[7u8; 32]);
        let attestation_did = encode_did_key(&attestation_key.verifying_key().to_bytes());
        let anchor_id = "anchor-r2-test";
        let email = "alice@example.com";
        let key_agreement_public_key = aimail_protocol::mail::base64url_encode(
            &aimail_store::address_key_agreement_public_key(&root, &key).unwrap(),
        );
        let preimage =
            email_binding_preimage(&did, email, &issuer_did, &key_agreement_public_key).unwrap();
        let expected_payload_hash = payload_hash(&preimage);
        let valid_until = (unix_now() + 3600) as u64;

        let revoked = Arc::new(AtomicBool::new(false));
        let stop = Arc::new(AtomicBool::new(false));
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let address = listener.local_addr().unwrap();
        let server_revoked = revoked.clone();
        let server_stop = stop.clone();
        let anchor_id_owned = anchor_id.to_string();
        let issuer_did_owned = issuer_did.clone();
        let email_owned = email.to_string();
        let did_owned = did.clone();
        let key_agreement_owned = key_agreement_public_key.clone();
        let attestation_key_clone = attestation_key.clone();
        let server_attestation_did = attestation_did.clone();
        let server = std::thread::spawn(move || {
            while !server_stop.load(Ordering::SeqCst) {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        let _ = stream.set_read_timeout(Some(Duration::from_millis(250)));
                        let mut buffer = [0u8; 4096];
                        let Ok(read) = stream.read(&mut buffer) else {
                            continue;
                        };
                        let request = String::from_utf8_lossy(&buffer[..read]);
                        let nonce = request
                            .lines()
                            .next()
                            .and_then(|line| line.split("nonce=").nth(1))
                            .and_then(|rest| rest.split(' ').next())
                            .unwrap_or("");
                        let anchor = serde_json::json!({
                            "anchor_id": anchor_id_owned,
                            "anchor_type": {"kind": "EmailBinding"},
                            "submitter_id": 1,
                            "issuer_did": issuer_did_owned,
                            "delegated_by_did": null,
                            "created_at": 1,
                            "subject": {"kind": "Email", "value": email_owned},
                            "public_payload": {
                                "did": did_owned,
                                "keyAgreementPublicKey": key_agreement_owned,
                            },
                            "profile": did_sdk::EMAIL_BINDING_PROFILE,
                            "payload_hash": expected_payload_hash,
                            "revoked": server_revoked.load(Ordering::SeqCst),
                            "valid_until": valid_until,
                        });
                        let anchor_json = anchor.to_string();
                        let attested_at = unix_now() as u64;
                        let signing_input = format!(
                            "AnchorAttestation-v1\n{}\n{}\n{}",
                            nonce, attested_at, anchor_json
                        );
                        let signature = hex::encode(
                            attestation_key_clone
                                .sign(signing_input.as_bytes())
                                .to_bytes(),
                        );
                        let body = serde_json::json!({
                            "anchor_json": anchor_json,
                            "proof": {
                                "version": 1,
                                "nonce": nonce,
                                "attested_at": attested_at,
                                "signer": server_attestation_did,
                                "signature": signature,
                            }
                        })
                        .to_string();
                        let reply = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                            body.len(),
                            body
                        );
                        let _ = stream.write_all(reply.as_bytes());
                    }
                    Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                        std::thread::sleep(Duration::from_millis(5));
                    }
                    Err(_) => break,
                }
            }
        });

        let issuer_config = DidSdkConfig {
            store_root: root.join("issuer-vc"),
            store_scope: did_sdk::StoreScope::default_client(),
            password_file: root.join("issuer-vc").join("store.password"),
            allow_auto_generate_password: true,
            ..Default::default()
        };
        let issuer_sdk =
            build_did_sdk_with_vault(&issuer_config, Arc::new(MemoryKeystore::new())).unwrap();
        issuer_sdk.set_request_handler(Arc::new(AutoConfirmHandler));
        let host_root = root.join("host");
        std::fs::create_dir_all(&host_root).unwrap();
        let host_runtime =
            futures_executor::block_on(aimail_testkit::initialize_test_host(&host_root)).unwrap();
        let host_context = host_runtime.context();
        let vc = futures_executor::block_on(issuer_sdk.issue_email_binding_vc(
            &host_context,
            Arc::new(TestIssuer {
                key: issuer_key,
                did: issuer_did.clone(),
            }),
            EmailBindingVcIssueRequest {
                holder_did: did,
                email: email.to_string(),
                subject_host: host_context.host_id().to_string(),
                expiration_date: Some("2099-01-01T00:00:00Z".into()),
                credential_status: Some(serde_json::json!({
                    "id": format!("chain:{anchor_id}"),
                    "type": "AnchorStatus",
                    "anchorId": anchor_id,
                })),
            },
            None,
        ))
        .unwrap()
        .credential;
        drop(host_context);
        drop(host_runtime);
        let vc_json = serde_json::to_value(&vc).unwrap();
        signer
            .store_email_binding_vc_json(&vc_json, email, Some(&issuer_did), anchor_id)
            .unwrap();
        install_gateway_status_resolver(
            &signer,
            &format!("http://{address}"),
            Some(&attestation_did),
        );
        assert_eq!(
            signer.email_binding_vc_state().unwrap(),
            EmailBindingVcState::Valid
        );
        assert!(!signer
            .sign(b"mail", "mail", "test", None)
            .unwrap()
            .is_empty());

        revoked.store(true, Ordering::SeqCst);
        assert_eq!(
            signer.email_binding_vc_state().unwrap(),
            EmailBindingVcState::Revoked
        );
        let refused = signer
            .sign(b"mail", "mail", "test", None)
            .expect_err("revoked anchor must block signing");
        assert_eq!(refused.code, "refused");
        assert!(refused.detail.contains("Revoked"), "{}", refused.detail);

        stop.store(true, Ordering::SeqCst);
        server.join().expect("status server");
        let _ = std::fs::remove_dir_all(&root);
    }
}
