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
use aimail_types::{AnchorRecord, Reason, Verdict};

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
        verifier
    }

    fn anchor(&self, base_url: &str, with_auth: bool, anchor_id: &str) -> AnchorAnswer {
        if anchor_id.trim().is_empty() {
            return AnchorAnswer::NotFound;
        }
        let path = format!("/api/v1/did/anchor/{}", anchor_id.trim());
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
            200 => serde_json::from_value::<AnchorRecord>(serde_json::Value::Object(reply.fields))
                .map_or(AnchorAnswer::Unavailable, AnchorAnswer::Found),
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
        if outcome.verdict != Verdict::Reject {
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
}
