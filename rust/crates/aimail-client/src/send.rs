//! The kernel's implementation of `aimail_tools::send::Sender` (M2.5d).
//!
//! The send *semantics* stay in `aimail-tools`; this module owns the one thing the tool must not:
//! how a request leaves the process (HMAC headers, timeout, HTTP). Both SDK bindings use this
//! struct, so the two languages cannot drift in auth or header assembly.

use aimail_tools::send::{Reply, Sender};
use serde_json::Value;

use aimail_transport::http::HttpConfig;

/// One authenticated HTTP client, as the send tool's port sees it.
#[derive(Debug, Clone)]
pub struct HttpSender {
    base_url: String,
    api_key: String,
    identity: String,
    timeout_ms: u64,
}

impl HttpSender {
    /// Build the client for one address/profile.
    #[must_use]
    pub fn new(
        base_url: impl Into<String>,
        api_key: impl Into<String>,
        identity: impl Into<String>,
        timeout_ms: u64,
    ) -> Self {
        Self {
            base_url: base_url.into(),
            api_key: api_key.into(),
            identity: identity.into(),
            timeout_ms,
        }
    }

    fn reply(status: u16, fields: serde_json::Map<String, Value>) -> Reply {
        Reply {
            status: i64::from(status),
            body: Value::Object(fields),
        }
    }
}

impl Sender for HttpSender {
    fn post(&self, path: &str, content_type: &str, body: &[u8]) -> Reply {
        let mut headers = aimail_transport::service::signed_headers_for(
            &self.base_url,
            &self.api_key,
            &self.identity,
            "",
            "POST",
            path,
            body,
        );
        headers.push(("Content-Type".to_string(), content_type.to_string()));
        let reply = aimail_transport::blocking::request(
            HttpConfig::new(self.base_url.clone()).with_timeout_ms(self.timeout_ms),
            "POST",
            path,
            Some(body),
            &headers,
        );
        Self::reply(reply.status, reply.fields)
    }

    fn get(&self, path: &str) -> Reply {
        let headers = aimail_transport::service::signed_headers_for(
            &self.base_url,
            &self.api_key,
            &self.identity,
            "",
            "GET",
            path,
            b"",
        );
        let reply = aimail_transport::blocking::request(
            HttpConfig::new(self.base_url.clone()).with_timeout_ms(self.timeout_ms),
            "GET",
            path,
            None,
            &headers,
        );
        Self::reply(reply.status, reply.fields)
    }
}
