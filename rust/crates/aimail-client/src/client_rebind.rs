//! Client Rebind: rotate the HostDID while keeping the stable HostID.
//!
//! The Host self-identity is keyed by HostID, so a normal Rebind rotates only the current
//! HostDID. The Gateway proof (`AIMail-ClientRebind-v2`) explicitly binds the stable HostID;
//! local bindings and their AddressWorkspaceBinding digests stay unchanged. Multi-system
//! clients still require platform approval and are intentionally not run from the host SDK.

use std::path::Path;

use aimail_store::binding::BindingFile;
use aimail_store::client;
use serde_json::{json, Value};

use aimail_transport::http::HttpConfig;

/// Parameters for a host-driven single-system Client Rebind.
#[derive(Debug, Clone)]
pub struct ClientRebindRequest<'a> {
    pub gateway_url: &'a str,
    pub home: &'a Path,
    /// Host adapter profile home used to derive the stable HostID.
    pub host_home: &'a Path,
    pub timeout_ms: u64,
}

fn wall_clock_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_millis() as u64)
        .unwrap_or_default()
}

fn failure(code: &str, error: &str, detail: Option<String>) -> Value {
    json!({
        "success": false,
        "error": error,
        "code": code,
        "detail": detail,
    })
}

fn rollback(home: &Path, host_id: &str, old: &str) -> Option<String> {
    client::activate_host_identity(home, host_id, old)
        .err()
        .map(|error| error.detail)
}

/// Perform a single-system Client Rebind.
#[must_use]
pub fn rebind_client(request: &ClientRebindRequest<'_>) -> Value {
    let host_id = match client::host_id_for(request.host_home) {
        Ok(value) => value,
        Err(error) => {
            return failure(
                "host_identity_unavailable",
                "HostID could not be derived from the host home",
                Some(error.detail),
            )
        }
    };
    let previous = match client::host_identity_for(request.home, &host_id) {
        Some(identity) => identity,
        None => {
            return failure(
                "client_key_unavailable",
                "no existing HostDID for this HostID",
                None,
            )
        }
    };
    let old = previous.host_did.clone();
    let rows = client::client_memberships(request.home, &old, request.gateway_url);
    if rows.is_empty() {
        return failure(
            "client_unbound",
            "this HostDID has no local members on the target gateway",
            None,
        );
    }
    let mut systems: Vec<String> = rows.iter().map(|(_, system)| system.clone()).collect();
    systems.sort();
    systems.dedup();
    if systems.len() > 1 {
        return failure(
            "platform_approval_required",
            "multi-system Client Rebind requires platform approval",
            Some("use the platform-approved operator path".to_string()),
        );
    }
    let want_gateway = request.gateway_url.trim_end_matches('/');
    for (_, document) in BindingFile::at(request.home).scan("") {
        if document.text("agent_system_id").trim() != old {
            continue;
        }
        if document.text("host_id").trim() != host_id {
            return failure(
                "client_host_mismatch",
                "a local member is not owned by this stable HostID",
                Some(document.text("host_id")),
            );
        }
        let doc_gateway = document
            .text("gateway_url")
            .trim_end_matches('/')
            .to_string();
        if !doc_gateway.is_empty() && doc_gateway != want_gateway {
            return failure(
                "client_rebind_multi_gateway_unsupported",
                "this HostDID has members on another gateway; rotating it would break that gateway",
                Some(doc_gateway),
            );
        }
    }
    let membership = client::membership_hash(&rows);
    let (_, next) = match client::rotate_host_identity(request.home, request.host_home) {
        Ok(value) => value,
        Err(error) => {
            return failure(
                "client_key_unavailable",
                "HostDID rotation failed",
                Some(error.detail),
            )
        }
    };
    let new = next.host_did.clone();
    let rollback_or = |detail: &str| {
        let mut response = failure("client_rebind_failed", detail, None);
        if let Some(rollback_error) = rollback(request.home, &host_id, &old) {
            response["rollback_error"] = json!(rollback_error);
        }
        response
    };
    let Some(nonce) = aimail_protocol::httpsig::fresh_nonce() else {
        return rollback_or("client rebind nonce generation failed");
    };
    let timestamp = wall_clock_ms();
    let old_proof = match client::client_rebind_proof(
        request.home,
        &host_id,
        &old,
        &systems,
        &membership,
        &old,
        &new,
        &nonce,
        timestamp,
    ) {
        Ok(value) => value,
        Err(error) => {
            let mut response = rollback_or("old client rebind proof failed");
            response["detail"] = json!(error.detail);
            return response;
        }
    };
    let new_proof = match client::client_rebind_proof(
        request.home,
        &host_id,
        &new,
        &systems,
        &membership,
        &old,
        &new,
        &nonce,
        timestamp,
    ) {
        Ok(value) => value,
        Err(error) => {
            let mut response = rollback_or("new client rebind proof failed");
            response["detail"] = json!(error.detail);
            return response;
        }
    };
    let path = "/api/v1/aimail-client/rebind";
    let body = serde_json::to_vec(&json!({
        "old_client_id": old,
        "new_client_id": new,
        "system_ids": systems,
        "membership_hash": membership,
        "host_id": host_id,
        "client_rebind_nonce": nonce,
        "client_rebind_ts": timestamp,
        "old_client_proof_signature": old_proof,
        "new_client_proof_signature": new_proof,
    }))
    .unwrap_or_default();
    let mut headers = aimail_transport::service::client_request_headers(
        request.gateway_url,
        request.home,
        &old,
        "POST",
        path,
        &body,
    );
    headers.push(("Content-Type".to_string(), "application/json".to_string()));
    let reply = aimail_transport::blocking::request(
        HttpConfig::new(request.gateway_url.to_string()).with_timeout_ms(request.timeout_ms),
        "POST",
        path,
        Some(&body),
        &headers,
    );
    if reply.status != 200 {
        let mut response = json!({
            "success": false,
            "error": reply
                .fields
                .get("error")
                .and_then(|value| value.as_str())
                .unwrap_or("client rebind failed"),
            "detail": reply
                .error
                .clone()
                .or_else(|| reply.fields.get("detail").and_then(|value| value.as_str()).map(str::to_string)),
            "status": reply.status,
            "retryable": reply.status == 0,
        });
        if let Some(rollback_error) = rollback(request.home, &host_id, &old) {
            response["rollback_error"] = json!(rollback_error);
        }
        return response;
    }
    // Gateway membership now points at the new HostDID. Move the local bindings before any
    // pull can present the old key; the HostID and workspace binding do not change.
    for (_, mut document) in BindingFile::at(request.home).scan("") {
        if document.text("agent_system_id").trim() != old {
            continue;
        }
        if document.text("host_id").trim() != host_id {
            continue;
        }
        let doc_gateway = document
            .text("gateway_url")
            .trim_end_matches('/')
            .to_string();
        if !doc_gateway.is_empty() && doc_gateway != want_gateway {
            continue;
        }
        let system_id = document.text("system_id").trim().to_string();
        let email = document.text("email").trim().to_string();
        if system_id.is_empty() || email.is_empty() {
            continue;
        }
        document.set("agent_system_id", Value::String(new.clone()));
        if let Err(error) = BindingFile::at(request.home).write(&system_id, &email, &document) {
            return json!({
                "success": false,
                "error": "gateway rebind succeeded but the local binding update failed",
                "code": "local_binding_update_failed",
                "detail": error.to_string(),
                "host_id": host_id,
                "new_client_id": new,
            });
        }
    }
    json!({
        "success": true,
        "status": "rebound",
        "old_client_id": old,
        "new_client_id": new,
        "host_id": host_id,
        "system_ids": systems,
        "members": rows.len(),
    })
}

#[cfg(test)]
mod tests {
    #![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::{Arc, Mutex};

    fn one_shot_gateway(seen: Arc<Mutex<Vec<u8>>>) -> (String, std::thread::JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").expect("listener");
        let address = listener.local_addr().expect("addr");
        let handle = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().expect("accept");
            let mut buffer = [0u8; 65536];
            let read = stream.read(&mut buffer).expect("read");
            let request = &buffer[..read];
            let split = request
                .windows(4)
                .position(|window| window == b"\r\n\r\n")
                .map(|position| position + 4)
                .unwrap_or(request.len());
            let body = String::from_utf8_lossy(&request[split..]);
            // The HTTP body is the last JSON value in the request; parse it for assertions.
            if let Some(start) = body.find('{') {
                seen.lock()
                    .unwrap()
                    .extend_from_slice(body[start..].as_bytes());
            }
            let body = "{\"status\":\"rebound\"}";
            let response = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            let _ = stream.write_all(response.as_bytes());
            let _ = stream.flush();
        });
        (format!("http://{address}"), handle)
    }

    #[test]
    fn rebind_rotates_host_did_and_moves_local_bindings_without_changing_host_id() {
        let root = std::env::temp_dir().join(format!(
            "aimail-rebind-{}-{}",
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
        let old = client::ensure_host_identity(&home, &host_home).expect("old host");
        let seen = Arc::new(Mutex::new(Vec::new()));
        let (gateway_url, server) = one_shot_gateway(seen.clone());
        let doc = aimail_store::binding::BindingDoc::parse(
            serde_json::json!({
                "email": "a@test.local",
                "gateway_url": gateway_url,
                "system_id": "sys1",
                "agent_system_id": old.host_did,
                "host_id": old.host_id,
                "workspace_binding": "1ca93fb661cba2d5a7e8cccfc261e72411b641880e5b4cd90412966cc5cb3fe4",
                "workspace_path": "/work/a",
            })
            .to_string()
            .as_bytes(),
        )
        .expect("doc");
        aimail_store::binding::BindingFile::at(&home)
            .write("sys1", "a@test.local", &doc)
            .expect("binding");
        let result = rebind_client(&ClientRebindRequest {
            gateway_url: &gateway_url,
            home: &home,
            host_home: &host_home,
            timeout_ms: 5_000,
        });
        eprintln!("rebind result: {result}");
        server.join().expect("server");
        assert!(result["success"].as_bool().unwrap_or(false), "{result}");
        assert_eq!(result["host_id"], json!(old.host_id));
        let new = result["new_client_id"].as_str().expect("new id");
        assert_ne!(new, old.host_did);
        let current = client::current_host_identity(&home, &host_home).expect("new key");
        assert_eq!(current.host_id, old.host_id);
        assert_eq!(current.host_did, new);
        let (_, updated) = aimail_store::binding::BindingFile::at(&home)
            .scan("")
            .into_iter()
            .next()
            .expect("binding");
        assert_eq!(updated.text("agent_system_id"), new);
        assert_eq!(updated.text("host_id"), old.host_id);
        assert_eq!(
            updated.text("workspace_binding"),
            "1ca93fb661cba2d5a7e8cccfc261e72411b641880e5b4cd90412966cc5cb3fe4"
        );
        let body = String::from_utf8(seen.lock().unwrap().clone()).expect("utf8");
        assert!(
            body.contains(&format!("\"host_id\":\"{}\"", old.host_id)),
            "{body}"
        );
        assert!(body.contains("\"old_client_proof_signature\""));
        assert!(body.contains("\"new_client_proof_signature\""));
        let _ = std::fs::remove_dir_all(&root);
    }
}
