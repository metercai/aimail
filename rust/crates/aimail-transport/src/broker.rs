//! The host-transport link (H-07 plan A): the kernel drives the pull loop, the host carries one
//! HTTP request/response at a time.
//!
//! Why a second link instead of a transport switch inside [`HttpLink`](crate::service::HttpLink):
//! the broker is a host capability (Electron's `pi.net.fetch` answers one whole response and
//! cannot stream), and the existing `HttpLink`/`PullService` contracts are frozen. These types are
//! additive:
//!
//! * [`HostHttp`] — the seam. A host implements it by moving a [`HostRequest`] to its own egress
//!   and answering with a [`HostReply`]; the Node binding does that with a ThreadsafeFunction and
//!   request ids, so attachment downloads can be in flight at the same time.
//! * [`BrokerLink`] — the same poll/ack/send legs as the HTTP link: same paths, bodies, signed
//!   headers and reply semantics, but every request goes through `HostHttp`, and there is no
//!   probe/stream path at all (those answer "refused"/"closed" without touching the host).
//! * [`BrokerAttachments`] / [`BrokerProfiles`] — the attachment and contact lookups the
//!   preprocessing chain needs, over the same seam (the broker is not only the pull leg).
//!
//! The transport is **poll-only**. The service a binding builds forces `mode: poll`; a probe or
//! stream call can only be a state-machine bug, and refusing it locally means no request is sent
//! and no whole HTTP response is ever passed off as an SSE event. Request building, signature
//! generation, reply normalisation and the ack decision remain the kernel's: the host only moves
//! bytes and later returns the delivery verdict.

use std::sync::Arc;

use serde_json::{Map, Value};

use crate::http::Reply;
use crate::limits::{MAX_ATTACHMENT_BYTES, MAX_HTTP_RESPONSE_BYTES};
use crate::pull_run::{Frame, Link, PollAnswer, ProbeAnswer, StreamAnswer};
use crate::service::{
    ack_body, install_binding_request_signer, interpret_ack_reply, interpret_poll_reply,
    interpret_send_reply, pending_body, send_body, signed_headers, AttachmentSource, ProfileSource,
    ServiceConfig, SEND_PATH,
};

/// One request the kernel wants the host to perform.
///
/// `url` is already absolute and `headers` already carry the kernel's signature, anchor claim,
/// client id and content type — the host must not add or rewrite request headers. `body` is UTF-8
/// text (the kernel's JSON legs); `None` means no request body.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostRequest {
    /// Upper-case HTTP method (`GET` / `POST`).
    pub method: String,
    /// Absolute URL (base URL joined with the kernel's path).
    pub url: String,
    /// The headers to send, in the kernel's order.
    pub headers: Vec<(String, String)>,
    /// The UTF-8 request body, when the leg carries one.
    pub body: Option<String>,
    /// The request budget the kernel would have used for this leg.
    pub timeout_ms: u64,
}

/// One HTTP answer from the host.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostReply {
    /// The HTTP status.
    pub status: u16,
    /// The response body bytes. Binary attachments stay bytes.
    pub body: Vec<u8>,
}

/// The host transport seam.
///
/// Synchronous because the pull loop runs on its own thread; the host keeps its own asynchrony and
/// blocks this call until the answer (or a transport failure) is available. Implementations must
/// be safe to call from several threads at once: the kernel downloads attachments in parallel.
pub trait HostHttp: Send + Sync {
    /// Perform one request. `Err` is a transport failure (no HTTP status was received).
    fn exchange(&self, request: &HostRequest) -> Result<HostReply, String>;
}

/// The broker-backed pull link: poll / ack / send through a [`HostHttp`].
pub struct BrokerLink {
    config: ServiceConfig,
    host: Arc<dyn HostHttp>,
}

impl BrokerLink {
    /// A link for one address/group over a host transport.
    #[must_use]
    pub fn new(config: ServiceConfig, host: Arc<dyn HostHttp>) -> Self {
        Self { config, host }
    }

    fn request(&self, method: &str, path: &str, body: Option<&[u8]>) -> Reply {
        reply_from_host(
            self.host
                .exchange(&config_request(&self.config, method, path, body)),
        )
    }
}

impl Link for BrokerLink {
    fn probe(&self) -> ProbeAnswer {
        // Never a host request: the broker is poll-only, and a whole response cannot be read as an
        // event stream. `status: None` keeps this a transport refusal, not an auth failure.
        ProbeAnswer::Refused {
            reason: "broker transport is poll-only".to_string(),
            status: None,
        }
    }

    fn open_stream(&self) -> StreamAnswer {
        StreamAnswer::Refused {
            reason: "broker transport is poll-only".to_string(),
            status: None,
        }
    }

    fn next_frame(&self) -> Frame {
        Frame::Closed {
            reason: "broker transport is poll-only".to_string(),
        }
    }

    fn poll(&self, limit: u32) -> PollAnswer {
        let bytes = pending_body(&self.config, limit);
        let reply = self.request("POST", self.config.pending_path(), Some(&bytes));
        interpret_poll_reply(&self.config, &reply)
    }

    fn send(&self, reply_to: &str, subject: &str, body: &str) -> Result<(), String> {
        let bytes = send_body(reply_to, subject, body);
        let reply = self.request("POST", SEND_PATH, Some(&bytes));
        interpret_send_reply(&reply)
    }

    fn ack(&self, ids: &[u64]) -> Result<u64, String> {
        let bytes = ack_body(ids);
        let reply = self.request("POST", self.config.ack_path(), Some(&bytes));
        interpret_ack_reply(&reply)
    }
}

/// Broker-backed attachment downloads for the preprocessing chain.
///
/// Mirrors `HttpAttachments`: same path, same signing rule (per-delivery address, re-resolved from
/// the bindings on disk), same status check. Only the request transport differs.
pub struct BrokerAttachments {
    config: ServiceConfig,
    host: Arc<dyn HostHttp>,
}

impl BrokerAttachments {
    /// A source for one mailbox over the host transport.
    #[must_use]
    pub fn new(config: ServiceConfig, host: Arc<dyn HostHttp>) -> Self {
        Self { config, host }
    }
}

impl AttachmentSource for BrokerAttachments {
    fn fetch(&self, identity: &str, id: &str) -> Result<Vec<u8>, String> {
        let path = format!("/api/v1/attachments/{id}");
        // Sign this leg as the delivery's address, the way `HttpAttachments` does: attachment
        // permissions are per recipient, so a multi-address group cannot fetch every mailbox's
        // bytes as its representative identity.
        let mut config = self.config.clone();
        config.identity = identity.to_string();
        config.request_signer = None;
        install_binding_request_signer(&mut config);
        let request = config_request(&config, "GET", &path, None);
        let reply = self.host.exchange(&request)?;
        if !(200..300).contains(&reply.status) {
            return Err(format!("HTTP {}", reply.status));
        }
        if reply.body.len() > MAX_ATTACHMENT_BYTES {
            return Err(format!(
                "attachment response exceeds the {MAX_ATTACHMENT_BYTES} byte limit"
            ));
        }
        Ok(reply.body)
    }
}

/// Broker-backed batch contact profiles for the preprocessing chain.
///
/// Mirrors `HttpProfiles`: same path, same signing, same "only a 200 yields profiles, a failure
/// is non-fatal and injects nothing" reading.
pub struct BrokerProfiles {
    config: ServiceConfig,
    host: Arc<dyn HostHttp>,
}

impl BrokerProfiles {
    /// A source for one mailbox over the host transport.
    #[must_use]
    pub fn new(config: ServiceConfig, host: Arc<dyn HostHttp>) -> Self {
        Self { config, host }
    }
}

impl ProfileSource for BrokerProfiles {
    fn fetch(
        &self,
        addresses: &[String],
    ) -> Result<Option<aimail_preprocess::contacts::Contacts>, String> {
        let Some(path) = aimail_preprocess::contacts::path(addresses) else {
            return Ok(None);
        };
        let request = config_request(&self.config, "GET", &path, None);
        let reply = self.host.exchange(&request)?;
        if reply.body.len() > MAX_HTTP_RESPONSE_BYTES {
            return Ok(None);
        }
        let text = String::from_utf8_lossy(&reply.body);
        let fields = serde_json::from_str::<Value>(&text)
            .ok()
            .and_then(|value| value.as_object().cloned());
        Ok(fields.and_then(|fields| aimail_preprocess::contacts::parse(reply.status, &fields)))
    }
}

/// One header in the request, with the same "a later value replaces an earlier one" behaviour a
/// JSON header object has in the host callback.
fn set_header(headers: &mut Vec<(String, String)>, name: &str, value: &str) {
    if let Some(existing) = headers
        .iter_mut()
        .find(|(candidate, _)| candidate.eq_ignore_ascii_case(name))
    {
        existing.1 = value.to_string();
    } else {
        headers.push((name.to_string(), value.to_string()));
    }
}

/// Build one host request exactly as the HTTP client would put it on the wire.
///
/// `HttpClient::send_raw` adds `X-Aimail-Client` and `Accept: application/json` before the
/// caller's headers, then adds `Content-Type: application/json` for a body that did not bring its
/// own content type. The signature, anchor claim, `X-Aimail-Client-Id` and client signature all
/// come from the headers the caller passes. This is public for the engine verifier (H-07): its
/// anchor fetch, sender-key lookup and sealed-failure receipt sign their own headers and route
/// them through [`HostHttp`] when a host is installed.
#[must_use]
pub fn host_request(
    base_url: &str,
    method: &str,
    path: &str,
    body: Option<&[u8]>,
    headers: &[(String, String)],
    timeout_ms: u64,
) -> HostRequest {
    let mut wire: Vec<(String, String)> = Vec::new();
    set_header(
        &mut wire,
        "X-Aimail-Client",
        crate::http::process_client_id(),
    );
    set_header(&mut wire, "Accept", "application/json");
    for (name, value) in headers {
        set_header(&mut wire, name, value);
    }
    if body.is_some()
        && !wire
            .iter()
            .any(|(name, _)| name.eq_ignore_ascii_case("content-type"))
    {
        set_header(&mut wire, "Content-Type", "application/json");
    }
    HostRequest {
        method: method.to_ascii_uppercase(),
        url: crate::http::join_url(base_url, path),
        headers: wire,
        body: body.map(|bytes| String::from_utf8_lossy(bytes).into_owned()),
        timeout_ms,
    }
}

/// Build a pull/attachment/profile leg from a [`ServiceConfig`] (signing with the same
/// `signed_headers` the HTTP link calls).
fn config_request(
    config: &ServiceConfig,
    method: &str,
    path: &str,
    body: Option<&[u8]>,
) -> HostRequest {
    host_request(
        &config.base_url,
        method,
        path,
        body,
        &signed_headers(config, method, path, body.unwrap_or(&[])),
        config.timeout_ms,
    )
}

/// Turn the host's answer into the same normalised reply `HttpClient::request` produces.
pub fn reply_from_host(result: Result<HostReply, String>) -> Reply {
    match result {
        Ok(reply) if reply.body.len() > MAX_HTTP_RESPONSE_BYTES => Reply {
            status: 0,
            error: Some(format!(
                "broker HTTP response body exceeds the {MAX_HTTP_RESPONSE_BYTES} byte limit"
            )),
            fields: Map::new(),
            body_text: None,
        },
        Ok(reply) => crate::http::normalise(reply.status, &String::from_utf8_lossy(&reply.body)),
        // No answer at all: the shipped clients report status 0 with the reason in `error`.
        Err(error) => Reply {
            status: 0,
            error: Some(error),
            fields: Map::new(),
            body_text: None,
        },
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Mutex;

    use super::*;
    use crate::pull_machine::Mode;
    use crate::pull_run::RawDelivery;
    use crate::service::{DeliveryVerifier, Envelope, PullService, Step, VerifyDrop, VerifyReport};

    type Responder = dyn Fn(&HostRequest) -> Result<HostReply, String> + Send + Sync;

    /// A host that records every request and answers from a closure — the broker's JS side, in
    /// memory. Safe for the parallel attachment threads because both the recorder and the
    /// responder are shared.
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

        fn paths(&self) -> Vec<String> {
            self.requests()
                .into_iter()
                .map(|request| request.url)
                .collect()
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

    fn poll_config() -> ServiceConfig {
        let mut config = ServiceConfig::new("https://gw.test");
        config.agent_system_id = "z6MktvdKuRtW7PYT2yFaS2bVHt4G2EvuRrwfKr6CvcedZEoA".to_string();
        config.mode = Mode::Poll;
        config.interval_ms = 1;
        config
    }

    fn header<'a>(request: &'a HostRequest, name: &str) -> Option<&'a str> {
        request
            .headers
            .iter()
            .find(|(candidate, _)| candidate.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }

    fn mail(id: u64) -> RawDelivery {
        RawDelivery {
            id,
            email: "a@test.local".into(),
            headers: serde_json::json!({"X-Aimail-Email": "a@test.local"}),
            body: serde_json::json!({"subject": "hi", "to": "a@test.local"}),
        }
    }

    fn batch(deliveries: &[RawDelivery]) -> String {
        let batches: Vec<Value> = deliveries
            .iter()
            .map(|delivery| {
                serde_json::json!({
                    "body": delivery.body,
                    "deliveries": [{
                        "id": delivery.id,
                        "email": delivery.email,
                        "headers": delivery.headers,
                    }],
                })
            })
            .collect();
        serde_json::json!({"batches": batches}).to_string()
    }

    /// Drive until a step the test names, so an idle/backoff chain cannot hide a wrong answer.
    fn step_until<L: Link>(service: &mut PullService<L>, wanted: &str) -> Value {
        for _ in 0..20 {
            let step: Value = serde_json::from_str(&service.advance_json()).expect("step JSON");
            if step.get("step").and_then(Value::as_str) == Some(wanted) {
                return step;
            }
        }
        panic!("never reached step {wanted}");
    }

    fn temp_home(tag: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "aimail-broker-{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|duration| duration.as_nanos())
                .unwrap_or(0)
        ));
        std::fs::create_dir_all(&dir).expect("temp home");
        dir
    }

    fn write_binding(home: &std::path::Path, email: &str, extra: Value) {
        let dir = home
            .join("systems")
            .join("sys-1")
            .join(aimail_store::binding::BindingFile::dir_name(email));
        std::fs::create_dir_all(&dir).expect("binding dir");
        let mut document = serde_json::json!({
            "email": email,
            "gateway_url": "https://gw.test",
        });
        if let (Some(base), Some(add)) = (document.as_object_mut(), extra.as_object()) {
            for (key, value) in add {
                base.insert(key.clone(), value.clone());
            }
        }
        std::fs::write(
            dir.join(aimail_contract::naming::BINDING_FILE),
            serde_json::to_vec_pretty(&document).expect("binding JSON"),
        )
        .expect("write binding");
    }

    #[test]
    fn broker_poll_ack_and_send_build_the_http_links_requests() {
        let host = FakeHost::new(|request| {
            if request.url.ends_with("/pending/ack") {
                reply(200, r#"{"acked":2}"#)
            } else if request.url.ends_with("/api/v1/send") {
                reply(200, "{}")
            } else {
                reply(200, r#"{"batches":[]}"#)
            }
        });
        let mut config = poll_config();
        config.anchor = "a@test.local;0123456789abcdef".to_string();
        let link = BrokerLink::new(config, host.clone());

        assert_eq!(link.poll(7), PollAnswer::Empty);
        assert_eq!(link.ack(&[1, 2]), Ok(2));
        assert_eq!(
            link.send("boss@corp.test", "__aimail_pong__:p-1", ""),
            Ok(())
        );

        let requests = host.requests();
        assert_eq!(requests.len(), 3, "poll + ack + send, nothing else");

        let poll = &requests[0];
        assert_eq!(poll.method, "POST");
        assert_eq!(
            poll.url, "https://gw.test/api/v1/aimail-client/pending",
            "the aggregate pending path, same as HttpLink"
        );
        assert_eq!(poll.timeout_ms, 65_000);
        assert_eq!(
            serde_json::from_str::<Value>(poll.body.as_deref().expect("poll body")).expect("body"),
            serde_json::json!({"limit": 7, "timeout_ms": 50_000}),
            "the long-poll body is the one the HTTP link sends"
        );
        assert_eq!(header(poll, "Accept"), Some("application/json"));
        assert_eq!(header(poll, "Content-Type"), Some("application/json"));
        assert_eq!(
            header(poll, "X-Aimail-Client"),
            Some(crate::http::process_client_id()),
            "the process-stable slot identity rides on every leg"
        );
        assert_eq!(
            header(poll, "X-Aimail-Client-Id"),
            Some("z6MktvdKuRtW7PYT2yFaS2bVHt4G2EvuRrwfKr6CvcedZEoA"),
            "the aggregate client id is a signing input and a header"
        );
        assert_eq!(
            header(poll, "X-Aimail-Anchor"),
            Some("a@test.local;0123456789abcdef"),
            "the signed header set, including the caller's anchor claim"
        );

        let ack = &requests[1];
        assert_eq!(ack.url, "https://gw.test/api/v1/aimail-client/pending/ack");
        assert_eq!(
            serde_json::from_str::<Value>(ack.body.as_deref().expect("ack body")).expect("body"),
            serde_json::json!({"ids": [1, 2]})
        );
        let send = &requests[2];
        assert_eq!(send.url, "https://gw.test/api/v1/send");
        assert_eq!(
            serde_json::from_str::<Value>(send.body.as_deref().expect("send body")).expect("body"),
            serde_json::json!({
                "to": "boss@corp.test",
                "subject": "__aimail_pong__:p-1",
                "markdown": "",
            })
        );
    }

    #[test]
    fn broker_link_resolves_the_binding_anchor_claim_like_http() {
        let home = temp_home("anchor");
        let host_id = "host_0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
        let workspace_binding = "1ca93fb661cba2d5a7e8cccfc261e72411b641880e5b4cd90412966cc5cb3fe4";
        write_binding(
            &home,
            "a@test.local",
            serde_json::json!({
                "agent_system_id": "z6MktvdKuRtW7PYT2yFaS2bVHt4G2EvuRrwfKr6CvcedZEoA",
                "host_id": host_id,
                "workspace_binding": workspace_binding,
                "workspace_path": "/work/a",
                "system_id": "sys-1",
            }),
        );
        let host = FakeHost::new(|_| reply(200, r#"{"batches":[]}"#));
        let mut config = poll_config();
        config.home = Some(home);
        config.identity = "a@test.local".to_string();
        let link = BrokerLink::new(config, host.clone());
        assert_eq!(link.poll(20), PollAnswer::Empty);
        let requests = host.requests();
        let expected =
            aimail_ident::workspace_binding_header([("a@test.local", workspace_binding)]);
        assert_eq!(
            header(&requests[0], "X-Aimail-Anchor"),
            Some(expected.as_str()),
            "a claim resolved from the binding, not frozen at arm time"
        );
        assert_eq!(
            header(&requests[0], "X-Aimail-Client-Id"),
            Some("z6MktvdKuRtW7PYT2yFaS2bVHt4G2EvuRrwfKr6CvcedZEoA")
        );
    }

    #[test]
    fn broker_probe_and_sse_never_touch_the_host() {
        let host = FakeHost::new(|_| {
            panic!("the broker must not make a request for a probe or a stream");
        });
        let link = BrokerLink::new(poll_config(), host.clone());
        assert_eq!(
            link.probe(),
            ProbeAnswer::Refused {
                reason: "broker transport is poll-only".to_string(),
                status: None,
            }
        );
        assert_eq!(
            link.open_stream(),
            StreamAnswer::Refused {
                reason: "broker transport is poll-only".to_string(),
                status: None,
            }
        );
        assert_eq!(
            link.next_frame(),
            Frame::Closed {
                reason: "broker transport is poll-only".to_string(),
            }
        );
        assert!(host.requests().is_empty());
    }

    #[test]
    fn broker_401_is_auth_fatal_and_never_retries_or_acks() {
        let host = FakeHost::new(|_| reply(401, r#"{"error":"unauthorized"}"#));
        let mut service =
            PullService::new(poll_config(), BrokerLink::new(poll_config(), host.clone()));
        let stop = step_until(&mut service, "stop");
        assert_eq!(stop["reason"], "auth-fatal");
        assert_eq!(stop["fatal"], true);
        let requests = host.requests();
        assert!(!requests.is_empty(), "the poll leg was attempted");
        assert!(
            requests
                .iter()
                .all(|request| request.url.ends_with("/pending")),
            "only the pending leg, never an ack or a stream: {:?}",
            host.paths()
        );
        assert_eq!(service.stats().acked, 0);
    }

    #[test]
    fn broker_poll_only_loop_sends_no_probe_or_stream_request() {
        let polls = Arc::new(AtomicUsize::new(0));
        let counter = polls.clone();
        let host = FakeHost::new(move |_| {
            counter.fetch_add(1, Ordering::SeqCst);
            reply(200, r#"{"batches":[]}"#)
        });
        let mut service =
            PullService::new(poll_config(), BrokerLink::new(poll_config(), host.clone()));
        for _ in 0..3 {
            assert!(matches!(service.advance(), Step::Idle(_)));
        }
        for request in host.requests() {
            assert_eq!(request.method, "POST");
            assert_eq!(request.url, "https://gw.test/api/v1/aimail-client/pending");
        }
        assert!(polls.load(Ordering::SeqCst) >= 1);
        assert_eq!(service.stats().round_errors, 0);
    }

    #[test]
    fn broker_parses_normal_replies_and_marks_401_and_403_fatal() {
        let empty = FakeHost::new(|_| reply(200, r#"{"batches":[]}"#));
        assert_eq!(
            BrokerLink::new(poll_config(), empty).poll(20),
            PollAnswer::Empty
        );

        let mail = FakeHost::new(|_| reply(200, batch(&[mail(9)])));
        match BrokerLink::new(poll_config(), mail).poll(20) {
            PollAnswer::Mail { deliveries } => {
                assert_eq!(deliveries.len(), 1);
                assert_eq!(deliveries[0].id, 9);
                assert_eq!(deliveries[0].body["subject"], "hi");
            }
            other => panic!("expected a mail, got {other:?}"),
        }

        for status in [401_u16, 403] {
            let refused = FakeHost::new(move |_| reply(status, r#"{"error":"nope"}"#));
            assert_eq!(
                BrokerLink::new(poll_config(), refused).poll(20),
                PollAnswer::Failed {
                    reason: "nope".to_string(),
                    auth: true,
                },
                "status {status}"
            );
        }
        let html = FakeHost::new(|_| reply(502, "<html>bad gateway</html>"));
        assert_eq!(
            BrokerLink::new(poll_config(), html).poll(20),
            PollAnswer::Failed {
                reason: "<html>bad gateway</html>".to_string(),
                auth: false,
            }
        );
        let occupied = FakeHost::new(|_| reply(409, r#"{"error":"occupied"}"#));
        match BrokerLink::new(poll_config(), occupied).poll(20) {
            PollAnswer::Occupied { wait_ms } => assert!(wait_ms > 0),
            other => panic!("expected the slot wait, got {other:?}"),
        }
    }

    #[test]
    fn broker_acks_only_after_the_host_accepted_the_delivery() {
        let polls = Arc::new(AtomicUsize::new(0));
        let counter = polls.clone();
        let host = FakeHost::new(move |request| {
            if request.url.ends_with("/pending/ack") {
                reply(200, r#"{"acked":1}"#)
            } else if counter.fetch_add(1, Ordering::SeqCst) == 0 {
                reply(200, batch(&[mail(7)]))
            } else {
                reply(200, r#"{"batches":[]}"#)
            }
        });
        let config = poll_config();
        let link = BrokerLink::new(config.clone(), host.clone());
        let mut service = PullService::new(config, link);

        let deliver = step_until(&mut service, "deliver");
        assert_eq!(deliver["delivery_id"], 7);
        assert_eq!(service.stats().acked, 0);
        assert!(
            host.requests()
                .iter()
                .all(|request| !request.url.ends_with("/pending/ack")),
            "nothing is acked before the host answers"
        );

        service
            .feed_json(r#"{"status":"accepted"}"#)
            .expect("verdict");
        // Close the round: the ack leg is the next thing the loop does.
        let _ = service.advance();
        assert_eq!(service.stats().acked, 1);
        let ack = host
            .requests()
            .into_iter()
            .find(|request| request.url.ends_with("/pending/ack"))
            .expect("ack request");
        assert_eq!(
            serde_json::from_str::<Value>(ack.body.as_deref().expect("ack body")).expect("body"),
            serde_json::json!({"ids": [7]})
        );
    }

    #[test]
    fn broker_skip_and_failure_never_ack() {
        for verdict in [
            r#"{"status":"skipped","reason":"paused"}"#,
            r#"{"status":"failed","detail":"host raised"}"#,
        ] {
            let host = FakeHost::new(|request| {
                if request.url.ends_with("/pending/ack") {
                    reply(200, r#"{"acked":1}"#)
                } else {
                    reply(200, batch(&[mail(3)]))
                }
            });
            let config = poll_config();
            let mut service =
                PullService::new(config.clone(), BrokerLink::new(config, host.clone()));
            let deliver = step_until(&mut service, "deliver");
            assert_eq!(deliver["delivery_id"], 3);
            service.feed_json(verdict).expect("verdict");
            let _ = service.advance();
            assert_eq!(service.stats().acked, 0, "verdict {verdict}");
            assert!(
                host.requests()
                    .iter()
                    .all(|request| !request.url.ends_with("/pending/ack")),
                "a declined delivery must stay pending: {verdict}"
            );
        }
    }

    #[test]
    fn broker_transport_failure_delivers_nothing_and_never_acks() {
        let host = FakeHost::new(|_| Err("connection refused".to_string()));
        let config = poll_config();
        let mut service = PullService::new(config.clone(), BrokerLink::new(config, host.clone()));
        let step: Value = serde_json::from_str(&service.advance_json()).expect("step JSON");
        assert_eq!(
            step["step"], "idle",
            "a failed round waits, it does not deliver"
        );
        assert!(service.stats().round_errors >= 1);
        assert_eq!(service.stats().acked, 0);
        let requests = host.requests();
        assert!(!requests.is_empty());
        assert!(requests
            .iter()
            .all(|request| !request.url.ends_with("/pending/ack")));
        assert!(service.stats().delivered == 0);
    }

    #[test]
    fn broker_ack_failure_is_recorded_and_not_counted_as_acked() {
        let host = FakeHost::new(|request| {
            if request.url.ends_with("/pending/ack") {
                Err("ack transport failed".to_string())
            } else {
                reply(200, batch(&[mail(11)]))
            }
        });
        let config = poll_config();
        let mut service = PullService::new(config.clone(), BrokerLink::new(config, host.clone()));
        let deliver = step_until(&mut service, "deliver");
        assert_eq!(deliver["delivery_id"], 11);
        service
            .feed_json(r#"{"status":"accepted"}"#)
            .expect("verdict");
        let _ = service.advance();
        assert_eq!(service.stats().acked, 0, "a failed ack is not an ack");
        assert!(service
            .drain_ledger()
            .iter()
            .any(|line| line.contains("ack failed")));
        assert!(host
            .requests()
            .iter()
            .any(|request| request.url.ends_with("/pending/ack")));
    }

    #[test]
    fn broker_attachments_and_profiles_are_fetched_through_the_host() {
        let home = temp_home("attachments");
        write_binding(&home, "a@test.local", serde_json::json!({}));
        let host = FakeHost::new(move |request| {
            if request.url.ends_with("/api/v1/aimail-client/pending") {
                reply(
                    200,
                    serde_json::json!({
                        "batches": [{
                            "body": {
                                "message_id": "<m-51@test.local>",
                                "subject": "with a note",
                                "from": "boss@corp.test",
                                "to": "a@test.local",
                                "cc": "peer@corp.test",
                                "body": "see attached",
                                "attachments": [
                                    {"attachment_id": "a1", "filename": "note.md"}
                                ]
                            },
                            "deliveries": [{
                                "id": 51,
                                "email": "a@test.local",
                                "headers": {"X-Aimail-Email": "a@test.local"}
                            }]
                        }]
                    })
                    .to_string(),
                )
            } else if request.url.contains("/api/v1/attachments/a1") {
                reply(200, b"# note\nbody".as_slice())
            } else if request.url.contains("/api/v1/contacts?addresses=") {
                reply(
                    200,
                    serde_json::json!({
                        "my_profile": "reviewer",
                        "sender_profile": {"boss@corp.test": "manager"},
                        "recipients_profile": {"a@test.local": "reviewer"}
                    })
                    .to_string(),
                )
            } else {
                Err(format!("unexpected request {}", request.url))
            }
        });
        let mut config = poll_config();
        config.identity = "a@test.local".to_string();
        config.system_id = "sys-1".to_string();
        config.month = Some("202612".to_string());
        config.home = Some(home.clone());

        let link = BrokerLink::new(config.clone(), host.clone());
        let mut service = PullService::new(config.clone(), link)
            .with_attachments(Box::new(BrokerAttachments::new(
                config.clone(),
                host.clone(),
            )))
            .with_profiles(Box::new(BrokerProfiles::new(config, host.clone())));
        let deliver = step_until(&mut service, "deliver");
        assert_eq!(deliver["delivery_id"], 51);
        assert_eq!(deliver["payload"]["my_profile"], "reviewer");
        assert_eq!(
            deliver["payload"]["sender_profile"]["boss@corp.test"],
            "manager"
        );
        assert_eq!(
            deliver["payload"]["recipients_profile"]["a@test.local"],
            "reviewer"
        );
        let attachments = deliver["attachments"]
            .as_array()
            .expect("saved attachments");
        assert_eq!(attachments.len(), 1);
        let saved = attachments[0].as_str().expect("saved path");
        assert!(saved.ends_with("/note.md"), "{saved}");
        assert_eq!(
            std::fs::read(saved).expect("read attachment"),
            b"# note\nbody"
        );

        let requests = host.requests();
        let attachment = requests
            .iter()
            .find(|request| request.url.ends_with("/api/v1/attachments/a1"))
            .expect("attachment leg went through the broker");
        assert_eq!(attachment.method, "GET");
        assert!(attachment.body.is_none());
        assert_eq!(header(attachment, "Accept"), Some("application/json"));
        assert_eq!(
            header(attachment, "X-Aimail-Client"),
            Some(crate::http::process_client_id())
        );
        let profiles = requests
            .iter()
            .find(|request| request.url.contains("/api/v1/contacts?addresses="))
            .expect("profile leg went through the broker");
        assert_eq!(profiles.method, "GET");
        assert!(profiles.body.is_none());
        assert!(
            profiles
                .url
                .contains("boss@corp.test%2Ca@test.local%2Cpeer@corp.test"),
            "sender first, comma encoded: {}",
            profiles.url
        );
    }

    #[test]
    fn broker_profile_failure_is_non_fatal_and_injects_nothing() {
        let home = temp_home("profiles-fail");
        write_binding(&home, "a@test.local", serde_json::json!({}));
        let host = FakeHost::new(|request| {
            if request.url.ends_with("/api/v1/aimail-client/pending") {
                reply(
                    200,
                    serde_json::json!({
                        "batches": [{
                            "body": {
                                "message_id": "<m-62@test.local>",
                                "subject": "who am I",
                                "from": "boss@corp.test",
                                "to": "a@test.local",
                                "body": "hello"
                            },
                            "deliveries": [{
                                "id": 62,
                                "email": "a@test.local",
                                "headers": {}
                            }]
                        }]
                    })
                    .to_string(),
                )
            } else if request.url.contains("/api/v1/contacts?addresses=") {
                Err("contacts transport failed".to_string())
            } else {
                Err(format!("unexpected request {}", request.url))
            }
        });
        let mut config = poll_config();
        config.identity = "a@test.local".to_string();
        config.system_id = "sys-1".to_string();
        config.home = Some(home);
        let link = BrokerLink::new(config.clone(), host.clone());
        let mut service = PullService::new(config.clone(), link)
            .with_profiles(Box::new(BrokerProfiles::new(config, host)));
        let deliver = step_until(&mut service, "deliver");
        assert_eq!(deliver["delivery_id"], 62);
        assert!(
            deliver["payload"].get("my_profile").is_none(),
            "a failed lookup injects nothing and the mail is still delivered"
        );
        assert_eq!(deliver["payload"]["subject"], "who am I");
    }

    /// A verifier that accepts everything: the route, not the DID check, is under test.
    struct AcceptVerifier;

    impl DeliveryVerifier for AcceptVerifier {
        fn verify(&self, _envelope: &Envelope) -> VerifyReport {
            VerifyReport {
                drop: None,
                audit: Vec::new(),
                verdict: Some("accept".to_string()),
                reason: None,
                signed_body: None,
            }
        }
    }

    /// A verifier that rejects every mail (the state a production verifier reaches on an invalid
    /// DID signature or a tampered envelope). The production verifier is exercised in
    /// `aimail-engine`'s broker integration test; here the seam proves the broker path honors it.
    struct DropVerifier;

    impl DeliveryVerifier for DropVerifier {
        fn verify(&self, _envelope: &Envelope) -> VerifyReport {
            VerifyReport {
                drop: Some(VerifyDrop {
                    reason: "signature_invalid".to_string(),
                    detail: "tampered envelope".to_string(),
                    audit: Vec::new(),
                }),
                audit: Vec::new(),
                verdict: Some("reject".to_string()),
                reason: Some("signature_invalid".to_string()),
                signed_body: None,
            }
        }
    }

    /// A mail with no sender/recipients, so enrichment does not try a profile lookup; routing
    /// (the thing under test) keys off the delivery's address.
    fn route_mail(id: u64) -> RawDelivery {
        RawDelivery {
            id,
            email: "a@test.local".into(),
            headers: serde_json::json!({}),
            body: serde_json::json!({"subject": "hi"}),
        }
    }

    #[test]
    fn broker_paused_and_unbound_addresses_are_never_delivered_or_acked() {
        for (tag, binding_email, paused) in [
            ("paused", Some("a@test.local"), true),
            ("unbound", Some("other@test.local"), false),
            ("no-binding", None, false),
        ] {
            let home = temp_home(tag);
            if let Some(email) = binding_email {
                write_binding(&home, email, serde_json::json!({"paused": paused}));
            }
            let polls = Arc::new(AtomicUsize::new(0));
            let counter = polls.clone();
            let host = FakeHost::new(move |request| {
                if request.url.ends_with("/pending/ack") {
                    reply(200, r#"{"acked":1}"#)
                } else if counter.fetch_add(1, Ordering::SeqCst) == 0 {
                    reply(200, batch(&[route_mail(5)]))
                } else {
                    reply(200, r#"{"batches":[]}"#)
                }
            });
            let mut config = poll_config();
            config.identity = "a@test.local".to_string();
            config.system_id = "sys-1".to_string();
            config.month = Some("202612".to_string());
            config.home = Some(home.clone());
            let link = BrokerLink::new(config.clone(), host.clone());
            let mut service = PullService::new(config, link);
            service.set_verifier(std::sync::Arc::new(AcceptVerifier));

            for _ in 0..4 {
                match service.advance() {
                    Step::Deliver { .. } => {
                        panic!("a {tag} address must never be handed to the host")
                    }
                    Step::Idle(_) => {}
                    Step::Stop { .. } => break,
                }
            }
            assert!(service.stats().skipped >= 1, "{tag}: the router skipped it");
            assert_eq!(service.stats().acked, 0, "{tag}: a skip is not acked");
            assert!(
                host.requests()
                    .iter()
                    .all(|request| !request.url.ends_with("/pending/ack")),
                "{tag}: no ack leg may be sent: {:?}",
                host.paths()
            );
            assert!(
                host.requests()
                    .iter()
                    .all(|request| request.url.ends_with("/pending")),
                "{tag}: only the pending poll, no verification-time network leg: {:?}",
                host.paths()
            );
        }
    }

    #[test]
    fn broker_verifier_drop_is_never_delivered_and_keeps_the_n33_ack() {
        let home = temp_home("drop");
        write_binding(&home, "a@test.local", serde_json::json!({}));
        let polls = Arc::new(AtomicUsize::new(0));
        let counter = polls.clone();
        let host = FakeHost::new(move |request| {
            if request.url.ends_with("/pending/ack") {
                reply(200, r#"{"acked":1}"#)
            } else if request.url.ends_with("/pending") {
                if counter.fetch_add(1, Ordering::SeqCst) == 0 {
                    reply(200, batch(&[mail(9)]))
                } else {
                    reply(200, r#"{"batches":[]}"#)
                }
            } else {
                Err(format!("unexpected request {}", request.url))
            }
        });
        let mut config = poll_config();
        config.identity = "a@test.local".to_string();
        config.system_id = "sys-1".to_string();
        config.month = Some("202612".to_string());
        config.home = Some(home);
        let link = BrokerLink::new(config.clone(), host.clone());
        let mut service = PullService::new(config, link);
        service.set_verifier(std::sync::Arc::new(DropVerifier));

        let mut delivered = false;
        for _ in 0..4 {
            match service.advance() {
                Step::Deliver { .. } => delivered = true,
                Step::Idle(_) => {}
                Step::Stop { .. } => break,
            }
        }
        assert!(!delivered, "a dropped delivery must never reach the host");
        assert_eq!(service.stats().dropped, 1);
        // N33 (existing contract, unchanged): a rejected delivery is acked by the kernel after
        // its rejection copy is written. The host is never asked for a verdict, so no host-side
        // ack exists; only the kernel's own ack leg is present.
        assert_eq!(service.stats().acked, 1);
        let paths = host.paths();
        assert!(
            paths.iter().any(|url| url.ends_with("/pending/ack")),
            "N33: the kernel acks a dropped delivery itself: {paths:?}"
        );
        assert!(
            paths
                .iter()
                .all(|url| url.ends_with("/pending") || url.ends_with("/pending/ack")),
            "the drop path must not fetch profiles/attachments: {paths:?}"
        );
    }

    #[test]
    fn broker_attachment_over_the_default_cap_is_refused() {
        let body = vec![0u8; MAX_ATTACHMENT_BYTES + 1];
        let host = FakeHost::new(move |request| {
            if request.url.ends_with("/api/v1/attachments/a1") {
                reply(200, &body)
            } else {
                Err(format!("unexpected request {}", request.url))
            }
        });
        let error = BrokerAttachments::new(poll_config(), host)
            .fetch("a@test.local", "a1")
            .expect_err("an attachment above 20 MiB must be refused");
        assert!(
            error.contains(&MAX_ATTACHMENT_BYTES.to_string()),
            "the 20 MiB broker attachment limit must be the refusal: {error}"
        );
    }
}
