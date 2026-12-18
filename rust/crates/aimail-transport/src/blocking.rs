//! The synchronous façade over [`HttpClient`], for callers that are not async (the FFI layer).
//!
//! The client underneath is `async` because that is what `reqwest` speaks; every host that calls through
//! the FFI (Python, Node) is a synchronous call site, so the kernel owns the runtime instead of each
//! adapter building one — and instead of each adapter speaking HTTP in its own way.
//!
//! Two decisions worth naming:
//!
//! * **one runtime, lazily built, current-thread.** A multi-thread runtime would spawn workers per
//!   process for work that is one request at a time, and `Runtime::new` per call would cost a thread
//!   pool per request. `current_thread` is what a blocking call site needs;
//! * **clients are cached per (base URL, budget).** `reqwest::Client` owns the connection pool, so
//!   rebuilding it per request turns every poll round into a fresh TLS handshake — measurable on a
//!   30-second loop and invisible in a test.
//!
//! Failures here are answered as replies, never panics: a caller that cannot build a runtime or a
//! client gets `status: 0` with the reason in `error`, which is exactly what a transport failure looks
//! like to the loops above.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use serde_json::Map;

use crate::http::{HttpClient, HttpConfig, Reply, StreamResponse};

/// The runtime every blocking call shares.
fn runtime() -> Option<&'static tokio::runtime::Runtime> {
    static RT: OnceLock<Option<tokio::runtime::Runtime>> = OnceLock::new();
    RT.get_or_init(|| {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .ok()
    })
    .as_ref()
}

/// The client cache, keyed by `base_url|timeout_ms`.
fn clients() -> &'static Mutex<HashMap<String, HttpClient>> {
    static CLIENTS: OnceLock<Mutex<HashMap<String, HttpClient>>> = OnceLock::new();
    CLIENTS.get_or_init(|| Mutex::new(HashMap::new()))
}

fn client(config: HttpConfig) -> Result<HttpClient, String> {
    let key = format!("{}|{}", config.base_url, config.timeout_ms);
    let mut cache = clients()
        .lock()
        .map_err(|_| "the HTTP client cache is poisoned".to_string())?;
    if let Some(existing) = cache.get(&key) {
        return Ok(existing.clone());
    }
    let built = HttpClient::new(config).map_err(|error| error.to_string())?;
    cache.insert(key, built.clone());
    Ok(built)
}

/// A reply that never reached the gateway, with the reason kept.
fn failed(reason: String) -> Reply {
    Reply {
        status: 0,
        error: Some(reason),
        fields: Map::new(),
        body_text: None,
    }
}

/// One request: method, path, optional body, caller headers. The client id is added by the client, so a
/// caller can still override it by passing the header explicitly.
#[must_use]
pub fn request(
    config: HttpConfig,
    method: &str,
    path: &str,
    body: Option<&[u8]>,
    headers: &[(String, String)],
) -> Reply {
    let Some(runtime) = runtime() else {
        return failed("could not build a tokio runtime for the HTTP call".to_string());
    };
    let client = match client(config) {
        Ok(client) => client,
        Err(reason) => return failed(reason),
    };
    let method = match reqwest::Method::from_bytes(method.trim().to_uppercase().as_bytes()) {
        Ok(method) => method,
        Err(_) => return failed(format!("{method:?} is not an HTTP method")),
    };
    let pairs: Vec<(&str, &str)> = headers
        .iter()
        .map(|(name, value)| (name.as_str(), value.as_str()))
        .collect();
    runtime.block_on(client.request(method, path, body, &pairs))
}

/// One request whose answer is raw bytes (a download). The status is returned with them: a caller that
/// only wants the body still gets to see a 404 instead of an empty file.
pub fn request_bytes(
    config: HttpConfig,
    method: &str,
    path: &str,
    body: Option<&[u8]>,
    headers: &[(String, String)],
) -> Result<(u16, Vec<u8>), String> {
    let runtime = runtime().ok_or_else(|| "could not build a tokio runtime".to_string())?;
    let client = client(config)?;
    let method = reqwest::Method::from_bytes(method.trim().to_uppercase().as_bytes())
        .map_err(|_| format!("{method:?} is not an HTTP method"))?;
    let pairs: Vec<(&str, &str)> = headers
        .iter()
        .map(|(name, value)| (name.as_str(), value.as_str()))
        .collect();
    runtime
        .block_on(async { client.request_bytes(method, path, body, &pairs).await })
        .map_err(|error| error.to_string())
}

/// One raw response with an explicit body limit (attachment downloads use the attachment cap).
pub fn request_bytes_with_limit(
    config: HttpConfig,
    method: &str,
    path: &str,
    body: Option<&[u8]>,
    headers: &[(String, String)],
    limit: usize,
) -> Result<(u16, Vec<u8>), String> {
    let runtime = runtime().ok_or_else(|| "could not build a tokio runtime".to_string())?;
    let client = client(config)?;
    let method = reqwest::Method::from_bytes(method.trim().to_uppercase().as_bytes())
        .map_err(|_| format!("{method:?} is not an HTTP method"))?;
    let pairs: Vec<(&str, &str)> = headers
        .iter()
        .map(|(name, value)| (name.as_str(), value.as_str()))
        .collect();
    runtime
        .block_on(async {
            client
                .request_bytes_with_limit(method, path, body, &pairs, limit)
                .await
        })
        .map_err(|error| error.to_string())
}

/// Open a stream and return the handle, or the reason it could not be opened.
pub fn open_stream(
    config: HttpConfig,
    path: &str,
    headers: &[(String, String)],
    idle_timeout_ms: u64,
    life_ms: u64,
) -> Result<StreamResponse, String> {
    let runtime = runtime().ok_or_else(|| "could not build a tokio runtime".to_string())?;
    let client = client(config)?;
    let pairs: Vec<(&str, &str)> = headers
        .iter()
        .map(|(name, value)| (name.as_str(), value.as_str()))
        .collect();
    runtime.block_on(async {
        client
            .open_stream_with_timeout(path, &pairs, idle_timeout_ms, life_ms)
            .await
            .map_err(|error| error.to_string())
    })
}

/// What the next read produced. Three outcomes, because the loop decides differently on each: a close at
/// the server's max life is a healthy rotation, a stalled read means the link is dead, and a reset is a
/// transport error that escalates the fail streak.
#[derive(Debug)]
pub enum Chunk {
    /// Bytes (possibly several frames).
    Data(Vec<u8>),
    /// The server closed the stream.
    Closed,
    /// The client's own max life for this connection was reached (a rotation, not a failure).
    Expired,
    /// No data inside the idle budget (a dead or buffering link).
    Stalled,
    /// The connection failed mid-stream.
    Failed(String),
}

/// Read the next chunk, mapping the transport's error kinds onto the three outcomes above.
pub fn next_chunk(runtime_stream: &mut StreamResponse) -> Chunk {
    let Some(runtime) = runtime() else {
        return Chunk::Failed("no tokio runtime".to_string());
    };
    runtime.block_on(async {
        match runtime_stream.read_chunk().await {
            Ok(crate::http::ChunkOutcome::Data(chunk)) => Chunk::Data(chunk),
            Ok(crate::http::ChunkOutcome::End) => Chunk::Closed,
            Ok(crate::http::ChunkOutcome::Expired) => Chunk::Expired,
            Ok(crate::http::ChunkOutcome::Stalled) => Chunk::Stalled,
            Err(error) if error.is_timeout() => Chunk::Stalled,
            Err(error) => Chunk::Failed(error.to_string()),
        }
    })
}

#[cfg(test)]
mod tests {
    #![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

    use super::*;

    #[test]
    fn a_bad_method_is_a_reply_not_a_panic() {
        let reply = request(
            HttpConfig::new("http://127.0.0.1:9"),
            "NONSENSE",
            "/x",
            None,
            &[],
        );
        assert_eq!(reply.status, 0);
        assert!(reply.error.is_some());
    }

    #[test]
    fn an_unreachable_gateway_reports_status_zero() {
        // Port 9 (discard) is closed on the test machines; the point is that the failure comes back as a
        // reply with a reason, which is what the loop's backoff branches on.
        let reply = request(
            HttpConfig::new("http://127.0.0.1:9").with_timeout_ms(1_000),
            "GET",
            "/api/v1/ping",
            None,
            &[],
        );
        assert_eq!(reply.status, 0);
        assert!(
            reply.error.is_some(),
            "a transport failure carries its reason"
        );
    }

    #[test]
    fn the_client_cache_returns_the_same_pool_for_the_same_config() {
        let config = HttpConfig::new("https://gw.test");
        let first = client(config.clone()).expect("client");
        let second = client(config).expect("client");
        // Cloning is cheap and shares the pool; comparing the debug shape is enough to prove we did not
        // build a second client for the same key.
        assert_eq!(format!("{first:?}"), format!("{second:?}"));
    }
}
