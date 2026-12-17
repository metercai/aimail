//! Client-key authenticated member leave.
//!
//! The Gateway removes the membership row; locally the address binding is kept (DID, anchor and mail
//! stay) but its `agent_system_id` is cleared so the host no longer groups it into the client pull.

use std::path::Path;

use aimail_store::binding::BindingFile;
use aimail_store::client;
use serde_json::{json, Value};

use aimail_transport::http::HttpConfig;

/// Parameters for one member leave.
#[derive(Debug, Clone)]
pub struct ClientLeaveRequest<'a> {
    pub gateway_url: &'a str,
    pub home: &'a Path,
    pub selector: &'a str,
    pub address: &'a str,
    pub system_id: &'a str,
    pub timeout_ms: u64,
}

fn failure(code: &str, error: &str, detail: Option<String>) -> Value {
    json!({
        "success": false,
        "error": error,
        "code": code,
        "detail": detail,
    })
}

/// Remove one address from the client and clear its local grouping.
#[must_use]
pub fn leave_client_member(request: &ClientLeaveRequest<'_>) -> Value {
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
    let address = request.address.trim().to_lowercase();
    let system_id = request.system_id.trim().to_string();
    if !address.contains('@') || system_id.is_empty() {
        return failure(
            "invalid_request",
            "address and system_id are required",
            None,
        );
    }
    let rows = client::client_memberships(request.home, &old, request.gateway_url);
    if !rows
        .iter()
        .any(|(email, system)| email == &address && system == &system_id)
    {
        return failure(
            "member_not_found",
            "the address is not a local member of this client on the target gateway",
            None,
        );
    }
    let path = "/api/v1/aimail-client/leave";
    let body = serde_json::to_vec(&json!({
        "address": address,
        "system_id": system_id,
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
        return json!({
            "success": false,
            "error": reply
                .fields
                .get("error")
                .and_then(|value| value.as_str())
                .unwrap_or("client leave failed"),
            "detail": reply
                .error
                .clone()
                .or_else(|| reply.fields.get("detail").and_then(|value| value.as_str()).map(str::to_string)),
            "status": reply.status,
            "retryable": reply.status == 0,
        });
    }
    let want_gateway = request.gateway_url.trim_end_matches('/');
    for (_, mut document) in BindingFile::at(request.home).scan("") {
        if document.text("agent_system_id").trim() != old {
            continue;
        }
        if document.text("gateway_url").trim_end_matches('/') != want_gateway
            || document.text("email").trim().to_lowercase() != address
            || document.text("system_id").trim() != system_id
        {
            continue;
        }
        document.set("agent_system_id", Value::String(String::new()));
        if let Err(error) = BindingFile::at(request.home).write(&system_id, &address, &document) {
            return json!({
                "success": false,
                "error": "gateway leave succeeded but the local binding update failed",
                "code": "local_binding_update_failed",
                "detail": error.to_string(),
            });
        }
    }
    json!({
        "success": true,
        "status": "left",
        "aimail_client_id": old,
        "address": address,
        "system_id": system_id,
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
            let body = br#"{"status":"left"}"#;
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
    fn leave_clears_local_grouping_but_keeps_the_address_binding() {
        let home = std::env::temp_dir().join(format!(
            "aimail-leave-{}-{}",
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
                "did_mail": "did:key:mail",
                "did_api": "did:key:api",
            })
            .to_string()
            .as_bytes(),
        )
        .expect("doc");
        aimail_store::binding::BindingFile::at(&home)
            .write("sys1", "a@test.local", &doc)
            .expect("binding");
        let result = leave_client_member(&ClientLeaveRequest {
            gateway_url: &gateway_url,
            home: &home,
            selector: "selector",
            address: "a@test.local",
            system_id: "sys1",
            timeout_ms: 5_000,
        });
        server.join().expect("server");
        assert!(result["success"].as_bool().unwrap_or(false), "{result}");
        let (_, updated) = aimail_store::binding::BindingFile::at(&home)
            .scan("")
            .into_iter()
            .next()
            .expect("binding");
        assert_eq!(updated.text("agent_system_id"), "");
        assert_eq!(updated.text("did_mail"), "did:key:mail");
        assert_eq!(updated.text("did_api"), "did:key:api");
        let _ = std::fs::remove_dir_all(&home);
    }
}
