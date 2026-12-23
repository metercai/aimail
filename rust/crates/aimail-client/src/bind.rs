//! Activation + DID bind, in the kernel (M2.5d).
//!
//! The adapters used to own this whole chain (pending key, proof, HTTP, binding fields), which
//! meant two copies that could drift. It is not host-specific: one request, one response, one
//! frozen binding layout. The adapter now supplies only its platform facts (home, agent id,
//! profile pointer) and writes the pointer afterwards.

use std::path::Path;

use aimail_store::binding::{BindingFile, WorkspaceUse};
use aimail_store::client;
use aimail_store::keystore::{
    adopt_pending, pending_encryption_identity, pending_identity, pending_identity_for,
    pending_root, pending_sign, pending_sign_for, FileKeystore,
};
use aimail_store::AimailDid;
use aimail_store::Store;
use aimail_types::{Binding, KeyPurpose, KeyRef};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use aimail_transport::http::HttpConfig;

/// The H-05 address rule lives in `aimail-ident`; this is only the call site's name for it.
fn valid_email(value: &str) -> bool {
    aimail_ident::is_valid_email(value)
}

/// Everything the bind needs from the caller.
#[derive(Debug, Clone)]
pub struct BindRequest<'a> {
    /// Gateway base URL.
    pub gateway_url: &'a str,
    /// One-time activation code.
    pub code: &'a str,
    /// Address being bound (lowercased by the gateway response).
    pub email: &'a str,
    /// `AIMAIL_HOME` root.
    pub home: &'a Path,
    /// Host agent id; empty means the address local-part.
    pub agent_id: &'a str,
    /// HostDID, when the host has one.
    pub host_did: &'a str,
    /// Stable HostID from the process HostRuntime.
    pub host_id: &'a str,
    /// Workspace path (local value; only its canonical digest leaves the host).
    pub workspace_path: &'a str,
    /// ISO timestamp for `activated_at` (the caller's clock).
    pub now: &'a str,
    /// HTTP timeout.
    pub timeout_ms: u64,
}

/// Bind one address: key, proof, activation, adoption, binding file.
///
/// Returns the JSON the tool layer hands back (success or a typed failure). The profile pointer
/// and gateway connection file stay with the adapter: they are platform/profile facts.
#[must_use]
pub fn bind_address(request: &BindRequest<'_>) -> Value {
    let email = request.email.trim().to_lowercase();
    if !valid_email(&email) {
        return json!({
            "success": false,
            "error": "the address is not a valid email",
            "code": "bad_args",
            "retryable": false,
        });
    }
    // H-09 (owner 2026-12-19): one canonical workspace holds one active mailbox. The lifecycle
    // guard refuses before a code is spent; this is the binding layer's own fail-closed check for
    // every bind path (including host adapters that call the activation primitive directly).
    match BindingFile::at(request.home).workspace_use(&email, request.workspace_path) {
        WorkspaceUse::Free => {}
        WorkspaceUse::Occupied {
            email: other,
            workspace_path,
        } => {
            return json!({
                "success": false,
                "error": format!(
                    "workspace {} already holds active mailbox {other}; one workspace holds one \
                     mailbox — unbind or move {other} before binding {email}",
                    request.workspace_path.trim()
                ),
                "code": "workspace_in_use",
                "retryable": false,
                "existing_email": other,
                "existing_workspace_path": workspace_path,
            });
        }
        WorkspaceUse::Unverifiable {
            email: other,
            workspace_path,
        } => {
            return json!({
                "success": false,
                "error": format!(
                    "cannot verify that workspace {} is free: {other} claims workspace \
                     {workspace_path}, which cannot be resolved for a canonical comparison",
                    request.workspace_path.trim()
                ),
                "code": "workspace_unverifiable",
                "retryable": false,
                "existing_email": other,
                "existing_workspace_path": workspace_path,
            });
        }
    }
    let host_id = request.host_id.trim().to_string();
    if !aimail_ident::is_valid_host_id(&host_id) {
        return json!({
            "success": false,
            "error": "host_id must be host_ followed by 64 lowercase hex characters",
            "code": "bad_args",
            "retryable": false,
        });
    }
    let canonical_workspace = match aimail_ident::canonical_workspace_path(request.workspace_path) {
        Ok(value) => value,
        Err(error) => {
            return json!({
                "success": false,
                "error": error,
                "code": "workspace_unavailable",
                "retryable": false,
            });
        }
    };
    let workspace_binding = aimail_ident::workspace_binding(&email, &host_id, &canonical_workspace);
    if workspace_binding.is_empty() {
        return json!({
            "success": false,
            "error": "workspace binding could not be derived",
            "code": "workspace_unavailable",
            "retryable": false,
        });
    }
    let host_identity = match aimail_store::host_runtime::identity_for_host_id(&host_id) {
        Some(identity) => identity,
        None => {
            return json!({
                "success": false,
                "error": "Host identity is not available for this HostID",
                "code": "host_key_unavailable",
                "retryable": false,
            });
        }
    };
    let requested_client = request.host_did.trim();
    let client_id = if requested_client.is_empty() {
        host_identity.host_did.clone()
    } else {
        match client::normalize_client_id(requested_client) {
            Some(value) => value,
            None => {
                return json!({
                    "success": false,
                    "error": "host_did is not an AIMail HostDID",
                    "code": "client_key_unavailable",
                    "retryable": false,
                });
            }
        }
    };
    if client_id != host_identity.host_did {
        return json!({
            "success": false,
            "error": "host_did is not the current HostDID for this HostID",
            "code": "client_key_unavailable",
            "retryable": false,
        });
    }
    let ts = unix_now();
    let (did, mail_key) = match pending_identity(request.home, &email, ts) {
        Ok(value) => value,
        Err(error) => {
            return json!({
                "success": false,
                "error": "DID key generation failed; the bind was not attempted",
                "code": "did_unavailable",
                "detail": error.detail,
            });
        }
    };
    let proof = match pending_sign(request.home, &email, request.code, ts) {
        Ok(value) => value,
        Err(error) => {
            return json!({
                "success": false,
                "error": "DID bind proof failed; the bind was not attempted",
                "code": "did_unavailable",
                "detail": error.detail,
            });
        }
    };
    let (did_api, _api_key) =
        match pending_identity_for(request.home, &email, KeyPurpose::ApiAccess, ts) {
            Ok(value) => value,
            Err(error) => {
                return json!({
                    "success": false,
                    "error": "API-access DID generation failed; the bind was not attempted",
                    "code": "did_unavailable",
                    "detail": error.detail,
                });
            }
        };
    let api_proof = match pending_sign_for(
        request.home,
        &email,
        request.code,
        ts,
        KeyPurpose::ApiAccess,
    ) {
        Ok(value) => value,
        Err(error) => {
            return json!({
                "success": false,
                "error": "API-access DID bind proof failed; the bind was not attempted",
                "code": "did_unavailable",
                "detail": error.detail,
            });
        }
    };
    let (_enc_key, enc_public) = match pending_encryption_identity(request.home, &email, ts) {
        Ok(value) => value,
        Err(error) => {
            return json!({
                "success": false,
                "error": "KeyEncryption key generation failed; the bind was not attempted",
                "code": "key_encryption_unavailable",
                "detail": error.detail,
            });
        }
    };
    let enc_pub_b64 = aimail_protocol::mail::base64url_encode(&enc_public);
    let enc_preimage = match aimail_protocol::anchor::key_encryption_publish_preimage(
        &email,
        &enc_pub_b64,
        ts,
        &did,
    ) {
        Ok(value) => value,
        Err(error) => {
            return json!({
                "success": false,
                "error": "KeyEncryption publish proof failed; the bind was not attempted",
                "code": "key_encryption_unavailable",
                "detail": error.to_string(),
            });
        }
    };
    let pending_root = pending_root(request.home, &email);
    let mail_signer = match AimailDid::for_address(
        &pending_root,
        &did,
        &KeyRef::new(mail_key.clone()),
        Some("pending-mail-signing".to_string()),
    ) {
        Ok(value) => value,
        Err(error) => {
            return json!({
                "success": false,
                "error": "KeyEncryption publish signer unavailable; the bind was not attempted",
                "code": "key_encryption_unavailable",
                "detail": error.detail,
            });
        }
    };
    let enc_proof = match mail_signer.sign(
        &enc_preimage,
        "key-encryption-publish",
        "AIMail KeyEncryption publish",
        None,
    ) {
        Ok(value) => aimail_protocol::mail::base64url_encode(&value),
        Err(error) => {
            return json!({
                "success": false,
                "error": "KeyEncryption publish proof failed; the bind was not attempted",
                "code": "key_encryption_unavailable",
                "detail": error.detail,
            });
        }
    };
    let mut body = json!({
        "code": request.code,
        "email_address": email,
        "host_id": host_id,
        "workspace_binding": workspace_binding,
        "scopes": ["agent"],
        "did": did,
        "proof_ts": ts,
        "proof_signature": proof,
        "did_api": did_api,
        "api_proof_ts": ts,
        "api_proof_signature": api_proof,
        "enc_pub_b64": enc_pub_b64,
        "enc_pub_proof": enc_proof,
        "enc_pub_ts": ts,
    });
    let preflight_body = json!({
        "code": request.code,
        "host_id": host_id,
        "initial_host_key_binding_hash": host_identity.host_key_binding_hash,
        "initial_hkb_generation": host_identity.generation,
    });
    let preflight = aimail_transport::blocking::request(
        HttpConfig::new(request.gateway_url.to_string()).with_timeout_ms(request.timeout_ms),
        "POST",
        "/api/v1/public/activation-code/preflight",
        Some(preflight_body.to_string().as_bytes()),
        &[("Content-Type".to_string(), "application/json".to_string())],
    );
    let system_id = preflight
        .fields
        .get("system_id")
        .and_then(|value| value.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    if preflight.status != 200
        || !preflight
            .fields
            .get("valid")
            .and_then(|v| v.as_bool())
            .unwrap_or(false)
        || system_id.is_empty()
    {
        return json!({
            "success": false,
            "error": "activation preflight failed; the bind was not attempted",
            "detail": preflight.error.clone().or_else(|| preflight.fields.get("error").and_then(|value| value.as_str()).map(str::to_string)),
            "status": preflight.status,
            "retryable": preflight.status == 0,
        });
    }
    if let Some(error) = preflight
        .fields
        .get("address_host_binding_error")
        .and_then(Value::as_str)
    {
        return json!({
            "success": false,
            "error": "Gateway AddressHostBinding is unavailable; the bind was not attempted",
            "code": "host_binding_unavailable",
            "detail": error,
            "retryable": false,
        });
    }
    if let Some(offer) = preflight.fields.get("address_host_binding_offer") {
        let claims = offer.get("claims").cloned().unwrap_or(Value::Null);
        if claims.is_null() {
            return json!({
                "success": false,
                "error": "Gateway returned no AddressHostBinding claims; the bind was not attempted",
                "code": "host_binding_unavailable",
                "retryable": false,
            });
        }
        let acceptance = match aimail_store::host_runtime::accept_principal_host_binding_for_host(
            &host_id, &claims,
        ) {
            Ok(value) => value,
            Err(error) => {
                return json!({
                    "success": false,
                    "error": "HostBinding acceptance failed; the bind was not attempted",
                    "code": "host_binding_unavailable",
                    "detail": error.detail,
                    "retryable": false,
                });
            }
        };
        body["host_binding_claims"] = claims;
        body["host_binding_acceptance"] = acceptance;
    }
    let nonce = match aimail_protocol::httpsig::fresh_nonce() {
        Some(value) => value,
        None => {
            return json!({
                "success": false,
                "error": "client join nonce generation failed",
                "code": "client_key_unavailable",
                "retryable": false,
            });
        }
    };
    let code_hash = format!("{:x}", Sha256::digest(request.code.as_bytes()));
    let join_proof = match client::client_join_proof(
        &host_id,
        &client_id,
        &system_id,
        &email,
        &did_api,
        &code_hash,
        &workspace_binding,
        &nonce,
        ts,
    ) {
        Ok(value) => value,
        Err(error) => {
            return json!({
                "success": false,
                "error": "client membership proof failed; the bind was not attempted",
                "code": "client_key_unavailable",
                "detail": error.detail,
            });
        }
    };
    body["client_proof_signature"] = Value::String(join_proof);
    body["client_proof_ts"] = Value::Number(ts.into());
    body["client_proof_nonce"] = Value::String(nonce);

    let mut headers = vec![("Content-Type".to_string(), "application/json".to_string())];
    headers.push(("X-Aimail-Client-Id".to_string(), client_id.clone()));
    let bytes = body.to_string();
    let reply = aimail_transport::blocking::request(
        HttpConfig::new(request.gateway_url.to_string()).with_timeout_ms(request.timeout_ms),
        "POST",
        "/api/v1/activate-address-code",
        Some(bytes.as_bytes()),
        &headers,
    );
    if reply.status != 200 {
        let message = reply
            .fields
            .get("error")
            .and_then(|value| value.as_str())
            .unwrap_or("activation failed");
        let mut failure =
            aimail_tools::address::activation_failure(i64::from(reply.status), message);
        if let Some(detail) = reply.error.clone().or_else(|| {
            reply
                .fields
                .get("detail")
                .and_then(|value| value.as_str())
                .map(str::to_string)
        }) {
            failure["detail"] = Value::String(detail);
        }
        return failure;
    }
    let response_host_id = text(&reply.fields, "host_id");
    let response_workspace_binding = text(&reply.fields, "workspace_binding");
    let mapping_version = reply.fields.get("mapping_version").and_then(Value::as_u64);
    let binding_state = text(&reply.fields, "binding_state");
    if response_host_id != host_id
        || response_workspace_binding != workspace_binding
        || mapping_version.is_none_or(|version| version == 0)
        || binding_state != "active"
    {
        return json!({
            "success": false,
            "error": "activation response did not confirm the requested HostID/workspace binding",
            "code": "activation_failed",
            "retryable": false,
            "host_id": {
                "requested": host_id,
                "returned": response_host_id,
            },
            "workspace_binding": {
                "requested": workspace_binding,
                "returned": response_workspace_binding,
            },
            "mapping_version": mapping_version,
            "binding_state": binding_state,
        });
    }
    let system_id = text(&reply.fields, "system_id");
    if !BindingFile::valid_system_id(&system_id) {
        return json!({
            "success": false,
            "error": "activation response carried an unsafe or missing system_id",
            "code": "activation_failed",
            "retryable": false,
        });
    }
    let email_address = {
        let value = text(&reply.fields, "email_address");
        if value.is_empty() {
            email.clone()
        } else {
            value.to_lowercase()
        }
    };
    if !valid_email(&email_address) {
        return json!({
            "success": false,
            "error": "activation response carried an invalid email_address",
            "code": "activation_failed",
            "retryable": false,
        });
    }
    let domain = email_address
        .rsplit_once('@')
        .map(|(_, domain)| domain.to_string())
        .unwrap_or_default();
    let did_anchor_id = text(&reply.fields, "did_anchor_id");
    if did_anchor_id.is_empty() {
        return json!({
            "success": false,
            "error": "activation response carried no DID anchor",
            "detail": Value::Object(reply.fields),
            "retryable": false,
        });
    }
    let did_api_anchor_id = text(&reply.fields, "did_api_anchor_id");
    let key_encryption_anchor_id = text(&reply.fields, "key_encryption_anchor_id");
    let issuer_did = text(&reply.fields, "issuer_did");
    let email_binding_vc = reply
        .fields
        .get("email_binding_vc")
        .cloned()
        .filter(|value| !value.is_null());
    let domain_control_anchor_id = text(&reply.fields, "domain_control_anchor_id");
    let domain_control_txt_value = text(&reply.fields, "domain_control_txt_value");

    let leaf = BindingFile::at(request.home).address_dir(&system_id, &email_address);
    let adopted = match adopt_pending(request.home, &email_address, &leaf) {
        Ok(value) => value,
        Err(error) => {
            return json!({
                "success": false,
                "error": "DID key could not be stored in the address leaf",
                "code": "did_unavailable",
                "detail": error.detail,
            });
        }
    };
    let api_did = FileKeystore::new(&leaf)
        .primary_did(KeyPurpose::ApiAccess)
        .ok()
        .flatten();
    let key_encryption_key_ref = FileKeystore::new(&leaf)
        .store()
        .primary(KeyPurpose::KeyEncryption)
        .ok()
        .flatten()
        .map(|key| key.0);
    let key_encryption_ref = if key_encryption_anchor_id.is_empty() {
        key_encryption_key_ref.clone()
    } else {
        Some(key_encryption_anchor_id.clone())
    };
    let mut extra = aimail_types::JsonMap::new();
    if !did_anchor_id.is_empty() {
        extra.insert("did_anchor_id".to_string(), json!(did_anchor_id));
    }
    if !did_api_anchor_id.is_empty() {
        extra.insert("did_api_anchor_id".to_string(), json!(did_api_anchor_id));
    }
    if !issuer_did.is_empty() {
        extra.insert("did_issuer".to_string(), json!(issuer_did));
    }
    if !domain_control_anchor_id.is_empty() {
        extra.insert(
            "domain_control_anchor_id".to_string(),
            json!(domain_control_anchor_id),
        );
    }
    if !domain_control_txt_value.is_empty() {
        extra.insert(
            "domain_control_txt_value".to_string(),
            json!(domain_control_txt_value),
        );
    }
    if !key_encryption_anchor_id.is_empty() {
        if let Some(key_ref) = key_encryption_key_ref {
            extra.insert(
                "key_encryption_keys".to_string(),
                json!({ key_encryption_anchor_id.clone(): key_ref }),
            );
        }
    }
    // H-03: never adopt the trust root from the activation response. The chain-owner signer is the
    // trust anchor; the SDK carries the compiled chain-owner root and the operator can override it
    // (system config or environment), so the proxy gateway whose attestations it verifies cannot
    // choose it. The SDK checks `proof.signer == effective root`; this keeps the root independent
    // of the gateway.
    let agent_id = if request.agent_id.trim().is_empty() {
        email_address.split('@').next().unwrap_or("").to_string()
    } else {
        request.agent_id.trim().to_string()
    };
    let binding = Binding {
        email: email_address.clone(),
        gateway_url: request.gateway_url.trim_end_matches('/').to_string(),
        domain,
        system_id: system_id.clone(),
        host_did: client_id.clone(),
        agent_id,
        expires_at: optional(&reply.fields, "expires_at"),
        manager_address: optional(&reply.fields, "manager_address"),
        paused: None,
        workspace_id: None,
        workspace_path: optional_text(request.workspace_path),
        binding_source: Some("activate-address-code".to_string()),
        activated_at: Some(request.now.to_string()),
        system_name: None,
        did_mail: Some(adopted.clone()),
        did_api: api_did,
        did_mail_primary: Some(true),
        key_encryption_ref,
        did_binding_id: None,
        host_id: Some(host_id.clone()),
        workspace_binding: Some(workspace_binding.clone()),
        mapping_version,
        extra,
    };
    if let Err(error) = Store::at(&leaf).write_binding(&binding) {
        return json!({
            "success": false,
            "error": "the binding could not be written after activation",
            "detail": error.to_string(),
        });
    }
    let mut email_binding_vc_hash = None;
    let mut email_binding_vc_error = None;
    if let Some(value) = email_binding_vc {
        match AimailDid::for_address(
            &leaf,
            &adopted,
            &KeyRef::new(mail_key.clone()),
            Some("mail-signing".to_string()),
        ) {
            Ok(signer) => {
                match signer.store_email_binding_vc_json(
                    &value,
                    &email_address,
                    (!issuer_did.is_empty()).then_some(issuer_did.as_str()),
                    &did_anchor_id,
                ) {
                    Ok(hash) => email_binding_vc_hash = Some(hash),
                    Err(error) => email_binding_vc_error = Some(error.detail),
                }
            }
            Err(error) => email_binding_vc_error = Some(error.detail),
        }
    }

    json!({
        "success": true,
        "system_id": system_id,
        "email_address": email_address,
        "domain": binding.domain,
        "expires_at": binding.expires_at,
        "manager_address": binding.manager_address,
        "host_did": binding.host_did,
        "host_id": host_id,
        "workspace_binding": workspace_binding,
        "mapping_version": mapping_version,
        "binding_state": binding_state,
        "did_mail": binding.did_mail,
        "did_anchor_id": did_anchor_id,
        "did_api_anchor_id": did_api_anchor_id,
        "did_state": if did_anchor_id.is_empty() { "absent" } else { "bound" },
        "issuer_did": issuer_did,
        "email_binding_vc_hash": email_binding_vc_hash,
        "email_binding_vc_error": email_binding_vc_error,
        "domain_control_anchor_id": domain_control_anchor_id,
        "domain_control_txt_value": domain_control_txt_value,
        "binding_path": leaf.join(aimail_contract::naming::BINDING_FILE).to_string_lossy(),
    })
}

fn text(fields: &serde_json::Map<String, Value>, key: &str) -> String {
    fields
        .get(key)
        .and_then(|value| value.as_str())
        .unwrap_or("")
        .to_string()
}

fn optional(fields: &serde_json::Map<String, Value>, key: &str) -> Option<String> {
    fields
        .get(key)
        .and_then(|value| value.as_str())
        .filter(|value| !value.is_empty())
        .map(str::to_string)
}

fn optional_text(value: &str) -> Option<String> {
    let value = value.trim();
    if value.is_empty() {
        None
    } else {
        Some(value.to_string())
    }
}

fn unix_now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_secs() as i64)
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    #![allow(clippy::expect_used, clippy::unwrap_used)]

    use super::*;

    #[test]
    fn activation_stores_the_inline_email_binding_vc() {
        use std::io::{Read as _, Write as _};
        use std::net::TcpListener;

        let root = std::env::temp_dir().join(format!(
            "aimail-client-bind-vc-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let _ = std::fs::remove_dir_all(&root);
        let home = root.join("aimail");
        let profile = root.join("profile");
        let workspace = root.join("workspace");
        let email = "alice@test.local";
        std::fs::create_dir_all(&home).expect("home");
        std::fs::create_dir_all(&profile).expect("profile");
        std::fs::create_dir_all(&workspace).expect("workspace");
        let context = aimail_store::host_runtime::initialize_main(&profile).expect("host");
        let host = aimail_store::host_runtime::identity_of(&context);
        let workspace_path = workspace.to_str().expect("utf-8 workspace");
        let canonical = aimail_ident::canonical_workspace_path(workspace_path).expect("canonical");
        let workspace_binding = aimail_ident::workspace_binding(email, &host.host_id, &canonical);
        let (pending_did, _) = pending_identity(&home, email, unix_now()).expect("pending DID");
        let anchor = "anchor-mail";
        let vc = json!({
            "@context": ["https://www.w3.org/ns/credentials/v2"],
            "id": "urn:uuid:email-binding-test",
            "type": ["VerifiableCredential", "EmailBindingVC"],
            "issuer": "did:key:z6MkTestIssuer",
            "issuanceDate": "2026-12-20T00:00:00Z",
            "credentialSubject": {
                "id": pending_did,
                "did": pending_did,
                "email": email,
                "issuer_did": "did:key:z6MkTestIssuer",
            },
            "credentialStatus": {
                "id": format!("chain:{anchor}"),
                "type": "AnchorStatus",
                "anchorId": anchor,
            },
        });
        let response = json!({
            "success": true,
            "system_id": "sys1",
            "email_address": email,
            "host_id": host.host_id,
            "workspace_binding": workspace_binding,
            "mapping_version": 1,
            "binding_state": "active",
            "did_anchor_id": anchor,
            "did_api_anchor_id": "anchor-api",
            "issuer_did": "did:key:z6MkTestIssuer",
            "email_binding_vc": vc,
        })
        .to_string();
        let preflight = r#"{"valid":true,"system_id":"sys1"}"#.to_string();
        let listener = TcpListener::bind("127.0.0.1:0").expect("listener");
        let address = listener.local_addr().expect("listener address");
        let server = std::thread::spawn(move || {
            for body in [preflight, response] {
                let (mut stream, _) = listener.accept().expect("accept");
                let mut buffer = [0u8; 4096];
                let _ = stream.read(&mut buffer);
                let reply = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                stream.write_all(reply.as_bytes()).expect("reply");
            }
        });
        let gateway_url = format!("http://{address}");
        let request = BindRequest {
            gateway_url: &gateway_url,
            code: "code-vc",
            email,
            home: &home,
            agent_id: "",
            host_did: &host.host_did,
            host_id: &host.host_id,
            workspace_path,
            now: "2026-12-20T00:00:00Z",
            timeout_ms: 2_000,
        };
        let out = bind_address(&request);
        server.join().expect("server");
        assert_eq!(out["success"], json!(true), "{out}");
        assert_eq!(out["host_id"], json!(host.host_id));
        assert_eq!(out["workspace_binding"], json!(workspace_binding));
        assert_eq!(out["mapping_version"], json!(1));
        assert_eq!(out["binding_state"], json!("active"));
        let hash = out["email_binding_vc_hash"].as_str().expect("VC hash");
        let binding_path = std::path::PathBuf::from(out["binding_path"].as_str().expect("binding"));
        let vc_file = binding_path
            .parent()
            .expect("address leaf")
            .join("did")
            .join("vc")
            .join(format!("{hash}.json"));
        assert!(
            vc_file.is_file(),
            "stored VC missing at {}",
            vc_file.display()
        );
        assert!(out["email_binding_vc_error"].is_null(), "{out}");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_second_address_in_one_workspace_is_refused_before_the_gateway() {
        let root = std::env::temp_dir().join(format!(
            "aimail-client-bind-workspace-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&root);
        let home = root.join("aimail");
        let workspace = root.join("workspace");
        std::fs::create_dir_all(&workspace).expect("workspace");
        let binding = BindingFile::at(&home).path_for("system-1", "other@test.local");
        std::fs::create_dir_all(binding.parent().expect("binding dir")).expect("binding dir");
        std::fs::write(
            &binding,
            json!({
                "email": "other@test.local",
                "workspace_path": workspace.to_string_lossy(),
            })
            .to_string(),
        )
        .expect("binding");
        let request = BindRequest {
            gateway_url: "http://127.0.0.1:9",
            code: "addr-1",
            email: "second@test.local",
            home: &home,
            agent_id: "",
            host_did: "z6MkgBP4vw43KWg2aFubmxLMWojscZguXcyXXPxcD4f8FXv1",
            host_id: "host_0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
            workspace_path: workspace.to_str().expect("utf-8 workspace"),
            now: "2026-12-19T00:00:00Z",
            timeout_ms: 100,
        };
        let out = bind_address(&request);
        assert_eq!(out["success"], json!(false));
        assert_eq!(out["code"], json!("workspace_in_use"));
        assert_eq!(out["existing_email"], json!("other@test.local"));
        assert!(out["error"].as_str().unwrap().contains("one workspace"));
        let _ = std::fs::remove_dir_all(&root);
    }
}
