//! Client-side KeyEncryption rotation (M3.3): new seed -> new anchor -> revoke old -> update binding.

use aimail_host::Keystore as _;
use aimail_protocol::mail::base64url_encode;
use aimail_store::binding::BindingFile;
use aimail_store::{AimailDid, Store};
use aimail_types::KeyPurpose;
use serde_json::{json, Value};

use crate::key_encryption::_private::leaf_for;

mod _private {
    use super::*;
    pub fn leaf_for(home: &std::path::Path, email: &str) -> Result<std::path::PathBuf, String> {
        let layout = BindingFile::at(home);
        let leaf = layout
            .scan("")
            .into_iter()
            .find(|(_, doc)| doc.email() == email.to_ascii_lowercase())
            .and_then(|(path, _)| path.parent().map(std::path::Path::to_path_buf))
            .ok_or_else(|| format!("no binding for {email}"))?;
        Ok(leaf)
    }
}

/// Rotate the address KeyEncryption key: publish a new anchor (revoking the old one) and update
/// `Binding.key_encryption_ref` plus the local anchor→key map.
pub fn rotate_key_encryption(home: &std::path::Path, email: &str) -> Value {
    let email = email.trim().to_ascii_lowercase();
    let leaf = match leaf_for(home, &email) {
        Ok(leaf) => leaf,
        Err(error) => {
            return json!({"success": false, "error": error, "code": "binding_missing"});
        }
    };
    let store = Store::at(&leaf);
    let mut binding = match store.read_binding() {
        Ok(Some(binding)) => binding,
        Ok(None) => {
            return json!({"success": false, "error": "binding missing", "code": "binding_missing"});
        }
        Err(error) => {
            return json!({"success": false, "error": error.to_string(), "code": "binding_unreadable"});
        }
    };
    let Some(mail_did) = binding.did_mail.clone() else {
        return json!({"success": false, "error": "binding has no mail-signing DID", "code": "did_unavailable"});
    };
    let keystore = aimail_store::keystore::FileKeystore::new(&leaf);
    let Some(mail_key) = keystore
        .store()
        .primary(KeyPurpose::MailSigning)
        .ok()
        .flatten()
    else {
        return json!({"success": false, "error": "mail-signing key missing", "code": "did_unavailable"});
    };
    let mail_signer =
        match AimailDid::for_address(&leaf, &mail_did, &mail_key, Some("mail-signing".into())) {
            Ok(signer) => signer,
            Err(error) => {
                return json!({"success": false, "error": error.detail, "code": "did_unavailable"});
            }
        };
    aimail_transport::credential_status::install_gateway_status_resolver(
        &mail_signer,
        &binding.gateway_url,
        None,
    );
    let new_key = match keystore.generate(KeyPurpose::KeyEncryption) {
        Ok(key) => key,
        Err(error) => {
            return json!({"success": false, "error": error.detail, "code": "key_encryption_unavailable"});
        }
    };
    let public = match keystore.public(&new_key) {
        Ok(public) => public,
        Err(error) => {
            return json!({"success": false, "error": error.detail, "code": "key_encryption_unavailable"});
        }
    };
    let enc_pub_b64 = base64url_encode(&public.bytes);
    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_secs() as i64)
        .unwrap_or_default();
    let preimage = match aimail_protocol::anchor::key_encryption_publish_preimage(
        &email,
        &enc_pub_b64,
        ts,
        &mail_did,
    ) {
        Ok(value) => value,
        Err(error) => {
            return json!({"success": false, "error": error.to_string(), "code": "key_encryption_unavailable"});
        }
    };
    let signature = match mail_signer.sign(
        &preimage,
        "key-encryption-publish",
        "AIMail KeyEncryption rotation",
        None,
    ) {
        Ok(signature) => base64url_encode(&signature),
        Err(error) => {
            return json!({"success": false, "error": error.detail, "code": "key_encryption_unavailable"});
        }
    };
    let old_anchor_id = binding.key_encryption_ref.clone().unwrap_or_default();
    let mut body = json!({
        "did": mail_did,
        "address": email,
        "enc_pub_b64": enc_pub_b64,
        "proof": signature,
        "ts": ts,
    });
    if !old_anchor_id.is_empty() {
        body["old_anchor_id"] = Value::String(old_anchor_id.clone());
    }
    let body = body.to_string();
    let headers = aimail_transport::service::signed_headers_for_home(
        &binding.gateway_url,
        &email,
        "",
        Some(home),
        "POST",
        "/api/v1/did/key-encryption",
        body.as_bytes(),
    );
    let reply = aimail_transport::blocking::request(
        aimail_transport::http::HttpConfig::new(binding.gateway_url.clone())
            .with_timeout_ms(30_000),
        "POST",
        "/api/v1/did/key-encryption",
        Some(body.as_bytes()),
        &headers,
    );
    if reply.status != 200 {
        return json!({
            "success": false,
            "error": "KeyEncryption rotation request failed",
            "code": "key_encryption_rotation_failed",
            "status": reply.status,
            "detail": reply.error,
        });
    }
    let Some(anchor_id) = reply.fields.get("anchor_id").and_then(Value::as_str) else {
        return json!({"success": false, "error": "rotation response carried no anchor_id", "code": "key_encryption_rotation_failed"});
    };
    binding.key_encryption_ref = Some(anchor_id.to_string());
    let map = binding
        .extra
        .get_mut("key_encryption_keys")
        .and_then(serde_json::Value::as_object_mut);
    let mut keys = map.cloned().unwrap_or_default();
    keys.insert(anchor_id.to_string(), Value::String(new_key.0.clone()));
    binding
        .extra
        .insert("key_encryption_keys".to_string(), Value::Object(keys));
    if let Err(error) = store.write_binding(&binding) {
        return json!({"success": false, "error": error.to_string(), "code": "binding_write_failed", "anchor_id": anchor_id});
    }
    json!({
        "success": true,
        "anchor_id": anchor_id,
        "revoked_anchor_id": if old_anchor_id.is_empty() { Value::Null } else { Value::String(old_anchor_id) },
        "key_encryption_ref": anchor_id,
    })
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

    use super::*;
    use aimail_store::keystore::FileKeystore;
    use std::io::{Read, Write};
    use std::net::TcpListener;

    #[test]
    fn rotates_anchor_and_keeps_the_old_key_mapping() {
        let home = std::env::temp_dir().join(format!(
            "aimail-kx-rotate-{}-{}",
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
        let old_key = ks.generate(KeyPurpose::KeyEncryption).unwrap();
        let mail_did = ks.key_did(&mail).unwrap();
        let api_did = ks.key_did(&api).unwrap();
        let old_anchor = "anchor-old";
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let mut extra = aimail_types::JsonMap::new();
        extra.insert(
            "key_encryption_keys".to_string(),
            serde_json::json!({old_anchor: old_key.0}),
        );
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
            did_mail: Some(mail_did),
            did_api: Some(api_did),
            did_mail_primary: None,
            key_encryption_ref: Some(old_anchor.to_string()),
            did_binding_id: None,
            host_id: None,
            workspace_binding: None,
            mapping_version: None,
            extra,
        };
        Store::at(&leaf).write_binding(&binding).unwrap();

        let server = std::thread::spawn(move || {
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
                    if let Some(end) = request.windows(4).position(|window| window == b"\r\n\r\n") {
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
            let end = request
                .windows(4)
                .position(|window| window == b"\r\n\r\n")
                .unwrap();
            let body = String::from_utf8_lossy(&request[end + 4..]).to_string();
            let response = r#"{"anchor_id":"anchor-new"}"#;
            write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                response.len(),
                response
            )
            .unwrap();
            body
        });

        let result = rotate_key_encryption(&home, email);
        let body = server.join().unwrap();
        assert_eq!(result["success"], true, "{result}");
        assert_eq!(result["anchor_id"], "anchor-new");
        assert!(body.contains("\"old_anchor_id\":\"anchor-old\""), "{body}");
        let binding = Store::at(&leaf).read_binding().unwrap().unwrap();
        assert_eq!(binding.key_encryption_ref.as_deref(), Some("anchor-new"));
        let mappings = binding
            .extra
            .get("key_encryption_keys")
            .unwrap()
            .as_object()
            .unwrap();
        assert!(mappings.contains_key("anchor-old"));
        assert!(mappings.contains_key("anchor-new"));
        assert_eq!(mappings["anchor-old"], old_key.0);
        assert!(
            ks.public(&old_key).is_ok(),
            "old key must remain for old mail"
        );
        let _ = std::fs::remove_dir_all(&home);
    }
}

/// Revoke the address's currently published KeyEncryption anchor. The local key stays for
/// historical decryption; `key_encryption_ref` is cleared so new sealed sends fail until a new
/// key/anchor is published.
pub fn revoke_key_encryption(home: &std::path::Path, email: &str) -> Value {
    let email = email.trim().to_ascii_lowercase();
    let leaf = match leaf_for(home, &email) {
        Ok(leaf) => leaf,
        Err(error) => return json!({"success": false, "error": error, "code": "binding_missing"}),
    };
    let store = Store::at(&leaf);
    let mut binding = match store.read_binding() {
        Ok(Some(binding)) => binding,
        Ok(None) => {
            return json!({"success": false, "error": "binding missing", "code": "binding_missing"});
        }
        Err(error) => {
            return json!({"success": false, "error": error.to_string(), "code": "binding_unreadable"});
        }
    };
    let Some(anchor_id) = binding
        .key_encryption_ref
        .clone()
        .filter(|value| !value.is_empty())
    else {
        return json!({"success": false, "error": "binding has no KeyEncryption anchor", "code": "key_encryption_unavailable"});
    };
    let body = json!({"anchor_id": anchor_id}).to_string();
    let headers = aimail_transport::service::signed_headers_for_home(
        &binding.gateway_url,
        &email,
        "",
        Some(home),
        "POST",
        "/api/v1/did/key-encryption/revoke",
        body.as_bytes(),
    );
    let reply = aimail_transport::blocking::request(
        aimail_transport::http::HttpConfig::new(binding.gateway_url.clone())
            .with_timeout_ms(30_000),
        "POST",
        "/api/v1/did/key-encryption/revoke",
        Some(body.as_bytes()),
        &headers,
    );
    if reply.status != 200 {
        return json!({
            "success": false,
            "error": "KeyEncryption revoke failed",
            "code": "key_encryption_revoke_failed",
            "status": reply.status,
        });
    }
    binding.key_encryption_ref = None;
    if let Err(error) = store.write_binding(&binding) {
        return json!({"success": false, "error": error.to_string(), "code": "binding_write_failed"});
    }
    json!({"success": true, "anchor_id": anchor_id, "revoked": true})
}

#[cfg(test)]
mod revoke_tests {
    #![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]
    use super::*;
    use aimail_store::keystore::FileKeystore;
    use std::io::{Read, Write};
    use std::net::TcpListener;

    #[test]
    fn revoke_clears_the_published_anchor_but_keeps_the_key() {
        let home = std::env::temp_dir().join(format!(
            "aimail-enc-revoke-{}-{}",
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
        let enc = ks.generate(KeyPurpose::KeyEncryption).unwrap();
        let old_key = enc.clone();
        let mut extra = aimail_types::JsonMap::new();
        extra.insert(
            "key_encryption_keys".to_string(),
            serde_json::json!({"anchor-enc": enc.0}),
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
            did_api: Some(ks.key_did(&api).unwrap()),
            did_mail_primary: None,
            key_encryption_ref: Some("anchor-enc".to_string()),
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
            let (mut stream, _) = listener.accept().unwrap();
            let mut buf = [0u8; 2048];
            let _ = stream.read(&mut buf);
            write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 29\r\nConnection: close\r\n\r\n{{\"anchor_id\":\"anchor-enc\",\"revoked\":true}}"
            )
            .unwrap();
        });
        let mut binding = Store::at(&leaf).read_binding().unwrap().unwrap();
        binding.gateway_url = format!("http://{address}");
        Store::at(&leaf).write_binding(&binding).unwrap();
        let result = revoke_key_encryption(&home, email);
        server.join().unwrap();
        assert_eq!(result["success"], true, "{result}");
        let binding = Store::at(&leaf).read_binding().unwrap().unwrap();
        assert!(binding.key_encryption_ref.is_none());
        assert!(ks.public(&old_key).is_ok());
    }
}
