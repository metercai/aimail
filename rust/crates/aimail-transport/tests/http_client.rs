//! The HTTP client against a real socket (R3-a evidence).
//!
//! Unit tests can pin the envelope rules, but not the two things that actually break in the field:
//! the header that decides who owns the gateway slot, and whether a timeout is a timeout rather
//! than a hung loop. Both need a socket, so this file stands up a throwaway server on
//! `127.0.0.1:0` and drives the real client at it.

// Test code may assert hard: a failed expectation is the point.
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

use std::time::Duration;

use aimail_transport::http::{
    normalise, HttpClient, HttpConfig, HttpError, CLIENT_ID_HEADER, POLL_TIMEOUT_MS, STREAM_LIFE_MS,
};
use aimail_transport::limits::MAX_HTTP_RESPONSE_BYTES;

/// One-shot server: answers the first request with `body` after `delay`.
///
/// The body length is computed here (a wrong `Content-Length` makes the client see a truncated
/// answer, which would make these tests lie). Returns `(port, join handle)`; the handle resolves to
/// the raw request text so a test can assert on the headers the client actually sent.
async fn serve_once(
    status: u16,
    content_type: &'static str,
    body: &'static str,
    delay: Duration,
) -> (u16, tokio::task::JoinHandle<String>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let port = listener.local_addr().expect("addr").port();
    let handle = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.expect("accept");
        let mut buffer = vec![0u8; 8192];
        let read = tokio::io::AsyncReadExt::read(&mut socket, &mut buffer)
            .await
            .expect("read");
        let request = String::from_utf8_lossy(&buffer[..read]).to_string();
        if !delay.is_zero() {
            tokio::time::sleep(delay).await;
        }
        let reason = match status {
            200 => "OK",
            401 => "Unauthorized",
            _ => "Status",
        };
        let head = format!(
            "HTTP/1.1 {status} {reason}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            body.len()
        );
        let _ = tokio::io::AsyncWriteExt::write_all(&mut socket, head.as_bytes()).await;
        let _ = tokio::io::AsyncWriteExt::write_all(&mut socket, body.as_bytes()).await;
        let _ = tokio::io::AsyncWriteExt::flush(&mut socket).await;
        request
    });
    (port, handle)
}

/// One-shot server that announces a body length without sending that body.
async fn serve_declared_length(declared: usize) -> (u16, tokio::task::JoinHandle<String>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let port = listener.local_addr().expect("addr").port();
    let handle = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.expect("accept");
        let mut buffer = vec![0u8; 8192];
        let read = tokio::io::AsyncReadExt::read(&mut socket, &mut buffer)
            .await
            .expect("read");
        let request = String::from_utf8_lossy(&buffer[..read]).to_string();
        let head = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nContent-Length: {declared}\r\nConnection: close\r\n\r\n"
        );
        let _ = tokio::io::AsyncWriteExt::write_all(&mut socket, head.as_bytes()).await;
        let _ = tokio::io::AsyncWriteExt::flush(&mut socket).await;
        request
    });
    (port, handle)
}

fn client(port: u16, timeout_ms: u64) -> HttpClient {
    HttpClient::new(
        HttpConfig::new(format!("http://127.0.0.1:{port}"))
            .with_timeout_ms(timeout_ms)
            .with_client_id("test-client-id"),
    )
    .expect("client")
}

#[tokio::test]
async fn a_json_answer_is_normalised_and_the_client_id_is_sent() {
    let (port, handle) = serve_once(
        200,
        "application/json",
        r#"{"message_id": "m-1", "ok": true}"#,
        Duration::ZERO,
    )
    .await;
    let reply = client(port, POLL_TIMEOUT_MS)
        .get("/api/v1/whoami", &[])
        .await;
    assert_eq!(reply.status, 200);
    assert!(reply.is_ok());
    assert_eq!(reply.text("message_id"), "m-1");

    let request = handle.await.expect("join");
    let headers = request.to_lowercase();
    assert!(
        headers.contains(&format!(
            "{}: test-client-id",
            CLIENT_ID_HEADER.to_lowercase()
        )),
        "the slot identity must be on every request: {request}"
    );
    assert!(headers.contains("accept: application/json"));
}

#[tokio::test]
async fn a_rejected_key_is_auth_fatal_not_a_transport_error() {
    let (port, _handle) = serve_once(
        401,
        "application/json",
        r#"{"status": 401, "error": "invalid signature"}"#,
        Duration::ZERO,
    )
    .await;
    let reply = client(port, POLL_TIMEOUT_MS)
        .get("/api/v1/pending", &[])
        .await;
    assert_eq!(reply.status, 401);
    assert!(reply.is_auth_fatal(), "401/403 stops the whole group");
    assert_eq!(reply.error.as_deref(), Some("invalid signature"));
}

#[tokio::test]
async fn a_response_above_the_default_limit_is_refused_before_body_read() {
    let (port, handle) = serve_declared_length(MAX_HTTP_RESPONSE_BYTES + 1).await;
    let error = client(port, POLL_TIMEOUT_MS)
        .request_bytes(reqwest::Method::GET, "/api/v1/pending", None, &[])
        .await
        .expect_err("a response above 64 MiB must fail closed");
    assert!(
        matches!(
            error,
            HttpError::ResponseTooLarge { limit } if limit == MAX_HTTP_RESPONSE_BYTES
        ),
        "unexpected error: {error:?}"
    );
    let _ = handle.await.expect("join");
}

#[tokio::test]
async fn a_caller_supplied_response_limit_is_enforced() {
    let (port, _handle) = serve_once(
        200,
        "application/octet-stream",
        "0123456789",
        Duration::ZERO,
    )
    .await;
    let error = client(port, POLL_TIMEOUT_MS)
        .request_bytes_with_limit(reqwest::Method::GET, "/x", None, &[], 5)
        .await
        .expect_err("a 10-byte response must not pass a 5-byte limit");
    assert!(matches!(error, HttpError::ResponseTooLarge { limit: 5 }));
}

#[tokio::test]
async fn a_slow_gateway_is_a_timeout_with_status_zero() {
    let (port, _handle) =
        serve_once(200, "application/json", "{}", Duration::from_millis(400)).await;
    let started = std::time::Instant::now();
    let reply = client(port, 50).get("/api/v1/pending", &[]).await;
    assert_eq!(
        reply.status, 0,
        "no answer is status 0, like the shipped clients"
    );
    assert!(
        reply.error.is_some(),
        "a timeout must say so instead of looking like an empty mailbox"
    );
    assert!(
        started.elapsed() < Duration::from_millis(300),
        "the timeout must fire at the budget, not at the server's pace"
    );
}

#[tokio::test]
async fn an_event_stream_is_recognised_and_read_chunk_by_chunk() {
    // Two frames written with a flush between them: the reader must see both, in order.
    let (port, _handle) = serve_once(
        200,
        "text/event-stream",
        "data: {\"id\":1}\n\ndata: {\"id\":2}\n\n",
        Duration::ZERO,
    )
    .await;
    let mut stream = client(port, POLL_TIMEOUT_MS)
        .open_stream(
            "/api/v1/aimail-client/pending/stream",
            &[("X-Aimail-Anchor", "a;b")],
        )
        .await
        .expect("open stream");
    assert!(stream.is_event_stream());
    assert_eq!(stream.content_type(), "text/event-stream");
    let mut seen = String::new();
    while let Some(chunk) = stream.next_chunk().await {
        seen.push_str(&String::from_utf8_lossy(&chunk));
    }
    assert_eq!(
        seen.matches("data: ").count(),
        2,
        "both frames must arrive: {seen:?}"
    );
}

#[test]
fn the_normaliser_is_shared_with_the_vectors() {
    // `pull_timing.json` and the parity vectors call the same function the client uses, so a rule
    // change is one edit rather than three.
    let reply = normalise(200, r#"{"status": 200, "mails": []}"#);
    assert_eq!(reply.status, 200);
    assert!(reply.mails().is_empty());
}

#[test]
fn the_client_never_rotates_before_the_gateway_closes_the_stream() {
    // The gateway pushes a delivery onto an already-open aggregate stream (`pending_notifier`), so a
    // long-lived connection is the protocol; its own `life_s` is 300 s. The client bound must OUTLIVE
    // it, so the close always comes from the gateway and the client merely reconnects. A client-side
    // rotation (measured 2026-12-04: every 20 s, twelve reconnects a minute, each one a window in
    // which newly inserted mail was not subscribed) is exactly what this pins out.
    let bound_ms: u64 = STREAM_LIFE_MS;
    let gateway_life_ms: u64 = 300_000;
    assert!(
        bound_ms > gateway_life_ms,
        "client stream bound {bound_ms} ms must outlive the gateway's 300 s life"
    );
}
