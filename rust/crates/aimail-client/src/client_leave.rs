//! Client-key authenticated member leave.
//!
//! The Gateway removes the membership row; locally the address binding is kept (DID, anchor and mail
//! stay) but its `host_did` is cleared so the host no longer groups it into the client pull.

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
    /// Host adapter profile home used to derive the stable HostID.
    pub host_home: &'a Path,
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
    let host = match aimail_store::host_runtime::identity_for_host_home(request.host_home) {
        Some(identity) => identity,
        None => {
            return failure(
                "host_identity_unavailable",
                "no open Host main runtime for this host home",
                None,
            )
        }
    };
    let host_id = host.host_id;
    let old = host.host_did;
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
        if document.text("host_did").trim() != old {
            continue;
        }
        if document.text("host_id").trim() != host_id {
            return failure(
                "client_host_mismatch",
                "the local member is not owned by this stable HostID",
                Some(document.text("host_id")),
            );
        }
        if document.text("gateway_url").trim_end_matches('/') != want_gateway
            || document.text("email").trim().to_lowercase() != address
            || document.text("system_id").trim() != system_id
        {
            continue;
        }
        document.set("host_did", Value::String(String::new()));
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
        "host_id": host_id,
        "address": address,
        "system_id": system_id,
    })
}

#[cfg(test)]
mod tests {
    #![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]
    const ROOT_DID: &str = "did:key:z6MktULudTtAsAhRegYPiZ6631RV3viv12qd4GQF8z1xB22S";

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
        let host_home = std::env::temp_dir().join(format!(
            "aimail-leave-profile-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&host_home).expect("profile");
        let roots_file = host_home.join("test-trust-roots.json");
        std::fs::write(&roots_file, format!(r#"["{}"]"#, ROOT_DID)).expect("roots");
        let context = aimail_store::host_runtime::initialize_main_with_trust_roots_file(
            &host_home,
            Some(&roots_file),
        )
        .expect("old");
        let old_host = aimail_store::host_runtime::identity_of(&context);
        let old = old_host.host_did;
        let (gateway_url, server) = one_shot_gateway();
        let doc = aimail_store::binding::BindingDoc::parse(
            serde_json::json!({
                "email": "a@test.local",
                "gateway_url": gateway_url,
                "system_id": "sys1",
                "host_did": old,
                "host_id": old_host.host_id,
                "workspace_path": "/work/a",
                "did_mail": "did:key:mail",
                "key_agreement_public_key": "BwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwc",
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
            host_home: &host_home,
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
        assert_eq!(updated.text("host_did"), "");
        assert_eq!(updated.text("host_id"), old_host.host_id);
        assert_eq!(updated.text("did_mail"), "did:key:mail");
        assert_eq!(
            updated.text("key_agreement_public_key"),
            "BwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwc"
        );
        let _ = std::fs::remove_dir_all(&home);
        let _ = std::fs::remove_dir_all(&host_home);
    }
}
