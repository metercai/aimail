//! Client Rebind: rotate the client key and move memberships without touching address DIDs.
//!
//! Single-system clients use the old/new key proofs. Multi-system clients require platform
//! approval and are intentionally not run from the host SDK (the host has no platform admin key).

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
    /// Host-local selector (same one passed to client identity); empty means current.
    pub selector: &'a str,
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

/// Perform a single-system Client Rebind.
#[must_use]
pub fn rebind_client(request: &ClientRebindRequest<'_>) -> Value {
    let old = match client::current_client_identity_for(request.home, request.selector) {
        Some((id, _)) => id,
        None => {
            return failure(
                "client_key_unavailable",
                "no existing client key for selector",
                None,
            )
        }
    };
    let rows = client::client_memberships(request.home, &old, request.gateway_url);
    if rows.is_empty() {
        return failure(
            "client_unbound",
            "this client has no local members on the target gateway",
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
    // A selector can only point at one client ID. Refuse a partial rebind if the same old client
    // is still used on another gateway: switching the local selector would break that gateway.
    let want_gateway = request.gateway_url.trim_end_matches('/');
    for (_, document) in BindingFile::at(request.home).scan("") {
        if document.text("agent_system_id").trim() != old {
            continue;
        }
        let doc_gateway = document
            .text("gateway_url")
            .trim_end_matches('/')
            .to_string();
        if !doc_gateway.is_empty() && doc_gateway != want_gateway {
            return failure(
                "client_rebind_multi_gateway_unsupported",
                "this client has members on another gateway; rebind cannot switch the local selector safely",
                Some(doc_gateway),
            );
        }
    }
    let membership = client::membership_hash(&rows);
    let (new, _) = match client::create_client_identity(request.home) {
        Ok(value) => value,
        Err(error) => {
            return failure(
                "client_key_unavailable",
                "new client key generation failed",
                Some(error.detail),
            )
        }
    };
    let nonce = match aimail_protocol::httpsig::fresh_nonce() {
        Some(value) => value,
        None => {
            client::remove_client_identity(request.home, &new);
            return failure(
                "client_rebind_failed",
                "client rebind nonce generation failed",
                None,
            );
        }
    };
    let timestamp = wall_clock_ms();
    let old_proof = match client::client_rebind_proof(
        request.home,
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
            client::remove_client_identity(request.home, &new);
            return failure(
                "client_key_unavailable",
                "old client rebind proof failed",
                Some(error.detail),
            );
        }
    };
    let new_proof = match client::client_rebind_proof(
        request.home,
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
            client::remove_client_identity(request.home, &new);
            return failure(
                "client_key_unavailable",
                "new client rebind proof failed",
                Some(error.detail),
            );
        }
    };
    let path = "/api/v1/aimail-client/rebind";
    let body = serde_json::to_vec(&json!({
        "old_client_id": old,
        "new_client_id": new,
        "system_ids": systems,
        "membership_hash": membership,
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
        client::remove_client_identity(request.home, &new);
        return json!({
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
    }
    // Gateway membership now points at the new client. Move the local bindings and selector in
    // the same operation so the next pull signs with the key the Gateway just authorized.
    for (_, mut document) in BindingFile::at(request.home).scan("") {
        if document.text("agent_system_id").trim() != old {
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
            });
        }
    }
    if let Err(error) = client::activate_client_identity(request.home, request.selector, &new) {
        return json!({
            "success": false,
            "error": "gateway rebind succeeded but the local selector update failed",
            "code": "local_binding_update_failed",
            "detail": error.detail,
        });
    }
    json!({
        "success": true,
        "status": "rebound",
        "old_client_id": old,
        "new_client_id": new,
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

    fn one_shot_gateway() -> (String, std::thread::JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").expect("listener");
        let address = listener.local_addr().expect("addr");
        let handle = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().expect("accept");
            let mut buffer = [0u8; 65536];
            let _ = stream.read(&mut buffer);
            let body = br#"{"status":"rebound"}"#;
            let response = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                String::from_utf8_lossy(body)
            );
            let _ = stream.write_all(response.as_bytes());
            let _ = stream.flush();
        });
        (format!("http://{address}"), handle)
    }

    #[test]
    fn rebind_moves_local_binding_and_selector_to_the_new_key() {
        let home = std::env::temp_dir().join(format!(
            "aimail-rebind-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let (old, _) = client::ensure_client_identity_for(&home, "selector").expect("old");
        let (gateway_url, server) = one_shot_gateway();
        let doc = aimail_store::binding::BindingDoc::parse(
            serde_json::json!({
                "email": "a@test.local",
                "gateway_url": gateway_url,
                "system_id": "sys1",
                "agent_system_id": old,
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
            selector: "selector",
            timeout_ms: 5_000,
        });
        server.join().expect("server");
        assert!(result["success"].as_bool().unwrap_or(false), "{result}");
        let new = result["new_client_id"].as_str().expect("new id");
        assert_ne!(new, old);
        let (selected, _) =
            client::current_client_identity_for(&home, "selector").expect("new key");
        assert_eq!(selected, new);
        let (_, updated) = aimail_store::binding::BindingFile::at(&home)
            .scan("")
            .into_iter()
            .next()
            .expect("binding");
        assert_eq!(updated.text("agent_system_id"), new);
        let _ = std::fs::remove_dir_all(&home);
    }
}
