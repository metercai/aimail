//! The inbound verifier the transport calls before a host sees a mail.
//!
//! `verify` stays pure; this module owns the two things it must not: fetching the anchor and
//! writing the rejection copy. A rejected delivery is acked by the service (N33) and never reaches
//! the host or the index.

use std::cell::Cell;
use std::path::PathBuf;

use aimail_protocol::mail::{anchor_id_from_vc, issuer_from_vc, parse_header, DidSignature};
use aimail_store::binding::BindingFile;
use aimail_transport::http::HttpConfig;
use aimail_transport::service::{DeliveryVerifier, Envelope, VerifyDrop, VerifyReport};
use aimail_types::{AnchorRecord, Reason, Verdict, VerdictPolicy};

use crate::verify::{verify, AnchorAnswer, AttachmentEvidence, VerifyInput};

/// HTTP anchor lookup + local rejection copy.
pub struct HttpDidVerifier {
    base_url: String,
    api_key: String,
    identity: String,
    anchor: String,
    allowed_sources: Vec<String>,
    timeout_ms: u64,
    home: PathBuf,
    system_id: String,
    policy: VerdictPolicy,
    attestation_trust_root: Option<String>,
    anchor_source_trust_roots: std::collections::BTreeMap<String, String>,
}

impl HttpDidVerifier {
    /// Build a verifier for one address/profile.
    #[must_use]
    pub fn new(
        base_url: impl Into<String>,
        timeout_ms: u64,
        home: impl Into<PathBuf>,
        system_id: impl Into<String>,
    ) -> Self {
        Self {
            base_url: base_url.into(),
            api_key: String::new(),
            identity: String::new(),
            anchor: String::new(),
            allowed_sources: Vec::new(),
            timeout_ms,
            home: home.into(),
            system_id: system_id.into(),
            policy: VerdictPolicy::Enforce,
            attestation_trust_root: None,
            anchor_source_trust_roots: std::collections::BTreeMap::new(),
        }
    }

    /// Build from the service's own config (the bindings call this).
    #[must_use]
    pub fn from_service_config(config: &aimail_transport::service::ServiceConfig) -> Self {
        let mut verifier = Self::new(
            config.base_url.clone(),
            1_500,
            config.home.clone().unwrap_or_default(),
            config.system_id.clone(),
        );
        verifier.api_key = config.api_key.clone();
        verifier.identity = config.identity.clone();
        verifier.anchor = config.anchor.clone();
        verifier.allowed_sources = config.anchor_sources.clone();
        verifier.policy = config.verdict_policy;
        verifier.attestation_trust_root = config.attestation_trust_root.clone();
        verifier.anchor_source_trust_roots = config.anchor_source_trust_roots.clone();
        verifier
    }

    fn effective_policy(&self, envelope: &Envelope) -> VerdictPolicy {
        let Ok(Some(doc)) =
            BindingFile::at(&self.home).read(&self.system_id, &envelope.delivery_email)
        else {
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
        if anchor_id.trim().is_empty() {
            return AnchorAnswer::NotFound;
        }
        let mut path = format!("/api/v1/did/anchor/{}", anchor_id.trim());
        let mut expected_nonce = None;
        let trust_root = if with_auth {
            self.attestation_trust_root.clone()
        } else {
            self.anchor_source_trust_roots
                .get(base_url.trim_end_matches('/'))
                .cloned()
        };
        if let Some(trust_root) = trust_root {
            let mut nonce = [0u8; 32];
            if getrandom::fill(&mut nonce).is_err() {
                return AnchorAnswer::Unavailable;
            }
            let nonce = aimail_protocol::mail::base64url_encode(&nonce);
            path.push_str(&format!("?nonce={nonce}"));
            expected_nonce = Some((nonce, trust_root.clone()));
        }
        let headers = if with_auth {
            aimail_transport::service::signed_headers_for(
                base_url,
                &self.api_key,
                &self.identity,
                &self.anchor,
                "GET",
                &path,
                b"",
            )
        } else {
            Vec::new()
        };
        let reply = aimail_transport::blocking::request(
            HttpConfig::new(base_url.to_string()).with_timeout_ms(self.timeout_ms),
            "GET",
            &path,
            None,
            &headers,
        );
        match reply.status {
            200 => {
                let value = serde_json::Value::Object(reply.fields);
                if let Some((expected_nonce, trust_root)) = expected_nonce {
                    let attested: aimail_types::AttestedAnchor =
                        match serde_json::from_value(value) {
                            Ok(value) => value,
                            Err(_) => return AnchorAnswer::NotFound,
                        };
                    match aimail_protocol::anchor::verify_attested_anchor(
                        &attested,
                        anchor_id.trim(),
                        &expected_nonce,
                        &trust_root,
                    ) {
                        Ok(record) => AnchorAnswer::Found(record),
                        Err(_) => AnchorAnswer::NotFound,
                    }
                } else {
                    serde_json::from_value::<AnchorRecord>(value)
                        .map_or(AnchorAnswer::Unavailable, AnchorAnswer::Found)
                }
            }
            404 => AnchorAnswer::NotFound,
            _ => AnchorAnswer::Unavailable,
        }
    }

    fn write_rejection(&self, envelope: &Envelope, reason: Reason, verdict: Verdict) -> String {
        let leaf =
            BindingFile::at(&self.home).address_dir(&self.system_id, &envelope.delivery_email);
        let dir = leaf.join("did").join("rejected");
        if let Err(error) = std::fs::create_dir_all(&dir) {
            return format!("rejection copy failed: {error}");
        }
        let safe = envelope
            .message_id
            .chars()
            .map(|ch| {
                if ch.is_ascii_alphanumeric() || "-_.@".contains(ch) {
                    ch
                } else {
                    '_'
                }
            })
            .collect::<String>();
        let name = if safe.is_empty() {
            "unknown".to_string()
        } else {
            safe
        };
        let body = serde_json::json!({
            "message_id": envelope.message_id,
            "delivery_id": envelope.delivery_id,
            "email": envelope.delivery_email,
            "verdict": verdict_token(verdict),
            "reason": reason.as_str(),
            "payload": envelope.payload,
        });
        match std::fs::write(
            dir.join(format!("{name}.json")),
            serde_json::to_vec_pretty(&body).unwrap_or_default(),
        ) {
            Ok(()) => format!(
                "did rejected copy {}/did/rejected/{name}.json",
                leaf.display()
            ),
            Err(error) => format!("rejection copy failed: {error}"),
        }
    }
}

impl DeliveryVerifier for HttpDidVerifier {
    fn verify(&self, envelope: &Envelope) -> VerifyReport {
        let policy = self.effective_policy(envelope);
        if policy == VerdictPolicy::Off {
            return VerifyReport {
                drop: None,
                audit: vec![format!("did verify {} skipped policy=off", envelope.message_id)],
            };
        }
        let Some(did) = envelope.payload.get("did") else {
            return VerifyReport {
                drop: None,
                audit: vec![format!("did verify {} absent", envelope.message_id)],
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
        let mut owned = Vec::new();
        for path in &envelope.attachments {
            owned.push(std::fs::read(path).ok());
        }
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
                envelope.message_id,
                outcome.facts.gateway_address,
                verdict,
                reason_text
            ));
        }
        if let Some(integrity) = outcome.facts.gateway_integrity {
            audit.push(format!(
                "integrity-claim {} claim={:?} authoritative=false",
                envelope.message_id, integrity
            ));
        }
        if outcome.verdict != Verdict::Reject || policy == VerdictPolicy::Record {
            return VerifyReport { drop: None, audit };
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

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use super::*;
    use aimail_transport::service::Envelope;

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
    fn record_policy_audits_but_never_drops() {
        let home = std::env::temp_dir().join(format!(
            "aimail-verify-record-{}",
            std::process::id()
        ));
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
        let home = std::env::temp_dir().join(format!(
            "aimail-verify-off-{}",
            std::process::id()
        ));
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
        let home = std::env::temp_dir().join(format!(
            "aimail-verify-address-{}",
            std::process::id()
        ));
        write_trust(&home, serde_json::json!({"policy":"enforce","domains":{"test.local":"record"}}));
        let verifier = HttpDidVerifier::new("http://127.0.0.1:1", 200, &home, "sys1");
        let report = verifier.verify(&envelope(
            "DID-Signature: v=1; did=\"did:key:x\"; t=1; s=bad; vc=\"chain:a\"; bh=\"sha256:00\"; rh=\"sha256:00\"",
        ));
        assert!(report.drop.is_some());
        std::fs::remove_dir_all(home).ok();
    }

    #[test]
    fn domain_policy_overrides_global_policy() {
        let home = std::env::temp_dir().join(format!(
            "aimail-verify-domain-{}",
            std::process::id()
        ));
        write_trust(&home, serde_json::json!({"domains":{"test.local":"record"}}));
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
        let rejected = home.join("systems/sys1/alice_test.local/did/rejected/m1@test.local.json");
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
                let input =
                    format!("AnchorAttestation-v1\n{nonce}\n1700000000\n{anchor_json}");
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

}
