//! Authoritative AddressWorkspaceBinding release from the owning Host.
//!
//! The Gateway route is authenticated by the current HostDID signature over
//! `AIMail-AddressRelease-v1` plus the existing `(address, HostDID, system, host_id)` membership.
//! Only a successful release lets the caller archive the local binding; a network or 4xx
//! failure leaves the local binding untouched.

use aimail_store::client;
use serde_json::{json, Value};

use aimail_transport::http::HttpConfig;

/// One owner release request.
#[derive(Debug, Clone)]
pub struct ReleaseRequest<'a> {
    pub gateway_url: &'a str,
    pub host_id: &'a str,
    pub client_id: &'a str,
    pub system_id: &'a str,
    pub email: &'a str,
    pub workspace_binding: &'a str,
    pub timeout_ms: u64,
}

fn wall_clock_s() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_secs() as i64)
        .unwrap_or_default()
}

fn failure(status: i64, error: &str, detail: Option<String>) -> Value {
    json!({
        "success": false,
        "status": status,
        "error": error,
        "detail": detail,
        "retryable": status == 0,
    })
}

/// Release one address's active workspace binding on its Gateway.
#[must_use]
pub fn release_address(request: &ReleaseRequest<'_>) -> Value {
    let email = request.email.trim().to_lowercase();
    let host_id = request.host_id.trim();
    let client_id = request.client_id.trim();
    let system_id = request.system_id.trim();
    let workspace_binding = request.workspace_binding.trim().to_lowercase();
    if !aimail_ident::is_valid_email(&email)
        || !aimail_ident::is_valid_host_id(host_id)
        || client::normalize_client_id(client_id).is_none()
        || system_id.is_empty()
        || !client::valid_workspace_binding(&workspace_binding)
    {
        return failure(400, "invalid address release request", None);
    }
    let Some(nonce) = aimail_protocol::httpsig::fresh_nonce() else {
        return failure(400, "address release nonce generation failed", None);
    };
    let timestamp = wall_clock_s();
    let proof = match client::address_release_proof(
        host_id,
        client_id,
        system_id,
        &email,
        &workspace_binding,
        &nonce,
        timestamp,
    ) {
        Ok(value) => value,
        Err(error) => {
            return failure(400, "address release proof failed", Some(error.detail));
        }
    };
    let body = serde_json::to_vec(&json!({
        "email_address": email,
        "host_id": host_id,
        "workspace_binding": workspace_binding,
        "client_release_nonce": nonce,
        "client_release_ts": timestamp,
        "client_release_signature": proof,
    }))
    .unwrap_or_default();
    let headers = vec![
        ("Content-Type".to_string(), "application/json".to_string()),
        ("X-Aimail-Client-Id".to_string(), client_id.to_string()),
    ];
    let reply = aimail_transport::blocking::request(
        HttpConfig::new(request.gateway_url.to_string()).with_timeout_ms(request.timeout_ms),
        "POST",
        "/api/v1/address/workspace-binding/release",
        Some(&body),
        &headers,
    );
    if !(200..300).contains(&reply.status) {
        return failure(
            i64::from(reply.status),
            reply
                .fields
                .get("error")
                .and_then(Value::as_str)
                .unwrap_or("address release failed"),
            reply.error.clone().or_else(|| {
                reply
                    .fields
                    .get("detail")
                    .and_then(Value::as_str)
                    .map(str::to_string)
            }),
        );
    }
    json!({
        "success": true,
        "http_status": reply.status,
        "status": reply.fields.get("status").cloned().unwrap_or(json!("released")),
        "binding_state": reply.fields.get("binding_state").cloned().unwrap_or(json!("unbound")),
        "mapping_version": reply.fields.get("mapping_version").cloned().unwrap_or(Value::Null),
        "welcome_state": reply.fields.get("welcome_state").cloned().unwrap_or(Value::Null),
        "email_address": reply.fields.get("email_address").cloned().unwrap_or(json!(email)),
        "host_id": reply.fields.get("host_id").cloned().unwrap_or(json!(host_id)),
    })
}

#[cfg(test)]
mod tests {
    #![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]
    const ROOT_DID: &str = "did:key:z6MktULudTtAsAhRegYPiZ6631RV3viv12qd4GQF8z1xB22S";

    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;

    const BINDING: &str = "1ab7996757517a040ef6abd0680138d771664c709dd13f3d732c2a8f900b2ebc";

    fn one_shot(status: u16, body: String) -> (String, std::thread::JoinHandle<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").expect("listener");
        let address = listener.local_addr().expect("addr");
        let handle = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().expect("accept");
            let mut buffer = [0u8; 65536];
            let read = stream.read(&mut buffer).expect("read");
            let request = String::from_utf8_lossy(&buffer[..read]).to_string();
            let reason = match status {
                200 => "OK",
                403 => "Forbidden",
                _ => "Error",
            };
            let response = format!(
                "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = stream.write_all(response.as_bytes());
            let _ = stream.flush();
            request
        });
        (format!("http://{address}"), handle)
    }

    fn setup(
        tag: &str,
    ) -> (
        std::path::PathBuf,
        std::path::PathBuf,
        aimail_store::host_runtime::HostRuntimeIdentity,
    ) {
        let root = std::env::temp_dir().join(format!(
            "aimail-release-{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let home = root.join("aimail");
        let host_home = root.join("profile");
        std::fs::create_dir_all(&home).expect("home");
        std::fs::create_dir_all(&host_home).expect("profile");
        let roots_file = host_home.join("test-trust-roots.json");
        std::fs::write(&roots_file, format!(r#"["{}"]"#, ROOT_DID)).expect("roots");
        let context = aimail_store::host_runtime::initialize_main_with_trust_roots_file(
            &host_home,
            Some(&roots_file),
        )
        .expect("host");
        let host = aimail_store::host_runtime::identity_of(&context);
        (home, host_home, host)
    }

    #[test]
    fn release_posts_the_v1_proof_and_reports_success() {
        let (home, host_home, host) = setup("ok");
        let (gateway_url, server) = one_shot(
            200,
            json!({
                "status": "released",
                "email_address": "a@test.local",
                "host_id": host.host_id,
                "workspace_binding": BINDING,
                "binding_state": "unbound",
                "mapping_version": 1,
                "welcome_state": "cancelled",
            })
            .to_string(),
        );
        let out = release_address(&ReleaseRequest {
            gateway_url: &gateway_url,
            host_id: &host.host_id,
            client_id: &host.host_did,
            system_id: "sys1",
            email: "a@test.local",
            workspace_binding: BINDING,
            timeout_ms: 5_000,
        });
        let request = server.join().expect("server");
        assert!(out["success"].as_bool().unwrap_or(false), "{out}");
        assert_eq!(out["status"], json!("released"));
        assert_eq!(out["binding_state"], json!("unbound"));
        assert!(request.starts_with("POST /api/v1/address/workspace-binding/release "));
        assert!(request.contains("x-aimail-client-id") || request.contains("X-Aimail-Client-Id"));
        assert!(!request.contains("AIMail-AddressRelease-v1"));
        // The preimage itself stays local; only its base64url signature crosses the wire.
        assert!(request.contains("client_release_signature"));
        assert!(request.contains("client_release_nonce"));
        let _ = std::fs::remove_dir_all(&home);
        let _ = std::fs::remove_dir_all(&host_home);
    }

    #[test]
    fn release_failure_is_explicit_and_retryable_only_for_network_errors() {
        let (home, host_home, host) = setup("fail");
        let (gateway_url, server) = one_shot(
            403,
            json!({"error": "membership_not_found", "detail": "no membership"}).to_string(),
        );
        let out = release_address(&ReleaseRequest {
            gateway_url: &gateway_url,
            host_id: &host.host_id,
            client_id: &host.host_did,
            system_id: "sys1",
            email: "a@test.local",
            workspace_binding: BINDING,
            timeout_ms: 5_000,
        });
        let _ = server.join().expect("server");
        assert_eq!(out["success"], json!(false));
        assert_eq!(out["status"], json!(403));
        assert_eq!(out["error"], json!("membership_not_found"));
        assert_eq!(out["retryable"], json!(false));
        let network = release_address(&ReleaseRequest {
            gateway_url: "http://127.0.0.1:9",
            host_id: &host.host_id,
            client_id: &host.host_did,
            system_id: "sys1",
            email: "a@test.local",
            workspace_binding: BINDING,
            timeout_ms: 50,
        });
        assert_eq!(network["success"], json!(false));
        assert_eq!(network["retryable"], json!(true));
        let _ = std::fs::remove_dir_all(&home);
        let _ = std::fs::remove_dir_all(&host_home);
    }
}
