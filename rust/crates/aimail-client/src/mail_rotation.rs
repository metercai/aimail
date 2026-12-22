//! M3.3b mail-signing DID rotation: add a new DID/anchor, switch primary, then promote locally.

use aimail_protocol::mail::base64url_encode;
use aimail_store::binding::BindingFile;
use aimail_store::{AimailDid, Store};
use aimail_types::KeyPurpose;
use serde_json::{json, Value};

fn leaf_for(home: &std::path::Path, email: &str) -> Result<std::path::PathBuf, String> {
    BindingFile::at(home)
        .scan("")
        .into_iter()
        .find(|(_, doc)| doc.email() == email.to_ascii_lowercase())
        .and_then(|(path, _)| path.parent().map(std::path::Path::to_path_buf))
        .ok_or_else(|| format!("no binding for {email}"))
}

fn post_binding(
    base_url: &str,
    home: &std::path::Path,
    email: &str,
    path: &str,
    body: &str,
) -> aimail_transport::http::Reply {
    let headers = aimail_transport::service::signed_headers_for_home(
        base_url,
        email,
        "",
        Some(home),
        "POST",
        path,
        body.as_bytes(),
    );
    aimail_transport::blocking::request(
        aimail_transport::http::HttpConfig::new(base_url.to_string()).with_timeout_ms(30_000),
        "POST",
        path,
        Some(body.as_bytes()),
        &headers,
    )
}

/// Rotate the address mail-signing DID. The old key and binding stay for verification history.
pub fn rotate_mail_signing(home: &std::path::Path, email: &str) -> Value {
    let email = email.trim().to_ascii_lowercase();
    let leaf = match leaf_for(home, &email) {
        Ok(leaf) => leaf,
        Err(error) => return json!({"success": false, "error": error, "code": "binding_missing"}),
    };
    let store = Store::at(&leaf);
    let mut binding = match store.read_binding() {
        Ok(Some(binding)) => binding,
        Ok(None) => {
            return json!({"success": false, "error": "binding missing", "code": "binding_missing"})
        }
        Err(error) => {
            return json!({"success": false, "error": error.to_string(), "code": "binding_unreadable"})
        }
    };
    if binding.did_api.as_deref().unwrap_or("").is_empty() {
        return json!({"success": false, "error": "binding has no api-access DID", "code": "did_unavailable"});
    }
    let old_did = binding.did_mail.clone().unwrap_or_default();
    let old_anchor = binding
        .extra
        .get("did_anchor_id")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let expected_issuer = binding
        .extra
        .get("did_issuer")
        .and_then(Value::as_str)
        .map(str::to_string);
    let keystore = aimail_store::keystore::FileKeystore::new(&leaf);
    let new_key = match keystore.generate_additional(KeyPurpose::MailSigning) {
        Ok(key) => key,
        Err(error) => {
            return json!({"success": false, "error": error.detail, "code": "did_unavailable"})
        }
    };
    let new_did = match keystore.key_did(&new_key) {
        Ok(did) => did,
        Err(error) => {
            return json!({"success": false, "error": error.detail, "code": "did_unavailable"})
        }
    };
    let signer =
        match AimailDid::for_address(&leaf, &new_did, &new_key, Some("mail-signing".into())) {
            Ok(signer) => signer,
            Err(error) => {
                return json!({"success": false, "error": error.detail, "code": "did_unavailable"})
            }
        };
    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_secs() as i64)
        .unwrap_or_default();
    let preimage = match aimail_protocol::anchor::did_binding_preimage(
        &email,
        "mail-signing",
        &new_did,
        ts,
    ) {
        Ok(value) => value,
        Err(error) => {
            return json!({"success": false, "error": error.to_string(), "code": "did_binding_failed"})
        }
    };
    let proof = match signer.sign(&preimage, "did-binding", "AIMail DID binding", None) {
        Ok(signature) => base64url_encode(&signature),
        Err(error) => {
            return json!({"success": false, "error": error.detail, "code": "did_binding_failed"})
        }
    };
    let enroll = json!({
        "did": new_did,
        "address": email,
        "purpose": "mail-signing",
        "proof": proof,
        "ts": ts,
    })
    .to_string();
    let reply = post_binding(
        &binding.gateway_url,
        home,
        &email,
        "/api/v1/did/bindings",
        &enroll,
    );
    if reply.status != 200 {
        return json!({"success": false, "error": "DID enrollment failed", "code": "did_binding_failed", "status": reply.status});
    }
    let Some(anchor_id) = reply.fields.get("anchor_id").and_then(Value::as_str) else {
        return json!({"success": false, "error": "enrollment response carried no anchor_id", "code": "did_binding_failed"});
    };
    let email_binding_vc = reply
        .fields
        .get("email_binding_vc")
        .cloned()
        .filter(|value| !value.is_null());
    let primary = json!({
        "did": new_did,
        "address": email,
        "purpose": "mail-signing",
    })
    .to_string();
    let reply = post_binding(
        &binding.gateway_url,
        home,
        &email,
        "/api/v1/did/bindings/primary",
        &primary,
    );
    if reply.status != 200 {
        return json!({"success": false, "error": "DID primary switch failed", "code": "did_binding_failed", "status": reply.status, "anchor_id": anchor_id});
    }
    if let Err(error) = keystore.make_primary(KeyPurpose::MailSigning, &new_key) {
        return json!({"success": false, "error": error.detail, "code": "did_unavailable", "anchor_id": anchor_id});
    }
    let mut history = binding
        .extra
        .get("did_mail_history")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    if !old_did.is_empty() {
        history.push(json!({"did": old_did, "anchor_id": old_anchor}));
    }
    binding
        .extra
        .insert("did_mail_history".to_string(), Value::Array(history));
    binding.did_mail = Some(new_did.clone());
    binding.extra.insert(
        "did_anchor_id".to_string(),
        Value::String(anchor_id.to_string()),
    );
    if let Err(error) = store.write_binding(&binding) {
        return json!({"success": false, "error": error.to_string(), "code": "binding_write_failed", "anchor_id": anchor_id});
    }
    let mut email_binding_vc_hash = None;
    let mut email_binding_vc_error = None;
    if let Some(value) = email_binding_vc {
        match signer.store_email_binding_vc_json(
            &value,
            &email,
            expected_issuer.as_deref(),
            anchor_id,
        ) {
            Ok(hash) => email_binding_vc_hash = Some(hash),
            Err(error) => email_binding_vc_error = Some(error.detail),
        }
    }
    json!({
        "success": true,
        "did": new_did,
        "anchor_id": anchor_id,
        "previous_did": old_did,
        "email_binding_vc_hash": email_binding_vc_hash,
        "email_binding_vc_error": email_binding_vc_error,
    })
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

    use super::*;
    use aimail_host::Keystore as _;
    use aimail_store::keystore::FileKeystore;
    use aimail_types::KeyRef;
    use std::io::{Read, Write};
    use std::net::TcpListener;

    #[test]
    fn rotates_mail_signing_did_and_keeps_history() {
        let home = std::env::temp_dir().join(format!(
            "aimail-mail-rotate-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let email = "alice@example.com";
        let leaf = BindingFile::at(&home).address_dir("sys1", email);
        std::fs::create_dir_all(&leaf).unwrap();
        let ks = FileKeystore::new(&leaf);
        let old_mail = ks.generate(KeyPurpose::MailSigning).unwrap();
        let api = ks.generate(KeyPurpose::ApiAccess).unwrap();
        let old_did = ks.key_did(&old_mail).unwrap();
        let api_did = ks.key_did(&api).unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let mut extra = aimail_types::JsonMap::new();
        extra.insert("did_anchor_id".to_string(), serde_json::json!("anchor-old"));
        let binding = aimail_types::Binding {
            email: email.to_string(),
            gateway_url: format!("http://{address}"),
            domain: "example.com".to_string(),
            system_id: "sys1".to_string(),
            agent_system_id: "z6MkgBP4vw43KWg2aFubmxLMWojscZguXcyXXPxcD4f8FXv1".to_string(),
            agent_id: String::new(),
            expires_at: None,
            manager_address: None,
            paused: None,
            workspace_id: None,
            workspace_path: None,
            binding_source: None,
            activated_at: None,
            system_name: None,
            did_mail: Some(old_did.clone()),
            did_api: Some(api_did),
            did_mail_primary: None,
            key_encryption_ref: None,
            did_binding_id: None,
            host_id: None,
            workspace_binding: None,
            mapping_version: None,
            extra,
        };
        Store::at(&leaf).write_binding(&binding).unwrap();

        let server = std::thread::spawn(move || {
            for _ in 0..2 {
                let (mut stream, _) = listener.accept().unwrap();
                let mut request = Vec::new();
                let mut buf = [0u8; 1024];
                let mut expected = None;
                loop {
                    let read = stream.read(&mut buf).unwrap();
                    if read == 0 {
                        break;
                    }
                    request.extend_from_slice(&buf[..read]);
                    if expected.is_none() {
                        if let Some(end) =
                            request.windows(4).position(|window| window == b"\r\n\r\n")
                        {
                            let headers = String::from_utf8_lossy(&request[..end]).to_string();
                            let length = headers
                                .lines()
                                .find_map(|line| {
                                    line.strip_prefix("content-length:")
                                        .or_else(|| line.strip_prefix("Content-Length:"))
                                })
                                .and_then(|value| value.trim().parse::<usize>().ok())
                                .unwrap_or(0);
                            expected = Some(end + 4 + length);
                        }
                    }
                    if expected.is_some_and(|end| request.len() >= end) {
                        break;
                    }
                }
                let request_text = String::from_utf8_lossy(&request).to_string();
                let response = if request_text.contains("/bindings/primary") {
                    r#"{"success":true}"#.to_string()
                } else {
                    let body = request_text
                        .split_once("\r\n\r\n")
                        .map(|(_, body)| body)
                        .unwrap_or("");
                    let enroll: Value = serde_json::from_str(body).unwrap_or(Value::Null);
                    let did = enroll["did"].as_str().unwrap_or("");
                    let address = enroll["address"].as_str().unwrap_or(email);
                    let vc = serde_json::json!({
                        "@context": ["https://www.w3.org/ns/credentials/v2"],
                        "id": "urn:uuid:mail-rotation-vc",
                        "type": ["VerifiableCredential", "EmailBindingVC"],
                        "issuer": "did:key:z6MkTestIssuer",
                        "issuanceDate": "2026-12-20T00:00:00Z",
                        "credentialSubject": {
                            "id": did,
                            "did": did,
                            "email": address,
                            "issuer_did": "did:key:z6MkTestIssuer",
                        },
                        "credentialStatus": {
                            "id": "chain:anchor-new",
                            "type": "AnchorStatus",
                            "anchorId": "anchor-new",
                        },
                    });
                    serde_json::json!({
                        "success": true,
                        "anchor_id": "anchor-new",
                        "email_binding_vc": vc,
                    })
                    .to_string()
                };
                write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    response.len(),
                    response
                )
                .unwrap();
            }
        });

        let result = rotate_mail_signing(&home, email);
        server.join().unwrap();
        assert_eq!(result["success"], true, "{result}");
        assert_eq!(result["did"], ks.key_did(&keystore_primary(&leaf)).unwrap());
        let vc_hash = result["email_binding_vc_hash"]
            .as_str()
            .expect("rotation stores the EmailBindingVC");
        assert!(
            leaf.join("did")
                .join("vc")
                .join(format!("{vc_hash}.json"))
                .is_file(),
            "rotated DID must have its own local VC"
        );
        let binding = Store::at(&leaf).read_binding().unwrap().unwrap();
        assert_eq!(binding.did_mail, result["did"].as_str().map(str::to_string));
        assert_eq!(
            binding.extra.get("did_anchor_id").and_then(Value::as_str),
            Some("anchor-new")
        );
        let history = binding
            .extra
            .get("did_mail_history")
            .unwrap()
            .as_array()
            .unwrap();
        assert_eq!(history[0]["did"], old_did);
        assert_eq!(history[0]["anchor_id"], "anchor-old");
        assert!(
            ks.public(&old_mail).is_ok(),
            "old key must remain for verification"
        );
        let _ = std::fs::remove_dir_all(&home);
    }

    fn keystore_primary(leaf: &std::path::Path) -> KeyRef {
        FileKeystore::new(leaf)
            .store()
            .primary(KeyPurpose::MailSigning)
            .unwrap()
            .unwrap()
    }
}

/// Rotate the address api-access DID. The old key/binding remain for verification history.
pub fn rotate_api_access(home: &std::path::Path, email: &str) -> Value {
    let email = email.trim().to_ascii_lowercase();
    let leaf = match leaf_for(home, &email) {
        Ok(leaf) => leaf,
        Err(error) => return json!({"success": false, "error": error, "code": "binding_missing"}),
    };
    let store = Store::at(&leaf);
    let mut binding = match store.read_binding() {
        Ok(Some(binding)) => binding,
        Ok(None) => {
            return json!({"success": false, "error": "binding missing", "code": "binding_missing"})
        }
        Err(error) => {
            return json!({"success": false, "error": error.to_string(), "code": "binding_unreadable"})
        }
    };
    if binding.did_api.as_deref().unwrap_or("").is_empty() {
        return json!({"success": false, "error": "binding has no api-access DID", "code": "did_unavailable"});
    }
    let old_did = binding.did_api.clone().unwrap_or_default();
    let old_anchor = binding
        .extra
        .get("did_api_anchor_id")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let keystore = aimail_store::keystore::FileKeystore::new(&leaf);
    let new_key = match keystore.generate_additional(KeyPurpose::ApiAccess) {
        Ok(key) => key,
        Err(error) => {
            return json!({"success": false, "error": error.detail, "code": "did_unavailable"})
        }
    };
    let new_did = match keystore.key_did(&new_key) {
        Ok(did) => did,
        Err(error) => {
            return json!({"success": false, "error": error.detail, "code": "did_unavailable"})
        }
    };
    let signer = match AimailDid::for_address(&leaf, &new_did, &new_key, Some("api-access".into()))
    {
        Ok(signer) => signer,
        Err(error) => {
            return json!({"success": false, "error": error.detail, "code": "did_unavailable"})
        }
    };
    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_secs() as i64)
        .unwrap_or_default();
    let preimage = match aimail_protocol::anchor::did_binding_preimage(
        &email,
        "api-access",
        &new_did,
        ts,
    ) {
        Ok(value) => value,
        Err(error) => {
            return json!({"success": false, "error": error.to_string(), "code": "did_binding_failed"})
        }
    };
    let proof = match signer.sign(&preimage, "did-binding", "AIMail DID binding", None) {
        Ok(signature) => base64url_encode(&signature),
        Err(error) => {
            return json!({"success": false, "error": error.detail, "code": "did_binding_failed"})
        }
    };
    let enroll = json!({
        "did": new_did,
        "address": email,
        "purpose": "api-access",
        "proof": proof,
        "ts": ts,
    })
    .to_string();
    let reply = post_binding(
        &binding.gateway_url,
        home,
        &email,
        "/api/v1/did/bindings",
        &enroll,
    );
    if reply.status != 200 {
        return json!({"success": false, "error": "DID enrollment failed", "code": "did_binding_failed", "status": reply.status});
    }
    let Some(anchor_id) = reply.fields.get("anchor_id").and_then(Value::as_str) else {
        return json!({"success": false, "error": "enrollment response carried no anchor_id", "code": "did_binding_failed"});
    };
    let primary = json!({
        "did": new_did,
        "address": email,
        "purpose": "api-access",
    })
    .to_string();
    let reply = post_binding(
        &binding.gateway_url,
        home,
        &email,
        "/api/v1/did/bindings/primary",
        &primary,
    );
    if reply.status != 200 {
        return json!({"success": false, "error": "DID primary switch failed", "code": "did_binding_failed", "status": reply.status, "anchor_id": anchor_id});
    }
    if let Err(error) = keystore.make_primary(KeyPurpose::ApiAccess, &new_key) {
        return json!({"success": false, "error": error.detail, "code": "did_unavailable", "anchor_id": anchor_id});
    }
    let mut history = binding
        .extra
        .get("did_api_history")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    if !old_did.is_empty() {
        history.push(json!({"did": old_did, "anchor_id": old_anchor}));
    }
    binding
        .extra
        .insert("did_api_history".to_string(), Value::Array(history));
    binding.did_api = Some(new_did.clone());
    binding.extra.insert(
        "did_api_anchor_id".to_string(),
        Value::String(anchor_id.to_string()),
    );
    if let Err(error) = store.write_binding(&binding) {
        return json!({"success": false, "error": error.to_string(), "code": "binding_write_failed", "anchor_id": anchor_id});
    }
    json!({
        "success": true,
        "did": new_did,
        "anchor_id": anchor_id,
        "previous_did": old_did,
    })
}

#[cfg(test)]
mod api_rotation_tests {
    #![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]
    use super::*;
    use aimail_host::Keystore as _;
    use aimail_store::keystore::FileKeystore;
    use std::io::{Read, Write};
    use std::net::TcpListener;

    #[test]
    fn rotates_api_access_did_and_keeps_old_binding() {
        let home = std::env::temp_dir().join(format!(
            "aimail-api-rotate-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let email = "alice@example.com";
        let leaf = BindingFile::at(&home).address_dir("sys1", email);
        std::fs::create_dir_all(&leaf).unwrap();
        let ks = FileKeystore::new(&leaf);
        let mail = ks.generate(KeyPurpose::MailSigning).unwrap();
        let api = ks.generate(KeyPurpose::ApiAccess).unwrap();
        let old_did = ks.key_did(&api).unwrap();
        let mut extra = aimail_types::JsonMap::new();
        extra.insert(
            "did_api_anchor_id".to_string(),
            serde_json::json!("api-anchor-old"),
        );
        let binding = aimail_types::Binding {
            email: email.to_string(),
            gateway_url: String::new(),
            domain: "example.com".to_string(),
            system_id: "sys1".to_string(),
            agent_system_id: "z6MkgBP4vw43KWg2aFubmxLMWojscZguXcyXXPxcD4f8FXv1".to_string(),
            agent_id: String::new(),
            expires_at: None,
            manager_address: None,
            paused: None,
            workspace_id: None,
            workspace_path: None,
            binding_source: None,
            activated_at: None,
            system_name: None,
            did_mail: Some(ks.key_did(&mail).unwrap()),
            did_api: Some(old_did.clone()),
            did_mail_primary: None,
            key_encryption_ref: None,
            did_binding_id: None,
            host_id: None,
            workspace_binding: None,
            mapping_version: None,
            extra,
        };
        Store::at(&leaf).write_binding(&binding).unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let server = std::thread::spawn(move || {
            for _ in 0..2 {
                let (mut stream, _) = listener.accept().unwrap();
                let mut request = Vec::new();
                let mut buf = [0u8; 1024];
                let mut expected = None;
                loop {
                    let read = stream.read(&mut buf).unwrap();
                    if read == 0 {
                        break;
                    }
                    request.extend_from_slice(&buf[..read]);
                    if expected.is_none() {
                        if let Some(end) =
                            request.windows(4).position(|window| window == b"\r\n\r\n")
                        {
                            let headers = String::from_utf8_lossy(&request[..end]).to_string();
                            let length = headers
                                .lines()
                                .find_map(|line| {
                                    line.strip_prefix("content-length:")
                                        .or_else(|| line.strip_prefix("Content-Length:"))
                                })
                                .and_then(|value| value.trim().parse::<usize>().ok())
                                .unwrap_or(0);
                            expected = Some(end + 4 + length);
                        }
                    }
                    if expected.is_some_and(|end| request.len() >= end) {
                        break;
                    }
                }
                let response = if String::from_utf8_lossy(&request).contains("/bindings/primary") {
                    r#"{"success":true}"#
                } else {
                    r#"{"success":true,"anchor_id":"api-anchor-new"}"#
                };
                write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    response.len(),
                    response
                )
                .unwrap();
            }
        });
        let mut binding = Store::at(&leaf).read_binding().unwrap().unwrap();
        binding.gateway_url = format!("http://{address}");
        Store::at(&leaf).write_binding(&binding).unwrap();
        let result = rotate_api_access(&home, email);
        server.join().unwrap();
        assert_eq!(result["success"], true, "{result}");
        let binding = Store::at(&leaf).read_binding().unwrap().unwrap();
        assert_ne!(binding.did_api.as_deref(), Some(old_did.as_str()));
        assert_eq!(
            binding
                .extra
                .get("did_api_anchor_id")
                .and_then(Value::as_str),
            Some("api-anchor-new")
        );
        let history = binding
            .extra
            .get("did_api_history")
            .unwrap()
            .as_array()
            .unwrap();
        assert_eq!(history[0]["did"], old_did);
        assert_eq!(history[0]["anchor_id"], "api-anchor-old");
    }
}
