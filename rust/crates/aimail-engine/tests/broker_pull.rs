//! H-07 broker transport with the production verifier and router.
//!
//! `aimail-transport` cannot depend on `aimail-engine` (the dependency points the other way), so
//! the cases that need both the broker link and the real [`HttpDidVerifier`] live here. No gateway
//! is required: the host transport is an in-memory `HostHttp`, and both tamper cases (body hash
//! mismatch, invalid signature) are rejected before the anchor lookup, so the verifier never
//! opens a socket.
//!
//! N33 is the existing contract and is asserted explicitly: a verifier-rejected delivery never
//! reaches the host and is acked by the kernel itself after its rejection copy is written. The
//! host is never asked for a verdict, so there is no host-side ack. Paused/unbound deliveries take
//! the router-skip path instead: no delivery and no ack at all.

#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use aimail_engine::delivery::HttpDidVerifier;
use aimail_protocol::anchor::{email_binding_preimage, payload_hash};
use aimail_protocol::mail::{
    base64url_encode, content_v1_hash, render_header, signing_preimage, AttachmentDigest,
    ContentProjection, DidSignature, SigningObject,
};
use aimail_transport::broker::{
    BrokerAttachments, BrokerLink, BrokerProfiles, HostHttp, HostReply, HostRequest,
};
use aimail_transport::pull_machine::Mode;
use aimail_transport::service::{DeliveryVerifier, Envelope, PullService, ServiceConfig, Step};
use serde_json::Value;

type Responder = dyn Fn(&HostRequest) -> Result<HostReply, String> + Send + Sync;

struct FakeHost {
    responder: Box<Responder>,
    requests: Mutex<Vec<HostRequest>>,
}

impl FakeHost {
    fn new(
        responder: impl Fn(&HostRequest) -> Result<HostReply, String> + Send + Sync + 'static,
    ) -> Arc<Self> {
        Arc::new(Self {
            responder: Box::new(responder),
            requests: Mutex::new(Vec::new()),
        })
    }

    fn requests(&self) -> Vec<HostRequest> {
        self.requests.lock().expect("requests").clone()
    }
}

impl HostHttp for FakeHost {
    fn exchange(&self, request: &HostRequest) -> Result<HostReply, String> {
        self.requests
            .lock()
            .expect("requests")
            .push(request.clone());
        (self.responder)(request)
    }
}

fn reply(status: u16, body: impl AsRef<[u8]>) -> Result<HostReply, String> {
    Ok(HostReply {
        status,
        body: body.as_ref().to_vec(),
    })
}

fn poll_reply(id: u64, body: Value) -> Result<HostReply, String> {
    reply(
        200,
        serde_json::json!({
            "batches": [{
                "body": body,
                "deliveries": [{
                    "id": id,
                    "email": "a@test.local",
                    "headers": {}
                }]
            }]
        })
        .to_string(),
    )
}

/// A one-shot local chain-owner attestation endpoint for the mail-credential
/// status check. The host transport is not used for this leg: the send path
/// resolves credential status through its own HTTP client.
fn spawn_anchor_status_server(
    anchor_json: String,
    attestation_seed: [u8; 32],
) -> (String, std::thread::JoinHandle<bool>) {
    use std::io::{Read, Write};
    use std::time::{Duration, Instant};

    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind status listener");
    listener.set_nonblocking(true).expect("nonblocking");
    let base_url = format!("http://{}", listener.local_addr().expect("addr"));
    let attestation_did = did_sdk::crypto::encode_did_key(
        &did_sdk::crypto::ed25519::public_key_from_seed(&attestation_seed),
    );
    let handle = std::thread::spawn(move || {
        let deadline = Instant::now() + Duration::from_secs(10);
        while Instant::now() < deadline {
            let (mut stream, _) = match listener.accept() {
                Ok(accepted) => accepted,
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                    std::thread::sleep(Duration::from_millis(10));
                    continue;
                }
                Err(_) => return false,
            };
            let _ = stream.set_read_timeout(Some(Duration::from_millis(500)));
            let mut request = Vec::new();
            let mut buffer = [0u8; 4096];
            while let Ok(read) = stream.read(&mut buffer) {
                if read == 0 {
                    break;
                }
                request.extend_from_slice(&buffer[..read]);
                if request.windows(4).any(|window| window == b"\r\n\r\n") {
                    break;
                }
            }
            let head = String::from_utf8_lossy(&request);
            let first_line = head.lines().next().unwrap_or_default();
            if !first_line.starts_with("GET /api/v1/did/anchor/") {
                return false;
            }
            let nonce = first_line
                .split_once("nonce=")
                .and_then(|(_, rest)| rest.split_whitespace().next())
                .unwrap_or_default();
            let attested_at = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|duration| duration.as_secs())
                .unwrap_or_default();
            let signing_input =
                format!("AnchorAttestation-v1\n{nonce}\n{attested_at}\n{anchor_json}");
            let signature = hex::encode(did_sdk::crypto::ed25519::sign_with_seed(
                &attestation_seed,
                signing_input.as_bytes(),
            ));
            let body = serde_json::json!({
                "anchor_json": anchor_json,
                "proof": {
                    "version": 1,
                    "nonce": nonce,
                    "attested_at": attested_at,
                    "signer": attestation_did,
                    "signature": signature,
                }
            })
            .to_string();
            let reply = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            let _ = stream.write_all(reply.as_bytes());
            return true;
        }
        false
    });
    (base_url, handle)
}

fn temp_home(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "aimail-engine-broker-{tag}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or(0)
    ));
    std::fs::create_dir_all(&dir).expect("temp home");
    dir
}

fn write_binding(home: &Path, email: &str, paused: bool) {
    let dir = home
        .join("systems")
        .join("sys-1")
        .join(aimail_store::binding::BindingFile::dir_name(email));
    std::fs::create_dir_all(&dir).expect("binding dir");
    let document = serde_json::json!({
        "email": email,
        "gateway_url": "https://gw.test",
        "system_id": "sys-1",
        "paused": paused,
    });
    std::fs::write(
        dir.join(aimail_contract::naming::BINDING_FILE),
        serde_json::to_vec_pretty(&document).expect("binding JSON"),
    )
    .expect("write binding");
}

fn config(home: &Path) -> ServiceConfig {
    let mut config = ServiceConfig::new("https://gw.test");
    config.identity = "a@test.local".to_string();
    config.system_id = "sys-1".to_string();
    config.month = Some("202612".to_string());
    config.home = Some(home.to_path_buf());
    config.mode = Mode::Poll;
    config.interval_ms = 1;
    config
}

fn service(config: ServiceConfig, host: Arc<FakeHost>) -> PullService<BrokerLink> {
    let verifier = Arc::new(HttpDidVerifier::from_service_config(&config).with_host(host.clone()));
    let link = BrokerLink::new(config.clone(), host.clone());
    let mut service = PullService::new(config.clone(), link)
        .with_attachments(Box::new(BrokerAttachments::new(
            config.clone(),
            host.clone(),
        )))
        .with_profiles(Box::new(BrokerProfiles::new(config.clone(), host)));
    service.set_verifier(verifier);
    service
}

const T: i64 = 1_765_144_656;

#[derive(Clone, Copy)]
enum Tamper {
    /// The gateway changed `body_signed` after the sender signed it.
    Body,
    /// The envelope carries a well-formed header whose signature bytes are invalid.
    Signature,
}

/// A delivery that would verify cleanly if the gateway had not tampered with it. The header is a
/// real Ed25519 signature over the subject/body/recipient projection.
fn tampered_payload(tamper: Tamper) -> Value {
    let seed = [7u8; 32];
    let public = did_sdk::crypto::ed25519::public_key_from_seed(&seed);
    let did = did_sdk::crypto::encode_did_key(&public);
    let from = "boss@corp.test";
    let to = "a@test.local";
    let subject = "tampered";
    let signed_body = "the signed text\n";
    let delivered_body = match tamper {
        Tamper::Body => "the gateway changed this text\n",
        Tamper::Signature => signed_body,
    };
    let attachments: Vec<AttachmentDigest> = Vec::new();
    let projection = ContentProjection {
        subject,
        body: signed_body,
        attachments: &attachments,
    };
    let bh = content_v1_hash(&projection).expect("content hash");
    let rh = aimail_protocol::recipient_hash([to], std::iter::empty());
    let object = SigningObject {
        did: &did,
        from,
        t: T,
        vc: "chain:anchor-1",
        bh: &bh,
        rh: &rh,
    };
    let preimage = signing_preimage(&object).expect("signing preimage");
    let mut signature = did_sdk::crypto::ed25519::sign_with_seed(&seed, &preimage);
    if matches!(tamper, Tamper::Signature) {
        signature = vec![0u8; 64];
    }
    let header = render_header(&DidSignature {
        v: 1,
        did: did.clone(),
        t: T,
        s: base64url_encode(&signature),
        vc: "chain:anchor-1".to_string(),
        bh: bh.clone(),
        rh: rh.clone(),
        extra: BTreeMap::new(),
    })
    .expect("DID-Signature header");
    serde_json::json!({
        "message_id": "m-tampered@test.local",
        "subject": subject,
        "from": from,
        "to": to,
        "body": delivered_body,
        "did": {
            "signature": header,
            "body_signed": delivered_body,
            "rcpt_to_raw": [to],
            "rcpt_cc_raw": [],
            "attachments": [],
            "gateway_time": T + 10,
        }
    })
}

fn first_poll_then_empty(
    polls: Arc<AtomicUsize>,
    body: Value,
    id: u64,
) -> impl Fn(&HostRequest) -> Result<HostReply, String> + Send + Sync + 'static {
    move |request| {
        if request.url.ends_with("/pending/ack") {
            reply(200, r#"{"acked":1}"#)
        } else if request.url.ends_with("/pending") {
            if polls.fetch_add(1, Ordering::SeqCst) == 0 {
                poll_reply(id, body.clone())
            } else {
                reply(200, r#"{"batches":[]}"#)
            }
        } else {
            Err(format!("unexpected request {}", request.url))
        }
    }
}

const SENDER_SEED: [u8; 32] = [7u8; 32];
const TRUST_SEED: [u8; 32] = [5u8; 32];
const ISSUER_DID: &str = "did:web:gw.test";
const ANCHOR_ID: &str = "anchor-1";

fn sender_did() -> String {
    let public = did_sdk::crypto::ed25519::public_key_from_seed(&SENDER_SEED);
    did_sdk::crypto::encode_did_key(&public)
}

fn trust_root_did() -> String {
    let public = did_sdk::crypto::ed25519::public_key_from_seed(&TRUST_SEED);
    did_sdk::crypto::encode_did_key(&public)
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn sender_key_agreement_public_b64() -> String {
    let secret =
        *did_sdk::keyvault_core::crypto::x25519::derive_address_agreement_secret(&SENDER_SEED)
            .unwrap();
    base64url_encode(&did_sdk::keyvault_core::crypto::x25519::public_key(&secret))
}

/// The EmailBinding v2 hash that makes this sender/from/issuer tuple valid.
fn anchor_binding_hash() -> String {
    let did = sender_did();
    let preimage = email_binding_preimage(
        &did,
        "boss@corp.test",
        ISSUER_DID,
        &sender_key_agreement_public_b64(),
    )
    .expect("binding preimage");
    payload_hash(&preimage)
}

/// The attested anchor the gateway would answer for this test identity. The proof is signed with
/// the pinned trust root over the per-request nonce, so `verify_attested_anchor` really runs.
fn anchor_response(nonce: &str) -> Result<HostReply, String> {
    let mut anchor = serde_json::json!({
        "anchor_id": ANCHOR_ID,
        "anchor_type": {"kind": "EmailBinding"},
        "submitter_id": 1,
        "issuer_did": ISSUER_DID,
        "delegated_by_did": null,
        "subject": {"kind": "Email", "value": "boss@corp.test"},
        "service_id": "service:test",
        "profile": did_sdk::EMAIL_BINDING_PROFILE,
        "public_payload": {
            "did": sender_did(),
            "keyAgreementPublicKey": sender_key_agreement_public_b64(),
        },
        "payload_hash": anchor_binding_hash(),
        "revoked": false,
        "created_at": 1,
        "valid_until": 0,
    });
    aimail_testkit::attach_anchor_host_evidence(&mut anchor, did_sdk::EMAIL_BINDING_PROFILE)
        .expect("attach anchor host evidence");
    let anchor_json = anchor.to_string();
    let attested_at = 1_700_000_000u64;
    let input = format!("AnchorAttestation-v1\n{nonce}\n{attested_at}\n{anchor_json}");
    let signature = did_sdk::crypto::ed25519::sign_with_seed(&TRUST_SEED, input.as_bytes());
    let proof = serde_json::json!({
        "version": 1,
        "nonce": nonce,
        "attested_at": attested_at,
        "signer": trust_root_did(),
        "signature": hex(&signature),
    });
    reply(
        200,
        serde_json::json!({"anchor_json": anchor_json, "proof": proof}).to_string(),
    )
}

/// A fully valid DID-signed mail. `vc` selects the primary gateway or an `anchor_sources` issuer.
fn valid_payload(vc: &str) -> Value {
    let public = did_sdk::crypto::ed25519::public_key_from_seed(&SENDER_SEED);
    let did = did_sdk::crypto::encode_did_key(&public);
    let from = "boss@corp.test";
    let to = "a@test.local";
    let subject = "budget";
    let body = "hello\nworld";
    let attachments: Vec<AttachmentDigest> = Vec::new();
    let projection = ContentProjection {
        subject,
        body,
        attachments: &attachments,
    };
    let bh = content_v1_hash(&projection).expect("content hash");
    let rh = aimail_protocol::recipient_hash([to], std::iter::empty());
    let object = SigningObject {
        did: &did,
        from,
        t: T,
        vc,
        bh: &bh,
        rh: &rh,
    };
    let preimage = signing_preimage(&object).expect("signing preimage");
    let signature = did_sdk::crypto::ed25519::sign_with_seed(&SENDER_SEED, &preimage);
    let header = render_header(&DidSignature {
        v: 1,
        did: did.clone(),
        t: T,
        s: base64url_encode(&signature),
        vc: vc.to_string(),
        bh: bh.clone(),
        rh: rh.clone(),
        extra: BTreeMap::new(),
    })
    .expect("DID-Signature header");
    serde_json::json!({
        "message_id": "m-valid@test.local",
        "subject": subject,
        "from": from,
        "to": to,
        "body": body,
        "did": {
            "signature": header,
            "body_signed": body,
            "rcpt_to_raw": [to],
            "rcpt_cc_raw": [],
            "attachments": [],
            "gateway_time": T + 10,
        }
    })
}

#[test]
fn tampered_and_invalid_did_deliveries_never_reach_the_host_and_keep_n33_ack() {
    for (tamper, reason) in [
        (Tamper::Body, "body_hash_mismatch"),
        (Tamper::Signature, "signature_invalid"),
    ] {
        let home = temp_home("tampered");
        write_binding(&home, "a@test.local", false);
        let polls = Arc::new(AtomicUsize::new(0));
        let host = FakeHost::new(first_poll_then_empty(polls, tampered_payload(tamper), 41));
        let config = config(&home);
        let mut service = service(config, host.clone());

        for _ in 0..4 {
            match service.advance() {
                Step::Deliver { .. } => {
                    panic!("a tampered delivery must never reach the host")
                }
                Step::Idle(_) => {}
                Step::Stop { .. } => break,
            }
        }
        assert_eq!(service.stats().dropped, 1, "{reason}");
        assert_eq!(
            service.stats().delivered,
            0,
            "the host was never asked for a verdict: {reason}"
        );
        // N33: the kernel acks a rejected delivery itself after its rejection copy is written.
        assert_eq!(service.stats().acked, 1, "N33 ack: {reason}");
        let requests = host.requests();
        assert!(
            requests
                .iter()
                .any(|request| request.url.ends_with("/pending/ack")),
            "N33: the kernel's ack leg is present: {reason}"
        );
        assert!(
            requests
                .iter()
                .all(|request| request.url.ends_with("/pending")
                    || request.url.ends_with("/pending/ack")),
            "a verifier drop must happen before profile/attachment legs: {reason}"
        );
        let leaf = home
            .join("systems")
            .join("sys-1")
            .join(aimail_store::binding::BindingFile::dir_name("a@test.local"));
        let store = aimail_store::Store::at(&leaf);
        assert!(
            store.has_rejected("m-tampered@test.local"),
            "the rejection audit copy must be written: {reason}"
        );
        let copy: Value = serde_json::from_slice(
            &std::fs::read(
                leaf.join("did")
                    .join("rejected")
                    .join("m-tampered_test.local.json"),
            )
            .expect("rejection copy readable"),
        )
        .expect("rejection copy JSON");
        assert_eq!(copy["reason"], reason);
        let _ = std::fs::remove_dir_all(&home);
    }
}

#[test]
fn valid_signed_mail_verifies_through_the_host_anchor_lookup_and_acks() {
    for (tag, vc, cross_gateway) in [
        ("primary", "chain:anchor-1", false),
        (
            "anchor-source",
            "chain:anchor-1@https://other-gw.test",
            true,
        ),
    ] {
        let home = temp_home(tag);
        write_binding(&home, "a@test.local", false);
        let polls = Arc::new(AtomicUsize::new(0));
        let counter = polls.clone();
        let vc_owned = vc.to_string();
        let host = FakeHost::new(move |request| {
            if request.url.ends_with("/pending/ack") {
                reply(200, r#"{"acked":1}"#)
            } else if request.url.ends_with("/pending") {
                if counter.fetch_add(1, Ordering::SeqCst) == 0 {
                    poll_reply(71, valid_payload(&vc_owned))
                } else {
                    reply(200, r#"{"batches":[]}"#)
                }
            } else if let Some((_, nonce)) = request.url.split_once("nonce=") {
                anchor_response(nonce)
            } else if request.url.contains("/api/v1/contacts?addresses=") {
                reply(200, "{}")
            } else {
                Err(format!("unexpected request {}", request.url))
            }
        });
        let mut config = config(&home);
        let trust_root = trust_root_did();
        config.attestation_trust_root = Some(trust_root.clone());
        if cross_gateway {
            config.anchor_sources = vec!["https://other-gw.test".to_string()];
            config
                .anchor_source_trust_roots
                .insert("https://other-gw.test".to_string(), trust_root);
        }
        let mut service = service(config, host.clone());

        let mut delivered = false;
        for _ in 0..4 {
            match service.advance() {
                Step::Deliver { delivery } => {
                    let (envelope, _route) = *delivery;
                    assert_eq!(envelope.delivery_id, 71, "{tag}");
                    assert_eq!(envelope.payload["subject"], "budget", "{tag}");
                    service
                        .feed_json(r#"{"status":"accepted"}"#)
                        .expect("verdict");
                    delivered = true;
                    break;
                }
                Step::Idle(_) => {}
                Step::Stop { .. } => break,
            }
        }
        assert!(delivered, "a valid signed mail must verify ({tag})");
        for _ in 0..4 {
            match service.advance() {
                Step::Deliver { .. } => panic!("unexpected second delivery ({tag})"),
                Step::Idle(_) => {}
                Step::Stop { .. } => break,
            }
        }
        assert_eq!(service.stats().delivered, 1, "{tag}");
        assert_eq!(service.stats().acked, 1, "{tag}");
        assert_eq!(service.stats().dropped, 0, "{tag}");

        let requests = host.requests();
        let anchor_base = if cross_gateway {
            "https://other-gw.test"
        } else {
            "https://gw.test"
        };
        let anchor_prefix = format!("{anchor_base}/api/v1/did/anchor/anchor-1?nonce=");
        let anchor = requests
            .iter()
            .find(|request| request.url.starts_with(&anchor_prefix))
            .unwrap_or_else(|| panic!("{tag}: anchor lookup must go through the host"));
        assert_eq!(anchor.method, "GET", "{tag}");
        assert!(
            anchor
                .headers
                .iter()
                .any(|(name, value)| name.eq_ignore_ascii_case("Accept")
                    && value == "application/json"),
            "{tag}: host transport adds the same Accept header"
        );
        assert!(
            anchor
                .headers
                .iter()
                .any(|(name, _)| name.eq_ignore_ascii_case("X-Aimail-Client")),
            "{tag}: host transport adds the same client-id header"
        );
        // The host callback carried the anchor lookup, the profile lookup and the N33 ack; no
        // direct socket is available at these https://gw.test URLs, so delivery proves the broker.
        assert!(
            requests
                .iter()
                .any(|request| request.url.contains("/api/v1/contacts?addresses=")),
            "{tag}: profile lookup goes through the host"
        );
        assert!(
            requests
                .iter()
                .any(|request| request.url.ends_with("/pending/ack")),
            "{tag}: ack goes through the host"
        );
        let _ = std::fs::remove_dir_all(&home);
    }
}

#[test]
fn sealed_failure_sender_lookup_and_receipt_post_go_through_the_host() {
    use aimail_host::Keystore as _;
    use aimail_store::binding::BindingFile;
    use aimail_store::keystore::FileKeystore;
    use aimail_store::Store;
    use aimail_types::{Binding, JsonMap, KeyPurpose};

    let home = temp_home("receipt");
    let email = "a@test.local";
    let leaf = BindingFile::at(&home).address_dir("sys-1", email);
    std::fs::create_dir_all(&leaf).expect("leaf");
    let keystore = FileKeystore::new(&leaf);
    let mail_key = keystore
        .generate(KeyPurpose::MailSigning)
        .expect("mail key");
    let mail_did = keystore.key_did(&mail_key).expect("mail did");
    let key_agreement = aimail_store::address_key_agreement_public_key(&leaf, &mail_key).unwrap();
    let key_agreement_public_key = base64url_encode(&key_agreement);
    let vc = aimail_testkit::issue_email_binding_vc(&mail_did, email, "anchor-mail")
        .expect("issue EmailBindingVC");
    let issuer_did = vc.issuer.clone();
    let preimage = email_binding_preimage(&mail_did, email, &issuer_did, &key_agreement_public_key)
        .expect("email binding preimage");
    let anchor_payload_hash = payload_hash(&preimage);
    let attestation_seed = [0x77u8; 32];
    let attestation_did = did_sdk::crypto::encode_did_key(
        &did_sdk::crypto::ed25519::public_key_from_seed(&attestation_seed),
    );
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
            "keyAgreementPublicKey": key_agreement_public_key,
        },
        "payload_hash": anchor_payload_hash,
        "revoked": false,
        "valid_until": 0,
    });
    aimail_testkit::attach_anchor_host_evidence(&mut anchor, did_sdk::EMAIL_BINDING_PROFILE)
        .expect("attach anchor host evidence");
    let anchor_json = anchor.to_string();
    let (status_base, status_server) = spawn_anchor_status_server(anchor_json, attestation_seed);
    let seed_signer = aimail_store::AimailDid::for_address(
        &leaf,
        &mail_did,
        &mail_key,
        Some("mail-signing".into()),
    )
    .expect("seed signer");
    seed_signer
        .store_email_binding_vc(vc)
        .expect("store EmailBindingVC");
    let mut extra = JsonMap::new();
    extra.insert(
        "did_anchor_id".to_string(),
        serde_json::json!("anchor-mail"),
    );
    let binding = Binding {
        email: email.to_string(),
        gateway_url: status_base.clone(),
        domain: "test.local".into(),
        system_id: "sys-1".into(),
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
        key_agreement_public_key: Some(key_agreement_public_key),
        did_binding_id: None,
        host_id: None,
        workspace_binding: None,
        mapping_version: None,
        extra,
    };
    Store::at(&leaf)
        .write_binding(&binding)
        .expect("write binding");

    let mut envelope = Envelope {
        delivery_id: 91,
        delivery_email: email.into(),
        payload: serde_json::json!({
            "from": "bob@test.local",
            "subject": "sealed",
            "body": "{\"secret\":\"original-ciphertext-marker\"}",
            "did": {
                "signature": "DID-Signature: v=1",
                "rcpt_to_raw": [email],
                "rcpt_cc_raw": [],
                "enc": {"v": 1, "alg": "x25519-xchacha20poly1305", "level": "restricted"}
            }
        }),
        message_id: "m-receipt@test.local".into(),
        address: String::new(),
        persona: String::new(),
        sys_name: String::new(),
        recipients_text: String::new(),
        ctx: BTreeMap::new(),
        thread_id: String::new(),
        thread_summary: None,
        prompt: "whoami",
        role_prompt: String::new(),
        attachment_dir: None,
        attachments: Vec::new(),
        attachments_md: Vec::new(),
        attachment_bytes: Vec::new(),
    };
    let host_base = status_base.clone();
    let host = FakeHost::new(move |request| {
        if request.url.starts_with(&format!(
            "{host_base}/api/v1/did/anchor/email/bob%40test.local?nonce="
        )) {
            reply(200, r#"{}"#)
        } else if request.url == format!("{host_base}/api/v1/send") {
            reply(200, "{}")
        } else {
            Err(format!("unexpected request {}", request.url))
        }
    });
    let mut service_config = config(&home);
    service_config.base_url = status_base.clone();
    service_config.attestation_trust_root = Some(attestation_did);
    let verifier = HttpDidVerifier::from_service_config(&service_config).with_host(host.clone());
    assert_eq!(
        verifier.open_sealed(&mut envelope).as_deref(),
        Some("sealed_unsupported")
    );
    assert!(status_server.join().expect("status server"));

    let requests = host.requests();
    let keys = requests
        .iter()
        .find(|request| {
            request.url.starts_with(&format!(
                "{status_base}/api/v1/did/anchor/email/bob%40test.local?nonce="
            ))
        })
        .expect("sender EmailBinding lookup through the host");
    assert_eq!(keys.method, "GET");
    let receipt = requests
        .iter()
        .find(|request| request.url == format!("{status_base}/api/v1/send"))
        .expect("receipt POST through the host");
    assert_eq!(receipt.method, "POST");
    assert!(receipt.headers.iter().any(|(name, value)| {
        name.eq_ignore_ascii_case("Content-Type") && value == "application/json"
    }));
    assert!(receipt
        .headers
        .iter()
        .any(|(name, _)| name.eq_ignore_ascii_case("X-Aimail-Did")));
    let body: Value =
        serde_json::from_str(receipt.body.as_deref().expect("receipt body")).expect("receipt JSON");
    assert_eq!(body["to"], "bob@test.local");
    assert_eq!(body["headers"]["X-Aimail-Receipt"], "sealed-failure");
    assert!(body["headers"]["DID-Signature"].is_string());
    assert!(!body["markdown"]
        .as_str()
        .expect("markdown")
        .contains("original-ciphertext-marker"));
    assert!(body["markdown"]
        .as_str()
        .expect("markdown")
        .contains("sealed_unsupported"));
    let _ = std::fs::remove_dir_all(&home);
}

fn route_payload() -> Value {
    // No sender/recipient fields: enrichment must not attempt a profile lookup away from the
    // broker, so only routing decides this delivery.
    serde_json::json!({"subject": "hi"})
}

#[test]
fn paused_and_unbound_addresses_are_never_delivered_or_acked() {
    for (tag, binding_email, paused) in [
        ("paused", Some("a@test.local"), true),
        ("unbound", Some("other@test.local"), false),
        ("no-binding", None, false),
    ] {
        let home = temp_home(tag);
        if let Some(email) = binding_email {
            write_binding(&home, email, paused);
        }
        let polls = Arc::new(AtomicUsize::new(0));
        let host = FakeHost::new(first_poll_then_empty(polls, route_payload(), 51));
        let config = config(&home);
        let mut service = service(config, host.clone());

        for _ in 0..4 {
            match service.advance() {
                Step::Deliver { .. } => {
                    panic!("a {tag} address must never reach the host")
                }
                Step::Idle(_) => {}
                Step::Stop { .. } => break,
            }
        }
        assert!(service.stats().skipped >= 1, "{tag}: router skipped it");
        assert_eq!(service.stats().delivered, 0, "{tag}");
        assert_eq!(service.stats().acked, 0, "{tag}: a skip is not acked");
        let requests = host.requests();
        assert!(
            requests
                .iter()
                .all(|request| request.url.ends_with("/pending")),
            "{tag}: only the pending poll, never an ack: {:?}",
            requests
                .iter()
                .map(|request| request.url.as_str())
                .collect::<Vec<_>>()
        );
        let _ = std::fs::remove_dir_all(&home);
    }
}
