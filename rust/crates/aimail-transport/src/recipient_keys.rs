//! Recipient `keyAgreementPublicKey` resolution from an EmailBinding anchor v2.
//!
//! The sender reads the address's active EmailBinding anchor v2 through the gateway's attested
//! by-email route and verifies the AnchorProof against the pinned chain-owner proof signer. There
//! is no separate KeyEncryption anchor or encryption-key list: one EmailBinding record yields the
//! DID, the normalized email and the X25519 child public key.

use aimail_host::{HostError, RecipientKeyResolver};
use aimail_protocol::anchor::verify_attested_anchor;
use aimail_protocol::httpsig::fresh_nonce;
use aimail_protocol::recipient_keys::{
    active_email_binding, email_binding_lookup_path, RecipientBinding,
};
use aimail_types::{AttestedAnchor, PublicKey};
use did_sdk::AnchorRecord;
use serde_json::Value;

use crate::attestation::effective_attestation_trust_root;
use crate::blocking;
use crate::http::HttpConfig;

/// Recipient-key resolver backed by `GET /api/v1/did/anchor/email/:address?nonce=...`.
#[derive(Debug, Clone)]
pub struct GatewayRecipientKeyResolver {
    base_url: String,
    timeout_ms: u64,
    trust_root: Option<String>,
}

impl GatewayRecipientKeyResolver {
    /// Build a resolver for one gateway.
    #[must_use]
    pub fn new(base_url: impl Into<String>, timeout_ms: u64) -> Self {
        Self {
            base_url: base_url.into(),
            timeout_ms,
            trust_root: None,
        }
    }

    /// Pin a chain-owner AnchorProof signer for tests or an explicit host configuration.
    #[must_use]
    pub fn with_trust_root(mut self, trust_root: impl Into<String>) -> Self {
        self.trust_root = Some(trust_root.into());
        self
    }

    fn binding(&self, address: &str) -> Result<RecipientBinding, HostError> {
        let address = address.trim().to_ascii_lowercase();
        let nonce = fresh_nonce()
            .ok_or_else(|| HostError::unsupported("kem_no_key: fresh nonce generation failed"))?;
        let path = email_binding_lookup_path(&address, &nonce);
        let reply = blocking::request(
            HttpConfig::new(self.base_url.clone()).with_timeout_ms(self.timeout_ms),
            "GET",
            &path,
            None,
            &[],
        );
        if reply.status != 200 {
            return Err(HostError::unsupported(format!(
                "kem_no_key: EmailBinding lookup failed for {address} (status {})",
                reply.status
            )));
        }
        let attested: AttestedAnchor = serde_json::from_value(Value::Object(reply.fields.clone()))
            .map_err(|_| {
                HostError::unsupported(format!(
                    "kem_no_key: malformed EmailBinding attestation for {address}"
                ))
            })?;
        let record: AnchorRecord = serde_json::from_str(&attested.anchor_json).map_err(|_| {
            HostError::unsupported(format!(
                "kem_no_key: malformed EmailBinding anchor for {address}"
            ))
        })?;
        let trust_root = effective_attestation_trust_root(self.trust_root.as_deref());
        verify_attested_anchor(&attested, &record.anchor_id, &nonce, &trust_root).map_err(
            |error| {
                HostError::unsupported(format!(
                    "kem_no_key: EmailBinding AnchorProof failed for {address}: {error}"
                ))
            },
        )?;
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|duration| duration.as_secs() as i64)
            .unwrap_or(i64::MAX);
        active_email_binding(&address, &record, now).ok_or_else(|| {
            HostError::unsupported(format!(
                "kem_no_key: no active EmailBinding anchor v2 for {address}"
            ))
        })
    }
}

impl RecipientKeyResolver for GatewayRecipientKeyResolver {
    fn encryption_key(&self, address: &str) -> Result<PublicKey, HostError> {
        let binding = self.binding(address)?;
        Ok(PublicKey {
            algorithm: "x25519".to_string(),
            bytes: binding.key_agreement_public_key_bytes.to_vec(),
        })
    }
}

/// Select the verified EmailBinding v2 recipient facts for `address`, if the record is active.
#[must_use]
pub fn choose_key_with_kid(
    address: &str,
    record: &AnchorRecord,
    now: i64,
) -> Option<RecipientBinding> {
    active_email_binding(address, record, now)
}

/// Select the verified X25519 child public key for `address`.
#[must_use]
pub fn choose_key(address: &str, record: &AnchorRecord, now: i64) -> Option<[u8; 32]> {
    choose_key_with_kid(address, record, now).map(|binding| binding.key_agreement_public_key_bytes)
}
