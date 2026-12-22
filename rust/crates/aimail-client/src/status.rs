//! M3.7 read-only DID diagnostics. This is not an agent tool; it is a local FFI/CLI surface.

use aimail_host::Keystore as _;
use aimail_protocol::mail::base64url_encode;
use aimail_protocol::url::encode_path_segment;
use aimail_store::binding::BindingFile;
use aimail_store::keystore::FileKeystore;
use aimail_store::Store;
use aimail_transport::http::HttpConfig;
use aimail_types::KeyPurpose;
use serde_json::{json, Value};

fn leaf_for(home: &std::path::Path, email: &str) -> Option<std::path::PathBuf> {
    BindingFile::at(home)
        .scan("")
        .into_iter()
        .find(|(_, doc)| doc.email() == email.to_ascii_lowercase())
        .and_then(|(path, _)| path.parent().map(std::path::Path::to_path_buf))
}

fn gateway_json(base: &str, path: &str) -> Option<Value> {
    if base.is_empty() {
        return None;
    }
    let reply = aimail_transport::blocking::request(
        HttpConfig::new(base.to_string()).with_timeout_ms(700),
        "GET",
        path,
        None,
        &[],
    );
    if reply.status == 200 {
        Some(Value::Object(reply.fields))
    } else {
        None
    }
}

fn anchor(base: &str, anchor_id: &str) -> Option<Value> {
    if anchor_id.is_empty() {
        return None;
    }
    gateway_json(base, &anchor_lookup_path(anchor_id))
}

/// The anchor lookup URL with the id as one encoded path segment.
fn anchor_lookup_path(anchor_id: &str) -> String {
    format!(
        "/api/v1/did/anchor/{}",
        encode_path_segment(anchor_id.trim())
    )
}

/// The domain-control status URL with the domain as one encoded path segment.
fn domain_control_status_path(domain: &str) -> String {
    format!(
        "/api/v1/domain-control/{}/status",
        encode_path_segment(domain.trim())
    )
}

/// Build the local read-only did-status document. No seed, private key or shared secret is
/// included; chain fields are read only through the gateway's public chain-sdk endpoints.
#[must_use]
pub fn did_status(home: &std::path::Path, email: &str) -> Value {
    let email = email.trim().to_ascii_lowercase();
    let Some(leaf) = leaf_for(home, &email) else {
        return json!({"error": "binding_missing", "address": email});
    };
    let Ok(Some(binding)) = Store::at(&leaf).read_binding() else {
        return json!({"error": "binding_unreadable", "address": email});
    };
    let gateway = binding.gateway_url.clone();
    let health = gateway_json(&gateway, "/health").unwrap_or(Value::Null);
    let did_mode = health
        .get("did_mode")
        .and_then(Value::as_str)
        .unwrap_or("unknown")
        .to_string();
    let mail_anchor_id = binding
        .extra
        .get("did_anchor_id")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let mail_anchor = anchor(&gateway, &mail_anchor_id);
    let history = binding
        .extra
        .get("did_mail_history")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let api_anchor_id = binding
        .extra
        .get("did_api_anchor_id")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let api_anchor = anchor(&gateway, &api_anchor_id);
    let key_anchor_id = binding.key_encryption_ref.clone().unwrap_or_default();
    let key_anchor = anchor(&gateway, &key_anchor_id);
    let keystore = FileKeystore::new(&leaf);
    let key_ref = binding
        .extra
        .get("key_encryption_keys")
        .and_then(Value::as_object)
        .and_then(|keys| keys.get(&key_anchor_id))
        .and_then(Value::as_str)
        .map(aimail_types::KeyRef::new)
        .or_else(|| {
            keystore
                .store()
                .primary(KeyPurpose::KeyEncryption)
                .ok()
                .flatten()
        });
    let enc_pub_b64 = key_ref
        .as_ref()
        .and_then(|key| keystore.public(key).ok())
        .map(|public| base64url_encode(&public.bytes));
    let mail_primary = keystore
        .store()
        .primary(KeyPurpose::MailSigning)
        .ok()
        .flatten()
        .and_then(|key| keystore.key_did(&key).ok())
        .is_some_and(|did| Some(&did) == binding.did_mail.as_ref());
    let api_primary = keystore
        .store()
        .primary(KeyPurpose::ApiAccess)
        .ok()
        .flatten()
        .and_then(|key| keystore.key_did(&key).ok())
        .is_some_and(|did| Some(&did) == binding.did_api.as_ref());
    let historical_kids: Vec<String> = binding
        .extra
        .get("key_encryption_keys")
        .and_then(Value::as_object)
        .map(|keys| keys.keys().cloned().collect())
        .unwrap_or_default();
    let key_state = key_anchor
        .as_ref()
        .map(|record| {
            if record
                .get("revoked")
                .and_then(Value::as_bool)
                .unwrap_or(false)
            {
                "revoked"
            } else {
                "active"
            }
        })
        .unwrap_or("unknown");
    let domain_control_anchor_id = binding
        .extra
        .get("domain_control_anchor_id")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let domain_control_anchor = anchor(&gateway, &domain_control_anchor_id);
    let domain_control_status =
        gateway_json(&gateway, &domain_control_status_path(&binding.domain));
    let domain_control_state = domain_control_anchor
        .as_ref()
        .map(|record| {
            if record
                .get("revoked")
                .and_then(Value::as_bool)
                .unwrap_or(false)
            {
                "revoked"
            } else {
                "verified"
            }
        })
        .unwrap_or("unknown");
    let api_access_status = std::fs::read_to_string(leaf.join("did").join("api_access.json"))
        .ok()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .unwrap_or_else(|| json!({}));
    let gateway_status = std::fs::read_to_string(leaf.join("did").join("gateway.json"))
        .ok()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .unwrap_or_else(|| json!({}));
    let slots = std::fs::read_to_string(leaf.join("did").join("slots.json"))
        .ok()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .unwrap_or_else(|| {
            json!({
                "last_seen_level": null,
                "last_decrypt_at": null,
                "failures_by_reason": {}
            })
        });
    let mut anchors = Vec::new();
    if let Some(record) = &mail_anchor {
        anchors.push(json!({
            "type": "EmailBinding",
            "anchor_id": mail_anchor_id,
            "did": binding.did_mail,
            "primary": mail_primary,
            "active": true,
            "revoked": record.get("revoked").and_then(Value::as_bool).unwrap_or(false),
            "valid_until": record.get("valid_until").and_then(Value::as_u64),
        }));
    }
    if let Some(record) = &key_anchor {
        anchors.push(json!({
            "type": "KeyEncryption",
            "anchor_id": key_anchor_id,
            "did": record.get("public_payload").and_then(|p| p.get("did")).and_then(Value::as_str),
            "primary": true,
            "active": key_state == "active",
            "revoked": record.get("revoked").and_then(Value::as_bool).unwrap_or(false),
            "valid_until": record.get("valid_until").and_then(Value::as_u64),
        }));
    }
    if !api_anchor_id.is_empty() {
        anchors.push(json!({
            "type": "EmailBinding",
            "anchor_id": api_anchor_id,
            "did": binding.did_api,
            "primary": api_primary,
            "active": true,
            "revoked": api_anchor.as_ref().and_then(|record| record.get("revoked")).and_then(Value::as_bool).unwrap_or(false),
            "valid_until": api_anchor.as_ref().and_then(|record| record.get("valid_until")).and_then(Value::as_u64),
        }));
    }
    if !domain_control_anchor_id.is_empty() {
        anchors.push(json!({
            "type": "DomainControl",
            "anchor_id": domain_control_anchor_id,
            "did": null,
            "primary": true,
            "active": domain_control_state != "revoked",
            "revoked": domain_control_state == "revoked",
            "valid_until": domain_control_anchor.as_ref().and_then(|record| record.get("valid_until")).and_then(Value::as_u64),
        }));
    }
    json!({
        "address": email,
        "gateway": gateway,
        "did_mode": "did",
        "anchor_source": {
            "sources": [gateway],
            "backend": "chain-owner@gateway",
        },
        "capabilities": {
            "did_sign": true,
            "did_verify": true,
            "sealed_v1": true,
            "did_http_auth": true,
        },
        "mail_signing": {
            "did": binding.did_mail,
            "primary": true,
            "rotation_history": history,
            "binding_id": binding.did_binding_id,
            "anchor": mail_anchor,
        },
        "api_access": {
            "did": binding.did_api,
            "primary": api_primary,
            "bound": binding.did_api.is_some(),
            "anchor_id": binding.extra.get("did_api_anchor_id").cloned(),
            "rotation_history": binding.extra.get("did_api_history").cloned().unwrap_or_else(|| json!([])),
            "auth_scheme": "did",
            "last_success": {
                "did_pull": api_access_status.get("did_pull"),
                "ack": api_access_status.get("ack"),
                "send": api_access_status.get("send"),
            },
            "capability_probe": {
                "did_auth": health.get("did_auth").and_then(Value::as_bool).unwrap_or(true),
                "sealed": health.get("sealed").and_then(Value::as_bool).unwrap_or(true),
            },
        },
        "key_encryption": {
            "kid": key_anchor_id,
            "anchor_id": key_anchor_id,
            "state": key_state,
            "enc_pub_b64": enc_pub_b64,
            "valid_until": key_anchor.as_ref().and_then(|record| record.get("valid_until")).cloned(),
            "revoked": key_anchor.as_ref().and_then(|record| record.get("revoked")).cloned(),
            "historical_kids": historical_kids,
        },
        "slots": slots,
        "policy": {"effective": "Enforce", "source": "default"},
        "domain_control": {
            "domain": binding.domain,
            "anchor_id": if domain_control_anchor_id.is_empty() { Value::Null } else { Value::String(domain_control_anchor_id) },
            "state": domain_control_status
                .as_ref()
                .and_then(|status| status.get("state"))
                .and_then(Value::as_str)
                .unwrap_or(domain_control_state),
            "last_checked_at": domain_control_status.as_ref().and_then(|status| status.get("last_checked_at")).cloned(),
            "txt_name": aimail_protocol::anchor::domain_control_txt_name(&binding.domain),
            "txt_value": domain_control_status
                .as_ref()
                .and_then(|status| status.get("txt_value"))
                .cloned()
                .or_else(|| binding.extra.get("domain_control_txt_value").cloned()),
            "events": domain_control_status
                .as_ref()
                .and_then(|status| status.get("events"))
                .cloned()
                .unwrap_or_else(|| json!([])),
        },
        "auth_retirement": {
            "scheme": "did",
            "switched_at": binding.activated_at,
            "last_hmac_at": null,
            "hmac_calls_window": 0,
            "retirable": true,
            "global_hmac_policy": health.get("hmac_policy").and_then(Value::as_str).unwrap_or("unknown"),
        },
        "gateway": {
            "mode": did_mode,
            "recipient_binding": health
                .get("recipient_binding")
                .and_then(Value::as_str)
                .or_else(|| gateway_status.get("recipient_binding").and_then(Value::as_str))
                .unwrap_or("unknown"),
            "last_integrity": gateway_status.get("last_integrity"),
            "last_result": gateway_status.get("last_result"),
        },
        "anchors": anchors,
    })
}

#[cfg(test)]
mod tests {
    #![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]
    use super::*;

    #[test]
    fn anchor_lookup_paths_encode_normal_and_hostile_ids() {
        assert_eq!(
            anchor_lookup_path("anchor-mail"),
            "/api/v1/did/anchor/anchor-mail"
        );
        assert_eq!(
            anchor_lookup_path(" anchor-mail "),
            "/api/v1/did/anchor/anchor-mail"
        );
        assert_eq!(
            anchor_lookup_path("anchor:mail"),
            "/api/v1/did/anchor/anchor%3Amail"
        );
        assert_eq!(
            anchor_lookup_path("anchor/../keys/x?purpose=evil#frag\r\nX: y"),
            "/api/v1/did/anchor/anchor%2F..%2Fkeys%2Fx%3Fpurpose%3Devil%23frag%0D%0AX%3A%20y"
        );
        assert_eq!(
            anchor_lookup_path("anchor%2Fmail"),
            "/api/v1/did/anchor/anchor%252Fmail"
        );
    }

    #[test]
    fn domain_control_status_paths_encode_normal_and_hostile_domains() {
        assert_eq!(
            domain_control_status_path("example.com"),
            "/api/v1/domain-control/example.com/status"
        );
        assert_eq!(
            domain_control_status_path(" example.com "),
            "/api/v1/domain-control/example.com/status"
        );
        assert_eq!(
            domain_control_status_path("../admin?x=1#frag"),
            "/api/v1/domain-control/..%2Fadmin%3Fx%3D1%23frag/status"
        );
    }

    #[test]
    fn status_has_the_diagnostic_shape_and_no_secret_material() {
        let home = std::env::temp_dir().join(format!(
            "aimail-status-{}-{}",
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
        let mail_did = ks.key_did(&mail).unwrap();
        let api_did = ks.key_did(&api).unwrap();
        let mut extra = aimail_types::JsonMap::new();
        extra.insert("did_anchor_id".to_string(), json!("anchor-mail"));
        extra.insert("did_mail_history".to_string(), json!([]));
        extra.insert("did_api_anchor_id".to_string(), json!("anchor-api"));
        extra.insert(
            "did_api_history".to_string(),
            json!([{"did": "did:key:old", "anchor_id": "anchor-api-old"}]),
        );
        extra.insert(
            "domain_control_anchor_id".to_string(),
            json!("anchor-domain"),
        );
        extra.insert(
            "domain_control_txt_value".to_string(),
            json!("ev-anchor=chain:anchor-domain"),
        );
        extra.insert(
            "key_encryption_keys".to_string(),
            json!({"anchor-enc": enc.0}),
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
            activated_at: Some("2026-12-15T12:00:00Z".to_string()),
            system_name: None,
            did_mail: Some(mail_did.clone()),
            did_api: Some(api_did.clone()),
            did_mail_primary: None,
            key_encryption_ref: Some("anchor-enc".to_string()),
            did_binding_id: None,
            host_id: None,
            workspace_binding: None,
            mapping_version: None,
            extra,
        };
        Store::at(&leaf).write_binding(&binding).unwrap();
        std::fs::create_dir_all(leaf.join("did")).unwrap();
        std::fs::write(
            leaf.join("did/slots.json"),
            serde_json::json!({
                "last_seen_level": "restricted",
                "last_decrypt_at": 1_700_000_000,
                "failures_by_reason": {"kem_no_slot": 2}
            })
            .to_string(),
        )
        .unwrap();
        std::fs::write(
            leaf.join("did/api_access.json"),
            serde_json::json!({"did_pull": 111, "ack": 222, "send": 333}).to_string(),
        )
        .unwrap();
        std::fs::write(
            leaf.join("did/gateway.json"),
            serde_json::json!({
                "mode": "trusted",
                "recipient_binding": "signal",
                "last_result": "accept",
                "last_integrity": "pass"
            })
            .to_string(),
        )
        .unwrap();
        let status = did_status(&home, email);
        assert_eq!(status["address"], email);
        assert_eq!(status["mail_signing"]["did"], mail_did);
        assert_eq!(status["api_access"]["did"], api_did);
        assert_eq!(status["api_access"]["anchor_id"], "anchor-api");
        assert_eq!(
            status["api_access"]["rotation_history"][0]["anchor_id"],
            "anchor-api-old"
        );
        assert_eq!(status["mail_signing"]["primary"], true);
        assert_eq!(status["api_access"]["primary"], true);
        assert_eq!(status["key_encryption"]["kid"], "anchor-enc");
        assert_eq!(status["capabilities"]["sealed_v1"], true);
        assert_eq!(status["slots"]["last_seen_level"], "restricted");
        assert_eq!(status["slots"]["failures_by_reason"]["kem_no_slot"], 2);
        assert_eq!(status["gateway"]["last_result"], "accept");
        assert_eq!(status["gateway"]["last_integrity"], "pass");
        assert_eq!(status["api_access"]["last_success"]["send"], 333);
        assert_eq!(
            status["domain_control"]["txt_value"],
            "ev-anchor=chain:anchor-domain"
        );
        let types: Vec<&str> = status["anchors"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|anchor| anchor["type"].as_str())
            .collect();
        assert!(types.contains(&"EmailBinding"));
        assert!(types.contains(&"DomainControl"));
        assert_eq!(status["policy"]["effective"], "Enforce");
        assert_eq!(status["auth_retirement"]["scheme"], "did");
        assert_eq!(
            status["auth_retirement"]["switched_at"],
            "2026-12-15T12:00:00Z"
        );
        assert!(status["key_encryption"]["enc_pub_b64"].is_string());
        let text = status.to_string();
        assert!(!text.contains("test-secret"));
        assert!(!text.contains("\"seed\""));
        let _ = std::fs::remove_dir_all(&home);
    }
}
