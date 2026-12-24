//! Inbound trust verdict (M2.4): recompute the local bytes, verify the signature, check the
//! anchor, and decide what the delivery is.
//!
//! This module is pure: it never touches the network or the filesystem. The caller supplies the
//! signed body, the raw recipient headers, the attachment bytes it already fetched, and one
//! anchor answer. That is what makes the 12-case reverse matrix a unit test instead of a fixture
//! that needs a live gateway.
//!
//! The order is the contract's (execution plan §3.1): echo attribution first, then signature,
//! then time, then anchor. `verified` is never inferred from the gateway's `results`.

#![forbid(unsafe_code)]

use aimail_protocol::anchor::{verify_anchor, AnchorState};
use aimail_protocol::mail::anchor_id_from_vc;
use aimail_protocol::mail::{
    body_hash, canonical_from, content_v1_hash, parse_header, signing_preimage, AttachmentDigest,
    ContentProjection, DidSignature, SigningObject, MAX_BODY_SIGNED,
};
use aimail_transport::{parse_entry_results, EntryClaim, IntegrityClaim};
use aimail_types::{AttestedAnchor, Reason, Verdict};
use did_sdk::anchor_claim::{AnchorClaimContext, AnchorClaimError};
use did_sdk::{AnchorError, AnchorProofRoots, AnchorVerificationError};

/// What the anchor source answered. The caller maps HTTP 404 to `NotFound`, a timeout or an
/// unreachable proxy to `Unavailable`, and a 200 body to `Found`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AnchorAnswer {
    /// The source returned an AnchorProof and the fresh nonce its request asked for.
    Found {
        /// The signed Anchor JSON and its AnchorProof, unconsumed until `AnchorVerifier` runs.
        attested: AttestedAnchor,
        /// The fresh nonce this caller requested; the proof must match it.
        expected_nonce: String,
    },
    /// The record does not exist (`anchor_not_found`).
    NotFound,
    /// The source could not answer (`chain_unavailable`; accepted with a flag).
    Unavailable,
}

/// One attachment as the verifier sees it: the name from the payload and the bytes it fetched.
#[derive(Debug, Clone, Copy)]
pub struct AttachmentEvidence<'a> {
    /// File name as sent.
    pub name: &'a str,
    /// Bytes downloaded by the SDK, or `None` when the fetch failed.
    pub bytes: Option<&'a [u8]>,
}

/// Everything the verifier needs from one delivery.
#[derive(Debug, Clone)]
pub struct VerifyInput<'a> {
    /// Raw `DID-Signature` header text, if the gateway carried one.
    pub signature: Option<&'a str>,
    /// Subject as delivered (one line).
    pub subject: &'a str,
    /// The bytes the sender signed, if the gateway carried them.
    pub body_signed: Option<&'a [u8]>,
    /// The sender as the payload/header spells it; canonicalized here.
    pub from: &'a str,
    /// Raw `To` values.
    pub rcpt_to_raw: &'a [String],
    /// Raw `Cc` values.
    pub rcpt_cc_raw: &'a [String],
    /// Attachment descriptors with locally fetched bytes.
    pub attachments: &'a [AttachmentEvidence<'a>],
    /// The gateway's clock at intake.
    pub gateway_time: Option<i64>,
    /// The verifier's clock, used for anchor lifecycle only.
    pub now: i64,
    /// AnchorProof roots read from the verifier Host's signed `host-trust-roots` document.
    pub anchor_proof_roots: &'a AnchorProofRoots,
    /// Gateway `DID-Auth-Results` header value, if the gateway carried one.
    pub gateway_results: Option<&'a str>,
}

/// The intermediate values the evidence line must be able to reproduce.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct VerifyFacts {
    /// Recomputed `Content-v1` projection hash.
    pub projection_hash: Option<String>,
    /// Recomputed body hash (the projection's third line).
    pub body_hash: Option<String>,
    /// Recomputed recipient hash.
    pub rcpt_hash: Option<String>,
    /// Whether the seven-line signature verified.
    pub signature_ok: bool,
    /// `t - gateway_time`, when both are present and the difference fits in `i64`.
    ///
    /// An unrepresentable difference is recorded as `None`; the timestamp window still treats it
    /// as out of window instead of wrapping.
    pub timestamp_delta: Option<i64>,
    /// Anchor lifecycle, when a record was found.
    pub anchor_state: Option<AnchorState>,
    /// The anchor id claimed by `vc`.
    pub anchor_id: Option<String>,
    /// How many attachments the projection committed to.
    pub attachment_count: usize,
    /// Gateway's address-dimension claim, when the results header parsed.
    pub gateway_address: Option<EntryClaim>,
    /// Gateway's integrity claim, recorded but never authoritative.
    pub gateway_integrity: Option<IntegrityClaim>,
    /// Whether the gateway address claim conflicts with the local selfcheck.
    pub address_conflict: bool,
}

/// The verdict plus the facts that justify it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerifyOutcome {
    /// Accept / accept-with-warning / accept-with-flag / reject / absent.
    pub verdict: Verdict,
    /// The specific reason, when something did not fully pass.
    pub reason: Option<Reason>,
    /// Values for the ledger / audit copy.
    pub facts: VerifyFacts,
}

impl VerifyOutcome {
    fn new(verdict: Verdict, reason: Option<Reason>, facts: VerifyFacts) -> Self {
        Self {
            verdict,
            reason,
            facts,
        }
    }

    fn reason_only(reason: Reason, facts: VerifyFacts) -> Self {
        Self::new(Verdict::of_reason(reason), Some(reason), facts)
    }
}

/// Judge one delivery and cross-check any gateway results.
///
/// The gateway's `address` claim can disagree with the local selfcheck; the local verdict always
/// wins and the disagreement is recorded in `facts`. The gateway's `integrity` claim is recorded
/// only and is never authoritative.
#[must_use]
pub fn verify(
    input: &VerifyInput<'_>,
    anchor_lookup: &dyn Fn(&str) -> AnchorAnswer,
) -> VerifyOutcome {
    let mut outcome = verify_local(input, anchor_lookup);
    if let Some(text) = input.gateway_results.filter(|text| !text.trim().is_empty()) {
        if let Ok(results) = parse_entry_results(text) {
            let local_address_verified = outcome.verdict == Verdict::Accept;
            let gateway_address_verified = results.address == EntryClaim::Verified;
            outcome.facts.gateway_address = Some(results.address);
            outcome.facts.gateway_integrity = Some(results.integrity);
            outcome.facts.address_conflict = local_address_verified != gateway_address_verified;
        }
    }
    outcome
}

fn verify_local(
    input: &VerifyInput<'_>,
    anchor_lookup: &dyn Fn(&str) -> AnchorAnswer,
) -> VerifyOutcome {
    let mut facts = VerifyFacts::default();

    let Some(header) = input.signature.filter(|text| !text.trim().is_empty()) else {
        return VerifyOutcome::reason_only(Reason::DidAbsent, facts);
    };
    let signature = match parse_header(header) {
        Ok(value) => value,
        Err(error) => return VerifyOutcome::reason_only(error.reason(), facts),
    };

    let Some(body_signed) = input.body_signed else {
        return VerifyOutcome::reason_only(Reason::NotVerifiable, facts);
    };
    if body_signed.len() > MAX_BODY_SIGNED {
        return VerifyOutcome::reason_only(Reason::NotVerifiable, facts);
    }
    let Ok(body_text) = std::str::from_utf8(body_signed) else {
        return VerifyOutcome::reason_only(Reason::NotVerifiable, facts);
    };

    facts.attachment_count = input.attachments.len();
    if input.attachments.iter().any(|item| item.bytes.is_none()) {
        return VerifyOutcome::reason_only(Reason::AttachmentFetchFailed, facts);
    }
    let digests: Vec<AttachmentDigest> = input
        .attachments
        .iter()
        .map(|item| AttachmentDigest::from_bytes(item.name, item.bytes.unwrap_or_default()))
        .collect();
    let projection = ContentProjection {
        subject: input.subject,
        body: body_text,
        attachments: &digests,
    };
    facts.body_hash = Some(body_hash(body_text));
    facts.projection_hash = match content_v1_hash(&projection) {
        Ok(value) => Some(value),
        Err(_) => return VerifyOutcome::reason_only(Reason::NotVerifiable, facts),
    };
    // 6. content echo
    if facts.projection_hash.as_deref() != Some(signature.bh.as_str()) {
        return VerifyOutcome::reason_only(Reason::BodyHashMismatch, facts);
    }

    // 7. recipient echo
    let mut recipients: Vec<String> = Vec::new();
    for address in input.rcpt_to_raw.iter().chain(input.rcpt_cc_raw.iter()) {
        match canonical_from(address) {
            Ok(value) => recipients.push(value),
            Err(_) => return VerifyOutcome::reason_only(Reason::NotVerifiable, facts),
        }
    }
    facts.rcpt_hash = Some(aimail_protocol::recipient_hash(
        recipients.iter().map(String::as_str),
        std::iter::empty(),
    ));
    if signature.rh.is_empty() || facts.rcpt_hash.as_deref() != Some(signature.rh.as_str()) {
        return VerifyOutcome::reason_only(Reason::RcptHashMismatch, facts);
    }

    // 8. signature over the seven-line object
    let Ok(from) = canonical_from(input.from) else {
        return VerifyOutcome::reason_only(Reason::NotVerifiable, facts);
    };
    let object = SigningObject {
        did: &signature.did,
        from: &from,
        t: signature.t,
        vc: &signature.vc,
        bh: &signature.bh,
        rh: &signature.rh,
    };
    let preimage = match signing_preimage(&object) {
        Ok(value) => value,
        Err(_) => return VerifyOutcome::reason_only(Reason::NotVerifiable, facts),
    };
    facts.signature_ok = verify_signature(&signature, &preimage);
    if !facts.signature_ok {
        return VerifyOutcome::reason_only(Reason::SignatureInvalid, facts);
    }

    // 9. time window
    let Some(gateway_time) = input.gateway_time else {
        return VerifyOutcome::reason_only(Reason::NotVerifiable, facts);
    };
    let (delta, in_window) = timestamp_window(signature.t, gateway_time);
    facts.timestamp_delta = delta;
    if !in_window {
        return VerifyOutcome::reason_only(Reason::TimestampOutOfWindow, facts);
    }

    // 10. anchor
    let Some(anchor_id) = anchor_id_from_vc(&signature.vc) else {
        return VerifyOutcome::reason_only(Reason::NotVerifiable, facts);
    };
    if anchor_id.is_empty() {
        return VerifyOutcome::reason_only(Reason::NotVerifiable, facts);
    }
    facts.anchor_id = Some(anchor_id.to_string());
    let (attested, expected_nonce) = match anchor_lookup(anchor_id) {
        AnchorAnswer::Found {
            attested,
            expected_nonce,
        } => (attested, expected_nonce),
        AnchorAnswer::NotFound => {
            return VerifyOutcome::reason_only(Reason::AnchorNotFound, facts);
        }
        AnchorAnswer::Unavailable => {
            return VerifyOutcome::reason_only(Reason::ChainUnavailable, facts);
        }
    };
    let Some(record) = aimail_protocol::anchor::anchor_record(&attested) else {
        return VerifyOutcome::reason_only(Reason::NotVerifiable, facts);
    };
    if record.anchor_type != did_sdk::AnchorType::EmailBinding {
        return VerifyOutcome::reason_only(Reason::AnchorTypeMismatch, facts);
    }
    let Some(key_agreement_public_key) = record
        .public_payload
        .as_ref()
        .and_then(|payload| payload.get("keyAgreementPublicKey"))
        .and_then(serde_json::Value::as_str)
    else {
        return VerifyOutcome::reason_only(Reason::NotVerifiable, facts);
    };
    let context = AnchorClaimContext::EmailBinding {
        did: &signature.did,
        email: &from,
        key_agreement_public_key,
    };
    let now = u64::try_from(input.now).unwrap_or(0);
    match verify_anchor(
        &attested,
        anchor_id,
        &expected_nonce,
        input.anchor_proof_roots,
        &context,
        now,
    ) {
        Ok(_) => {
            facts.anchor_state = Some(AnchorState::Valid);
            VerifyOutcome::new(Verdict::Accept, None, facts)
        }
        Err(error) => {
            let reason = match error {
                AnchorError::Lifecycle(AnchorVerificationError::AnchorRevoked(_)) => {
                    Reason::AnchorRevoked
                }
                AnchorError::Lifecycle(AnchorVerificationError::AnchorExpired(_)) => {
                    Reason::AnchorExpired
                }
                AnchorError::Claim(AnchorClaimError::TypeMismatch { .. }) => {
                    Reason::AnchorTypeMismatch
                }
                AnchorError::Claim(AnchorClaimError::PayloadHashMismatch { .. }) => {
                    Reason::AnchorHashMismatch
                }
                // A proof failure previously surfaced as no usable anchor from the source.
                AnchorError::Proof(_) => Reason::AnchorNotFound,
                _ => Reason::NotVerifiable,
            };
            VerifyOutcome::reason_only(reason, facts)
        }
    }
}

/// Build the claim-verification view for did-sdk from AIMail's wire DTO.
///
/// The anchor source has already authenticated the full canonical AnchorRecord through the G8
/// verifier. EmailBinding verification now uses the host-grounded profile: the DTO's profile,
/// issuer_host, issuer_host_proof and subject_host fields are mapped into the did-sdk view so the
/// same hosted claim checks applied by the Gateway apply here.
#[cfg(test)]
fn claim_view(record: &aimail_types::AnchorRecord) -> Result<did_sdk::AnchorRecord, Reason> {
    let payload_hash = record
        .payload_hash
        .clone()
        .ok_or(Reason::AnchorHashMismatch)?;
    let issuer_did = record
        .extra
        .get("issuer_did")
        .and_then(serde_json::Value::as_str)
        .ok_or(Reason::NotVerifiable)?
        .to_string();
    let submitter_id = record
        .extra
        .get("submitter_id")
        .and_then(serde_json::Value::as_u64)
        .and_then(|value| u32::try_from(value).ok())
        .unwrap_or_default();
    let created_at = record
        .extra
        .get("created_at")
        .and_then(serde_json::Value::as_u64)
        .unwrap_or_default();
    let delegated_by_did = record
        .extra
        .get("delegated_by_did")
        .and_then(serde_json::Value::as_str)
        .map(str::to_string);
    let subject = record
        .extra
        .get("subject")
        .and_then(|value| serde_json::from_value(value.clone()).ok());
    let public_payload = record.extra.get("public_payload").cloned();
    let service_id = record
        .extra
        .get("service_id")
        .and_then(serde_json::Value::as_str)
        .map(str::to_string);
    Ok(did_sdk::AnchorRecord {
        anchor_id: record.anchor_id.clone(),
        anchor_type: did_sdk_anchor_type(&record.anchor_type),
        submitter_id,
        issuer_did,
        delegated_by_did,
        payload_hash,
        revoked: record.revoked,
        created_at,
        valid_until: record
            .valid_until
            .and_then(|value| u64::try_from(value).ok())
            .unwrap_or_default(),
        subject,
        public_payload,
        service_id,
        profile: record
            .extra
            .get("profile")
            .and_then(serde_json::Value::as_str)
            .map(str::to_string),
        issuer_host: record
            .extra
            .get("issuer_host")
            .and_then(|value| serde_json::from_value(value.clone()).ok()),
        issuer_host_proof: record
            .extra
            .get("issuer_host_proof")
            .and_then(|value| serde_json::from_value(value.clone()).ok()),
        subject_host: record
            .extra
            .get("subject_host")
            .and_then(serde_json::Value::as_str)
            .map(str::to_string),
    })
}

#[cfg(test)]
fn did_sdk_anchor_type(value: &str) -> did_sdk::AnchorType {
    use did_sdk::AnchorType;

    match value {
        "EmailBinding" => AnchorType::EmailBinding,
        "DomainControl" => AnchorType::DomainControl,
        "HostIdentityAnchor" => AnchorType::HostIdentityAnchor,
        "DidDocument" => AnchorType::DidDocument,
        "Warrant" => AnchorType::Warrant,
        "Delegation" => AnchorType::Delegation,
        "OrgMembership" => AnchorType::OrgMembership,
        "IssuedVc" => AnchorType::IssuedVc,
        "GatewayAccess" => AnchorType::GatewayAccess,
        other => AnchorType::Custom(other.to_string()),
    }
}

fn verify_signature(signature: &DidSignature, preimage: &[u8]) -> bool {
    let Ok(public) = did_sdk::crypto::decode_did_key_pubkey(&signature.did) else {
        return false;
    };
    let Ok(bytes) = signature.signature_bytes() else {
        return false;
    };
    did_sdk::crypto::ed25519::verify(&public, preimage, &bytes)
}

/// `(t - gateway_time, within the ±300s window)`, written so `i64` extremes neither wrap nor panic.
fn timestamp_window(t: i64, gateway_time: i64) -> (Option<i64>, bool) {
    (t.checked_sub(gateway_time), t.abs_diff(gateway_time) <= 300)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

    use super::*;
    use aimail_protocol::anchor::{email_binding_preimage, payload_hash};
    use aimail_protocol::mail::{
        base64url_encode, content_v1_hash, render_header, signing_preimage, AttachmentDigest,
        ContentProjection, DidSignature, SigningObject,
    };
    use aimail_types::AnchorRecord;
    use did_sdk::crypto::encode_did_key;
    use std::collections::BTreeMap;

    const SEED: [u8; 32] = [7u8; 32];
    const FROM: &str = "alice@test.local";
    const TO: &str = "bob@test.local";
    const T: i64 = 1_765_144_656;
    const ISSUER: &str = "did:key:z6MkIssuer";
    const PROOF_SEED: [u8; 32] = [0x6e; 32];

    struct Fixture {
        did: String,
        header: String,
        projection_hash: String,
        rcpt_hash: String,
        anchor: AnchorRecord,
        anchor_roots: AnchorProofRoots,
    }

    fn fixture(attachments: &[(String, Vec<u8>)]) -> Fixture {
        fixture_at(T, attachments)
    }

    fn fixture_at(t: i64, attachments: &[(String, Vec<u8>)]) -> Fixture {
        let public = did_sdk::crypto::ed25519::public_key_from_seed(&SEED);
        let did = encode_did_key(&public);
        let subject = "budget";
        let body = "hello\nworld";
        let digests: Vec<AttachmentDigest> = attachments
            .iter()
            .map(|(name, bytes)| AttachmentDigest::from_bytes(name, bytes))
            .collect();
        let projection = ContentProjection {
            subject,
            body,
            attachments: &digests,
        };
        let bh = content_v1_hash(&projection).unwrap();
        let rh = aimail_protocol::recipient_hash([TO], std::iter::empty());
        let object = SigningObject {
            did: &did,
            from: FROM,
            t,
            vc: "chain:anchor-1",
            bh: &bh,
            rh: &rh,
        };
        let preimage = signing_preimage(&object).unwrap();
        let signature = did_sdk::crypto::ed25519::sign_with_seed(&SEED, &preimage);
        let header = render_header(&DidSignature {
            v: 1,
            did: did.clone(),
            t,
            s: base64url_encode(&signature),
            vc: "chain:anchor-1".to_string(),
            bh: bh.clone(),
            rh: rh.clone(),
            extra: BTreeMap::new(),
        })
        .unwrap();
        let key_secret =
            did_sdk::keyvault_core::crypto::x25519::derive_address_agreement_secret(&SEED).unwrap();
        let key_agreement_public_key = base64url_encode(
            &did_sdk::keyvault_core::crypto::x25519::public_key(&key_secret),
        );
        let binding =
            email_binding_preimage(&did, FROM, ISSUER, &key_agreement_public_key).unwrap();
        let anchored_hash = payload_hash(&binding);
        let subject = did_sdk::AnchorSubject::Email(FROM.to_string());
        let service_id = "service:test";
        let public_payload = serde_json::json!({
            "did": did,
            "keyAgreementPublicKey": key_agreement_public_key,
        });
        let host_evidence = aimail_testkit::anchor_host_evidence(
            did_sdk::EMAIL_BINDING_PROFILE,
            &did_sdk::AnchorType::EmailBinding,
            ISSUER,
            &anchored_hash,
            Some(&subject),
            Some(service_id),
            None,
            Some(&public_payload),
        )
        .unwrap();
        let mut extra = aimail_types::JsonMap::new();
        extra.insert("issuer_did".to_string(), serde_json::json!(ISSUER));
        extra.insert(
            "subject".to_string(),
            serde_json::to_value(&subject).unwrap(),
        );
        extra.insert("service_id".to_string(), serde_json::json!(service_id));
        extra.insert(
            "profile".to_string(),
            serde_json::json!(did_sdk::EMAIL_BINDING_PROFILE),
        );
        extra.insert("public_payload".to_string(), public_payload);
        for (key, value) in host_evidence.as_object().unwrap() {
            extra.insert(key.clone(), value.clone());
        }
        let anchor = AnchorRecord {
            anchor_id: "anchor-1".to_string(),
            anchor_type: "EmailBinding".to_string(),
            payload_hash: Some(anchored_hash),
            valid_until: Some(if t > i64::MAX - 1000 { 0 } else { t + 1000 }),
            revoked: false,
            extra,
        };
        let proof_signer =
            encode_did_key(&did_sdk::crypto::ed25519::public_key_from_seed(&PROOF_SEED));
        Fixture {
            did,
            header,
            projection_hash: bh,
            rcpt_hash: rh,
            anchor,
            anchor_roots: AnchorProofRoots::from_dids([proof_signer]).unwrap(),
        }
    }

    fn input<'a>(
        fixture: &'a Fixture,
        body: Option<&'a [u8]>,
        from: &'a str,
        to: &'a [String],
        attachments: &'a [AttachmentEvidence<'a>],
    ) -> VerifyInput<'a> {
        VerifyInput {
            signature: Some(&fixture.header),
            subject: "budget",
            body_signed: body,
            from,
            rcpt_to_raw: to,
            rcpt_cc_raw: &[],
            attachments,
            gateway_time: Some(T + 10),
            now: T,
            anchor_proof_roots: &fixture.anchor_roots,
            gateway_results: None,
        }
    }

    fn signed_answer(record: &AnchorRecord) -> AnchorAnswer {
        let sdk_record = claim_view(record).unwrap();
        let anchor_json = serde_json::to_string(&sdk_record).unwrap();
        let nonce = "proof-nonce-1";
        let signer = encode_did_key(&did_sdk::crypto::ed25519::public_key_from_seed(&PROOF_SEED));
        let input = did_sdk::anchor_proof_v1_signing_input(nonce, 1_700_000_000, &anchor_json);
        let signature = did_sdk::crypto::ed25519::sign_with_seed(&PROOF_SEED, &input);
        AnchorAnswer::Found {
            attested: AttestedAnchor {
                anchor_json,
                proof: aimail_types::AnchorProof {
                    version: 1,
                    nonce: nonce.into(),
                    attested_at: 1_700_000_000,
                    signer,
                    signature: hex::encode(signature),
                },
            },
            expected_nonce: nonce.into(),
        }
    }

    fn found(fixture: &Fixture) -> AnchorAnswer {
        signed_answer(&fixture.anchor)
    }

    #[test]
    fn a_clean_delivery_is_verified() {
        let fixture = fixture(&[]);
        let body = b"hello\nworld";
        let to = vec![TO.to_string()];
        let outcome = verify(&input(&fixture, Some(body), FROM, &to, &[]), &|_| {
            found(&fixture)
        });
        assert_eq!(outcome.verdict, Verdict::Accept);
        assert_eq!(outcome.reason, None);
        assert!(outcome.facts.signature_ok);
        assert_eq!(
            outcome.facts.projection_hash.as_deref(),
            Some(fixture.projection_hash.as_str())
        );
        assert_eq!(
            outcome.facts.rcpt_hash.as_deref(),
            Some(fixture.rcpt_hash.as_str())
        );
        assert_eq!(outcome.facts.timestamp_delta, Some(-10));
    }

    #[test]
    fn gateway_failed_address_with_local_verified_is_a_conflict_but_local_wins() {
        let fixture = fixture(&[]);
        let body = b"hello\nworld";
        let to = vec![TO.to_string()];
        let mut input = input(&fixture, Some(body), FROM, &to, &[]);
        input.gateway_results = Some("result=failed; integrity=pass; address=failed");
        let outcome = verify(&input, &|_| found(&fixture));
        assert_eq!(outcome.verdict, Verdict::Accept);
        assert!(outcome.facts.address_conflict);
        assert_eq!(outcome.facts.gateway_address, Some(EntryClaim::Failed));
        assert_eq!(outcome.facts.gateway_integrity, Some(IntegrityClaim::Pass));
    }

    #[test]
    fn gateway_verified_address_with_local_reject_is_a_conflict_and_local_rejects() {
        let mut fixture = fixture(&[]);
        fixture.anchor.revoked = true;
        let body = b"hello\nworld";
        let to = vec![TO.to_string()];
        let mut input = input(&fixture, Some(body), FROM, &to, &[]);
        input.gateway_results = Some("result=verified; integrity=pass; address=verified");
        let outcome = verify(&input, &|_| found(&fixture));
        assert_eq!(outcome.verdict, Verdict::Reject);
        assert!(outcome.facts.address_conflict);
    }

    #[test]
    fn malformed_gateway_results_are_treated_as_missing() {
        let fixture = fixture(&[]);
        let body = b"hello\nworld";
        let to = vec![TO.to_string()];
        let mut input = input(&fixture, Some(body), FROM, &to, &[]);
        input.gateway_results = Some("not-a-results-header");
        let outcome = verify(&input, &|_| found(&fixture));
        assert_eq!(outcome.verdict, Verdict::Accept);
        assert!(!outcome.facts.address_conflict);
        assert!(outcome.facts.gateway_address.is_none());
    }

    #[test]
    fn matching_gateway_address_is_not_a_conflict() {
        let fixture = fixture(&[]);
        let body = b"hello\nworld";
        let to = vec![TO.to_string()];
        let mut input = input(&fixture, Some(body), FROM, &to, &[]);
        input.gateway_results = Some("result=verified; integrity=delegated; address=verified");
        let outcome = verify(&input, &|_| found(&fixture));
        assert_eq!(outcome.verdict, Verdict::Accept);
        assert!(!outcome.facts.address_conflict);
    }

    #[test]
    fn a_changed_body_is_a_body_hash_mismatch() {
        let fixture = fixture(&[]);
        let to = vec![TO.to_string()];
        let outcome = verify(
            &input(&fixture, Some(b"hello\nworld!"), FROM, &to, &[]),
            &|_| found(&fixture),
        );
        assert_eq!(outcome.reason, Some(Reason::BodyHashMismatch));
        assert_eq!(outcome.verdict, Verdict::Reject);
    }

    #[test]
    fn a_changed_recipient_is_a_rcpt_hash_mismatch() {
        let fixture = fixture(&[]);
        let body = b"hello\nworld";
        let to = vec!["eve@test.local".to_string()];
        let outcome = verify(&input(&fixture, Some(body), FROM, &to, &[]), &|_| {
            found(&fixture)
        });
        assert_eq!(outcome.reason, Some(Reason::RcptHashMismatch));
    }

    #[test]
    fn a_changed_bh_echo_is_attributed_before_the_signature() {
        let fixture = fixture(&[]);
        let body = b"hello\nworld";
        let to = vec![TO.to_string()];
        let mut tampered = fixture.header.clone();
        tampered = tampered.replace(
            &fixture.projection_hash,
            "sha256:0000000000000000000000000000000000000000000000000000000000000000",
        );
        let mut verify_input = input(&fixture, Some(body), FROM, &to, &[]);
        verify_input.signature = Some(&tampered);
        let outcome = verify(&verify_input, &|_| found(&fixture));
        assert_eq!(outcome.reason, Some(Reason::BodyHashMismatch));
    }

    #[test]
    fn a_changed_did_or_signature_is_signature_invalid() {
        let fixture = fixture(&[]);
        let body = b"hello\nworld";
        let to = vec![TO.to_string()];
        let mut did_input = input(&fixture, Some(body), FROM, &to, &[]);
        let tampered = fixture.header.replace(&fixture.did, "did:key:z6MkOther");
        did_input.signature = Some(&tampered);
        assert_eq!(
            verify(&did_input, &|_| found(&fixture)).reason,
            Some(Reason::SignatureInvalid)
        );

        let mut sig_input = input(&fixture, Some(body), FROM, &to, &[]);
        let broken = fixture.header.replace("s=", "s=AAAA");
        sig_input.signature = Some(&broken);
        assert_eq!(
            verify(&sig_input, &|_| found(&fixture)).reason,
            Some(Reason::SignatureInvalid)
        );
    }

    #[test]
    fn a_timestamp_outside_the_window_is_refused() {
        let fixture = fixture(&[]);
        let body = b"hello\nworld";
        let to = vec![TO.to_string()];
        let mut verify_input = input(&fixture, Some(body), FROM, &to, &[]);
        verify_input.gateway_time = Some(T + 400);
        assert_eq!(
            verify(&verify_input, &|_| found(&fixture)).reason,
            Some(Reason::TimestampOutOfWindow)
        );
    }

    #[test]
    fn the_timestamp_window_is_inclusive_at_three_hundred_seconds() {
        let fixture = fixture(&[]);
        let body = b"hello\nworld";
        let to = vec![TO.to_string()];
        for (gateway_time, delta) in [(T + 300, -300), (T - 300, 300)] {
            let mut verify_input = input(&fixture, Some(body), FROM, &to, &[]);
            verify_input.gateway_time = Some(gateway_time);
            let outcome = verify(&verify_input, &|_| found(&fixture));
            assert_eq!(outcome.verdict, Verdict::Accept, "{:?}", outcome.reason);
            assert_eq!(outcome.facts.timestamp_delta, Some(delta));
        }
        for gateway_time in [T + 301, T - 301] {
            let mut verify_input = input(&fixture, Some(body), FROM, &to, &[]);
            verify_input.gateway_time = Some(gateway_time);
            let outcome = verify(&verify_input, &|_| found(&fixture));
            assert_eq!(outcome.reason, Some(Reason::TimestampOutOfWindow));
            assert_eq!(outcome.verdict, Verdict::Reject);
        }
    }

    #[test]
    fn timestamp_arithmetic_is_overflow_free_at_i64_extremes() {
        assert_eq!(timestamp_window(i64::MIN, i64::MAX), (None, false));
        assert_eq!(timestamp_window(i64::MAX, i64::MIN), (None, false));
        assert_eq!(timestamp_window(i64::MIN, 0), (Some(i64::MIN), false));
        assert_eq!(timestamp_window(i64::MAX, 0), (Some(i64::MAX), false));
        assert_eq!(
            timestamp_window(i64::MIN, i64::MIN + 300),
            (Some(-300), true)
        );
        assert_eq!(
            timestamp_window(i64::MAX, i64::MAX - 300),
            (Some(300), true)
        );
        assert_eq!(
            timestamp_window(i64::MIN, i64::MIN + 301),
            (Some(-301), false)
        );
        assert_eq!(timestamp_window(100, 400), (Some(-300), true));
        assert_eq!(timestamp_window(100, 401), (Some(-301), false));
        assert_eq!(timestamp_window(400, 100), (Some(300), true));
        assert_eq!(timestamp_window(401, 100), (Some(301), false));
    }

    #[test]
    fn extreme_gateway_timestamps_are_out_of_window_without_overflow() {
        let body = b"hello\nworld";
        let to = vec![TO.to_string()];
        for (t, gateway_time, expected_delta) in [
            (T, i64::MIN, None),
            (T, i64::MAX, Some(T - i64::MAX)),
            (i64::MAX, i64::MIN, None),
            (i64::MAX, 0, Some(i64::MAX)),
        ] {
            let fixture = fixture_at(t, &[]);
            let mut verify_input = input(&fixture, Some(body), FROM, &to, &[]);
            verify_input.gateway_time = Some(gateway_time);
            verify_input.now = t;
            let outcome = verify(&verify_input, &|_| found(&fixture));
            assert_eq!(outcome.reason, Some(Reason::TimestampOutOfWindow));
            assert_eq!(outcome.verdict, Verdict::Reject);
            assert_eq!(outcome.facts.timestamp_delta, expected_delta);
        }
    }

    #[test]
    fn extreme_timestamps_inside_the_window_keep_their_delta() {
        let body = b"hello\nworld";
        let to = vec![TO.to_string()];
        for (t, gateway_time, expected_delta) in
            [(i64::MAX, i64::MAX - 300, Some(300)), (0, 300, Some(-300))]
        {
            let fixture = fixture_at(t, &[]);
            let mut verify_input = input(&fixture, Some(body), FROM, &to, &[]);
            verify_input.gateway_time = Some(gateway_time);
            verify_input.now = t;
            let outcome = verify(&verify_input, &|_| found(&fixture));
            assert_eq!(outcome.verdict, Verdict::Accept, "{:?}", outcome.reason);
            assert_eq!(outcome.facts.timestamp_delta, expected_delta);
        }
    }

    #[test]
    fn an_absent_signature_is_absent_not_failed() {
        let fixture = fixture(&[]);
        let to = vec![TO.to_string()];
        let mut verify_input = input(&fixture, Some(b"x"), FROM, &to, &[]);
        verify_input.signature = None;
        let outcome = verify(&verify_input, &|_| found(&fixture));
        assert_eq!(outcome.verdict, Verdict::Absent);
        assert_eq!(outcome.reason, Some(Reason::DidAbsent));
    }

    #[test]
    fn missing_body_signed_is_not_verifiable() {
        let fixture = fixture(&[]);
        let to = vec![TO.to_string()];
        let outcome = verify(&input(&fixture, None, FROM, &to, &[]), &|_| found(&fixture));
        assert_eq!(outcome.reason, Some(Reason::NotVerifiable));
        assert_eq!(outcome.verdict, Verdict::AcceptWarn);
    }

    #[test]
    fn a_missing_anchor_is_anchor_not_found_and_an_outage_is_chain_unavailable() {
        let fixture = fixture(&[]);
        let to = vec![TO.to_string()];
        let body = b"hello\nworld";
        assert_eq!(
            verify(&input(&fixture, Some(body), FROM, &to, &[]), &|_| {
                AnchorAnswer::NotFound
            })
            .reason,
            Some(Reason::AnchorNotFound)
        );
        let outcome = verify(&input(&fixture, Some(body), FROM, &to, &[]), &|_| {
            AnchorAnswer::Unavailable
        });
        assert_eq!(outcome.reason, Some(Reason::ChainUnavailable));
        assert_eq!(outcome.verdict, Verdict::AcceptFlag);
    }

    #[test]
    fn attachments_are_hashed_locally_and_a_missing_byte_degrades() {
        let files = vec![("q3.pdf".to_string(), b"PDF".to_vec())];
        let fixture = fixture(&files);
        let to = vec![TO.to_string()];
        let body = b"hello\nworld";
        let present = [AttachmentEvidence {
            name: "q3.pdf",
            bytes: Some(b"PDF"),
        }];
        let outcome = verify(&input(&fixture, Some(body), FROM, &to, &present), &|_| {
            found(&fixture)
        });
        assert_eq!(outcome.verdict, Verdict::Accept);

        let tampered = [AttachmentEvidence {
            name: "q3.pdf",
            bytes: Some(b"PDG"),
        }];
        assert_eq!(
            verify(&input(&fixture, Some(body), FROM, &to, &tampered), &|_| {
                found(&fixture)
            })
            .reason,
            Some(Reason::BodyHashMismatch)
        );

        let missing = [AttachmentEvidence {
            name: "q3.pdf",
            bytes: None,
        }];
        let outcome = verify(&input(&fixture, Some(body), FROM, &to, &missing), &|_| {
            found(&fixture)
        });
        assert_eq!(outcome.reason, Some(Reason::AttachmentFetchFailed));
        assert_eq!(outcome.verdict, Verdict::AcceptFlag);
    }

    #[test]
    fn lifecycle_is_reported_as_revoked_or_expired() {
        let fixture = fixture(&[]);
        let to = vec![TO.to_string()];
        let body = b"hello\nworld";
        let mut revoked = fixture.anchor.clone();
        revoked.revoked = true;
        assert_eq!(
            verify(&input(&fixture, Some(body), FROM, &to, &[]), &|_| {
                signed_answer(&revoked)
            })
            .reason,
            Some(Reason::AnchorRevoked)
        );
        let mut expired = fixture.anchor.clone();
        expired.valid_until = Some(T - 1);
        assert_eq!(
            verify(&input(&fixture, Some(body), FROM, &to, &[]), &|_| {
                signed_answer(&expired)
            })
            .reason,
            Some(Reason::AnchorExpired)
        );
    }
}
