//! AIMail client protocol identities and proof preimages.
//!
//! The Host identity (stable HostID plus current HostDID and signing capability) is owned by
//! did-sdk's Host runtime. AIMail keeps the protocol-side alias used in wire fields: the bare
//! `did:key` multibase form of the current HostDID (`z6Mk...`). This module only normalizes that
//! alias and builds/signs the legacy client membership and address-release proofs; Host key
//! material and legacy `AIMAIL_HOME/hosts/<HostID>/` storage are not read or written here.

use std::path::Path;

use aimail_host::HostError;
use sha2::{Digest, Sha256};

use crate::host_runtime;

/// Canonical client ID: bare multibase did:key payload (`z6Mk...`). The `did:key:` method prefix
/// is the implicit default and is not stored or transmitted.
#[must_use]
pub fn normalize_client_id(input: &str) -> Option<String> {
    let trimmed = input.trim();
    if !aimail_ident::is_valid_client_ref(trimmed) {
        return None;
    }
    let bare = trimmed.strip_prefix("did:key:").unwrap_or(trimmed);
    Some(bare.to_string())
}

/// Whether an input names a HostDID/client id (bare or fully-qualified did:key spelling).
#[must_use]
pub fn is_client_id(input: &str) -> bool {
    normalize_client_id(input).is_some()
}

/// Member rows visible locally for one HostDID and gateway (`gateway_url` empty means all).
pub fn client_memberships(
    home: &Path,
    client_id: &str,
    gateway_url: &str,
) -> Vec<(String, String)> {
    let want_gateway = gateway_url.trim_end_matches('/');
    let mut rows = Vec::new();
    for (_, document) in crate::binding::BindingFile::at(home).scan("") {
        if document.text("host_did").trim() != client_id {
            continue;
        }
        let doc_gateway = document
            .text("gateway_url")
            .trim_end_matches('/')
            .to_string();
        if !want_gateway.is_empty() && doc_gateway != want_gateway {
            continue;
        }
        let email = document.text("email").trim().to_lowercase();
        let system_id = document.text("system_id").trim().to_string();
        if email.is_empty() || system_id.is_empty() {
            continue;
        }
        rows.push((email, system_id));
    }
    rows.sort();
    rows.dedup();
    rows
}

/// Canonical membership hash shared with the Gateway (`address|system_id` lines).
#[must_use]
pub fn membership_hash(rows: &[(String, String)]) -> String {
    let mut lines: Vec<String> = rows
        .iter()
        .map(|(address, system_id)| {
            format!("{}|{}", address.trim().to_lowercase(), system_id.trim())
        })
        .collect();
    lines.sort();
    if lines.is_empty() {
        return format!("{:x}", Sha256::digest(b""));
    }
    format!(
        "{:x}",
        Sha256::digest(format!("{}\n", lines.join("\n")).as_bytes())
    )
}

/// Canonical `AIMail-ClientJoin-v2` preimage (shared with the Gateway verifier).
#[allow(clippy::too_many_arguments)]
pub fn client_join_preimage(
    system_id: &str,
    client_id: &str,
    host_id: &str,
    email: &str,
    address_did: &str,
    code_hash: &str,
    workspace_binding: &str,
    nonce: &str,
    timestamp: i64,
) -> Result<Vec<u8>, HostError> {
    for (field, value) in [
        ("system_id", system_id),
        ("client_id", client_id),
        ("host_id", host_id),
        ("email", email),
        ("address_did", address_did),
        ("code_hash", code_hash),
        ("workspace_binding", workspace_binding),
        ("nonce", nonce),
    ] {
        if value.contains('\n') || value.contains('\r') {
            return Err(HostError::refused(format!("{field} must be a single line")));
        }
    }
    if !aimail_ident::is_valid_host_id(host_id.trim()) {
        return Err(HostError::refused("host_id is not a stable HostID"));
    }
    if !valid_workspace_binding(workspace_binding) {
        return Err(HostError::refused(
            "workspace_binding is not an AddressWorkspaceBinding-v1 digest",
        ));
    }
    let client_id = client_id.strip_prefix("did:key:").unwrap_or(client_id);
    Ok(format!(
        "AIMail-ClientJoin-v2\n{system_id}\n{client_id}\n{host_id}\n{}\n{address_did}\n{code_hash}\n{workspace_binding}\n{nonce}\n{timestamp}\n",
        email.trim().to_lowercase()
    )
    .into_bytes())
}

/// Sign a Client Join-v2 proof with the active HostDID for `host_id`.
#[allow(clippy::too_many_arguments)]
pub fn client_join_proof(
    host_id: &str,
    client_id: &str,
    system_id: &str,
    email: &str,
    address_did: &str,
    code_hash: &str,
    workspace_binding: &str,
    nonce: &str,
    timestamp: i64,
) -> Result<String, HostError> {
    let client_id = normalize_client_id(client_id)
        .ok_or_else(|| HostError::refused("client id is not a HostDID"))?;
    let preimage = client_join_preimage(
        system_id,
        &client_id,
        host_id,
        email,
        address_did,
        code_hash,
        workspace_binding,
        nonce,
        timestamp,
    )?;
    let signature = host_runtime::sign_host_payload(host_id, &client_id, &preimage)?;
    Ok(aimail_protocol::mail::base64url_encode(&signature))
}

/// Whether `value` is a 64-character lowercase hex workspace binding digest.
#[must_use]
pub fn valid_workspace_binding(value: &str) -> bool {
    aimail_ident::is_valid_workspace_binding(value.trim())
}

/// Canonical `AIMail-AddressRelease-v1` preimage.
#[allow(clippy::too_many_arguments)]
pub fn address_release_preimage(
    system_id: &str,
    client_id: &str,
    host_id: &str,
    email: &str,
    workspace_binding: &str,
    nonce: &str,
    timestamp: i64,
) -> Result<Vec<u8>, HostError> {
    for (field, value) in [
        ("system_id", system_id),
        ("client_id", client_id),
        ("host_id", host_id),
        ("email", email),
        ("workspace_binding", workspace_binding),
        ("nonce", nonce),
    ] {
        if value.contains('\n') || value.contains('\r') {
            return Err(HostError::refused(format!("{field} must be a single line")));
        }
    }
    if !aimail_ident::is_valid_host_id(host_id.trim()) {
        return Err(HostError::refused("host_id is not a stable HostID"));
    }
    if !valid_workspace_binding(workspace_binding) {
        return Err(HostError::refused(
            "workspace_binding is not an AddressWorkspaceBinding-v1 digest",
        ));
    }
    let client_id = client_id.strip_prefix("did:key:").unwrap_or(client_id);
    Ok(format!(
        "AIMail-AddressRelease-v1\n{system_id}\n{client_id}\n{host_id}\n{}\n{workspace_binding}\n{nonce}\n{timestamp}\n",
        email.trim().to_lowercase()
    )
    .into_bytes())
}

/// Sign an Address Release proof with the active HostDID for `host_id`.
#[allow(clippy::too_many_arguments)]
pub fn address_release_proof(
    host_id: &str,
    client_id: &str,
    system_id: &str,
    email: &str,
    workspace_binding: &str,
    nonce: &str,
    timestamp: i64,
) -> Result<String, HostError> {
    let client_id = normalize_client_id(client_id)
        .ok_or_else(|| HostError::refused("client id is not a HostDID"))?;
    let preimage = address_release_preimage(
        system_id,
        &client_id,
        host_id,
        email,
        workspace_binding,
        nonce,
        timestamp,
    )?;
    let signature = host_runtime::sign_host_payload(host_id, &client_id, &preimage)?;
    Ok(aimail_protocol::mail::base64url_encode(&signature))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

    use super::*;

    const HOST_ID: &str = "host_0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
    const BINDING: &str = "1ca93fb661cba2d5a7e8cccfc261e72411b641880e5b4cd90412966cc5cb3fe4";

    #[test]
    fn client_join_preimage_is_the_wire_format() {
        let preimage = client_join_preimage(
            "system-1",
            "did:key:client",
            HOST_ID,
            "Alice@Test.Local",
            "did:key:address",
            "codehash",
            BINDING,
            "nonce",
            100,
        )
        .expect("preimage");
        assert_eq!(
            String::from_utf8(preimage).unwrap(),
            format!(
                "AIMail-ClientJoin-v2\nsystem-1\nclient\n{HOST_ID}\nalice@test.local\ndid:key:address\ncodehash\n{BINDING}\nnonce\n100\n"
            )
        );
    }

    #[test]
    fn address_release_preimage_is_the_wire_format() {
        let preimage = address_release_preimage(
            "sys1",
            "did:key:client",
            HOST_ID,
            "Alice@Test.Local",
            BINDING,
            "nonce",
            100,
        )
        .expect("preimage");
        assert_eq!(
            String::from_utf8(preimage).unwrap(),
            format!(
                "AIMail-AddressRelease-v1\nsys1\nclient\n{HOST_ID}\nalice@test.local\n{BINDING}\nnonce\n100\n"
            )
        );
    }

    #[test]
    fn membership_hash_is_the_gateway_order() {
        let rows = vec![
            ("b@test.local".to_string(), "sys2".to_string()),
            ("a@test.local".to_string(), "sys1".to_string()),
        ];
        let expected = format!(
            "{:x}",
            Sha256::digest(b"a@test.local|sys1\nb@test.local|sys2\n")
        );
        assert_eq!(membership_hash(&rows), expected);
    }

    #[test]
    fn malformed_proof_inputs_are_refused() {
        assert!(client_join_preimage(
            "system-1",
            "did:key:client",
            HOST_ID,
            "a@test.local",
            "did:key:address",
            "codehash",
            BINDING,
            "non\nce",
            100,
        )
        .is_err());
        assert!(address_release_preimage(
            "sys1",
            "did:key:client",
            HOST_ID,
            "a@test.local",
            BINDING,
            "nonce",
            100,
        )
        .is_ok());
        assert!(address_release_preimage(
            "sys1",
            "did:key:client",
            "host_bad",
            "a@test.local",
            BINDING,
            "nonce",
            100
        )
        .is_err());
    }
}
