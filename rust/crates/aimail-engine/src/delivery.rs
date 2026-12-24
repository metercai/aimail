//! The inbound verifier the transport calls before a host sees a mail.
//!
//! `verify` stays pure; this module owns the two things it must not: fetching the anchor and
//! writing the rejection copy. A rejected delivery is acked by the service (N33) and never reaches
//! the host or the index.

use std::cell::Cell;
use std::path::PathBuf;
use std::sync::Arc;

use aimail_protocol::mail::{
    anchor_id_from_vc, base64url_decode, base64url_encode, content_v1_hash, issuer_from_vc,
    parse_header, render_header, signing_preimage, ContentProjection, DidSignature, SigningObject,
};
use aimail_protocol::recipient_hash;
use aimail_protocol::sealed::{open_sealed_message, OpenSealedRequest, SealedEnvelope};
use aimail_protocol::url::{encode_path_segment, encode_query_value};
use aimail_store::binding::BindingFile;
use aimail_store::keystore::FileKeystore;
use aimail_store::AimailDid;
use aimail_store::Store;
use aimail_transport::attestation::effective_attestation_trust_root;
use aimail_transport::blocking;
use aimail_transport::broker::HostHttp;
use aimail_transport::http::HttpConfig;
use aimail_transport::service::{
    signed_headers_for_home, DeliveryVerifier, Envelope, VerifyDrop, VerifyReport,
};
use aimail_types::{KeyPurpose, Reason, Verdict, VerdictPolicy};

use crate::verify::{verify, AnchorAnswer, AttachmentEvidence, VerifyInput};

/// HTTP anchor lookup + local rejection copy.
pub struct HttpDidVerifier {
    base_url: String,
    identity: String,
    anchor: String,
    allowed_sources: Vec<String>,
    timeout_ms: u64,
    home: PathBuf,
    system_id: String,
    policy: VerdictPolicy,
    attestation_trust_root: Option<String>,
    anchor_source_trust_roots: std::collections::BTreeMap<String, String>,
    /// Optional host transport (H-07 broker). When set, every verifier HTTP leg — anchor fetch
    /// (primary and cross-gateway sources), sender-key lookup and the sealed-failure receipt —
    /// goes through this seam instead of the kernel's own client. `None` keeps the existing
    /// socket behavior byte-for-byte.
    host: Option<Arc<dyn HostHttp>>,
}

impl HttpDidVerifier {
    /// Build a verifier for one address/profile.
    ///
    /// Uses the effective chain-owner attestation root: `AIMAIL_ATTESTATION_TRUST_ROOT` when set
    /// and non-empty, otherwise the compiled default.
    #[must_use]
    pub fn new(
        base_url: impl Into<String>,
        timeout_ms: u64,
        home: impl Into<PathBuf>,
        system_id: impl Into<String>,
    ) -> Self {
        Self {
            base_url: base_url.into(),
            identity: String::new(),
            anchor: String::new(),
            allowed_sources: Vec::new(),
            timeout_ms,
            home: home.into(),
            system_id: system_id.into(),
            policy: VerdictPolicy::Enforce,
            attestation_trust_root: Some(effective_attestation_trust_root(None)),
            anchor_source_trust_roots: std::collections::BTreeMap::new(),
            host: None,
        }
    }

    /// Build from the service's own config (the bindings call this).
    ///
    /// An explicit `attestation_trust_root` wins; absent/empty falls back to the environment
    /// override or the compiled chain-owner root.
    #[must_use]
    pub fn from_service_config(config: &aimail_transport::service::ServiceConfig) -> Self {
        let mut verifier = Self::new(
            config.base_url.clone(),
            1_500,
            config.home.clone().unwrap_or_default(),
            config.system_id.clone(),
        );
        verifier.identity = config.identity.clone();
        verifier.anchor = config.anchor.clone();
        verifier.allowed_sources = config.anchor_sources.clone();
        verifier.policy = config.verdict_policy;
        verifier.attestation_trust_root = Some(effective_attestation_trust_root(
            config.attestation_trust_root.as_deref(),
        ));
        verifier.anchor_source_trust_roots = config.anchor_source_trust_roots.clone();
        verifier
    }

    /// Route this verifier's HTTP legs through a host transport (H-07 scheme A).
    ///
    /// Additive and optional: without a host the verifier uses the kernel's own client exactly as
    /// before. With one, the anchor fetch (primary and `anchor_sources`), the sender-key lookup
    /// (`sender_is_sendable`) and the sealed-failure receipt POST all become single host requests
    /// with the same signed headers and status handling.
    #[must_use]
    pub fn with_host(mut self, host: Arc<dyn HostHttp>) -> Self {
        self.host = Some(host);
        self
    }

    /// The setter form of [`Self::with_host`].
    pub fn set_host(&mut self, host: Arc<dyn HostHttp>) {
        self.host = Some(host);
    }

    /// One verifier HTTP leg: the host when installed, the kernel client otherwise. The caller
    /// supplies the already-signed headers; both paths add the same client id/accept/content-type
    /// headers and share the same URL joining.
    fn request(
        &self,
        base_url: &str,
        method: &str,
        path: &str,
        body: Option<&[u8]>,
        headers: &[(String, String)],
    ) -> aimail_transport::http::Reply {
        match &self.host {
            Some(host) => {
                let request = aimail_transport::broker::host_request(
                    base_url,
                    method,
                    path,
                    body,
                    headers,
                    self.timeout_ms,
                );
                aimail_transport::broker::reply_from_host(host.exchange(&request))
            }
            None => blocking::request(
                HttpConfig::new(base_url.to_string()).with_timeout_ms(self.timeout_ms),
                method,
                path,
                body,
                headers,
            ),
        }
    }

    /// The address leaf for one mailbox, resolving by email when the group config did not pin a
    /// system id (multi-address pull groups deliberately run with `system_id == ""`).
    fn leaf_for(&self, email: &str) -> Option<PathBuf> {
        let wanted = email.trim().to_ascii_lowercase();
        if self.system_id.is_empty() {
            return BindingFile::at(&self.home)
                .scan("")
                .into_iter()
                .find(|(_, doc)| doc.email() == wanted)
                .and_then(|(path, _)| path.parent().map(std::path::Path::to_path_buf));
        }
        Some(BindingFile::at(&self.home).address_dir(&self.system_id, &wanted))
    }

    fn binding_doc_for(&self, email: &str) -> Option<aimail_store::binding::BindingDoc> {
        let wanted = email.trim().to_ascii_lowercase();
        if self.system_id.is_empty() {
            return aimail_store::binding::BindingFile::at(&self.home)
                .scan("")
                .into_iter()
                .find(|(_, doc)| doc.email() == wanted)
                .map(|(_, doc)| doc);
        }
        aimail_store::binding::BindingFile::at(&self.home)
            .read(&self.system_id, &wanted)
            .ok()
            .flatten()
    }

    fn effective_policy(&self, envelope: &Envelope) -> VerdictPolicy {
        let Some(doc) = self.binding_doc_for(&envelope.delivery_email) else {
            return self.policy;
        };
        let Some(trust) = doc.fields().get("trust") else {
            return self.policy;
        };
        if let Some(policy) = trust.get("policy").and_then(parse_policy) {
            return policy;
        }
        if let Some(domain) = envelope
            .delivery_email
            .rsplit_once('@')
            .map(|(_, domain)| domain.to_ascii_lowercase())
        {
            if let Some(domains) = trust.get("domains").and_then(|value| value.as_object()) {
                if let Some(policy) = domains
                    .iter()
                    .find(|(key, _)| key.eq_ignore_ascii_case(&domain))
                    .and_then(|(_, value)| parse_policy(value))
                {
                    return policy;
                }
            }
        }
        self.policy
    }

    fn anchor(&self, base_url: &str, with_auth: bool, anchor_id: &str) -> AnchorAnswer {
        let anchor_id = anchor_id.trim();
        if anchor_id.is_empty() {
            return AnchorAnswer::NotFound;
        }
        let trust_root = if with_auth {
            self.attestation_trust_root.clone()
        } else {
            self.anchor_source_trust_roots
                .get(base_url.trim_end_matches('/'))
                .cloned()
        };
        // A plain anchor fetch is not evidence: without a pinned attestation signer the gateway
        // could invent the ISG/EmailBinding record that we are about to trust. Refuse to read a
        // plain record instead of silently accepting "the gateway said so".
        let Some(trust_root) = trust_root else {
            return AnchorAnswer::Unavailable;
        };
        let mut nonce = [0u8; 32];
        if getrandom::fill(&mut nonce).is_err() {
            return AnchorAnswer::Unavailable;
        }
        let nonce = aimail_protocol::mail::base64url_encode(&nonce);
        let path = anchor_lookup_path(anchor_id, &nonce);
        let headers = if with_auth {
            aimail_transport::service::signed_headers_for(
                base_url,
                &self.identity,
                &self.anchor,
                "GET",
                &path,
                b"",
            )
        } else {
            Vec::new()
        };
        let reply = self.request(base_url, "GET", &path, None, &headers);
        match reply.status {
            200 => {
                let value = serde_json::Value::Object(reply.fields);
                let attested: aimail_types::AttestedAnchor = match serde_json::from_value(value) {
                    Ok(value) => value,
                    Err(_) => return AnchorAnswer::NotFound,
                };
                match aimail_protocol::anchor::verify_attested_anchor(
                    &attested,
                    anchor_id,
                    &nonce,
                    &trust_root,
                ) {
                    Ok(record) => AnchorAnswer::Found(record),
                    Err(_) => AnchorAnswer::NotFound,
                }
            }
            404 => AnchorAnswer::NotFound,
            _ => AnchorAnswer::Unavailable,
        }
    }

    fn write_rejection(&self, envelope: &Envelope, reason: Reason, verdict: Verdict) -> String {
        let Some(leaf) = self.leaf_for(&envelope.delivery_email) else {
            return "rejection copy failed: no local binding for the address".to_string();
        };
        let body = serde_json::json!({
            "message_id": envelope.message_id,
            "delivery_id": envelope.delivery_id,
            "email": envelope.delivery_email,
            "verdict": verdict_token(verdict),
            "reason": reason.as_str(),
            "payload": envelope.payload,
        });
        let bytes = serde_json::to_vec_pretty(&body).unwrap_or_default();
        match Store::at(&leaf).write_rejected(&envelope.message_id, &bytes) {
            Ok(path) => format!("did rejected copy {}", path.display()),
            Err(error) => format!("rejection copy failed: {error}"),
        }
    }
}

impl HttpDidVerifier {
    fn record_gateway_status(&self, envelope: &Envelope, result: &str, integrity: Option<&str>) {
        let email = envelope.delivery_email.to_ascii_lowercase();
        let Some(leaf) = BindingFile::at(&self.home)
            .scan("")
            .into_iter()
            .find(|(_, doc)| doc.email() == email)
            .and_then(|(path, _)| path.parent().map(std::path::Path::to_path_buf))
        else {
            return;
        };
        let path = leaf.join("did").join("gateway.json");
        let mut status: serde_json::Value = std::fs::read_to_string(&path)
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_else(
                || serde_json::json!({"mode": "unknown", "recipient_binding": "unknown"}),
            );
        status["last_result"] = serde_json::Value::String(result.to_string());
        status["last_integrity"] = integrity
            .map(|value| serde_json::Value::String(value.to_string()))
            .unwrap_or(serde_json::Value::Null);
        let _ = std::fs::write(&path, serde_json::to_vec(&status).unwrap_or_default());
    }

    fn record_sealed_status(
        &self,
        envelope: &Envelope,
        level: Option<&str>,
        failure: Option<&str>,
    ) {
        let email = envelope.delivery_email.to_ascii_lowercase();
        let Some(leaf) = BindingFile::at(&self.home)
            .scan("")
            .into_iter()
            .find(|(_, doc)| doc.email() == email)
            .and_then(|(path, _)| path.parent().map(std::path::Path::to_path_buf))
        else {
            return;
        };
        let path = leaf.join("did").join("slots.json");
        let mut status: serde_json::Value = std::fs::read_to_string(&path)
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_else(|| {
                serde_json::json!({
                    "last_seen_level": null,
                    "last_decrypt_at": null,
                    "failures_by_reason": {}
                })
            });
        if let Some(level) = level {
            status["last_seen_level"] = serde_json::Value::String(level.to_string());
        }
        if let Some(reason) = failure {
            let failures = status
                .get_mut("failures_by_reason")
                .and_then(serde_json::Value::as_object_mut);
            if let Some(failures) = failures {
                let count = failures
                    .get(reason)
                    .and_then(serde_json::Value::as_u64)
                    .unwrap_or(0)
                    + 1;
                failures.insert(reason.to_string(), serde_json::json!(count));
            }
        } else {
            status["last_decrypt_at"] = serde_json::json!(unix_now());
        }
        let _ = std::fs::write(&path, serde_json::to_vec(&status).unwrap_or_default());
    }

    fn receipt_marker(payload: &serde_json::Value) -> bool {
        payload
            .get("headers")
            .and_then(serde_json::Value::as_object)
            .is_some_and(|headers| {
                headers.iter().any(|(key, value)| {
                    key.eq_ignore_ascii_case("X-Aimail-Receipt")
                        && value.as_str().is_some_and(|value| !value.trim().is_empty())
                })
            })
    }

    fn receipt_allowed(&self, local: &str, from: &str, message_id: &str) -> bool {
        let path = self.home.join("receipts.json");
        let now = unix_now();
        let mut state: serde_json::Value = std::fs::read_to_string(&path)
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_else(|| serde_json::json!({"seen": {}, "hourly": {}}));
        let Some(object) = state.as_object_mut() else {
            return false;
        };
        let mut seen = object
            .remove("seen")
            .unwrap_or_else(|| serde_json::json!({}));
        let mut hourly = object
            .remove("hourly")
            .unwrap_or_else(|| serde_json::json!({}));
        let (Some(seen), Some(hourly)) = (seen.as_object_mut(), hourly.as_object_mut()) else {
            return false;
        };
        let key = format!("{local}|{from}|{message_id}");
        if seen.contains_key(&key) {
            return false;
        }
        let from_key = format!("{local}|{from}");
        let mut stamps: Vec<i64> = hourly
            .get(&from_key)
            .and_then(serde_json::Value::as_array)
            .map(|items| items.iter().filter_map(serde_json::Value::as_i64).collect())
            .unwrap_or_default();
        stamps.retain(|stamp| now - *stamp < 3600);
        if stamps.len() >= 10 {
            return false;
        }
        stamps.push(now);
        hourly.insert(from_key, serde_json::json!(stamps));
        seen.insert(key, serde_json::json!(now));
        object.insert("seen".to_string(), serde_json::Value::Object(seen.clone()));
        object.insert(
            "hourly".to_string(),
            serde_json::Value::Object(hourly.clone()),
        );
        let _ = std::fs::write(&path, serde_json::to_vec(&state).unwrap_or_default());
        true
    }

    fn sender_is_sendable(&self, from: &str) -> bool {
        if !from.contains('@') || self.base_url.is_empty() {
            return false;
        }
        let Some(nonce) = aimail_protocol::httpsig::fresh_nonce() else {
            return false;
        };
        let path = aimail_protocol::recipient_keys::email_binding_lookup_path(from, &nonce);
        let reply = self.request(&self.base_url, "GET", &path, None, &[]);
        reply.status == 200
    }

    fn send_sealed_failure_receipt(&self, envelope: &Envelope, reason: &str) {
        if self.home.as_os_str().is_empty() || Self::receipt_marker(&envelope.payload) {
            return;
        }
        let from = envelope
            .payload
            .get("from")
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default()
            .trim()
            .to_ascii_lowercase();
        let local = envelope.delivery_email.to_ascii_lowercase();
        if from.is_empty() || !from.contains('@') || from == local {
            return;
        }
        if !self.sender_is_sendable(&from) {
            return;
        }
        let leaf = BindingFile::at(&self.home)
            .scan("")
            .into_iter()
            .find(|(_, doc)| doc.email() == local)
            .and_then(|(path, _)| path.parent().map(std::path::Path::to_path_buf));
        let Some(leaf) = leaf else { return };
        let Ok(Some(binding)) = Store::at(&leaf).read_binding() else {
            return;
        };
        let Some(did) = binding.did_mail.clone() else {
            return;
        };
        let Some(anchor_id) = binding
            .extra
            .get("did_anchor_id")
            .and_then(serde_json::Value::as_str)
            .map(str::to_string)
        else {
            return;
        };
        let keystore = FileKeystore::new(&leaf);
        let Some(key) = keystore
            .store()
            .primary(KeyPurpose::MailSigning)
            .ok()
            .flatten()
        else {
            return;
        };
        let Ok(signer) = AimailDid::for_address(&leaf, &did, &key, Some("mail-signing".into()))
        else {
            return;
        };
        aimail_transport::credential_status::install_gateway_status_resolver(
            &signer,
            &self.base_url,
            self.attestation_trust_root.as_deref(),
        );
        let message_id = envelope.message_id.trim().to_string();
        if !self.receipt_allowed(&local, &from, &message_id) {
            return;
        }
        let subject = "AIMail sealed message could not be opened";
        let body = format!(
            "A sealed message sent to {local} could not be opened by this client.\n\nOriginal message: {message_id}\nReason: {reason}\n\nThe sender can upgrade this client, resend as plain text, or use another recipient address. No original content is included in this receipt.\n"
        );
        let rh = recipient_hash([from.as_str()], std::iter::empty());
        let projection = ContentProjection {
            subject,
            body: &body,
            attachments: &[],
        };
        let Ok(bh) = content_v1_hash(&projection) else {
            return;
        };
        let t = unix_now();
        let object = SigningObject {
            did: &did,
            from: &local,
            t,
            vc: &format!("chain:{anchor_id}"),
            bh: &bh,
            rh: &rh,
        };
        let Ok(preimage) = signing_preimage(&object) else {
            return;
        };
        let Ok(signature) = signer.sign(&preimage, "mail", "sealed failure receipt", None) else {
            return;
        };
        let header = match render_header(&DidSignature {
            v: 1,
            did,
            t,
            s: aimail_protocol::mail::base64url_encode(&signature),
            vc: format!("chain:{anchor_id}"),
            bh,
            rh,
            extra: std::collections::BTreeMap::new(),
        }) {
            Ok(header) => header,
            Err(_) => return,
        };
        let receipt = serde_json::json!({
            "to": from,
            "subject": subject,
            "markdown": body,
            "body_signed": body,
            "headers": {
                "DID-Signature": header,
                "X-Aimail-Receipt": "sealed-failure",
            }
        });
        let Ok(bytes) = serde_json::to_vec(&receipt) else {
            return;
        };
        let headers = signed_headers_for_home(
            &self.base_url,
            &local,
            "",
            Some(&self.home),
            "POST",
            "/api/v1/send",
            &bytes,
        );
        let _ = self.request(
            &self.base_url,
            "POST",
            "/api/v1/send",
            Some(&bytes),
            &headers,
        );
    }
}

impl DeliveryVerifier for HttpDidVerifier {
    fn open_sealed(&self, envelope: &mut Envelope) -> Option<String> {
        let level = envelope
            .payload
            .get("did")
            .and_then(|did| did.get("enc"))
            .and_then(|enc| enc.get("level"))
            .and_then(serde_json::Value::as_str)
            .map(str::to_string);
        let sealed_store = std::env::var("AIMAIL_STORE")
            .map(|value| value.eq_ignore_ascii_case("sealed"))
            .unwrap_or(false);
        if sealed_store {
            let body = envelope
                .payload
                .get("body")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default()
                .to_string();
            let bundles: Vec<String> = envelope
                .attachment_bytes
                .iter()
                .map(|bytes| bytes.as_deref().unwrap_or_default())
                .map(base64url_encode)
                .collect();
            if let Some(payload) = envelope.payload.as_object_mut() {
                payload.insert(
                    "sealed_storage".to_string(),
                    serde_json::json!({
                        "envelope": body,
                        "bundles_b64": bundles,
                        "level": level,
                    }),
                );
            }
        }
        let result = (|| -> Option<String> {
            let did = envelope.payload.get("did")?;
            did.get("enc")?;
            let recipient = envelope.delivery_email.to_ascii_lowercase();
            let from = envelope
                .payload
                .get("from")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default()
                .to_string();
            let subject = envelope
                .payload
                .get("subject")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default()
                .to_string();
            let outer_signature = did
                .get("signature")
                .and_then(serde_json::Value::as_str)
                .map(str::to_string)?;
            let body = envelope
                .payload
                .get("body")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default()
                .to_string();
            let to_raw = strings(did.get("rcpt_to_raw"));
            let cc_raw = strings(did.get("rcpt_cc_raw"));
            let rh = aimail_protocol::recipient_hash(
                to_raw.iter().map(String::as_str),
                cc_raw.iter().map(String::as_str),
            );
            let parsed = match SealedEnvelope::parse(body.as_bytes()) {
                Ok(value) => value,
                Err(_) => {
                    return Some(if body.trim_start().starts_with('{') {
                        "sealed_unsupported".to_string()
                    } else {
                        "downgrade".to_string()
                    });
                }
            };
            let slot = match parsed.slots.iter().find(|slot| slot.to == recipient) {
                Some(slot) => slot,
                None => return Some("kem_no_slot".to_string()),
            };
            let binding = match BindingFile::at(&self.home)
                .scan("")
                .into_iter()
                .find(|(_, doc)| doc.email() == recipient)
            {
                Some((path, _)) => path.parent().map(std::path::Path::to_path_buf),
                None => None,
            };
            let Some(leaf) = binding else {
                return Some("kem_no_key".to_string());
            };
            let binding = match Store::at(&leaf).read_binding() {
                Ok(Some(binding)) => binding,
                _ => return Some("kem_no_key".to_string()),
            };
            let expected_did = if binding
                .extra
                .get("did_anchor_id")
                .and_then(serde_json::Value::as_str)
                == Some(slot.kid.as_str())
            {
                binding.did_mail.clone()
            } else {
                binding
                    .extra
                    .get("did_mail_history")
                    .and_then(serde_json::Value::as_array)
                    .and_then(|history| {
                        history.iter().find(|entry| {
                            entry.get("anchor_id").and_then(serde_json::Value::as_str)
                                == Some(slot.kid.as_str())
                        })
                    })
                    .and_then(|entry| entry.get("did"))
                    .and_then(serde_json::Value::as_str)
                    .map(str::to_string)
            };
            let Some(expected_did) = expected_did else {
                return Some("kem_no_key".to_string());
            };
            let keystore = FileKeystore::new(&leaf);
            let key_ref = keystore
                .keys_with_purpose(KeyPurpose::MailSigning)
                .ok()?
                .into_iter()
                .find(|key| keystore.key_did(key).ok().as_deref() == Some(expected_did.as_str()));
            let Some(key_ref) = key_ref else {
                return Some("kem_no_key".to_string());
            };
            let recipient_public =
                match aimail_store::address_key_agreement_public_key(&leaf, &key_ref) {
                    Ok(public) => public,
                    Err(_) => return Some("kem_no_key".to_string()),
                };
            let Some(ephemeral) =
                base64url_decode(&slot.epk).and_then(|bytes| <[u8; 32]>::try_from(bytes).ok())
            else {
                return Some("kem_no_key".to_string());
            };
            let shared =
                match aimail_store::address_key_agreement_agree(&leaf, &key_ref, &ephemeral) {
                    Ok(shared) => shared,
                    Err(_) => return Some("kem_no_key".to_string()),
                };
            let mut bundles = Vec::with_capacity(envelope.attachment_bytes.len());
            for bytes in &envelope.attachment_bytes {
                match bytes {
                    Some(bytes) => bundles.push(bytes.clone()),
                    None => return Some("attachment_fetch_failed".to_string()),
                }
            }
            let opened = match open_sealed_message(&OpenSealedRequest {
                subject: &subject,
                envelope_bytes: body.as_bytes(),
                bundles: &bundles,
                recipient: &recipient,
                recipient_shared_secret: &shared,
                recipient_public_key: &recipient_public,
                recipient_kid: &slot.kid,
                outer_signature: &outer_signature,
                from: &from,
                rh: &rh,
            }) {
                Ok(value) => value,
                Err(_) => return Some("sealed_unsupported".to_string()),
            };
            if opened.attachments.len() != envelope.attachment_bytes.len() {
                return Some("sealed_unsupported".to_string());
            }
            if let Some(payload) = envelope.payload.as_object_mut() {
                if let Some(body) = payload.get_mut("body") {
                    *body = serde_json::Value::String(opened.body.clone());
                }
                if let Some(did) = payload
                    .get_mut("did")
                    .and_then(serde_json::Value::as_object_mut)
                {
                    did.insert(
                        "signature".to_string(),
                        serde_json::Value::String(opened.inner_sig.clone()),
                    );
                    did.insert(
                        "body_signed".to_string(),
                        serde_json::Value::String(opened.body.clone()),
                    );
                    did.remove("enc");
                }
            }
            // Keep the verified plaintext in memory until the service has decided to commit it.
            // No system-wide temp file, no sender-controlled file name, no unmanaged lifetime.
            envelope.attachment_bytes = opened
                .attachments
                .iter()
                .map(|(_, bytes)| Some(bytes.clone()))
                .collect();
            envelope.attachments.clear();
            envelope.attachments_md.clear();
            None
        })();
        if level.is_some() {
            self.record_sealed_status(envelope, level.as_deref(), result.as_deref());
        }
        if let Some(reason) = result.as_deref() {
            self.send_sealed_failure_receipt(envelope, reason);
        }
        result
    }

    fn verify(&self, envelope: &Envelope) -> VerifyReport {
        let policy = self.effective_policy(envelope);
        if policy == VerdictPolicy::Off {
            return VerifyReport {
                drop: None,
                audit: vec![format!(
                    "did verify {} skipped policy=off",
                    envelope.message_id
                )],
                verdict: Some("off".to_string()),
                reason: None,
                signed_body: None,
            };
        }
        let Some(did) = envelope.payload.get("did") else {
            return VerifyReport {
                drop: None,
                audit: vec![format!("did verify {} absent", envelope.message_id)],
                verdict: Some("absent".to_string()),
                reason: Some("did_absent".to_string()),
                signed_body: None,
            };
        };
        let signature = did.get("signature").and_then(|value| value.as_str());
        let body_signed = did.get("body_signed").and_then(|value| value.as_str());
        let from = envelope
            .payload
            .get("from")
            .and_then(|value| value.as_str())
            .unwrap_or_default();
        let to = strings(did.get("rcpt_to_raw"));
        let cc = strings(did.get("rcpt_cc_raw"));
        let gateway_time = did.get("gateway_time").and_then(|value| value.as_i64());
        let gateway_results = did.get("results").and_then(|value| value.as_str());
        let required_pin_missing =
            policy == VerdictPolicy::Enforce && self.attestation_trust_root.is_none();

        let names = did
            .get("attachments")
            .and_then(|value| value.as_array())
            .map(|items| {
                items
                    .iter()
                    .filter_map(|item| item.get("filename").and_then(|value| value.as_str()))
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        let owned = envelope.attachment_bytes.clone();
        let attachments = names
            .iter()
            .enumerate()
            .map(|(index, name)| AttachmentEvidence {
                name,
                bytes: owned.get(index).and_then(|bytes| bytes.as_deref()),
            })
            .collect::<Vec<_>>();

        let vc = signature
            .and_then(|text| parse_header(text).ok())
            .map(|parsed| parsed.vc)
            .unwrap_or_default();
        let (anchor_base, anchor_auth) = issuer_from_vc(&vc)
            .filter(|issuer| {
                self.allowed_sources
                    .iter()
                    .any(|source| source.trim_end_matches('/') == issuer.trim_end_matches('/'))
            })
            .map_or((self.base_url.clone(), true), |issuer| {
                (issuer.to_string(), false)
            });
        let anchor_seen = Cell::new("not_called");
        let signature_text = signature.map(str::to_string);
        let body_bytes = body_signed.map(str::to_string);
        let input = VerifyInput {
            signature: signature_text.as_deref(),
            subject: envelope
                .payload
                .get("subject")
                .and_then(|value| value.as_str())
                .unwrap_or_default(),
            body_signed: body_bytes.as_deref().map(str::as_bytes),
            from,
            rcpt_to_raw: &to,
            rcpt_cc_raw: &cc,
            attachments: &attachments,
            gateway_time,
            now: unix_now(),
            gateway_results,
        };
        let outcome = verify(&input, &|anchor_id| {
            let answer = self.anchor(&anchor_base, anchor_auth, anchor_id);
            anchor_seen.set(match &answer {
                AnchorAnswer::Found(_) => "found",
                AnchorAnswer::NotFound => "not_found",
                AnchorAnswer::Unavailable => "unavailable",
            });
            answer
        });

        let anchor_id = signature
            .and_then(|text| parse_header(text).ok())
            .and_then(|parsed: DidSignature| anchor_id_from_vc(&parsed.vc).map(str::to_string))
            .unwrap_or_default();
        let verdict = verdict_token(outcome.verdict);
        let integrity_text = outcome.facts.gateway_integrity.map(|claim| match claim {
            aimail_transport::IntegrityClaim::Pass => "pass",
            aimail_transport::IntegrityClaim::Fail => "fail",
            aimail_transport::IntegrityClaim::Delegated => "delegated",
        });
        self.record_gateway_status(envelope, verdict, integrity_text);
        let reason_text = outcome.reason.map(Reason::as_str).unwrap_or("accept");
        let mut audit = vec![format!(
            "did verify {} {} reason={} anchor={}",
            envelope.message_id,
            verdict,
            reason_text,
            anchor_seen.get()
        )];
        if anchor_seen.get() != "not_called" {
            audit.push(format!("anchor {} {}", anchor_id, anchor_seen.get()));
        }
        if outcome.facts.address_conflict {
            audit.push(format!(
                "address-conflict {} gateway={:?} local={} reason={} action=selfcheck",
                envelope.message_id, outcome.facts.gateway_address, verdict, reason_text
            ));
        }
        if let Some(integrity) = outcome.facts.gateway_integrity {
            audit.push(format!(
                "integrity-claim {} claim={:?} authoritative=false",
                envelope.message_id, integrity
            ));
        }
        if required_pin_missing && outcome.verdict != Verdict::Reject {
            let reason = outcome.reason.unwrap_or(Reason::ChainUnavailable);
            let copy = self.write_rejection(envelope, reason, outcome.verdict);
            audit.push(copy);
            return VerifyReport {
                drop: Some(VerifyDrop {
                    reason: reason.as_str().to_string(),
                    detail: "attestation trust root is not pinned".to_string(),
                    audit: Vec::new(),
                }),
                audit,
                verdict: Some(verdict.to_string()),
                reason: Some(reason.as_str().to_string()),
                signed_body: None,
            };
        }
        if outcome.verdict != Verdict::Reject || policy == VerdictPolicy::Record {
            let signed_body = if outcome.verdict == Verdict::Accept {
                body_signed.map(aimail_protocol::mail::normalize_body)
            } else {
                None
            };
            return VerifyReport {
                drop: None,
                audit,
                verdict: Some(verdict.to_string()),
                reason: Some(reason_text.to_string()),
                signed_body,
            };
        }
        let reason = outcome.reason.unwrap_or(Reason::SignatureInvalid);
        let copy = self.write_rejection(envelope, reason, outcome.verdict);
        audit.push(copy);
        VerifyReport {
            drop: Some(VerifyDrop {
                reason: reason.as_str().to_string(),
                detail: verdict.to_string(),
                audit: Vec::new(),
            }),
            audit,
            verdict: Some(verdict.to_string()),
            reason: Some(reason.as_str().to_string()),
            signed_body: None,
        }
    }
}

fn parse_policy(value: &serde_json::Value) -> Option<VerdictPolicy> {
    serde_json::from_value::<VerdictPolicy>(value.clone()).ok()
}

fn strings(value: Option<&serde_json::Value>) -> Vec<String> {
    value
        .and_then(|value| value.as_array())
        .map(|items| {
            items
                .iter()
                .filter_map(|item| item.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

fn unix_now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_secs() as i64)
        .unwrap_or_default()
}

fn verdict_token(verdict: Verdict) -> &'static str {
    match verdict {
        Verdict::Accept => "accept",
        Verdict::AcceptWarn => "accept_warn",
        Verdict::AcceptFlag => "accept_flag",
        Verdict::Reject => "reject",
        Verdict::Absent => "absent",
    }
}

/// The attested-anchor URL with the anchor id as one encoded path segment and the nonce encoded
/// as a query value.
fn anchor_lookup_path(anchor_id: &str, nonce: &str) -> String {
    format!(
        "/api/v1/did/anchor/{}?nonce={}",
        encode_path_segment(anchor_id),
        encode_query_value(nonce)
    )
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

    use super::*;
    use aimail_transport::service::{Envelope, ServiceConfig};

    static ATTESTATION_ENV_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    /// Save/restore `AIMAIL_ATTESTATION_TRUST_ROOT` for one test. Tests that change it hold
    /// [`ATTESTATION_ENV_LOCK`] so a sibling test cannot observe the temporary value.
    struct AttestationEnv {
        previous: Option<std::ffi::OsString>,
    }

    impl AttestationEnv {
        fn set(value: Option<&str>) -> Self {
            let key = aimail_transport::attestation::ATTESTATION_TRUST_ROOT_ENV;
            let previous = std::env::var_os(key);
            match value {
                Some(value) => std::env::set_var(key, value),
                None => std::env::remove_var(key),
            }
            Self { previous }
        }
    }

    impl Drop for AttestationEnv {
        fn drop(&mut self) {
            let key = aimail_transport::attestation::ATTESTATION_TRUST_ROOT_ENV;
            match self.previous.take() {
                Some(value) => std::env::set_var(key, value),
                None => std::env::remove_var(key),
            }
        }
    }

    fn lock_attestation_env() -> std::sync::MutexGuard<'static, ()> {
        ATTESTATION_ENV_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn envelope(signature: &str) -> Envelope {
        Envelope {
            delivery_id: 7,
            delivery_email: "alice@test.local".into(),
            payload: serde_json::json!({
                "from": "bob@test.local",
                "subject": "hi",
                "did": {
                    "signature": signature,
                    "body_signed": "body\n",
                    "rcpt_to_raw": ["alice@test.local"],
                    "rcpt_cc_raw": [],
                    "attachments": [],
                    "gateway_time": 1,
                },
            }),
            message_id: "m1@test.local".into(),
            address: "alice@test.local".into(),
            persona: String::new(),
            sys_name: String::new(),
            recipients_text: String::new(),
            ctx: std::collections::BTreeMap::new(),
            thread_id: String::new(),
            thread_summary: None,
            prompt: "whoami",
            role_prompt: String::new(),
            attachment_dir: None,
            attachments: Vec::new(),
            attachments_md: Vec::new(),
            attachment_bytes: Vec::new(),
        }
    }

    fn write_trust(home: &std::path::Path, trust: serde_json::Value) {
        let fields = serde_json::from_value::<serde_json::Map<String, serde_json::Value>>(
            serde_json::json!({"trust": trust}),
        )
        .unwrap();
        aimail_store::binding::BindingFile::at(home)
            .write(
                "sys1",
                "alice@test.local",
                &aimail_store::binding::BindingDoc::from_fields(fields),
            )
            .unwrap();
    }

    #[test]
    fn open_sealed_decrypts_the_recipient_body_and_swaps_inner_signature() {
        use aimail_host::Keystore as _;
        use aimail_types::Binding;

        let home = std::env::temp_dir().join(format!(
            "aimail-open-sealed-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let leaf = BindingFile::at(&home).address_dir("sys1", "alice@test.local");
        std::fs::create_dir_all(&leaf).unwrap();
        let keystore = FileKeystore::new(&leaf);
        let mail_key = keystore.generate(KeyPurpose::MailSigning).unwrap();
        let mail_did = keystore.key_did(&mail_key).unwrap();
        let recipient_public =
            aimail_store::address_key_agreement_public_key(&leaf, &mail_key).unwrap();
        let mut extra = aimail_types::JsonMap::new();
        extra.insert(
            "did_anchor_id".to_string(),
            serde_json::json!("anchor-self"),
        );
        let binding = Binding {
            email: "alice@test.local".into(),
            gateway_url: "http://gw.test".into(),
            domain: "test.local".into(),
            system_id: "sys1".into(),
            host_did: "z6MkgBP4vw43KWg2aFubmxLMWojscZguXcyXXPxcD4f8FXv1".to_string(),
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
            key_agreement_public_key: Some(aimail_protocol::mail::base64url_encode(
                &recipient_public,
            )),
            did_binding_id: None,
            host_id: None,
            workspace_binding: None,
            mapping_version: None,
            extra,
        };
        Store::at(&leaf).write_binding(&binding).unwrap();

        let sender_seed = [9u8; 32];
        let sender_public = did_sdk::crypto::ed25519::public_key_from_seed(&sender_seed);
        let sender_did = did_sdk::crypto::encode_did_key(&sender_public);
        let sender_seed_enc = [3u8; 32];
        let sender_secret_enc =
            *did_sdk::keyvault_core::crypto::x25519::derive_address_agreement_secret(
                &sender_seed_enc,
            )
            .unwrap();
        let sender_public_enc =
            did_sdk::keyvault_core::crypto::x25519::public_key(&sender_secret_enc);
        let sender_recipient = aimail_protocol::sealed::SealRecipient {
            address: "carol@test.local".into(),
            public_key: sender_public_enc,
            kid: "anchor-sender".into(),
        };
        let alice_recipient = aimail_protocol::sealed::SealRecipient {
            address: "alice@test.local".into(),
            public_key: recipient_public,
            kid: "anchor-self".into(),
        };
        let sign = |preimage: &[u8]| {
            Ok(did_sdk::crypto::ed25519::sign_with_seed(
                &sender_seed,
                preimage,
            ))
        };
        let message =
            aimail_protocol::sealed::seal_message(&aimail_protocol::sealed::SealRequest {
                level: aimail_types::SecurityLevel::Restricted,
                from: "carol@test.local",
                did: &sender_did,
                vc: "chain:sender",
                t: 1_700_000_000,
                to: &[alice_recipient],
                cc: &[],
                sender: &sender_recipient,
                subject: "budget",
                body: "hello",
                attachments: &[aimail_protocol::sealed::SealAttachmentInput {
                    name: "q3.pdf".into(),
                    plaintext: b"secret attachment".to_vec(),
                }],
                sign: &sign,
            })
            .unwrap();
        let mut envelope = envelope("placeholder");
        envelope.delivery_email = "alice@test.local".into();
        envelope.payload["subject"] = serde_json::json!("budget");
        envelope.payload["from"] = serde_json::json!("carol@test.local");
        envelope.payload["body"] =
            serde_json::json!(String::from_utf8(message.envelope_bytes.clone()).unwrap());
        envelope.payload["did"] = serde_json::json!({
            "signature": message.outer_signature_header,
            "rcpt_to_raw": ["alice@test.local"],
            "rcpt_cc_raw": [],
            "attachments": [{"filename": "q3.pdf"}],
            "gateway_time": 1,
            "enc": {"v": 1, "alg": "x25519-xchacha20poly1305", "level": "restricted"}
        });
        envelope.attachment_bytes = vec![Some(message.bundles[0].clone())];
        let slot = message
            .envelope
            .slots
            .iter()
            .find(|slot| slot.to == "alice@test.local")
            .unwrap();
        let ephemeral: [u8; 32] = aimail_protocol::mail::base64url_decode(&slot.epk)
            .unwrap()
            .try_into()
            .unwrap();
        let shared =
            aimail_store::address_key_agreement_agree(&leaf, &mail_key, &ephemeral).unwrap();
        let direct = aimail_protocol::sealed::open_sealed_message(
            &aimail_protocol::sealed::OpenSealedRequest {
                subject: "budget",
                envelope_bytes: message.envelope_bytes.as_slice(),
                bundles: &message.bundles,
                recipient: "alice@test.local",
                recipient_shared_secret: &shared,
                recipient_public_key: &recipient_public,
                recipient_kid: "anchor-self",
                outer_signature: &message.outer_signature_header,
                from: "carol@test.local",
                rh: &message.rh,
            },
        );
        assert!(direct.is_ok(), "direct open failed: {direct:?}");
        let verifier = HttpDidVerifier::new("http://127.0.0.1:1", 200, &home, "sys1");
        let opened = verifier.open_sealed(&mut envelope);
        assert!(opened.is_none(), "open failed: {opened:?}");
        assert_eq!(envelope.payload["body"], "hello");
        assert_eq!(
            envelope.attachment_bytes[0].as_deref(),
            Some(&b"secret attachment"[..])
        );
        assert!(envelope.attachments.is_empty());
        assert!(envelope.payload["did"].get("enc").is_none());
        assert!(envelope.payload["did"]["signature"]
            .as_str()
            .unwrap()
            .starts_with("v=1"));
        let slots: serde_json::Value =
            serde_json::from_slice(&std::fs::read(leaf.join("did").join("slots.json")).unwrap())
                .unwrap();
        assert_eq!(slots["last_seen_level"], "restricted");
        assert!(slots["last_decrypt_at"].as_i64().is_some());
        std::fs::remove_dir_all(home).ok();
    }

    #[test]
    fn sealed_failure_sends_a_signed_plain_receipt_to_the_sender() {
        use aimail_host::Keystore as _;
        use aimail_types::Binding;
        use std::io::{Read, Write};

        let home = std::env::temp_dir().join(format!(
            "aimail-receipt-send-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let email = "alice@test.local";
        let leaf = BindingFile::at(&home).address_dir("sys1", email);
        std::fs::create_dir_all(&leaf).unwrap();
        let ks = FileKeystore::new(&leaf);
        let mail = ks.generate(KeyPurpose::MailSigning).unwrap();
        let mail_did = ks.key_did(&mail).unwrap();
        let key_agreement = aimail_store::address_key_agreement_public_key(&leaf, &mail).unwrap();
        let vc = aimail_testkit::issue_email_binding_vc(&mail_did, email, "anchor-mail").unwrap();
        let issuer_did = vc.issuer.clone();
        let preimage = aimail_protocol::anchor::email_binding_preimage(
            &mail_did,
            email,
            &issuer_did,
            &aimail_protocol::mail::base64url_encode(&key_agreement),
        )
        .unwrap();
        let anchor_payload_hash = aimail_protocol::anchor::payload_hash(&preimage);
        let attestation_seed = [0x77u8; 32];
        let attestation_did = did_sdk::crypto::encode_did_key(
            &did_sdk::crypto::ed25519::public_key_from_seed(&attestation_seed),
        );
        let server_attestation_did = attestation_did.clone();
        let mut anchor = serde_json::json!({
            "anchor_id": "anchor-mail",
            "anchor_type": {"kind": "EmailBinding"},
            "submitter_id": 1,
            "issuer_did": issuer_did,
            "delegated_by_did": null,
            "created_at": 1,
            "subject": {"kind": "Email", "value": email},
            "service_id": "service:test",
            "profile": did_sdk::EMAIL_BINDING_PROFILE,
            "public_payload": {
                "did": mail_did,
                "keyAgreementPublicKey": aimail_protocol::mail::base64url_encode(&key_agreement),
            },
            "payload_hash": anchor_payload_hash,
            "revoked": false,
            "valid_until": 0,
        });
        aimail_testkit::attach_anchor_host_evidence(&mut anchor, did_sdk::EMAIL_BINDING_PROFILE)
            .expect("attach anchor host evidence");
        let anchor_json = anchor.to_string();
        let seed_signer =
            AimailDid::for_address(&leaf, &mail_did, &mail, Some("mail-signing".into())).unwrap();
        seed_signer.store_email_binding_vc(vc).unwrap();
        let mut extra = aimail_types::JsonMap::new();
        extra.insert(
            "did_anchor_id".to_string(),
            serde_json::json!("anchor-mail"),
        );
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let address = listener.local_addr().unwrap();
        let binding = Binding {
            email: email.to_string(),
            gateway_url: format!("http://{address}"),
            domain: "test.local".into(),
            system_id: "sys1".into(),
            host_did: "z6MkgBP4vw43KWg2aFubmxLMWojscZguXcyXXPxcD4f8FXv1".to_string(),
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
            key_agreement_public_key: Some(aimail_protocol::mail::base64url_encode(&key_agreement)),
            did_binding_id: None,
            host_id: None,
            workspace_binding: None,
            mapping_version: None,
            extra,
        };
        Store::at(&leaf).write_binding(&binding).unwrap();
        let mut envelope = envelope("placeholder");
        envelope.delivery_email = email.into();
        envelope.payload["from"] = serde_json::json!("bob@test.local");
        envelope.payload["body"] = serde_json::json!("{\"secret\":\"original-ciphertext-marker\"}");
        envelope.payload["did"] = serde_json::json!({
            "signature": "DID-Signature: v=1",
            "rcpt_to_raw": [email],
            "rcpt_cc_raw": [],
            "enc": {"v": 1, "alg": "x25519-xchacha20poly1305", "level": "restricted"}
        });
        let server = std::thread::spawn(move || {
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
            let mut receipt = None;
            while receipt.is_none() && std::time::Instant::now() < deadline {
                let (mut stream, _) = match listener.accept() {
                    Ok(accepted) => accepted,
                    Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                        std::thread::sleep(std::time::Duration::from_millis(10));
                        continue;
                    }
                    Err(_) => break,
                };
                let _ = stream.set_read_timeout(Some(std::time::Duration::from_millis(500)));
                let mut request = Vec::new();
                let mut buf = [0u8; 4096];
                let mut expected = None;
                while let Ok(read) = stream.read(&mut buf) {
                    if read == 0 {
                        break;
                    }
                    request.extend_from_slice(&buf[..read]);
                    if expected.is_none() {
                        if let Some(end) = request.windows(4).position(|w| w == b"\r\n\r\n") {
                            let headers = String::from_utf8_lossy(&request[..end]).to_string();
                            let length = headers
                                .lines()
                                .find_map(|line| {
                                    line.strip_prefix("content-length:")
                                        .or_else(|| line.strip_prefix("Content-Length:"))
                                })
                                .and_then(|v| v.trim().parse::<usize>().ok())
                                .unwrap_or(0);
                            expected = Some(end + 4 + length);
                        }
                    }
                    if expected.is_some_and(|end| request.len() >= end) {
                        break;
                    }
                }
                let head = String::from_utf8_lossy(&request).to_string();
                let first_line = head.lines().next().unwrap_or_default();
                let body = if first_line.starts_with("GET /api/v1/did/keys/") {
                    r#"{"keys":[{"anchor_id":"anchor-sender"}]}"#.to_string()
                } else if first_line.starts_with("GET /api/v1/did/anchor/") {
                    let nonce = first_line
                        .split_once("nonce=")
                        .and_then(|(_, rest)| rest.split_whitespace().next())
                        .unwrap_or_default();
                    let attested_at = std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .unwrap()
                        .as_secs();
                    let signing_input =
                        format!("AnchorAttestation-v1\n{nonce}\n{attested_at}\n{anchor_json}");
                    let signature = hex::encode(did_sdk::crypto::ed25519::sign_with_seed(
                        &attestation_seed,
                        signing_input.as_bytes(),
                    ));
                    serde_json::json!({
                        "anchor_json": anchor_json,
                        "proof": {
                            "version": 1,
                            "nonce": nonce,
                            "attested_at": attested_at,
                            "signer": server_attestation_did,
                            "signature": signature,
                        }
                    })
                    .to_string()
                } else if first_line.starts_with("POST /api/v1/send ") {
                    receipt = Some(request);
                    "{}".to_string()
                } else {
                    r#"{"error":"unexpected request"}"#.to_string()
                };
                let _ = write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
            }
            receipt
        });
        let mut verifier = HttpDidVerifier::new(format!("http://{address}"), 1000, &home, "sys1");
        verifier.attestation_trust_root = Some(attestation_did);
        let result = verifier.open_sealed(&mut envelope);
        assert_eq!(result.as_deref(), Some("sealed_unsupported"));
        let request = server.join().unwrap().expect("receipt request");
        let text = String::from_utf8_lossy(&request).to_string();
        assert!(text.starts_with("POST /api/v1/send "), "{text}");
        let (head, body) = text.split_once("\r\n\r\n").unwrap();
        assert!(head.to_ascii_lowercase().contains("x-aimail-did"), "{head}");
        let receipt: serde_json::Value = serde_json::from_slice(body.as_bytes()).unwrap();
        assert_eq!(receipt["to"], "bob@test.local");
        assert_eq!(receipt["headers"]["X-Aimail-Receipt"], "sealed-failure");
        assert!(receipt["headers"]["DID-Signature"].is_string());
        assert!(!receipt["markdown"]
            .as_str()
            .unwrap()
            .contains("original-ciphertext-marker"));
        assert!(receipt["markdown"]
            .as_str()
            .unwrap()
            .contains("sealed_unsupported"));
        std::fs::remove_dir_all(home).ok();
    }

    #[test]
    fn sealed_failure_receipts_are_marked_and_rate_limited() {
        let home = std::env::temp_dir().join(format!(
            "aimail-receipts-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&home).unwrap();
        let verifier = HttpDidVerifier::new("http://127.0.0.1:1", 200, &home, "sys1");
        assert!(HttpDidVerifier::receipt_marker(&serde_json::json!({
            "headers": {"X-Aimail-Receipt": "sealed-failure"}
        })));
        assert!(!HttpDidVerifier::receipt_marker(
            &serde_json::json!({"headers": {}})
        ));
        assert!(verifier.receipt_allowed("alice@example.com", "bob@example.com", "m1"));
        assert!(!verifier.receipt_allowed("alice@example.com", "bob@example.com", "m1"));
        for index in 0..9 {
            assert!(verifier.receipt_allowed(
                "alice@example.com",
                "bob@example.com",
                &format!("m-{index}")
            ));
        }
        assert!(!verifier.receipt_allowed("alice@example.com", "bob@example.com", "m-10"));
        std::fs::remove_dir_all(home).ok();
    }

    #[test]
    fn record_policy_audits_but_never_drops() {
        let home =
            std::env::temp_dir().join(format!("aimail-verify-record-{}", std::process::id()));
        let mut verifier = HttpDidVerifier::new("http://127.0.0.1:1", 200, &home, "sys1");
        verifier.policy = VerdictPolicy::Record;
        let report = verifier.verify(&envelope(
            "DID-Signature: v=1; did=\"did:key:x\"; t=1; s=bad; vc=\"chain:a\"; bh=\"sha256:00\"; rh=\"sha256:00\"",
        ));
        assert!(report.drop.is_none());
        assert!(report
            .audit
            .iter()
            .any(|line| line.starts_with("did verify")));
        std::fs::remove_dir_all(home).ok();
    }

    #[test]
    fn off_policy_skips_did_verification() {
        let home = std::env::temp_dir().join(format!("aimail-verify-off-{}", std::process::id()));
        let mut verifier = HttpDidVerifier::new("http://127.0.0.1:1", 200, &home, "sys1");
        verifier.policy = VerdictPolicy::Off;
        let report = verifier.verify(&envelope(
            "DID-Signature: v=1; did=\"did:key:x\"; t=1; s=bad; vc=\"chain:a\"; bh=\"sha256:00\"; rh=\"sha256:00\"",
        ));
        assert!(report.drop.is_none());
        assert!(report
            .audit
            .iter()
            .any(|line| line.contains("skipped policy=off")));
        std::fs::remove_dir_all(home).ok();
    }

    #[test]
    fn address_policy_overrides_global_and_domain_policy() {
        let home =
            std::env::temp_dir().join(format!("aimail-verify-address-{}", std::process::id()));
        write_trust(
            &home,
            serde_json::json!({"policy":"enforce","domains":{"test.local":"record"}}),
        );
        let verifier = HttpDidVerifier::new("http://127.0.0.1:1", 200, &home, "sys1");
        let report = verifier.verify(&envelope(
            "DID-Signature: v=1; did=\"did:key:x\"; t=1; s=bad; vc=\"chain:a\"; bh=\"sha256:00\"; rh=\"sha256:00\"",
        ));
        assert!(report.drop.is_some());
        std::fs::remove_dir_all(home).ok();
    }

    #[test]
    fn domain_policy_overrides_global_policy() {
        let home =
            std::env::temp_dir().join(format!("aimail-verify-domain-{}", std::process::id()));
        write_trust(
            &home,
            serde_json::json!({"domains":{"test.local":"record"}}),
        );
        let verifier = HttpDidVerifier::new("http://127.0.0.1:1", 200, &home, "sys1");
        let report = verifier.verify(&envelope(
            "DID-Signature: v=1; did=\"did:key:x\"; t=1; s=bad; vc=\"chain:a\"; bh=\"sha256:00\"; rh=\"sha256:00\"",
        ));
        assert!(report.drop.is_none());
        std::fs::remove_dir_all(home).ok();
    }

    #[test]
    fn an_invalid_signature_is_dropped_and_copied() {
        let home = std::env::temp_dir().join(format!("aimail-verify-{}", std::process::id()));
        let verifier = HttpDidVerifier::new("http://127.0.0.1:1", 200, &home, "sys1");
        let report = verifier.verify(&envelope(
            "DID-Signature: v=1; did=\"did:key:x\"; t=1; s=bad; vc=\"chain:a\"; bh=\"sha256:00\"; rh=\"sha256:00\"",
        ));
        let drop = report.drop.expect("a bad signature is a drop");
        assert_eq!(drop.reason, "body_hash_mismatch");
        assert!(report
            .audit
            .iter()
            .any(|line| line.starts_with("did rejected copy")));
        let rejected = home.join("systems/sys1/alice_test.local/did/rejected/m1_test.local.json");
        assert!(rejected.is_file());
        std::fs::remove_dir_all(home).ok();
    }

    #[test]
    fn g8_anchor_read_uses_a_fresh_nonce_and_verifies_the_proof() {
        use std::io::{Read, Write};
        use std::net::TcpListener;

        fn hex(bytes: &[u8]) -> String {
            bytes.iter().map(|byte| format!("{byte:02x}")).collect()
        }

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let seed = [7u8; 32];
        let public = did_sdk::crypto::ed25519::public_key_from_seed(&seed);
        let trust_root = did_sdk::crypto::encode_did_key(&public);
        let anchor_id = "anchor:test";
        let anchor_json = serde_json::json!({
            "anchor_id": anchor_id,
            "anchor_type": {"kind": "EmailBinding"},
            "submitter_id": 1,
            "issuer_did": "did:web:gw.test",
            "delegated_by_did": null,
            "payload_hash": "blake2b:aa",
            "revoked": false,
            "created_at": 1,
            "valid_until": 0
        })
        .to_string();
        let server = std::thread::spawn({
            let trust_root = trust_root.clone();
            let anchor_json = anchor_json.clone();
            move || {
                let (mut stream, _) = listener.accept().unwrap();
                let mut request = String::new();
                let mut buf = [0u8; 1024];
                loop {
                    let read = stream.read(&mut buf).unwrap();
                    if read == 0 {
                        break;
                    }
                    request.push_str(&String::from_utf8_lossy(&buf[..read]));
                    if request.contains("\r\n\r\n") {
                        break;
                    }
                }
                let target = request
                    .lines()
                    .next()
                    .unwrap()
                    .split_whitespace()
                    .nth(1)
                    .unwrap();
                let nonce = target.split("nonce=").nth(1).unwrap();
                let input = format!("AnchorAttestation-v1\n{nonce}\n1700000000\n{anchor_json}");
                let signature = hex(&did_sdk::crypto::ed25519::sign_with_seed(
                    &seed,
                    input.as_bytes(),
                ));
                let body = serde_json::json!({
                    "anchor_json": anchor_json,
                    "proof": {
                        "version": 1,
                        "nonce": nonce,
                        "attested_at": 1_700_000_000u64,
                        "signer": trust_root,
                        "signature": signature
                    }
                });
                let body = serde_json::to_vec(&body).unwrap();
                write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                )
                .unwrap();
                stream.write_all(&body).unwrap();
            }
        });
        let home = std::env::temp_dir().join(format!(
            "aimail-g8-verify-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let base_url = format!("http://{address}");
        let mut verifier = HttpDidVerifier::new(&base_url, 1_000, &home, "sys1");
        verifier.attestation_trust_root = Some(trust_root);
        let answer = verifier.anchor(&base_url, true, anchor_id);
        server.join().unwrap();
        match answer {
            AnchorAnswer::Found(record) => {
                assert_eq!(record.anchor_id, anchor_id);
                assert_eq!(record.anchor_type, "EmailBinding");
            }
            other => panic!("expected verified G8 anchor, got {other:?}"),
        }
    }

    fn service_config_without_a_pin() -> ServiceConfig {
        ServiceConfig::new("http://127.0.0.1:1")
    }

    #[test]
    fn a_pull_verifier_without_a_pin_uses_the_compiled_attestation_root() {
        let _lock = lock_attestation_env();
        let _env = AttestationEnv::set(None);
        let compiled = aimail_transport::attestation::default_attestation_trust_root();
        let config = service_config_without_a_pin();
        assert!(config.attestation_trust_root.is_none());

        let verifier = HttpDidVerifier::from_service_config(&config);
        assert_eq!(
            verifier.attestation_trust_root.as_deref(),
            Some(compiled.as_str())
        );
        assert!(
            verifier.anchor_source_trust_roots.is_empty(),
            "per-source anchors keep their own pins; only the primary root is defaulted"
        );

        let direct = HttpDidVerifier::new("http://127.0.0.1:1", 200, std::env::temp_dir(), "sys1");
        assert_eq!(
            direct.attestation_trust_root.as_deref(),
            Some(compiled.as_str())
        );

        let mut empty = service_config_without_a_pin();
        empty.attestation_trust_root = Some("   ".to_string());
        let verifier = HttpDidVerifier::from_service_config(&empty);
        assert_eq!(
            verifier.attestation_trust_root.as_deref(),
            Some(compiled.as_str())
        );
    }

    #[test]
    fn the_attestation_env_override_replaces_the_compiled_root() {
        let _lock = lock_attestation_env();
        let _env = AttestationEnv::set(Some("did:key:z6MkEnvRoot"));
        let config = service_config_without_a_pin();
        let verifier = HttpDidVerifier::from_service_config(&config);
        assert_eq!(
            verifier.attestation_trust_root.as_deref(),
            Some("did:key:z6MkEnvRoot")
        );

        let direct = HttpDidVerifier::new("http://127.0.0.1:1", 200, std::env::temp_dir(), "sys1");
        assert_eq!(
            direct.attestation_trust_root.as_deref(),
            Some("did:key:z6MkEnvRoot")
        );
    }

    #[test]
    fn an_explicit_config_pin_wins_over_the_attestation_env_override() {
        let _lock = lock_attestation_env();
        let _env = AttestationEnv::set(Some("did:key:z6MkEnvRoot"));
        let mut config = service_config_without_a_pin();
        config.attestation_trust_root = Some("did:key:z6MkConfigRoot".to_string());
        let verifier = HttpDidVerifier::from_service_config(&config);
        assert_eq!(
            verifier.attestation_trust_root.as_deref(),
            Some("did:key:z6MkConfigRoot")
        );
    }

    #[test]
    fn a_pull_verifier_without_a_pin_requests_attested_anchors() {
        use std::io::{Read, Write};
        use std::net::TcpListener;

        let _lock = lock_attestation_env();
        let _env = AttestationEnv::set(None);
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = String::new();
            let mut buf = [0u8; 1024];
            loop {
                let read = stream.read(&mut buf).unwrap();
                if read == 0 {
                    break;
                }
                request.push_str(&String::from_utf8_lossy(&buf[..read]));
                if request.contains("\r\n\r\n") {
                    break;
                }
            }
            write!(
                stream,
                "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
            )
            .unwrap();
            request
        });
        let base_url = format!("http://{address}");
        let config = ServiceConfig::new(base_url.clone());
        let verifier = HttpDidVerifier::from_service_config(&config);
        let answer = verifier.anchor(&base_url, true, "anchor:test");
        let request = server.join().unwrap();
        assert!(matches!(answer, AnchorAnswer::NotFound), "{answer:?}");
        assert!(
            request.contains("/api/v1/did/anchor/anchor%3Atest?nonce="),
            "the compiled default must still ask for an attested anchor: {request}"
        );
    }

    #[test]
    fn lookup_paths_percent_encode_untrusted_components() {
        assert_eq!(
            anchor_lookup_path("anchor-1", "nonce-_AbC123"),
            "/api/v1/did/anchor/anchor-1?nonce=nonce-_AbC123"
        );
        assert_eq!(
            anchor_lookup_path("anchor:test", "nonce-_AbC123"),
            "/api/v1/did/anchor/anchor%3Atest?nonce=nonce-_AbC123"
        );
        assert_eq!(
            anchor_lookup_path("anchor/../keys/x?purpose=evil#frag\r\n", "n/once?x=1#y"),
            "/api/v1/did/anchor/anchor%2F..%2Fkeys%2Fx%3Fpurpose%3Devil%23frag%0D%0A?nonce=n%2Fonce%3Fx%3D1%23y"
        );
        assert_eq!(
            aimail_protocol::recipient_keys::email_binding_lookup_path("bob@test.local", "nonce"),
            "/api/v1/did/anchor/email/bob%40test.local?nonce=nonce"
        );
        assert_eq!(
            aimail_protocol::recipient_keys::email_binding_lookup_path(
                "bob@test.local/../alice?x=1#frag",
                "nonce"
            ),
            "/api/v1/did/anchor/email/bob%40test.local%2F..%2Falice%3Fx%3D1%23frag?nonce=nonce"
        );
        assert_eq!(
            aimail_protocol::recipient_keys::email_binding_lookup_path("bob%40test.local", "nonce"),
            "/api/v1/did/anchor/email/bob%2540test.local?nonce=nonce"
        );
    }
}
